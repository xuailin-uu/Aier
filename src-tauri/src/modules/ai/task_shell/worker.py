"""One WSL task command. Only the trusted supervisor sees the request/receipt pipe."""
import base64
import json
import os
from pathlib import Path
import pwd
import re
import selectors
import stat
import subprocess
import sys
import time

MAX_FILE_BYTES = 2 << 20
MAX_SNAPSHOT_BYTES = 3 << 20
MAX_FRAME_BYTES = 6 << 20
STAGING_MIB = 6


def emit_log(stream, chunk, skill, logs, overflow):
    print(json.dumps({"log": stream, "data": base64.b64encode(chunk).decode("ascii")}), flush=True)
    # Only duplicate an entire small skill artifact. The command log travels separately.
    if skill and stream not in overflow:
        if len(logs[stream]) + len(chunk) > 128 * 1024:
            overflow.add(stream)
            logs[stream].clear()
        else:
            logs[stream].extend(chunk)


def tool_bindings(home):
    # Only fixed Linux installation paths. Never interpolate a project path, command,
    # environment value or unvalidated symlink into a systemd mount specification.
    result = []

    def bind(source, name):
        if (not re.fullmatch(r"/[a-zA-Z0-9_./+-]+", str(source))
                or not source.exists() or source.resolve() != source):
            return False
        result.extend(["-p", f"BindReadOnlyPaths={source}:/run/tools-desktop-{name}"])
        return True

    nvm = home / ".nvm/versions/node/v24.18.0"
    for prefix in (nvm, Path("/usr/local"), Path("/usr")):
        binary = prefix / "bin/node"
        if binary.is_file() and os.access(binary, os.X_OK) and bind(binary, "node"):
            break
    for prefix in (nvm, Path("/usr/local"), Path("/usr")):
        package = prefix / "lib/node_modules/pnpm"
        if (package / "bin/pnpm.mjs").is_file() and bind(package, "pnpm"):
            break
    rustup = home / ".cargo/bin/rustup"
    installed = home / ".rustup/toolchains"
    if rustup.is_file() and installed.is_dir() and bind(rustup, "rustup"):
        available = set()
        for toolchain in installed.iterdir():
            if (re.fullmatch(r"(?:stable|beta|nightly|[0-9]+[.][0-9]+(?:[.][0-9]+)?)(?:-[0-9-]+)?-[a-z0-9_]+-unknown-linux-(?:gnu|musl)", toolchain.name)
                    and (toolchain / "bin/rustc").is_file() and bind(toolchain, "rust-" + toolchain.name)):
                available.add(toolchain.name)
        # Extract only the default name. Do not expose overrides or host Cargo credentials.
        settings = home / ".rustup/settings.toml"
        if settings.is_file() and settings.resolve() == settings:
            match = re.search(r'^default_toolchain = "([a-z0-9_.-]+)"$', settings.read_text(errors="replace"), re.M)
            if match and match[1] in available:
                result.extend(["--setenv=TOOLS_DESKTOP_RUST_DEFAULT=" + match[1]])
    return result


