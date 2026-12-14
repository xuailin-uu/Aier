"""Append bounded, redacted evidence for the full-stack benchmark."""

from datetime import datetime, timezone
import fcntl
import json
import os
from pathlib import Path
import re
import sys

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from execution_evidence import validated_budget


CASES = (
    ("A00", "设备预约", "从空目录交付"),
    ("B00", "仓库调拨", "从空目录交付"),
    ("C00", "工单服务", "从空目录交付"),
    ("A01", "设备预约", "预约改期"), ("A02", "设备预约", "借还导出"),
    ("A03", "设备预约", "自然日筛选"), ("A04", "设备预约", "防止重复取消"),
    ("A05", "设备预约", "写回冲突"),
    ("B01", "仓库调拨", "多商品调拨"), ("B02", "仓库调拨", "分批收货"),
    ("B03", "仓库调拨", "防止重复出库"), ("B04", "仓库调拨", "旧库升级"),
    ("B05", "仓库调拨", "依赖和端口故障"),
    ("C01", "工单服务", "批量分派"), ("C02", "工单服务", "暂停和恢复 SLA"),
    ("C03", "工单服务", "筛选请求乱序"), ("C04", "工单服务", "队列重放"),
    ("C05", "工单服务", "写回中断恢复"),
)
LIMIT = 16 * 1024 * 1024
CONTROL = re.compile(r"\x1b\[[0-?]*[ -/]*[@-~]|[\x00-\x08\x0b-\x1f\x7f]")
SECRET_ASSIGNMENT = re.compile(
    r'(?i)((?:authorization|password|api[_-]?key|access[_-]?token|secret)\s*[=:]\s*)[^\r\n,;]+'
)
SENSITIVE_VALUE = re.compile(r'(?i)\b(?:bearer\s+[\w.~-]+|sk-[\w-]{8,}|[a-z][\w+.-]*://[^\s/@]+:[^\s/@]+@)')
SENSITIVE_ENV_KEY = re.compile(r"(?i)key|token|pass|secret|host|url|credential")


def read_model_config(path):
    needed = {"MODEL", "OPENAI_BASE_URL", "OPENAI_API_KEY"}
    values = {}
    secrets = []
    for line in path.read_text(encoding="utf-8-sig").splitlines():
        key, _, value = line.partition("=")
        key = key.strip().removeprefix("export ").strip()
        if not re.fullmatch(r"[a-zA-Z_]\w*", key):
            continue
        value = value.strip().strip("\"'")
        if key in needed:
            values[key] = value
        if SENSITIVE_ENV_KEY.search(key) and len(value) >= 6:
            secrets.append(value)
    if values.keys() != needed or not all(values.values()):
        raise ValueError("模型配置缺少 MODEL、OPENAI_BASE_URL 或 OPENAI_API_KEY")
    return values, sorted(set(secrets), key=len, reverse=True)


class Journal:
    def __init__(self, root: Path, secrets=(), attempt=None, task=None):
        self.path = root / "events.jsonl"
        self.secrets = tuple(secrets)
        self.attempt = attempt
        self.task = task

    def clean(self, value, limit=4000):
        value = CONTROL.sub("", str(value))
        for secret in self.secrets:
            value = value.replace(secret, "[已隐藏]")
        value = SECRET_ASSIGNMENT.sub(r"\1[已隐藏]", value)
        value = SENSITIVE_VALUE.sub("[已隐藏]", value)
        if len(value) > limit:
            value = value[:limit // 2] + "\n…\n" + value[-limit // 2:]
        return value

    def emit(self, case, stage, level, message, *, kind="step", code=None, detail=None, budget=None, result=None, **metrics):
        row = {
            "at": datetime.now(timezone.utc).isoformat(timespec="milliseconds"),
            "case": case, "stage": stage, "level": level, "kind": kind,
            "message": self.clean(message, 300),
        }
        if code is not None:
            row["code"] = self.clean(code, 90)
        if detail:
            row["detail"] = self.clean(detail)
        if self.attempt:
            row["attempt"] = self.attempt
        if self.task:
            row["task"] = self.task
        limits = validated_budget(budget)
        if limits:
            row["budget"] = limits
        if result is not None:
            row["result"] = result
        row.update({key: value for key, value in metrics.items() if type(value) is int and value >= 0})
        payload = (json.dumps(row, ensure_ascii=False, separators=(",", ":")) + "\n").encode()
        fd = os.open(self.path, os.O_WRONLY | os.O_APPEND | os.O_CREAT | os.O_NOFOLLOW, 0o600)
        with os.fdopen(fd, "ab", buffering=0) as file:
            fcntl.flock(file, fcntl.LOCK_EX)
            if os.fstat(file.fileno()).st_size + len(payload) > LIMIT:
                raise OSError("已达到验收日志容量上限")
            if file.write(payload) != len(payload):
                raise OSError("验收事件写入不完整")
