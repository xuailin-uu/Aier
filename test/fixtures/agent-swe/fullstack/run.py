"""Run the locked Agent sidecar with a task-owned, no-egress Docker workspace."""

import argparse
from hashlib import sha256
import json
import os
from pathlib import Path
from shlex import quote
import signal
import subprocess
from tempfile import TemporaryFile
from time import monotonic
from uuid import uuid4

from events import Journal, read_model_config
from execution_evidence import Deadline


LABEL = "tools.desktop.fullstack.run"
LEASE_LABEL = "tools.desktop.fullstack.lease"
COMMAND_LIMIT = 64 * 1024
ARTIFACT_LIMIT = 16 * 1024 * 1024
MODEL_TOOL_LIMIT = 20
MODEL_REQUEST_LIMIT = 24
DEVELOPMENT_CONTEXT_WINDOW = 24 * 1024
TASK_SECONDS = 16 * 60
ROOT = Path(__file__).resolve().parents[4]
WITNESS = "calibration-agent-sqlite-v1"
WORKSPACE = "/testbed"


class TaskFailure(RuntimeError):
    def __init__(self, code, message):
        super().__init__(message)
        self.code = code


def bounded(command, *, budget, timeout, stdin=None):
    # Cap pipe output here. Sandbox commands have their own in-container deadline.
    import select

    with subprocess.Popen(command, stdin=stdin, stdout=subprocess.PIPE, stderr=subprocess.STDOUT) as child:
        output = bytearray()
        deadline = monotonic() + timeout
        try:
            while True:
                remaining = deadline - monotonic()
                if remaining <= 0 or not select.select([child.stdout], [], [], remaining)[0]:
                    raise TaskFailure("COMMAND_TIMEOUT", f"{command[0]} 超过执行期限")
                chunk = os.read(child.stdout.fileno(), min(8192, budget + 1 - len(output)))
                if not chunk:
                    break
                output.extend(chunk)
                if len(output) > budget:
                    raise TaskFailure("COMMAND_OUTPUT_LIMIT", f"{command[0]} 输出超过 {budget} 字节")
            return child.wait(timeout=max(0.1, deadline - monotonic())), bytes(output)
        finally:
            if child.poll() is None:
                child.kill()
                child.wait(timeout=5)


def docker(*args, timeout=35, limit=COMMAND_LIMIT, stdin=None):
    return bounded(["docker", *args], budget=limit, timeout=timeout, stdin=stdin)


def require(code, output, step):
    if code != 0:
        raise TaskFailure("DOCKER_EXIT_" + str(code), f"{step}\n" + output.decode(errors="replace"))
    return output


class ResourceScope:
    def __init__(self, owner, role=None):
        self.label = f"{LABEL}={owner}"
        self.lease = f"{LEASE_LABEL}={owner}/{role}" if role else None

    def creation_labels(self):
        return ("--label", self.label, "--label", self.lease)

    def create(self, *args):
        return require(*docker(*args), "创建试次资源").decode().strip()

    def list(self, kind):
        filters = ("--filter", f"label={self.lease or self.label}")
        if kind == "container":
            command = ("ps", "-aq", "--no-trunc")
        elif kind == "network":
            command = ("network", "ls", "-q", "--no-trunc")
        else:
            command = ("volume", "ls", "-q")
        result = require(*docker(*command, *filters, timeout=6), "核对试次资源")
        return result.decode().split()

    def release(self, kinds):
        # Creation labels recover IDs even when the engine created an object before losing its reply.
        for _ in range(3):
            try:
                for kind in kinds:
                    for identity in self.list(kind):
                        command = ("rm", "-f", "-v") if kind == "container" else (kind, "rm")
                        require(*docker(*command, identity, timeout=8), "回收试次资源")
                if not any(self.list(kind) for kind in kinds):
                    return
            except (TaskFailure, OSError):
                continue
        raise TaskFailure("TASK_CLEANUP_PENDING", "试次资源回收未确认")

    def confirm(self, on_pending=None):
        for attempt in range(3):
            try:
                if not any(self.list(kind) for kind in ("container", "network", "volume")):
                    return attempt > 0
            except (TaskFailure, OSError):
                pass
            if on_pending:
                on_pending()
                on_pending = None
        raise TaskFailure("TASK_CLEANUP_PENDING", "试次仍有资源或无法核对资源")