def tool_mounts(scratch):
    mounts = []
    # Keep the compiler at its /usr/bin location so it can find GCC plugins.
    cc = Path("/etc/alternatives/cc").resolve()
    if cc.parent == Path("/usr/bin") and cc.is_file():
        mounts.extend(["--symlink", str(cc), "/etc/alternatives/cc"])
    if Path("/run/tools-desktop-node").is_file():
        mounts.extend(["--ro-bind", "/run/tools-desktop-node", "/usr/local/bin/node",
                       "--symlink", "node", "/usr/local/bin/nodejs",
                       "--ro-bind-try", "/usr/share/nodejs", "/usr/share/nodejs"])
        if Path("/run/tools-desktop-pnpm").is_dir():
            mounts.extend(["--ro-bind", "/run/tools-desktop-pnpm", "/opt/pnpm",
                           "--symlink", "/opt/pnpm/bin/pnpm.mjs", "/usr/local/bin/pnpm"])
    if Path("/run/tools-desktop-rustup").is_file():
        root = scratch / "rustup"
        root.mkdir()
        default = os.environ.get("TOOLS_DESKTOP_RUST_DEFAULT", "")
        if re.fullmatch(r"[a-z0-9_.-]+", default):
            (root / "settings.toml").write_text(f'version = "12"\ndefault_toolchain = "{default}"\n')
        mounts.extend(["--ro-bind", "/run/tools-desktop-rustup", "/usr/local/bin/rustup",
                       "--setenv", "RUSTUP_HOME", "/tmp/rustup",
                       "--setenv", "RUSTUP_AUTO_INSTALL", "0",
                       "--setenv", "CARGO_HOME", "/tmp/cargo"])
        for source in Path("/run").glob("tools-desktop-rust-*"):
            name = source.name.removeprefix("tools-desktop-rust-")
            mounts.extend(["--ro-bind", str(source), "/tmp/rustup/toolchains/" + name])
        for proxy in ("cargo", "rustc", "rustdoc", "rustfmt", "cargo-fmt", "cargo-clippy", "clippy-driver"):
            mounts.extend(["--symlink", "rustup", "/usr/local/bin/" + proxy])
    return mounts


def launch():
    # Keep the supervisor in the same bounded service as every sandbox child.
    service_seconds = int(sys.argv.pop())
    if not 1 <= service_seconds <= 63:
        raise ValueError("service deadline")
    manager = ["--user"] if os.geteuid() else ["-p", "DynamicUser=yes"]
    # Discover tools before DynamicUser loses access to the caller's home.
    bindings = tool_bindings(Path(pwd.getpwuid(os.getuid()).pw_dir))
    args = ["/usr/bin/systemd-run", *manager, "--quiet", "--pipe", "--wait",
            "--collect", "--service-type=exec", "-p", "TasksMax=32",
            *bindings,
            "-p", "MemoryMax=256M", "-p", "MemorySwapMax=0", "-p", "CPUQuota=100%",
            "-p", f"RuntimeMaxSec={service_seconds}", "-p", "TimeoutStopSec=1", "-p", "LimitCORE=0",
            "-p", "NoNewPrivileges=yes", "-p", "RestrictAddressFamilies=AF_UNIX AF_NETLINK AF_INET AF_INET6",
            "-p", "SystemCallFilter=~io_uring_setup:ENOSYS", "/usr/bin/unshare", "--user",
            "--map-root-user", "--mount", "--propagation", "private",
            "/usr/bin/python3", "-I", "-c", *sys.argv[1:]]
    os.execv(args[0], args)


def check_limits():
    relative = Path("/proc/self/cgroup").read_text().strip().removeprefix("0::/")
    group = Path("/sys/fs/cgroup") / relative
    if int((group / "pids.max").read_text()) > 32 or int((group / "memory.max").read_text()) > 256 << 20:
        raise ValueError("cgroup")
    subprocess.run(["/usr/bin/mount", "-t", "tmpfs", "-o", f"size={STAGING_MIB}m,nr_inodes=256,nodev,nosuid",
                    "tmpfs", "/tmp"], check=True)
    quota = os.statvfs("/tmp")
    if quota.f_blocks * quota.f_frsize > STAGING_MIB << 20 or quota.f_files > 256:
        raise ValueError("tmpfs")


def relative_path(value):
    parts = value.split("/")
    if not value or len(parts) > 16 or any(p in ("", ".", "..") or "\\" in p or ":" in p for p in parts):
        raise ValueError("path")
    return Path(*parts)


