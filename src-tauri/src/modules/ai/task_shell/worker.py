"""One WSL task command. Only the trusted supervisor sees the request/receipt pipe."""
import base64
import errno
import json
import os
from pathlib import Path
import pwd
import re
import selectors
import stat
import subprocess
import sys
import tempfile
import time


DISK_MOUNT = Path("/run/td-task")
# Put the existing 256 MiB worker and 64 MiB scratch capacity on one
# disposable filesystem. The process cgroup keeps its own original limits.
DISK_BYTES = (256 + 64) << 20



def emit_log(stream, chunk, skill, logs, overflow):
    print(json.dumps({"log": stream, "data": base64.b64encode(chunk).decode("ascii")}), flush=True)
    # Only duplicate an entire small skill artifact. The command log travels separately.
    if skill and stream not in overflow:
        if len(logs[stream]) + len(chunk) > 128 * 1024:
            overflow.add(stream)
            logs[stream].clear()
        else:
            logs[stream].extend(chunk)


def tool_bindings(home, *, browser_node=None):
    # Only fixed Linux installation paths. Never interpolate a project path, command,
    # environment value or unvalidated symlink into a systemd mount specification.
    result = []

    def bind(source, name):
        if (not re.fullmatch(r"/[a-zA-Z0-9_./+-]+", str(source))
                or not source.exists() or source.resolve() != source):
            return False
        result.extend(["-p", f"BindReadOnlyPaths={source}:/run/tools-desktop-{name}"])
        return True

    documents = home / ".local/share/tools-desktop/document-python"
    if browser_node is None and documents.is_dir():
        bind(documents, "document-python")
    nvm = home / ".nvm/versions/node/v24.18.0"
    for prefix in (nvm, Path("/usr/local"), Path("/usr")):
        binary = prefix / "bin/node"
        if (binary.is_file() and os.access(binary, os.X_OK)
                and (browser_node is None or browser_node(binary)) and bind(binary, "node")):
            break
    if browser_node is not None:
        return result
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
    _, configs = openjdk_paths()
    for path in configs:
        try:
            if path.resolve(strict=True) != path:
                continue
            info = path.lstat()
        except (OSError, RuntimeError):
            continue
        if (stat.S_ISREG(info.st_mode) and info.st_uid == 0
                and info.st_mode & stat.S_IROTH and not info.st_mode & 0o022):
            result.extend(["-p", f"BindReadOnlyPaths={path}:/run/tools-desktop-jdk{path}"])
    return result


def openjdk_paths():
    mounts = []
    configs = set()
    for tool in ("java", "javac", "jar", "javap", "javadoc", "jdeps", "jlink", "jmod", "jshell"):
        alias = Path("/etc/alternatives") / tool
        try:
            target = alias.resolve(strict=True)
        except (OSError, RuntimeError):
            continue
        match = re.fullmatch(r"/usr/lib/jvm/java-([0-9]+)-openjdk-([a-z0-9_]+)/bin/" + tool, str(target))
        if not match or not target.is_file() or not os.access(target, os.X_OK):
            continue
        mounts.extend(["--symlink", str(target), str(alias)])
        version, arch = match.groups()
        conf = Path(f"/etc/java-{version}-openjdk")
        for name in (f"jvm-{arch}.cfg", "logging.properties", "net.properties", "jaxp.properties",
                     "security/java.security", "security/java.policy", "security/default.policy",
                     "security/blocked.certs", "security/public_suffix_list.dat", "security/nss.cfg"):
            configs.add(conf / name)
        for policy in ("limited", "unlimited"):
            for name in ("default_US_export.policy", "default_local.policy", "exempt_local.policy"):
                configs.add(conf / "security/policy" / policy / name)
    return mounts, sorted(configs)


def openjdk_mounts():
    mounts, configs = openjdk_paths()
    for path in configs:
        source = Path(f"/run/tools-desktop-jdk{path}")
        if source.is_file():
            mounts.extend(["--ro-bind", str(source), str(path)])
    return mounts


