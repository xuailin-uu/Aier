import base64
from contextlib import contextmanager
import json
import os
from pathlib import Path
import re
import selectors
import socket
import subprocess
import sys
import time


def browser_bindings(home):
    def trusted(path):
        return (re.fullmatch(r"/[a-zA-Z0-9_./+@-]+", str(path))
                and path.is_relative_to(home) and path.resolve(strict=True) == path
                and all(p.stat().st_uid == 0 and not p.stat().st_mode & 0o022
                        for p in (path, *path.parents)))

    def trusted_node(node):
        # nvm tarballs can preserve the builder UID. Accept that layout only
        # under a root-private home with a protected installation directory.
        private_nvm = (node.is_relative_to(home / ".nvm/versions/node")
                       and not home.stat().st_mode & 0o077 and trusted(node.parent.parent))
        return ((private_nvm or node.stat().st_uid == node.parent.stat().st_uid == 0)
                and not (node.stat().st_mode | node.parent.stat().st_mode) & 0o022)

    cache = home / ".cache/ms-playwright"
    try:
        bindings = tool_bindings(home, browser_node=trusted_node)
        if not bindings or not trusted(cache / ".links"):
            return []
        for link in sorted((cache / ".links").iterdir()):
            try:
                if not re.fullmatch("[0-9a-f]{40}", link.name) or not trusted(link) or not link.is_file():
                    continue
                core = Path(link.read_text().strip())
                if (core.parts[-2:] != ("node_modules", "playwright-core")
                        or not trusted(core / "browsers.json") or not trusted(core / "index.js")
                        or not trusted(core / "package.json")
                        or json.loads((core / "package.json").read_text())["name"] != "playwright-core"):
                    continue
                builds = json.loads((core / "browsers.json").read_text())["browsers"]
                for build in builds:
                    if build["name"] != "chromium-headless-shell" or not build["revision"].isdigit():
                        continue
                    directory = cache / ("chromium_headless_shell-" + build["revision"])
                    for binary in sorted(directory.glob("*/chrome-headless-shell")):
                        if trusted(binary) and binary.is_file() and os.access(binary, os.X_OK):
                            return [*bindings,
                                    "-p", f"BindReadOnlyPaths={core}:/run/tools-desktop-playwright",
                                    "-p", f"BindReadOnlyPaths={binary.parent}:/run/tools-desktop-chromium"]
            except (OSError, ValueError, RuntimeError, TypeError, KeyError, AttributeError):
                continue
    except (OSError, RuntimeError):
        pass
    return []


def prepare_browser_groups(group):
    # Fail closed even on managers that ignore an unsupported isolation property.
    quota, period = map(int, (group / "cpu.max").read_text().split())
    if (quota > 2 * period or int((group / "memory.swap.max").read_text()) != 0
            or os.stat("/proc/self/ns/net").st_ino == int(os.environ["TOOLS_DESKTOP_HOST_NET"])
            or [name for _, name in socket.if_nameindex()] != ["lo"]):
        raise ValueError("isolation")
    for name in ("supervisor", "service", "browser"):
        (group / name).mkdir()
    (group / "supervisor/cgroup.procs").write_text(str(os.getpid()))
    (group / "cgroup.subtree_control").write_text("+cpu +memory +pids")
    for key, value in (("pids.max", 32), ("memory.max", 256 << 20),
                       ("memory.swap.max", 0), ("cpu.max", "100000 100000")):
        (group / "service" / key).write_text(str(value))


def browser_sandbox():
    return ["/usr/bin/bwrap", "--unshare-all", "--share-net", "--die-with-parent", "--new-session",
            "--uid", "65534", "--gid", "65534", "--cap-drop", "ALL", "--clearenv",
            "--setenv", "PATH", "/usr/local/bin:/usr/bin:/bin", "--setenv", "HOME", "/tmp",
            "--setenv", "LC_ALL", "C.UTF-8", "--setenv", "PYTHONDONTWRITEBYTECODE", "1",
            "--ro-bind", "/usr/bin", "/usr/bin", "--ro-bind", "/usr/lib", "/usr/lib",
            "--ro-bind-try", "/usr/lib64", "/usr/lib64", "--symlink", "usr/lib", "/lib",
            "--symlink", "usr/lib64", "/lib64", "--symlink", "usr/bin", "/bin",
            "--ro-bind", "/run/tools-desktop-node", "/usr/local/bin/node",
            "--ro-bind-try", "/usr/share/nodejs", "/usr/share/nodejs",
            "--symlink", "/usr/bin/python3", "/usr/local/bin/python",
            "--proc", "/proc", "--dev", "/dev", "--tmpfs", "/tmp"]