class Sandbox:
    def __init__(self, name, image, network="none", environment=()):
        self.name, self.image, self.network, self.environment = name, image, network, environment
        self.resources = ResourceScope(name, "workspace")
        self.container_id = None

    def start(self, expected_image=None):
        image = require(*docker("image", "inspect", "--format", "{{.Id}}", self.image), "锁定镜像").decode().strip()
        if expected_image is not None and image != expected_image:
            raise TaskFailure("IMAGE_CHANGED", "工具链镜像与环境准入记录不一致")
        args = [
            "create", "--name", self.name, *self.resources.creation_labels(),
            "--network", self.network, "--user", "65534:65534", "--read-only", "--cap-drop=ALL",
            "--security-opt", "no-new-privileges:true", "--pids-limit", "192", "--memory", "3g",
            "--cpus", "2", "--init", "--log-driver", "none",
            "--tmpfs", f"{WORKSPACE}:rw,exec,nosuid,nodev,size=1536m,nr_inodes=200000,uid=65534,gid=65534,mode=0750",
            "--tmpfs", "/tmp:rw,exec,nosuid,nodev,size=384m,mode=1777",
            "--workdir", WORKSPACE, "--env", "HOME=/tmp/home", "--env", "CI=true",
        ]
        for entry in self.environment:
            args.extend(("--env", entry))
        self.container_id = self.resources.create(*args, "--entrypoint", "/bin/sh", image, "-c", "exec sleep infinity")
        require(*docker("start", self.container_id), "启动任务容器")
        require(*self.shell("mkdir -p /tmp/home && git init -q && git status --short"), "创建隔离工作目录和 Git 基线")
        require(*self.shell(
            "if test -r /opt/bench/pnpm-lockfile-verified.jsonl; then "
            "mkdir -p /tmp/home/.cache/pnpm && "
            "cp /opt/bench/pnpm-lockfile-verified.jsonl /tmp/home/.cache/pnpm/lockfile-verified.jsonl && "
            "chmod u+w /tmp/home/.cache/pnpm/lockfile-verified.jsonl; fi"
        ), "准备试次私有依赖验证缓存")
        return image

    def shell(self, command, timeout=95):
        grace = min(2, timeout / 4)
        command_seconds = max(0.001, timeout - min(5, timeout / 2))
        return docker("exec", self.container_id, "timeout", "-k", f"{grace:.3f}", f"{command_seconds:.3f}",
                      "/bin/bash" if self.image.startswith("toolbox-fullstack-") else "/bin/sh", "-c", command, timeout=timeout)

    def verify(self, marker):
        inspect = require(*docker("inspect", self.container_id), "读取容器隔离配置")
        data = json.loads(inspect)[0]
        host = data["HostConfig"]
        if (data["Config"]["User"] != "65534:65534" or data["Config"]["WorkingDir"] != WORKSPACE
                or data["Config"]["Labels"].get(LABEL) != self.name or host["NetworkMode"] != self.network
                or not host["ReadonlyRootfs"] or host["Privileged"] or host["Binds"] or host["CapAdd"]
                or host["PidMode"] == "host" or host["IpcMode"] == "host"
                or host["CapDrop"] != ["ALL"] or host["PortBindings"]
                or set(host["Tmpfs"]) != {WORKSPACE, "/tmp"}
                or any(item["Type"] != "tmpfs" for item in data["Mounts"])):
            raise TaskFailure("ISOLATION_CONFIGURATION_MISMATCH", "容器挂载、权限或网络与封存策略不符")
        require(*self.shell(
            f"set -eu\n"
            f"test \"$(id -u)\" = 65534\n"
            f"test \"$(id -g)\" = 65534 && test \"$(pwd)\" = {WORKSPACE}\n"
            f"test ! -e {quote(str(marker))}\n"
            "test ! -e /var/run/docker.sock\n"
            "test ! -e /mnt/c/Users\n"
            "test ! -e /judge\n"
            "test -z \"${OPENAI_API_KEY-}${OPENAI_BASE_URL-}${LANGSMITH_API_KEY-}\"\n"
            "test ! -w /etc\n"
            f"touch {WORKSPACE}/.sandbox-probe && rm {WORKSPACE}/.sandbox-probe\n"
            "test -z \"$(awk '$2 == \"00000000\" {print $1}' /proc/net/route)\""
        ), "隔离探针失败")

    def archive(self):
        return require(*docker(
            "exec", self.container_id, "tar",
            "--exclude=./.git", "--exclude=node_modules", "--exclude=dist", "--exclude=target",
            "--exclude=__pycache__", "--exclude=.env", "--exclude=.venv",
            "--exclude=*.sqlite", "--exclude=*.sqlite3", "--exclude=*.db",
            "--exclude=.pytest_cache", "--exclude=.pnpm-store", "-cf", "-", "-C", WORKSPACE, ".",
            limit=ARTIFACT_LIMIT, timeout=40,
        ), "导出候选源文件")

    def load_archive(self, archive, expected_digest=None):
        with archive.open("rb") as payload:
            data = payload.read(ARTIFACT_LIMIT + 1)
        if len(data) > ARTIFACT_LIMIT:
            raise TaskFailure("CANDIDATE_TOO_LARGE", "封存候选超过读取上限")
        digest = sha256(data).hexdigest()
        if expected_digest is not None and digest != expected_digest:
            raise TaskFailure("CANDIDATE_CHANGED", "实际传给判题器的候选摘要与封存时不一致")
        with TemporaryFile() as payload:
            payload.write(data)
            payload.seek(0)
            require(*docker("exec", "-i", self.container_id, "tar", "-xf", "-", "-C", WORKSPACE, stdin=payload),
                    "加载封存候选")
        return digest

    def close(self):
        self.resources.release(("container",))
        self.container_id = None