def tool_mounts(scratch):
    mounts = openjdk_mounts()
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
    access = sys.argv.pop() if len(sys.argv) == 6 else "readonly-drives"
    storage = sys.argv.pop() if len(sys.argv) == 5 else "transient"
    service_seconds = int(sys.argv.pop())
    # The broker has validated the bounded command timeout before starting this lease.
    if service_seconds < 1:
        raise ValueError("service deadline")
    # A system unit provides removable disk storage. A user-manager unit keeps
    # the previous private tmpfs, so it needs no additional mount capabilities.
    disk_staging = os.geteuid() == 0
    manager = ["-p", "DynamicUser=yes", "-p", "PrivateTmp=yes"] if disk_staging else ["--user"]
    # Discover tools before DynamicUser loses access to the caller's home.
    home = Path(pwd.getpwuid(os.getuid()).pw_dir)
    if access == "local-browser":
        if storage != "transient" or not disk_staging:
            print(json.dumps({"status": "environment_unavailable", "message": "需要可创建隔离系统服务的 WSL 环境。"}), flush=True)
            return
        bindings = browser_bindings(home)
        budget = ["-p", "TasksMax=224", "-p", "MemoryMax=768M", "-p", "CPUQuota=200%",
                  "-p", "PrivateNetwork=yes", "-p", "Delegate=yes",
                  "--setenv=TOOLS_DESKTOP_HOST_NET=" + str(os.stat("/proc/self/ns/net").st_ino)]
    else:
        bindings = tool_bindings(home)
        budget = ["-p", "TasksMax=32", "-p", "MemoryMax=256M", "-p", "CPUQuota=100%"]
    args = ["/usr/bin/systemd-run", *manager, "--quiet", "--pipe", "--wait",
            "--collect", "--service-type=exec", *budget, *bindings, "-p", "MemorySwapMax=0",
            # Keep the supervisor alive to report the command's cgroup OOM event.
            "-p", "OOMPolicy=continue",
            "-p", f"RuntimeMaxSec={service_seconds}", "-p", "TimeoutStopSec=1", "-p", "LimitCORE=0",
            "--setenv=TOOLS_DESKTOP_PRIVATE_DISK=" + ("1" if disk_staging else "0"),
            "-p", "NoNewPrivileges=yes", "-p", "RestrictAddressFamilies=AF_UNIX AF_NETLINK AF_INET AF_INET6",
            "-p", "SystemCallFilter=~io_uring_setup:ENOSYS"]
    # DynamicUser implies ProtectSystem=strict. Open only actual drive roots
    # for this command before entering the unprivileged mount namespace.
    if disk_staging and access == "writable-drives":
        for root in drive_mounts().values():
            args.extend(["-p", "ReadWritePaths=" + json.dumps(root.replace("%", "%%"), ensure_ascii=False)])
    worker = ["/usr/bin/unshare", "--user", "--map-root-user", "--mount", "--propagation", "private",
              "/usr/bin/python3", "-I", "-c", *sys.argv[1:]]
    if access == "local-browser":
        worker.append(access)
    tools = ("/usr/sbin/mkfs.ext4", "/usr/sbin/debugfs")
    if storage != "project" or not disk_staging or not os.access("/dev/loop-control", os.W_OK) or not all(
            os.access(tool, os.X_OK) for tool in tools):
        os.execv(args[0], args + worker)
    # systemd owns the mount and autoclearing loop device. The anonymous
    # file survives only while held open by this launcher or the mount.
    # No untrusted command, user path or credential is used to prepare it.
    try:
        with tempfile.TemporaryFile(dir="/var/tmp") as disk:
            os.posix_fallocate(disk.fileno(), 0, DISK_BYTES)
            image = f"/proc/{os.getpid()}/fd/{disk.fileno()}"
            subprocess.run([tools[0], "-q", "-F", "-m", "0", "-E", "nodiscard", image],
                           check=True, stdout=subprocess.DEVNULL, timeout=service_seconds)
            subprocess.run([tools[1], "-w", "-R", "set_inode_field <2> mode 041777", image],
                           check=True, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
                           timeout=service_seconds)
            args.extend(["-p", f"MountImages={image}:{DISK_MOUNT}:nodev,nosuid",
                         "--setenv=TOOLS_DESKTOP_TASK_DISK=1"])
            raise SystemExit(subprocess.call(args + worker))
    except (OSError, subprocess.SubprocessError) as error:
        exhausted = isinstance(error, OSError) and error.errno in (errno.ENOSPC, errno.EDQUOT)
        print(json.dumps({"error": "ai.task_disk_full" if exhausted else "ai.task_shell_unavailable",
                          "notStarted": True, "exitCode": None, "stdout": "",
                          "stderr": ("WSL task storage exhausted." if exhausted else
                                     "WSL task disk could not be prepared.")}), flush=True)


