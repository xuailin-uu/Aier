"""One WSL task command. Only the trusted supervisor sees the request/receipt pipe."""
import base64
import errno
import json
import os
from pathlib import Path
import selectors
import socket
import stat
import subprocess
import sys
import time


def launch():
    # Keep the supervisor in the same bounded service as every sandbox child.
    manager = ["--user"] if os.geteuid() else ["-p", "DynamicUser=yes"]
    args = ["/usr/bin/systemd-run", *manager, "--quiet", "--pipe", "--wait",
            "--collect", "--service-type=exec", "-p", "TasksMax=32",
            "-p", "MemoryMax=256M", "-p", "MemorySwapMax=0", "-p", "CPUQuota=100%",
            "-p", "RuntimeMaxSec=8", "-p", "TimeoutStopSec=1", "-p", "LimitCORE=0",
            "-p", "NoNewPrivileges=yes", "-p", "RestrictAddressFamilies=AF_UNIX AF_NETLINK",
            "-p", "SystemCallFilter=~io_uring_setup", "/usr/bin/unshare", "--user",
            "--map-root-user", "--mount", "--propagation", "private",
            "/usr/bin/python3", "-I", "-c", sys.argv[1]]
    os.execv(args[0], args)


def check_limits():
    relative = Path("/proc/self/cgroup").read_text().strip().removeprefix("0::/")
    group = Path("/sys/fs/cgroup") / relative
    if int((group / "pids.max").read_text()) > 32 or int((group / "memory.max").read_text()) > 256 << 20:
        raise ValueError("cgroup")
    try:
        with socket.socket(socket.AF_INET):
            raise ValueError("network")
    except OSError as error:
        if error.errno not in (errno.EAFNOSUPPORT, errno.EPERM):
            raise
    subprocess.run(["/usr/bin/mount", "-t", "tmpfs", "-o", "size=4m,nr_inodes=256,nodev,nosuid",
                    "tmpfs", "/tmp"], check=True)
    quota = os.statvfs("/tmp")
    if quota.f_blocks * quota.f_frsize > 4 << 20 or quota.f_files > 256:
        raise ValueError("tmpfs")


def relative_path(value):
    parts = value.split("/")
    if not value or len(parts) > 16 or any(p in ("", ".", "..") or "\\" in p or ":" in p for p in parts):
        raise ValueError("path")
    return Path(*parts)


def command(request):
    work, inputs = Path("/tmp/work"), Path("/tmp/inputs")
    work.mkdir()
    inputs.mkdir()
    (inputs / "project-files.json").write_text(json.dumps(request.get("catalog", {}), ensure_ascii=False), encoding="utf-8")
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
    scratch = Path("/tmp/scratch")
    scratch.mkdir()
    args = ["/usr/bin/bwrap", "--unshare-all", "--die-with-parent", "--new-session",
            "--cap-drop", "ALL", "--clearenv", "--setenv", "PATH", "/usr/bin:/bin",
            "--setenv", "HOME", "/work", "--setenv", "LC_ALL", "C.UTF-8",
            "--setenv", "PYTHONDONTWRITEBYTECODE", "1",
            "--ro-bind", "/usr/bin", "/usr/bin", "--ro-bind", "/usr/lib", "/usr/lib",
            "--ro-bind-try", "/usr/lib64", "/usr/lib64", "--symlink", "usr/lib", "/lib",
            "--symlink", "usr/lib64", "/lib64", "--symlink", "usr/bin", "/bin",
            "--ro-bind-try", "/usr/bin/awk", "/etc/alternatives/awk",
            "--proc", "/proc", "--remount-ro", "/proc",
            "--bind" if request["capture"] else "--ro-bind", str(work), "/work", "--ro-bind", str(inputs), "/inputs",
            "--ro-bind" if request.get("verify") or not request.get("projectWritable", request.get("project")) else "--bind", str(project), "/project",
            *(["--ro-bind" if request.get("verify") or not request.get("externalWritable") else "--bind", str(roots["external"]), "/external"] if "external" in roots else []),
            "--bind", str(scratch), "/tmp", "--dir", "/dev", "--dev-bind", "/dev/null", "/dev/null",
            "--dev-bind", "/dev/urandom", "/dev/urandom",
            "--symlink", "/proc/self/fd", "/dev/fd", "--symlink", "/proc/self/fd/0", "/dev/stdin",
            "--symlink", "/proc/self/fd/1", "/dev/stdout", "--symlink", "/proc/self/fd/2", "/dev/stderr", "--remount-ro", "/",
            "--chdir", working_dir, "/bin/bash", "--noprofile", "--norc",
            "-o", "pipefail", "-c", request["command"]]
    logs = {"stdout": bytearray(), "stderr": bytearray()}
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
                        elif len(logs[key.data]) + len(chunk) > 32768:
                            logs[key.data].extend(chunk[:32768 - len(logs[key.data])])
                            failure = "ai.task_shell_output_limit"
                            break
                        else:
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
                    if not stat.S_ISREG(meta.st_mode) or meta.st_nlink != 1 or meta.st_size > 256 * 1024:
                        raise ValueError("file")
                    total += meta.st_size
                    if len(files) >= 128 or total > 1024 * 1024:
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
    return {"operations": operations, "moves": moves if not failure else {}, "exitCode": child.returncode, "error": failure, "files": files, "layout": layout,
            "stdout": logs["stdout"].decode(errors="replace"), "stderr": logs["stderr"].decode(errors="replace")}


def main():
    if len(sys.argv) == 2:
        launch()
    try:
        check_limits()
        raw = sys.stdin.buffer.readline(2 << 20)
        if not raw.endswith(b"\n"):
            raise ValueError("request")
        receipt = command(json.loads(raw))
    except (OSError, ValueError, KeyError, subprocess.SubprocessError):
        receipt = {"error": "ai.task_shell_unavailable", "exitCode": None, "stdout": "",
                   "stderr": "WSL task isolation or its required tools are unavailable.", "artifacts": []}
    print(json.dumps(receipt, ensure_ascii=True), flush=True)


if __name__ == "__main__":
    main()