@contextmanager
def isolated_process(group, args, output):
    # This supervisor is single-threaded. Enter the delegated group before exec,
    # including before bwrap creates its first child.
    def join():
        (group / "cgroup.procs").write_text(str(os.getpid()))

    process = subprocess.Popen(args, stdin=subprocess.DEVNULL, stdout=output,
                               stderr=subprocess.DEVNULL, preexec_fn=join, bufsize=0)
    try:
        yield process
    finally:
        if process.stdout:
            process.stdout.close()
        (group / "cgroup.kill").write_text("1")
        # bwrap can exit before the last Chromium threads and sockets disappear.
        until = time.monotonic() + 1
        process.wait(timeout=1)
        while int((group / "pids.current").read_text()):
            if time.monotonic() >= until:
                raise ValueError("cgroup still populated")
            time.sleep(0.01)


def local_listener(port):
    # Do not send a readiness request. A GET can change the application state.
    for name in ("tcp", "tcp6"):
        table = Path("/proc/net") / name
        if table.exists():
            for line in table.read_text().splitlines()[1:]:
                row = line.split()
                if row[3] == "0A" and int(row[1].split(":")[1], 16) == port:
                    return True
    return False


def browser_failure(status, message, completed=0):
    return {"status": status, "message": message, "stepsCompleted": completed}


def observe_browser(poll, controller, service, deadline, completed, end):
    poll.register(controller.stdout, selectors.EVENT_READ, "controller")
    phase = "launch"
    pending = bytearray()
    while True:
        remaining = deadline - time.monotonic()
        if remaining <= 0:
            if phase == "mismatch":
                return browser_failure("page_failed", f"第 {completed + 1} 步未出现期望的可见文本。", completed)
            detail = {"launch": "启动 Chromium", "page": f"加载页面或执行第 {completed + 1} 步",
                      "capture": "获取页面证据"}[phase]
            return browser_failure("timed_out", detail + "超时。", completed)
        if service.poll() is not None:
            return browser_failure("service_failed", "本地服务在检查过程中退出。", completed)
        for key, _ in poll.select(min(remaining, 0.1)):
            if key.data == "disconnect":
                return browser_failure("cancelled", "宿主已取消页面检查。", completed)
            chunk = os.read(key.fd, 65536)
            if not chunk:
                if controller.wait(timeout=1) != 0:
                    return dict(browser_failure("browser_failed", "浏览器进程异常退出。", completed), phase=phase)
                if service.poll() is not None:
                    return browser_failure("service_failed", "本地服务在检查过程中退出。", completed)
                try:
                    result = json.loads(pending)
                    if result["stepsCompleted"] != completed:
                        raise ValueError("step count")
                    if result["status"] == "passed":
                        png = base64.b64decode(result["screenshot"], validate=True)
                        if (phase != "capture" or not result["browserVersion"] or not isinstance(result["title"], str)
                                or completed != end or not png.startswith(b"\x89PNG\r\n\x1a\n")):
                            raise ValueError("evidence")
                    return dict(result, phase=phase)
                except (ValueError, TypeError, KeyError):
                    return browser_failure("result_failed", "浏览器回执或截图不完整。", completed)
            pending.extend(chunk)
            while pending and pending[0] != ord("{") and b"\n" in pending:
                line, _, pending = pending.partition(b"\n")
                if line == b"step":
                    completed += 1
                    phase = "page"
                elif line in (b"page", b"mismatch", b"capture"):
                    phase = line.decode()
                else:
                    return browser_failure("result_failed", "浏览器回执格式异常。", completed)


def browser_session(group, transaction, request):
    check = request["browserCheck"]
    deadline = time.monotonic() + request["timeoutMs"] / 1000
    controls = transaction / "check"
    controls.mkdir()
    (controls / "controller.cjs").write_text(sys.argv[1])
    service_args = [*browser_sandbox(), "--remount-ro", "/proc",
                    "--bind", str(transaction / "project"), "/project", "--remount-ro", "/", "--chdir", "/project",
                    "/bin/bash", "--noprofile", "--norc", "-o", "pipefail", "-c", request["command"]]
    # Chromium's own sandbox needs a writable uid_map inside this private PID
    # namespace. It gets no project files, service temp files or host drives.
    browser_args = [*browser_sandbox(), "--ro-bind", str(controls), "/check",
                    "--ro-bind", "/run/tools-desktop-playwright", "/opt/playwright-core",
                    "--ro-bind", "/run/tools-desktop-chromium", "/opt/chromium",
                    "--ro-bind-try", "/etc/fonts", "/etc/fonts", "--ro-bind-try", "/usr/share/fonts", "/usr/share/fonts",
                    "--remount-ro", "/", "--chdir", "/tmp", "/usr/local/bin/node", "/check/controller.cjs"]
    # The project copy alone survives a restart. Reap the old service and the
    # entire browser first, then use the original command and shared deadline.
    steps = check["steps"]
    offset = 0
    writes, readbacks, restarts, changed = [], [], [], []
    proofs = []
    for end in range(len(steps) + 1):
        if end != len(steps) and steps[end]["action"] != "restart":
            continue
        segment = dict(check, steps=steps[offset:end], offset=offset, proofs=proofs, laterRestart=end < len(steps))
        (controls / "input.json").write_text(json.dumps(segment))
        result = browser_segment(group, segment, service_args, browser_args, deadline)
        if local_listener(check["port"]):
            raise ValueError("cleanup")
        if result["status"] != "passed":
            return result
        proofs = result.pop("proofs")
        if offset:
            restarts.append(offset)
        changed.extend(result["changed"])
        writes.extend(result["writes"])
        readbacks.extend(result["readbacks"])
        offset = end + 1
    return dict(result, writes=writes, readbacks=readbacks,
                restarts=restarts, changed=changed)