def check_limits(tasks=32, memory_mib=256):
    relative = Path("/proc/self/cgroup").read_text().strip().removeprefix("0::/")
    group = Path("/sys/fs/cgroup") / relative
    if int((group / "pids.max").read_text()) > tasks or int((group / "memory.max").read_text()) > memory_mib << 20:
        raise ValueError("cgroup")
    # systemd owns the disk-backed PrivateTmp and removes it when this unit stops.
    # Only immutable staged mounts use it. Every writable sandbox backing stays
    # on the supervisor's accounted tmpfs, including scratch and output collection.
    if os.environ.get("TOOLS_DESKTOP_PRIVATE_DISK") == "1":
        if not any(line.split()[4] == "/tmp" for line in Path("/proc/self/mountinfo").read_text().splitlines()):
            raise ValueError("private staging unavailable")
    else:
        subprocess.run(["/usr/bin/mount", "-t", "tmpfs", "-o", "nodev,nosuid",
                        "tmpfs", "/tmp"], check=True)
    disk = os.environ.get("TOOLS_DESKTOP_TASK_DISK") == "1"
    if disk and not DISK_MOUNT.is_mount():
        raise ValueError("task disk unavailable")
    transaction = (DISK_MOUNT if disk else Path("/tmp")) / "transaction"
    transaction.mkdir(mode=0o700)
    if not disk:
        subprocess.run(["/usr/bin/mount", "-t", "tmpfs", "-o", "nodev,nosuid",
                        "tmpfs", str(transaction)], check=True)
    return group, transaction


def memory_kills(group):
    # The model's process cannot write this cgroup counter. Exit 137 alone
    # also occurs for explicit exits and unrelated SIGKILLs.
    try:
        for row in (group / "memory.events").read_text().splitlines():
            name, value = row.split()
            if name == "oom_kill":
                return int(value)
    except (OSError, ValueError):
        pass
    return None


def relative_path(value):
    parts = value.split("/")
    if not value or len(os.fsencode(value)) + len("/tmp/transaction/external/") >= 4096 or any(
        p in ("", ".", "..") or "\\" in p or ":" in p for p in parts
    ):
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


