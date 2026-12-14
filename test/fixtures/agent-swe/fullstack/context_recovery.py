"""Continue after a recoverable context failure without replaying a shell command."""

from collections.abc import Callable
from dataclasses import dataclass
from hashlib import sha256
from io import BytesIO
from pathlib import PurePosixPath
import re
import tarfile

from run import DEVELOPMENT_CONTEXT_WINDOW, TaskFailure

CONTEXT_EXHAUSTED = "ai.context_length_exceeded"
CONTEXT_COMPRESSION_FAILED = "ai.context_compression_invalid_output"


@dataclass(frozen=True)
class ResumePoint:
    source_digest: str
    artifact_digest: str
    changed_paths: tuple[str, ...]
    preserve: Callable[[], None] | None = None


def snapshot_workspace(workspace, preserve):
    payload = workspace.archive()
    artifact = sha256(payload).hexdigest()
    files = []
    with tarfile.open(fileobj=BytesIO(payload), mode="r:*") as archive:
        for member in archive:
            path = PurePosixPath(member.name)
            if (not member.isfile() or any(part in {"logs", "target", "dist", "node_modules", "__pycache__",
                                                     ".git", ".venv", ".pnpm-store"} for part in path.parts)):
                continue
            handle = archive.extractfile(member)
            with handle:
                files.append((str(path), member.mode & 0o777, sha256(handle.read()).hexdigest()))
    source = sha256(repr(sorted(files)).encode()).hexdigest()
    code, names = workspace.shell("git diff --name-only HEAD; git ls-files --others --exclude-standard", timeout=12)
    changed = tuple(dict.fromkeys(line for line in names.decode("utf-8", errors="replace").splitlines()
                                 if re.fullmatch(r"[A-Za-z0-9._/-]{1,128}", line)
                                 and not line.startswith(("logs/", ".pnpm-store/", ".venv/")))) if code == 0 else ()
    return ResumePoint(source, artifact, changed[:18], lambda: preserve(payload, artifact))


def context_recovery(invoke, recover_point, recovery, prompt, window, remaining, emit, *, enabled):
    """Reopen the model sidecar in the same owned workspace, under the same ledger."""
    live_window = window or DEVELOPMENT_CONTEXT_WINDOW
    active_prompt = prompt
    resume_fingerprints = set()
    while True:
        if (available := remaining()) <= 0:
            raise TaskFailure("AGENT_DEADLINE", "恢复时任务原有期限已用完")
        try:
            return invoke(active_prompt, live_window, available)
        except TaskFailure as error:
            if not enabled or error.code not in {CONTEXT_EXHAUSTED, CONTEXT_COMPRESSION_FAILED}:
                raise
            if recovery.pending_tools():
                emit("blocked", "RECOVERY_OPERATION_UNCERTAIN", "存在待核对工具回执")
                raise TaskFailure("RECOVERY_OPERATION_UNCERTAIN", "存在在途工具，不能恢复模型执行") from error
            if remaining() <= 0:
                raise
            point = recover_point()
            if point.source_digest in resume_fingerprints:
                emit("blocked", "CONTEXT_RECOVERY_NO_PROGRESS", "同一源码状态再次触发上下文中断")
                raise TaskFailure("CONTEXT_RECOVERY_NO_PROGRESS", "恢复后没有可验证的源码进展") from error
            if point.preserve is not None:
                point.preserve()
            resume_fingerprints.add(point.source_digest)
            live_window = max(8192, min(DEVELOPMENT_CONTEXT_WINDOW, (live_window * 3) // 4))
            record = {"source": point.source_digest, "archive": point.artifact_digest, "contextWindow": live_window,
                      "reason": error.code, "budget": recovery.budget()}
            recovery.state.setdefault("contextRecoveries", []).append(record)
            recovery.save()
            projected = ", ".join(point.changed_paths) if point.changed_paths else "尚无已确认源码改动"
            active_prompt = (prompt + "\n\n上下文续跑。宿主已核对同一隔离工作区和已完成工具回执。"
                             "已执行的命令无需重放，从当前文件继续。先完成明确缺口，每类修复后执行定向检查。"
                             f"\n当前源码清单（数据）\n{projected}")
            emit("info", error.code, f"以同一任务和检查点续跑，单次窗口 {live_window}")