def drive_mounts():
    # Identify actual WSL drive roots, including installations with a custom
    # automount root. /mnt also contains WSL system mounts that are not drives.
    mounts = {}
    for line in Path("/proc/self/mountinfo").read_text().splitlines():
        fields, detail = line.split(" - ", 1)
        _, _, _, root, mountpoint, *_ = fields.split()
        kind, source, options = detail.split()
        drive = re.fullmatch(r"([A-Za-z]):(?:\\134)?", source)
        if root == "/" and drive and (kind == "drvfs" or kind == "9p" and "aname=drvfs" in options):
            path = re.sub(r"\\([0-7]{3})", lambda m: chr(int(m[1], 8)), mountpoint)
            mounts.setdefault(drive[1].lower(), path)
    return mounts


def command(request):
    work, inputs = Path("/tmp/work"), Path("/tmp/inputs")
    work.mkdir()
    inputs.mkdir()
    (inputs / "project-files.json").write_text(json.dumps(request.get("catalog", {}), ensure_ascii=False), encoding="utf-8")
    helper = inputs / "drive_files.py"
    helper.write_text(sys.argv[1], encoding="utf-8")
    helper.chmod(0o555)
    project = Path("/tmp/project")
    project.mkdir()
    roots = {"work": work, "project": project}

    if request.get("external"):
        roots["external"] = Path("/tmp/external")
        roots["external"].mkdir()

    def local_path(virtual):
        root, name = virtual.removeprefix("/").split("/", 1)
        return roots[root] / relative_path(name)

    for virtual, encoded in request["files"].items():
        path = local_path(virtual)
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_bytes(base64.b64decode(encoded, validate=True))
    for virtual, mode in sorted(request.get("layout", {}).items(), key=lambda item: -item[0].count("/")):
        path = local_path(virtual)
        if virtual not in request["files"]:
            path.mkdir(parents=True, exist_ok=True)
        path.chmod(mode & 0o777)
    # Pin original inodes through collection so unlink/create cannot reuse an inode
    # and be misreported as a rename. FDs are private to this short-lived supervisor.
    origins = {}
    if request["capture"] and not request.get("verify"):
        for mount, directory in roots.items():
            if mount == "work":
                continue
            for path in directory.rglob("*"):
                name = "/" + mount + "/" + str(path.relative_to(directory))
                fd = os.open(path, os.O_PATH | os.O_NOFOLLOW | os.O_CLOEXEC)
                meta = os.fstat(fd)
                origins[(meta.st_dev, meta.st_ino)] = (name, fd)
    working_dir = "/project" if request["project"] else "/work"
    skill = request.get("skill")
    skill_mount = []
    if skill:
        directory = inputs / "skills"
        for name, encoded in skill["files"].items():
            path = directory / relative_path(name)
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_bytes(base64.b64decode(encoded, validate=True))
        working_dir = skill["cwd"]
        workspace_dir = "/" + working_dir.strip("/").split("/", 1)[0]
        skill_mount = ["--ro-bind", str(directory), skill["directory"],
                       "--setenv", "SKILL_DIR", skill["directory"],
                       "--setenv", "SKILL_WORKSPACE_DIR", workspace_dir]
        for name, value in skill["env"].items():
            skill_mount.extend(["--setenv", name, value])
    if skill or request.get("skillProbe"):
        skill_mount.extend(["--setenv", "PATH", "/work/skill-env/bin:/usr/local/bin:/usr/bin:/bin",
                            "--setenv", "PYTHONPATH", "/work/skill-env/python",
                            "--setenv", "NODE_PATH", "/work/skill-env/node_modules"])
        modules = work / "skill-env" / "node_modules"
        if skill and modules.is_dir():
            skill_mount.extend(["--ro-bind", str(modules), skill["directory"] + "/node_modules"])
    scratch = Path("/tmp/scratch")
    scratch.mkdir()
    if request["project"] and request["capture"]:
        # Dependencies and caches live only for this command. Keep them off the
        # smaller filesystem whose project and work trees are exported.
        subprocess.run(["/usr/bin/mount", "-t", "tmpfs", "-o", "size=64m,nr_inodes=4096,nodev,nosuid",
                        "tmpfs", str(scratch)], check=True)
    network = []
    if request.get("network"):
        # Share WSL routes (including loopback) and only the public resolver/trust files.
        network.append("--share-net")
        for path in ("/etc/resolv.conf", "/etc/hosts", "/etc/nsswitch.conf"):
            network.extend(["--ro-bind-try", path, path])
        for bundle in ("/etc/ssl/certs/ca-certificates.crt", "/etc/pki/tls/certs/ca-bundle.crt",
                       "/etc/ssl/cert.pem"):
            if os.path.isfile(bundle):
                network.extend(["--ro-bind", bundle, bundle, "--setenv", "SSL_CERT_FILE", bundle])
                break
    drives = []
    if "acceptancePython" in request:
        # Only the test build sets this private frame field. The grader and its
        # hidden examples live outside both the project and the dependency mount.
        import sysconfig
        drives.extend(["--ro-bind", request["acceptancePython"], sysconfig.get_path("purelib")])
    else:
        for letter, source in drive_mounts().items():
            drives.extend(["--ro-bind", source, "/mnt/" + letter])
    tools = tool_mounts(scratch)
    # Apply user values after defaults. Skill-specific bindings below stay authoritative.
    environment = []
    for key, value in request.get("environment", {}).items():
        environment.extend(["--setenv", key, value])
    args = ["/usr/bin/bwrap", "--unshare-all", "--die-with-parent", "--new-session",
            "--cap-drop", "ALL", "--clearenv", *network, "--setenv", "PATH", "/usr/local/bin:/usr/bin:/bin",
            "--setenv", "HOME", "/work", "--setenv", "LC_ALL", "C.UTF-8",
            "--setenv", "XDG_CACHE_HOME", "/tmp/cache",
            "--setenv", "npm_config_cache", "/tmp/cache/npm",
            "--setenv", "PYTHONDONTWRITEBYTECODE", "1",
            "--setenv", "PYTEST_ADDOPTS", "-o cache_dir=/tmp/cache/pytest", *environment,
            "--ro-bind", "/usr/bin", "/usr/bin", "--ro-bind", "/usr/lib", "/usr/lib",
            "--ro-bind-try", "/usr/lib64", "/usr/lib64", "--symlink", "usr/lib", "/lib",
            "--symlink", "usr/lib64", "/lib64", "--symlink", "usr/bin", "/bin",
            "--ro-bind-try", "/usr/bin/awk", "/etc/alternatives/awk",
            "--proc", "/proc", "--remount-ro", "/proc", "--dir", "/mnt", *drives,
            "--bind" if request["capture"] else "--ro-bind", str(work), "/work", "--ro-bind", str(inputs), "/inputs",
            "--ro-bind" if request.get("verify") or not request.get("projectWritable", request.get("project")) else "--bind", str(project), "/project",
            *(["--ro-bind" if request.get("verify") or not request.get("externalWritable") else "--bind", str(roots["external"]), "/external"] if "external" in roots else []),
            "--bind", str(scratch), "/tmp", "--dir", "/dev", "--dev-bind", "/dev/null", "/dev/null",
            "--dev-bind", "/dev/urandom", "/dev/urandom",
            "--symlink", "/proc/self/fd", "/dev/fd", "--symlink", "/proc/self/fd/0", "/dev/stdin",
            "--symlink", "/proc/self/fd/1", "/dev/stdout", "--symlink", "/proc/self/fd/2", "/dev/stderr",
            "--ro-bind", str(helper), "/usr/local/bin/wslpath", *tools,
            "--symlink", "/usr/bin/python3", "/usr/local/bin/python",
            *skill_mount, "--remount-ro", "/", "--chdir", working_dir]
    download = request.get("download")
    lookup = request.get("driveGlob")
    if download:
        args.extend(["/usr/bin/python3", "-I", "/inputs/drive_files.py", "read", download])
    elif lookup:
        args.extend(["/usr/bin/python3", "-I", "/inputs/drive_files.py", "glob", json.dumps(lookup)])
    elif isinstance(request["command"], dict):
        script = request["command"]
        if script["runtime"] == "node" and not Path("/run/tools-desktop-node").is_file():
            return {"error": "ai.task_runtime_unavailable", "exitCode": None, "stdout": "",
                    "stderr": "Node.js is unavailable in this WSL distribution."}
        program = {"python": "/usr/bin/python3", "node": "/usr/local/bin/node", "bash": "/bin/bash"}[script["runtime"]]
        args.extend([program, "--", script["file_path"], *script["args"]])
    else:
        args.extend(["/bin/bash", "--noprofile", "--norc", "-o", "pipefail", "-c", request["command"]])
    logs = {"stdout": bytearray(), "stderr": bytearray()}
    # Private pipe, not a model result. Preserve stream identity and raw UTF-8 boundaries.
    overflow = set()
    streaming = request.get("logFrames") and request["capture"] and not (download or lookup)
    failure = None
    until = time.monotonic() + request["timeoutMs"] / 1000
    with subprocess.Popen(args, stdin=subprocess.DEVNULL, stdout=subprocess.PIPE,
                          stderr=subprocess.PIPE, bufsize=0) as child:
        try:
            with selectors.DefaultSelector() as poll:
                poll.register(0, selectors.EVENT_READ, "disconnect")
                for key in logs:
                    poll.register(getattr(child, key), selectors.EVENT_READ, key)
                while len(poll.get_map()) > 1 and not failure:
                    remaining = until - time.monotonic()
                    if remaining <= 0:
                        failure = "ai.task_shell_timeout"
                        break
                    for key, _ in poll.select(remaining):
                        if key.data == "disconnect":
                            failure = "ai.cancelled"
                            break
                        chunk = os.read(key.fd, 8192)
                        if not chunk:
                            poll.unregister(key.fd)
                        else:
                            if streaming:
                                emit_log(key.data, chunk, skill, logs, overflow)
                                continue
                            limit = (3 << 20 if download and key.data == "stdout"
                                     else 128 * 1024 if skill else 32768)
                            if len(logs[key.data]) + len(chunk) > limit:
                                logs[key.data].extend(chunk[:limit - len(logs[key.data])])
                                failure = "ai.task_shell_output_limit"
                                break
                            logs[key.data].extend(chunk)
            if not failure:
                try:
                    child.wait(max(0, until - time.monotonic()))
                except subprocess.TimeoutExpired:
                    failure = "ai.task_shell_timeout"
        finally:
            if child.poll() is None:
                child.kill()
            child.wait()
    if download or lookup:
        if failure or child.returncode != 0:
            return {"error": failure or "ai.task_shell_failed"}
        return json.loads(logs["stdout"])
    output_files = []
    if skill and not failure and child.returncode == 0:
        for stream, log in logs.items():
            if len(log) <= 8192 or re.search(rb"(?i)authorization\s*:|cookie:|bearer\s+|api[_-]?key|password|token|secret|://[^\s/]+:[^/\s]+@|PRIVATE KEY", log):
                continue
            virtual = skill["outputDir"] + "/" + stream + ".log"
            path = local_path(virtual)
            path.parent.mkdir(exist_ok=True)
            # The script cannot claim the host's per-call output path.
            with path.open("xb") as output:
                output.write(log)
            output_files.append(virtual)
            logs[stream] = log[:4096] + ("\n[Full output: " + virtual + "]\n").encode()
    files, layout, moves = {}, {}, {}
    if not failure and child.returncode == 0 and request["capture"]:
        # The PID namespace is gone before exporting the inert tree.
        try:
            total = 0
            for root in roots.values():
                for path in root.rglob("*"):
                    meta = path.lstat()
                    name = "/" + root.name + "/" + str(path.relative_to(root))
                    original = origins.get((meta.st_dev, meta.st_ino))
                    if original and original[0] != name:
                        moves[name] = original[0]
                    if stat.S_ISDIR(meta.st_mode):
                        layout[name] = stat.S_IMODE(meta.st_mode)
                        continue
                    if not stat.S_ISREG(meta.st_mode) or meta.st_nlink != 1 or meta.st_size > MAX_FILE_BYTES:
                        raise ValueError("file")
                    total += meta.st_size
                    if len(files) >= 128 or total > MAX_SNAPSHOT_BYTES:
                        raise ValueError("quota")
                    files[name] = base64.b64encode(path.read_bytes()).decode("ascii")
                    if stat.S_IMODE(meta.st_mode) != 0o644:
                        layout[name] = stat.S_IMODE(meta.st_mode)
        except (OSError, ValueError):
            failure = "ai.task_shell_artifact_invalid"
            files, layout = {}, {}
    operations = []
    manifest = scratch / "project-operations.json"
    if not failure and child.returncode == 0 and request["capture"] and os.path.lexists(manifest):
        try:
            fd = os.open(manifest, os.O_RDONLY | os.O_NONBLOCK | os.O_NOFOLLOW)
            with os.fdopen(fd, "rb") as source:
                meta = os.fstat(source.fileno())
                if not stat.S_ISREG(meta.st_mode) or meta.st_nlink != 1 or meta.st_size > 128 * 1024:
                    raise ValueError("manifest")
                operations = json.loads(source.read(128 * 1024 + 1))
                if not isinstance(operations, list) or len(operations) > 128 or any(
                    not isinstance(op, dict) or op.get("operation") not in ("copy", "move", "delete")
                    or set(op) != ({"operation", "path"} if op["operation"] == "delete" else {"operation", "from", "path"})
                    or any(not isinstance(value, str) for value in op.values()) for op in operations
                ):
                    raise ValueError("operations")
        except (OSError, ValueError, UnicodeError):
            failure, operations = "ai.task_file_operation_invalid", []
    for _, fd in origins.values():
        os.close(fd)
    return {"operations": operations, "outputFiles": output_files, "moves": moves if not failure else {}, "exitCode": child.returncode, "error": failure, "files": files, "layout": layout,
            "stdout": logs["stdout"].decode(errors="replace"), "stderr": logs["stderr"].decode(errors="replace")}