def stage_originals(files, directory, *, uploads=False):
    directory.mkdir()
    if not files:
        return
    # Separate from the writable project snapshot. The existing service memory
    # cgroup covers both this transient mount and the command process.
    page = os.sysconf("SC_PAGE_SIZE")
    required = sum((size + page - 1) // page * page for _, size in files)
    subprocess.run(["/usr/bin/mount", "-t", "tmpfs", "-o", f"size={max(page, required)},nodev,nosuid,noexec",
                    "tmpfs", str(directory)], check=True)
    for name, size in files:
        if (not name or name in (".", "..") or "/" in name or "\\" in name
                or any(ord(c) < 32 for c in name) or size < 0):
            raise ValueError("invalid attachment")
        if not uploads and not re.fullmatch(r"[0-9a-f]{8}(?:-[0-9a-f]{4}){3}-[0-9a-f]{12}\.(?:png|jpg|gif|webp)", name):
            raise ValueError("image")
        with (directory / name).open("xb") as output:
            while size:
                chunk = sys.stdin.buffer.read(min(size, 65536))
                if not chunk:
                    raise ValueError("missing attachment bytes")
                output.write(chunk)
                size -= len(chunk)
    subprocess.run(["/usr/bin/mount", "-o", "remount,ro,nodev,nosuid,noexec", "tmpfs", str(directory)], check=True)


def entry_type(meta):
    mode = meta.st_mode
    if stat.S_ISREG(mode):
        return "hardlink" if meta.st_nlink != 1 else None
    if stat.S_ISDIR(mode):
        return None
    for matches, name in ((stat.S_ISLNK, "symlink"), (stat.S_ISFIFO, "fifo"),
                          (stat.S_ISSOCK, "socket"), (stat.S_ISBLK, "block-device"),
                          (stat.S_ISCHR, "character-device")):
        if matches(mode):
            return name
    return "unsupported"


class IncompleteSnapshot(ValueError):
    pass


def stage_snapshot(request, roots):
    def local_path(virtual):
        root, name = virtual.removeprefix("/").split("/", 1)
        return roots[root] / relative_path(name)

    staged = set(request["files"])
    for virtual, encoded in request["files"].items():
        path = local_path(virtual)
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_bytes(base64.b64decode(encoded, validate=True))
    for virtual, size in request.get("snapshotFiles", ()):
        if virtual in staged or not isinstance(size, int) or size < 0:
            raise ValueError("snapshot frame")
        staged.add(virtual)
        path = local_path(virtual)
        path.parent.mkdir(parents=True, exist_ok=True)
        with path.open("xb") as output:
            while size:
                chunk = sys.stdin.buffer.read(min(size, 65536))
                if not chunk:
                    raise IncompleteSnapshot("incomplete snapshot")
                output.write(chunk)
                size -= len(chunk)
    for virtual, mode in sorted(request.get("layout", {}).items(), key=lambda item: -item[0].count("/")):
        path = local_path(virtual)
        if virtual not in staged:
            path.mkdir(parents=True, exist_ok=True)
        path.chmod(mode & 0o777)


def command(request, group, transaction):
    disk = transaction.parent == DISK_MOUNT
    work, inputs = transaction / "work", transaction / "inputs"
    work.mkdir()
    (work / "outputs").mkdir()
    inputs.mkdir()
    if request.get("originals"):
        stage_originals(request["originals"], inputs / "images")
    uploads = transaction / "upfiles"
    stage_originals(request.get("uploads"), uploads, uploads=True)
    (inputs / "project-files.json").write_text(json.dumps(request.get("catalog", {}), ensure_ascii=False), encoding="utf-8")
    helper = inputs / "drive_files.py"
    helper.write_text(sys.argv[1], encoding="utf-8")
    helper.chmod(0o555)
    roots = {"work": work}
    project_readonly = request.get("verify") or not request.get("projectWritable", request.get("project"))
    external_readonly = request.get("verify") or not request.get("externalWritable")
    for name, readonly in (("project", project_readonly), ("external", external_readonly)):
        if name == "project" or request.get("external"):
            path = (Path("/tmp") if readonly else transaction) / name
            path.mkdir()
            roots[name] = path
    project = roots["project"]

    stage_snapshot(request, roots)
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
    scratch = transaction / "scratch"
    scratch.mkdir()
    if not disk and request["project"] and request["capture"]:
        # Dependencies and caches in the memory-backed fallback stay separate
        # from the project and work trees that the host exports.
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
    elif request.get("hostDrives", True):
        writable = request.get("writableDrives") is True and request["capture"] and not request.get("verify")
        for letter, source in drive_mounts().items():
            drives.extend(["--bind" if writable else "--ro-bind", source, "/mnt/" + letter])
    # Use the sandbox interpreter's package directory. Never mount the user's site-packages.
    if not request.get("acceptancePython") and Path("/run/tools-desktop-document-python").is_dir():
        import sysconfig
        drives.extend(["--ro-bind", "/run/tools-desktop-document-python", sysconfig.get_path("purelib")])
    tools = tool_mounts(scratch)
    # Apply user values after defaults. Skill-specific bindings below stay authoritative.
    environment = []
    for key, value in request.get("environment", {}).items():
        environment.extend(["--setenv", key, value])
    args = ["/usr/bin/bwrap", "--unshare-all", "--die-with-parent", "--new-session",
            "--cap-drop", "ALL", "--clearenv", *network, "--setenv", "PATH", "/usr/local/bin:/usr/bin:/bin",
            "--setenv", "HOME", "/work", "--setenv", "LC_ALL", "C.UTF-8",
            "--setenv", "TMPDIR", "/tmp", "--setenv", "TEMP", "/tmp", "--setenv", "TMP", "/tmp",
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
            "--bind" if request["capture"] else "--ro-bind", str(work / "outputs"), "/outputs",
            "--ro-bind" if project_readonly else "--bind", str(project), "/project",
            *(["--ro-bind" if external_readonly else "--bind", str(roots["external"]), "/external"] if "external" in roots else []),
            "--bind", str(scratch), "/tmp", "--dir", "/dev", "--dev-bind", "/dev/null", "/dev/null",
            "--dev-bind", "/dev/urandom", "/dev/urandom",
            "--symlink", "/proc/self/fd", "/dev/fd", "--symlink", "/proc/self/fd/0", "/dev/stdin",
            "--symlink", "/proc/self/fd/1", "/dev/stdout", "--symlink", "/proc/self/fd/2", "/dev/stderr",
            "--ro-bind", str(uploads), "/upfiles",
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
            return {"error": "ai.task_runtime_unavailable", "notStarted": True, "exitCode": None, "stdout": "",
                    "stderr": "Node.js is unavailable in this WSL distribution."}
        program = {"python": "/usr/bin/python3", "node": "/usr/local/bin/node", "bash": "/bin/bash"}[script["runtime"]]
        args.extend([program, "--", script["file_path"], *script["args"]])
    else:
        args.extend(["/bin/bash", "--noprofile", "--norc", "-o", "pipefail", "-c", request["command"]])
    logs = {"stdout": bytearray(), "stderr": bytearray()}
    # Private pipe, not a model result. Preserve stream identity and raw UTF-8 boundaries.
    overflow = set()
    streaming = request.get("logFrames") and not (download or lookup)
    failure = None
    initial_kills = memory_kills(group)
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
                            if download and key.data == "stdout":
                                logs[key.data].extend(chunk)
                                continue
                            limit = 128 * 1024 if skill or lookup else 32768
                            if len(logs[key.data]) + len(chunk) > limit:
                                logs[key.data].extend(chunk[:limit - len(logs[key.data])])
                                overflow.add(key.data)
                                continue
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
    if not failure and child.returncode:
        final_kills = memory_kills(group)
        if initial_kills is not None and final_kills is not None and final_kills > initial_kills:
            failure = "ai.task_memory_exhausted"
        else:
            for path in (scratch, transaction):
                capacity = os.statvfs(path)
                if capacity.f_bavail == 0 or capacity.f_favail == 0:
                    failure = "ai.task_disk_full"
                    break
    if download or lookup:
        if failure or child.returncode != 0:
            return {"error": failure or "ai.task_shell_failed"}
        if "stdout" in overflow:
            return {"error": "ai.task_shell_protocol_error"}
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
    artifact_failure = None
    files, layout, moves = {}, {}, {}
    if not failure and child.returncode == 0 and request["capture"]:
        # The PID namespace is gone before exporting the inert tree.
        try:
            for root in roots.values():
                name = "/" + root.name
                issue = "directory-read"
                pending = [root]
                while pending:
                    path = pending.pop()
                    if path == root:
                        pending.extend(path.iterdir())
                        continue
                    name = "/" + root.name + "/" + str(path.relative_to(root))
                    issue = "non-utf8"
                    name.encode("utf-8")
                    issue = "metadata"
                    meta = path.lstat()
                    issue = entry_type(meta)
                    if issue:
                        raise ValueError("file")
                    original = origins.get((meta.st_dev, meta.st_ino))
                    if original and original[0] != name:
                        moves[name] = original[0]
                    if stat.S_ISDIR(meta.st_mode):
                        if path == work / "outputs" and not any(path.iterdir()):
                            continue
                        layout[name] = stat.S_IMODE(meta.st_mode)
                        issue = "directory-read"
                        pending.extend(path.iterdir())
                        continue
                    issue = "file-read"
                    if request.get("fileFrames"):
                        with path.open("rb") as source:
                            print(json.dumps({"file": name, "bytes": meta.st_size}), flush=True)
                            size = meta.st_size
                            while size:
                                chunk = source.read(min(size, 65536))
                                if not chunk:
                                    # The host must treat an incomplete binary frame as a lost receipt.
                                    sys.exit(1)
                                sys.stdout.buffer.write(chunk)
                                size -= len(chunk)
                            sys.stdout.buffer.flush()
                    else:
                        files[name] = base64.b64encode(path.read_bytes()).decode("ascii")
                    if stat.S_IMODE(meta.st_mode) != 0o644:
                        layout[name] = stat.S_IMODE(meta.st_mode)
        except (OSError, ValueError):
            failure = "ai.task_shell_artifact_invalid"
            artifact_failure = {"stage": "capture", "kind": issue,
                                "path": os.fsencode(name).decode("utf-8", "backslashreplace")}
            files, layout = {}, {}
    operations = []
    manifest = scratch / "project-operations.json"
    if not failure and child.returncode == 0 and request["capture"] and os.path.lexists(manifest):
        try:
            fd = os.open(manifest, os.O_RDONLY | os.O_NONBLOCK | os.O_NOFOLLOW)
            with os.fdopen(fd, "rb") as source:
                meta = os.fstat(source.fileno())
                if not stat.S_ISREG(meta.st_mode) or meta.st_nlink != 1:
                    raise ValueError("manifest")
                operations = json.loads(source.read())
                if not isinstance(operations, list) or any(
                    not isinstance(op, dict) or op.get("operation") not in ("copy", "move", "delete")
                    or set(op) != ({"operation", "path"} if op["operation"] == "delete" else {"operation", "from", "path"})
                    or any(not isinstance(value, str) for value in op.values()) for op in operations
                ):
                    raise ValueError("operations")
        except (OSError, ValueError, UnicodeError):
            failure, operations = "ai.task_file_operation_invalid", []
    for _, fd in origins.values():
        os.close(fd)
    return {"artifactFailure": artifact_failure, "operations": operations, "outputFiles": output_files, "moves": moves if not failure else {}, "exitCode": child.returncode, "error": failure, "files": files, "layout": layout,
            "stdout": logs["stdout"].decode(errors="replace"), "stderr": logs["stderr"].decode(errors="replace"),
            "logTruncated": bool(overflow) and not streaming, "storageKind": "disk" if disk else "tmpfs"}


def preflight(request):
    # Never evaluate shell text or launch probes. Check only actual staging requirements.
    for entry in ("/usr/bin/bwrap", "/bin/bash", "/usr/bin/python3"):
        if not os.access(entry, os.X_OK):
            return "ai.task_runtime_unavailable", "Required WSL executable unavailable: " + entry
    files = request["files"].values()
    skill_files = (request.get("skill") or {}).get("files", {}).values()
    required = (sum(len(data.rstrip("=")) * 6 // 8 for data in (*files, *skill_files))
                + sum(size for _, size in request.get("snapshotFiles", ())))
    disk = os.statvfs("/tmp")
    if required > disk.f_bavail * disk.f_frsize:
        return "ai.task_disk_full", "ENOSPC: not enough space to stage the requested files"
    return None


def main():
    if len(sys.argv) >= 4:
        launch()
        return
    if sys.argv[2:] == ["local-browser"]:
        print(json.dumps(browser_command(), ensure_ascii=True), flush=True)
        return
    try:
        group, transaction = check_limits()
        raw = sys.stdin.buffer.readline()
        if not raw.endswith(b"\n"):
            raise ValueError("request")
        request = json.loads(raw)
        problem = preflight(request)
        receipt = {"error": problem[0], "notStarted": True, "exitCode": None, "stdout": "",
                   "stderr": problem[1]} if problem else command(request, group, transaction)
    except (OSError, ValueError, KeyError, subprocess.SubprocessError) as error:
        exhausted = isinstance(error, OSError) and error.errno in (errno.ENOSPC, errno.EDQUOT)
        receipt = {"error": "ai.task_disk_full" if exhausted else "ai.task_shell_unavailable",
                   "exitCode": None, "stdout": "", "artifacts": [],
                   "stderr": ("WSL task storage exhausted." if exhausted else
                              "WSL task isolation or its required tools are unavailable.")}
    print(json.dumps(receipt, ensure_ascii=True), flush=True)


if __name__ == "__main__":
    main()
