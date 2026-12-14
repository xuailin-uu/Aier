"""Durable, task-local recovery metadata for the full-stack runner."""

from contextlib import contextmanager
import fcntl
from hashlib import sha256
import json
import os
import re
from time import time
from uuid import uuid4

from run import ARTIFACT_LIMIT, MODEL_REQUEST_LIMIT, MODEL_TOOL_LIMIT, TaskFailure


def fingerprint(value):
    return sha256(json.dumps(value, sort_keys=True, separators=(",", ":")).encode()).hexdigest()


def sync_directory(path):
    fd = os.open(path, os.O_RDONLY | os.O_DIRECTORY)
    try:
        os.fsync(fd)
    finally:
        os.close(fd)


class Recovery:
    @classmethod
    @contextmanager
    def open(cls, root, case, inputs, *, task=None, archive=None):
        directory = root / "tasks"
        directory.mkdir(mode=0o700, exist_ok=True)
        if archive is not None:
            # Only a candidate referenced by a durable, matching task record is resumable.
            matches = []
            for path in directory.glob("*.json"):
                saved = json.loads(path.read_text())
                if saved.get("case") == case and saved.get("candidate", {}).get("name") == archive.name:
                    matches.append(path.stem)
            if len(matches) != 1:
                raise TaskFailure("RECOVERY_UNVERIFIED_CANDIDATE", "封存候选缺少唯一的试次与摘要回执")
            task = matches[0]
        creating = task is None
        task = task or uuid4().hex
        if not re.fullmatch(r"[a-f0-9]{32}", task):
            raise TaskFailure("RECOVERY_INVALID_TASK", "恢复任务 ID 无效")
        path = directory / f"{task}.json"
        fd = os.open(path.with_suffix(".lock"), os.O_CREAT | os.O_RDWR | os.O_NOFOLLOW, 0o600)
        with os.fdopen(fd, "rb") as lock:
            try:
                fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
            except BlockingIOError as error:
                raise TaskFailure("RECOVERY_BUSY", "同一逻辑任务仍有一个活动执行进程") from error
            state = json.loads(path.read_text()) if not creating and path.is_file() else None
            if creating:
                state = {"version": 1, "task": task, "case": case, "inputs": inputs, "stage": "ready",
                         "deadline": None, "models": [], "tools": {}, "candidate": {}, "owners": []}
            elif not state or (state.get("version"), state.get("task"), state.get("case"), state.get("inputs")) != (1, task, case, inputs):
                raise TaskFailure("RECOVERY_INPUT_CHANGED", "任务、环境、模型或原始预算配置不匹配")
            recovery = cls(root, path, state)
            if creating:
                recovery.save()
            if archive and state["candidate"].get("name") != archive.name:
                raise TaskFailure("RECOVERY_CANDIDATE_CHANGED", "当前任务的封存版本已更新")
            yield recovery

    def __init__(self, root, path, state):
        self.root, self.path, self.state = root, path, state

    def save(self):
        temporary = self.path.with_suffix(".next")
        fd = os.open(temporary, os.O_WRONLY | os.O_CREAT | os.O_TRUNC | os.O_NOFOLLOW, 0o600)
        with os.fdopen(fd, "w") as handle:
            json.dump(self.state, handle, sort_keys=True)
            handle.flush()
            os.fsync(handle.fileno())
        temporary.replace(self.path)
        sync_directory(self.path.parent)

    def owner(self, name):
        self.state["owners"].append(name)
        self.save()

    def owners_released(self):
        self.state["owners"] = []
        self.save()

    def finish(self, passed):
        self.state["passed"] = passed
        self.state["stage"] = "finished"
        self.save()

    def pending_tools(self):
        return any(tool["status"] != "verified" for tool in self.state["tools"].values())

    def start_runtime(self, seconds):
        if self.state["deadline"] is None:
            self.state["deadline"] = time() + seconds
            self.save()
        return min(seconds, self.state["deadline"] - time())

    def budget(self):
        known = [usage for usage in self.state["models"] if usage is not None]
        return {"modelCalls": len(self.state["models"]), "toolDispatches": len(self.state["tools"]),
                "inputTokens": sum(u[0] for u in known), "outputTokens": sum(u[1] for u in known)}

    def admit_model(self, *, fixed=True):
        models = self.state["models"]
        if fixed and len(models) >= MODEL_REQUEST_LIMIT:
            raise TaskFailure("MODEL_TOOL_SCOPE", "已达到逻辑任务累计模型预算")
        models.append(None)
        self.save()
        return len(models)

    def model_usage(self, step, input_tokens, output_tokens):
        if (type(step) is int and 1 <= step <= len(self.state["models"])
                and all(type(value) is int and 0 <= value <= 2**32 - 1 for value in (input_tokens, output_tokens))
                and self.state["models"][step - 1] is None):
            self.state["models"][step - 1] = (input_tokens, output_tokens)
            self.save()

    def admit_tool(self, key, arguments, *, fixed=True):
        tools = self.state["tools"]
        if key in tools or (fixed and len(tools) >= MODEL_TOOL_LIMIT):
            raise TaskFailure("RECOVERY_DUPLICATE_OR_OVER_BUDGET", "工具调用已登记或达到逻辑任务累计上限")
        tools[key] = {"arguments": fingerprint(arguments), "status": "in_flight"}
        self.state["stage"] = "working"
        self.save()

    def record_uncertain_tool(self, key, arguments, receipt):
        saved = self.state["tools"].get(key)
        if saved is None or saved["arguments"] != fingerprint(arguments) or saved["status"] != "in_flight":
            raise TaskFailure("RECOVERY_OPERATION_MISMATCH", "无法将工具中断归入在途操作")
        saved["uncertainty"] = receipt
        self.save()

    def resolve_tool(self, key, arguments, receipt):
        saved = self.state["tools"].get(key)
        if saved is None or saved["arguments"] != fingerprint(arguments):
            raise TaskFailure("RECOVERY_OPERATION_MISMATCH", "回执与原操作的业务键或输入不匹配")
        if receipt is None:
            raise TaskFailure("RECOVERY_OPERATION_UNCERTAIN", "上一工具的实际结果待核对，已停止自动重放")
        stamp = fingerprint(receipt)
        if saved["status"] == "verified":
            if saved["receipt"] != stamp:
                raise TaskFailure("RECOVERY_OPERATION_MISMATCH", "回执内容与原已验证结果不一致")
            return
        saved.update(status="verified", receipt=stamp)
        self.save()

    def seal(self, archive, digest, execution, *, forensic=False):
        with archive.open("rb") as handle:
            data = handle.read(ARTIFACT_LIMIT + 1)
            if len(data) > ARTIFACT_LIMIT or sha256(data).hexdigest() != digest:
                raise TaskFailure("RECOVERY_CANDIDATE_CHANGED", "候选在封存前发生变化")
            os.fsync(handle.fileno())
        sync_directory(archive.parent)
        assets = self.path.with_suffix(".assets")
        assets.mkdir(mode=0o700, exist_ok=True)
        original = assets / (digest + ".tar")
        if not original.is_file():
            temporary = original.with_suffix(".next")
            fd = os.open(temporary, os.O_CREAT | os.O_WRONLY | os.O_TRUNC | os.O_NOFOLLOW, 0o600)
            with os.fdopen(fd, "wb") as handle:
                handle.write(data)
                handle.flush()
                os.fsync(handle.fileno())
            temporary.replace(original)
            original.chmod(0o400)
            sync_directory(assets)
        record = {"name": archive.name, "sha256": digest, "execution": execution,
                  "original": str(original.relative_to(self.root))}
        if forensic:
            self.state["forensic"] = record
        else:
            self.state["candidate"] = record
            self.state["stage"] = "sealed"
        self.save()

    def candidate(self):
        candidate = self.state["candidate"]
        if not candidate:
            return None, None
        archive = self.root / "projects" / candidate["name"]
        with archive.open("rb") as handle:
            digest = sha256(handle.read(ARTIFACT_LIMIT + 1)).hexdigest()
        if digest != candidate["sha256"]:
            raise TaskFailure("RECOVERY_CANDIDATE_CHANGED", "已封存候选内容发生变化，保留原回执等待核对")
        return archive, digest