def preflight(request):
    # Never evaluate shell text or launch probes. Check only actual staging requirements.
    for entry in ("/usr/bin/bwrap", "/bin/bash", "/usr/bin/python3"):
        if not os.access(entry, os.X_OK):
            return "ai.task_runtime_unavailable", "Required WSL executable unavailable: " + entry
    files = request["files"].values()
    skill_files = (request.get("skill") or {}).get("files", {}).values()
    required = sum(len(data.rstrip("=")) * 6 // 8 for data in (*files, *skill_files))
    disk = os.statvfs("/tmp")
    if required > disk.f_bavail * disk.f_frsize:
        return "ai.task_disk_full", "ENOSPC: not enough space to stage the requested files"
    return None


def main():
    if len(sys.argv) == 4:
        launch()
    try:
        check_limits()
        raw = sys.stdin.buffer.readline(MAX_FRAME_BYTES)
        if not raw.endswith(b"\n"):
            raise ValueError("request")
        request = json.loads(raw)
        problem = preflight(request)
        receipt = {"error": problem[0], "exitCode": None, "stdout": "", "stderr": problem[1]} if problem else command(request)
    except (OSError, ValueError, KeyError, subprocess.SubprocessError):
        receipt = {"error": "ai.task_shell_unavailable", "exitCode": None, "stdout": "",
                   "stderr": "WSL task isolation or its required tools are unavailable.", "artifacts": []}
    print(json.dumps(receipt, ensure_ascii=True), flush=True)


if __name__ == "__main__":
    main()