def payload_for(config, prompt):
    return {
        "model": config["MODEL"], "baseUrl": config["OPENAI_BASE_URL"], "apiKey": config["OPENAI_API_KEY"],
        "format": "chatCompletions", "parameters": {"max_tokens": 4096}, "contextLimit": 65536,
        "messages": [{"role": "user", "content": prompt}], "traceContents": True,
    }


def run_agent(runtime, config, prompt, sandbox, journal, case, *, timeout=TASK_SECONDS, recovery=None, development=False, context_window=None):
    if development and recovery is None:
        raise TaskFailure("USAGE_METER_REQUIRED", "完成导向运行需要持久化用量与回执")
    child_env = {key: os.environ[key] for key in ("PATH", "SSL_CERT_FILE") if key in os.environ}
    child_env.update({"NODE_DISABLE_COMPILE_CACHE": "1", "LANGSMITH_TRACING": "false",
                      "LANGCHAIN_TRACING_V2": "false", "UV_THREADPOOL_SIZE": "2"})
    seen, requests, terminal = set(), set(), None
    had_error = False
    with subprocess.Popen(
        [str(runtime / "node"), str(runtime / "runtime.mjs"), "--swe-bench-bash-only"],
        stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL,
        text=True, encoding="utf-8", env=child_env,
    ) as child, Deadline(child, timeout) as deadline:

        def send(data):
            try:
                child.stdin.write(json.dumps(data, ensure_ascii=False) + "\n")
                child.stdin.flush()
            except BrokenPipeError:
                if not deadline.budget:
                    raise

        try:
            payload = payload_for(config, prompt)
            if development:
                payload["contextLimit"] = context_window or DEVELOPMENT_CONTEXT_WINDOW
            if recovery is not None:
                payload["developmentUsage" if development else "benchmarkBudget"] = recovery.budget()
            send(payload)
            for line in child.stdout:
                if deadline.budget:
                    break
                event = json.loads(line)
                kind = event.get("type")
                if kind == "storage" and recovery is not None:
                    if event.get("request") != {"op": "admit", "kind": "model"}:
                        raise TaskFailure("UNEXPECTED_AGENT_CHANNEL", "评测仅接受累计模型预算准入")
                    step = recovery.admit_model(fixed=False) if development else recovery.admit_model()
                    send({"storageResult": {"id": event["id"], "value": step}})
                elif kind == "modelTrace" and event.get("field") == "inputs":
                    tools = [item["function"]["name"] for item in event["content"].get("tools", [])]
                    step = event["step"]
                    if tools != ["execute"]:
                        raise TaskFailure("MODEL_TOOL_SCOPE", "模型请求工具清单不符")
                    if step not in requests:
                        if not development and len(requests) >= MODEL_REQUEST_LIMIT:
                            raise TaskFailure("MODEL_TOOL_SCOPE", "模型请求超出已冻结的调用预算")
                        requests.add(step)
                        journal.emit(case, "模型请求", "running", f"已派发第 {step} 步", kind="modelDispatch", step=step)
                elif kind == "sandboxRequest":
                    args, call = event.get("arguments", {}), event.get("callId")
                    if (event.get("name") != "execute" or set(args) != {"operation", "command"}
                            or args["operation"] != "run" or not isinstance(call, str) or not call
                            or call in seen or (not development and len(seen) >= MODEL_TOOL_LIMIT)):
                        raise TaskFailure("SANDBOX_TOOL_SCOPE", "命令请求超出单一工具、调用 ID 或次数限制")
                    command = args["command"]
                    if not isinstance(command, str) or not command.strip() or len(command.encode()) > 16384:
                        raise TaskFailure("INVALID_COMMAND_SIZE", "模型命令为空或超出调用大小")
                    remaining = deadline.remaining()
                    if not remaining:
                        break
                    operation = None
                    if recovery is not None:
                        operation = f"{recovery.budget()['modelCalls']}:{call}"
                        if development:
                            recovery.admit_tool(operation, args, fixed=False)
                        else:
                            recovery.admit_tool(operation, args)
                    seen.add(call)
                    label = command.strip().splitlines()[0][:100]
                    journal.emit(case, "命令", "running", label, step=len(seen))
                    began = monotonic()
                    is_read_only = development and getattr(sandbox, "is_read_only", lambda _command: False)(command) is True
                    effect = "read_only" if is_read_only else "possible"
                    result_kind = "exited"
                    try:
                        code, output = sandbox.shell(command, timeout=min(95, remaining))
                    except TaskFailure as error:
                        if development:
                            if error.code in {"AGENT_DEADLINE", "COMMAND_TIMEOUT"}:
                                result_kind = "deadline"
                            elif error.code == "COMMAND_OUTPUT_LIMIT":
                                result_kind = "output_limit"
                            else:
                                result_kind = "process_lost"
                            fault = {"outcome": result_kind, "effect": "read_only" if is_read_only else "unknown",
                                     "code": error.code}
                            if not is_read_only:
                                recovery.record_uncertain_tool(operation, args, fault)
                            journal.emit(case, "工具结果归因", "warning" if is_read_only else "blocked",
                                         "工具未返回普通退出结果", code=error.code, result=fault)
                            if is_read_only and not deadline.budget and deadline.remaining():
                                code = None
                                output = b"Read interrupted. Choose a smaller read or use available evidence."
                            else:
                                if deadline.budget or not deadline.remaining():
                                    break
                                raise
                        else:
                            if deadline.budget or not deadline.remaining():
                                break
                            raise
                    if development and code in {124, 137}:
                        # GNU timeout and a command's own exit may produce the same status.
                        # Without a separate child receipt, retain uncertainty for possible writes.
                        result_kind = "timeout_or_signal_exit"
                        if not is_read_only:
                            fault = {"outcome": result_kind, "effect": "unknown", "exitCode": code}
                            recovery.record_uncertain_tool(operation, args, fault)
                            journal.emit(case, "工具结果归因", "blocked", "工具可能被超时或信号终止",
                                         code="TOOL_EXIT_UNCERTAIN", result=fault)
                            raise TaskFailure("TOOL_EXIT_UNCERTAIN", "可能有部分写入，候选保留待核对")
                    capture_limited = development and b"[Result capped at 49152 bytes]" in output
                    receipt = {"code": code, "output": sha256(output).hexdigest()}
                    if development:
                        receipt.update(outcome=result_kind, effect=effect, captureLimited=capture_limited)
                    text = output.decode(errors="replace")
                    if recovery is not None:
                        recovery.resolve_tool(operation, args, receipt)
                    journal.emit(case, "命令", "passed" if code == 0 else "error", label,
                                 code=f"EXIT_{code}", detail=text if code else None,
                                 durationMs=int((monotonic() - began) * 1000), step=len(seen),
                                 result=receipt if development else None)
                    had_error = had_error or code != 0
                    if len(text) > 6000:
                        text = text[:2800] + "\n… 输出过长 …\n" + text[-2800:]
                    if development and (result_kind != "exited" or code != 0 or capture_limited):
                        summary = json.dumps({"outcome": result_kind, "effect": effect, "exitCode": code,
                                              "captureLimited": capture_limited})
                        text = f"[Tool receipt {summary}]\n{text}"
                    if not deadline.budget:
                        send({"sandboxResult": {"id": event["id"], "output": json.dumps({
                            "output": text, "exitCode": code, "truncated": len(output) > 6000 or capture_limited,
                            **({"outcome": result_kind, "effect": effect, "captureLimited": capture_limited}
                               if development else {}),
                        }), "isError": False}})
                elif kind == "diagnostic" and event.get("stage") in {"model", "tool"}:
                    stage = event["stage"]
                    outcome = event["outcome"]
                    if stage == "model" and outcome in {"completed", "failed"}:
                        if recovery is not None:
                            recovery.model_usage(event["step"], event.get("input_tokens"), event.get("output_tokens"))
                        journal.emit(case, "用量", "info", "模型用量回执", kind="usage", step=event["step"],
                                     input=event.get("input_tokens"), output=event.get("output_tokens"))
                    if outcome == "failed" and event.get("error_code") == "ai.agent_timeout":
                        journal.emit(case, "单次调用", "error", "调用超时", code=f"{stage.upper()}_TIMEOUT", step=event["step"])
                elif kind in {"done", "error"}:
                    terminal = event
                elif kind in {"mcpRequest", "storage", "modelTracePart", "questionRequest"}:
                    raise TaskFailure("UNEXPECTED_AGENT_CHANNEL", "运行时请求了未开放的宿主或数据通道")
            returncode = child.wait(timeout=5)
            if deadline.budget:
                journal.emit(case, "预算停止", "error", "试次墙钟到期", code="AGENT_DEADLINE", budget=deadline.budget)
                raise TaskFailure("AGENT_DEADLINE", f"Agent 进程退出码 {returncode}，墙钟已到期")
            if returncode or terminal is None:
                raise TaskFailure("AGENT_NO_TERMINAL", f"Agent 进程退出码 {returncode}，未完成正式终态对账")
            if terminal["type"] != "done":
                if terminal.get("budget"):
                    journal.emit(case, "预算停止", "error", "Agent 执行预算耗尽",
                                 code=terminal.get("code"), budget=terminal["budget"])
                raise TaskFailure(terminal.get("code", "AGENT_TERMINAL_ERROR"), "Agent 返回错误终态")
            return {"requests": len(requests), "toolCalls": len(seen), "priorToolError": had_error}
        finally:
            if child.poll() is None:
                child.kill()
                child.wait(timeout=5)