def browser_segment(group, check, service_args, browser_args, deadline):
    # A restart completes only when Chromium has loaded the new service.
    completed = max(0, check["offset"] - 1)
    end = check["offset"] + len(check["steps"])
    with selectors.DefaultSelector() as poll:
        poll.register(0, selectors.EVENT_READ, "disconnect")
        if poll.select(0):
            return browser_failure("cancelled", "宿主已取消页面检查。", completed)
        with isolated_process(group / "service", service_args, subprocess.DEVNULL) as service:
            while not local_listener(check["port"]):
                if service.poll() is not None:
                    return browser_failure("service_failed", f"本地服务启动失败，退出码 {service.returncode}。请检查前台命令。", completed)
                remaining = deadline - time.monotonic()
                if remaining <= 0:
                    return browser_failure("timed_out", "等待本地服务监听指定端口超时。", completed)
                if poll.select(min(remaining, 0.05)):
                    return browser_failure("cancelled", "宿主已取消页面检查。", completed)
            with isolated_process(group / "browser", browser_args, subprocess.PIPE) as controller:
                return observe_browser(poll, controller, service, deadline, completed, end)


def browser_command():
    try:
        group, transaction = check_limits(224, 768)
        prepare_browser_groups(group)
        raw = sys.stdin.buffer.readline()
        if not raw.endswith(b"\n"):
            return browser_failure("cancelled", "宿主在请求传输完成前断开。")
        request = json.loads(raw)
        check = request["browserCheck"]
        if (request["project"] is not True or request["projectWritable"] is not True
                or any(request[key] is not False for key in ("capture", "verify", "external", "network", "hostDrives", "writableDrives"))
                or type(check["port"]) is not int or not 0 < check["port"] <= 65535
                or not check["path"].startswith("/") or check["path"].startswith("//")
                or "\\" in check["path"] or any(ord(ch) < 32 for ch in check["path"])
                or not isinstance(request["command"], str) or not isinstance(check["steps"], list)
                or type(request["timeoutMs"]) is not int or request["timeoutMs"] <= 0):
            raise ValueError("browser frame")
        project = transaction / "project"
        project.mkdir()
        try:
            stage_snapshot(request, {"project": project})
        except IncompleteSnapshot:
            return browser_failure("cancelled", "宿主在项目副本传输完成前断开。")
        if (not Path("/run/tools-desktop-node").is_file() or not Path("/run/tools-desktop-playwright/index.js").is_file()
                or not Path("/run/tools-desktop-chromium/chrome-headless-shell").is_file()
                or not os.access("/usr/bin/bwrap", os.X_OK)):
            return browser_failure("environment_unavailable", "WSL 缺少可用的 Node、Playwright、匹配的无头 Chromium 或 bwrap，页面未测。")
        result = browser_session(group, transaction, request)
        metrics = {"oomKills": memory_kills(group), "portClosed": True, "remainingTasks": 0}
        # Peak counters appeared in different kernel releases.
        for name, counter in (("tasksPeak", "pids.peak"), ("memoryPeakBytes", "memory.peak"),
                              ("serviceTasksPeak", "service/pids.peak"),
                              ("serviceMemoryPeakBytes", "service/memory.peak")):
            if (group / counter).exists():
                metrics[name] = int((group / counter).read_text())
        result["metrics"] = metrics
        return result
    except (OSError, ValueError, KeyError, TypeError, AttributeError, subprocess.SubprocessError):
        return browser_failure("isolation_failed", "无法建立或确认回收独立服务、浏览器和私有回环，请检查 WSL 的 systemd 与 cgroup v2。")