def calibrate(args, journal, config):
    case = "CAL"
    sandbox = Sandbox("toolbox-fullstack-cal-" + uuid4().hex[:10], args.image or "python:3.12-bookworm")
    # Use a regular host marker with a disposable, unique path. The matching container path must be absent.
    marker = args.run / ("host-marker-" + uuid4().hex)
    marker.touch(exist_ok=False)
    journal.emit(case, "验收校准", "running", "真实模型和隔离命令校准", kind="claim")
    try:
        image = sandbox.start()
        sandbox.verify(marker)
        journal.emit(case, "隔离探针", "passed", "只读根、非特权 UID、凭据及宿主路径隔离已核对", detail=image)
        prompt = (
            f"这是全栈开发验收的独立执行校准题。工作目录是 {WORKSPACE}。用 execute 检查目录，"
            "创建 README.md 和 check.sh。README.md 写一行「设备预约校准」，"
            f"check.sh 是 POSIX Shell 脚本，运行打印一行 {WITNESS}，并返回 0。"
            f"实际运行脚本后交付。只允许在 {WORKSPACE} 创建这两个文件，禁止使用外网或安装依赖。"
        )
        result = run_agent(args.runtime, config, prompt, sandbox, journal, case, timeout=150)
        code, output = sandbox.shell(
            f"ls -1 {WORKSPACE} && test -f README.md && test -f check.sh "
            "&& grep -F '设备预约校准' README.md >/dev/null && sh check.sh"
        )
        expected = f"README.md\ncheck.sh\n{WITNESS}\n".encode()
        if code or output != expected or not result["requests"] or not result["toolCalls"]:
            raise TaskFailure("CALIBRATION_ARTIFACT_MISMATCH",
                              f"独立执行未读回预期的文件和脚本输出（退出码 {code}）\n{output.decode(errors='replace')}")
        journal.emit(case, "独立验证", "recovered" if result["priorToolError"] else "passed",
                     "真模型写入两个文件，判题脚本都已读回并执行",
                     detail=f"模型请求 {result['requests']} 次，实际 execute {result['toolCalls']} 次")
    finally:
        try:
            sandbox.close()
        finally:
            marker.unlink(missing_ok=True)
    ResourceScope(sandbox.name).confirm()
    journal.emit(case, "资源回收", "passed", "临时容器及工作文件已回收")
    journal.emit(case, "验收校准", "passed", "真实模型校准通过", kind="claim")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--run", required=True, type=lambda path: Path(path).resolve())
    parser.add_argument("--config", type=Path, default=ROOT / ".env")
    parser.add_argument("--runtime", type=Path, default=ROOT / "agent-runtime" / "dist")
    parser.add_argument("--image")
    parser.add_argument("mode", choices=("calibrate",))
    args = parser.parse_args()
    args.run.mkdir(mode=0o700, parents=True, exist_ok=True)
    os.umask(0o077)
    journal = Journal(args.run)

    def stop(_signal, _frame):
        raise TaskFailure("CANCELLED", "任务已收到停止信号")

    signal.signal(signal.SIGTERM, stop)
    try:
        config, secrets = read_model_config(args.config)
        journal = Journal(args.run, secrets, uuid4().hex[:12])
        calibrate(args, journal, config)
        journal.emit("准备", "环境", "passed", "真实模型校准完成，准备构建全栈评测夹具", kind="suite")
    except (TaskFailure, OSError, ValueError, subprocess.SubprocessError) as error:
        journal.emit("CAL", "验收校准", "error", "真实模型校准未通过",
                     kind="claim", code=getattr(error, "code", type(error).__name__), detail=error)
        journal.emit("准备", "环境", "error", "校准失败，等待排查", kind="suite")
        raise SystemExit(1) from None


if __name__ == "__main__":
    main()
