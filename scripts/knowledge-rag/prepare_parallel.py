"""Bind a freshly ingested local-only Rust fixture to the parallel model capture.

This is not an application command. Never read or write a live application profile.
Use --verify after measurements start. It performs only read-only checks.
"""
import argparse
from contextlib import closing
import fcntl
import hashlib
import json
from pathlib import Path
import sqlite3
from time import time

from judge import MODEL, RUBRIC
from parallel import atomic

ONNX = "http://127.0.0.1:18082/v1"
SERIAL = "http://127.0.0.1:18083/v1"
PARALLEL = "http://127.0.0.1:18086/v1"


def validate(conn, ids):
    providers = list(conn.execute("SELECT name, base_url FROM ai_providers ORDER BY name"))
    if len(providers) != 2 or dict(providers).get("隔离本地 ONNX") != ONNX:
        raise ValueError("Expected only the isolated ONNX and text fixtures")
    provider = dict(providers).get("隔离本地文本")
    if provider not in {SERIAL, PARALLEL}:
        raise ValueError("This provider is not the isolated local text fixture")
    expected = [(ids["embedding"], "bge-small-zh-v1.5", ONNX),
                (ids["rerank"], "bge-reranker-base", ONNX), (ids["chat"], "qwen3-1.7b", provider)]
    actual = list(conn.execute("SELECT m.id,m.model_id,p.base_url FROM ai_models m "
                               "LEFT JOIN ai_providers p ON p.id = m.provider_id"))
    if sorted(actual) != sorted(expected):
        raise ValueError("Unexpected model binding")
    return provider


def prepare(root, *, verify=False):
    root = root.resolve()
    path = root / "isolated-rag.sqlite"
    for file in (root / ".isolated-rag", root / "ids.json", path):
        if not file.is_file() or file.is_symlink() or file.stat().st_nlink != 1:
            raise ValueError("Expected an isolated test directory with independent files")
    ids = json.loads((root / "ids.json").read_text())
    judge = {"model": MODEL, "rubric": RUBRIC, "temperature": 0,
             "implementationSha256": hashlib.sha256(Path(__file__).with_name("judge.py").read_bytes()).hexdigest()}
    protocol = root / "judge-protocol.json"
    transport = root / "transport.json"
    if protocol.exists() and json.loads(protocol.read_text()) != judge:
        raise ValueError("Existing judge protocol differs")
    if transport.exists():
        existing = json.loads(transport.read_text())
        if existing.get("kind") != "vulkan" or existing.get("server") != 18086:
            raise ValueError("Existing transport differs")
    if verify:
        with closing(sqlite3.connect(path.as_uri()+"?mode=ro", uri=True)) as conn:
            if validate(conn, ids) != PARALLEL or not protocol.exists() or not transport.exists():
                raise ValueError("Parallel fixture was not initialized")
        return
    with (root/"parallel.lock").open("a") as lock:
        fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
        if any((root/name).exists() for name in ("nonpdf-inputs.json", "full-inputs.json",
                                                 "parallel-state.json", "judge.jsonl")):
            raise ValueError("Measurements started. Use --verify")
        with closing(sqlite3.connect(path.as_uri()+"?mode=rw", uri=True)) as conn, conn:
            conn.execute("BEGIN IMMEDIATE")
            if validate(conn, ids) == SERIAL:
                updated = conn.execute("UPDATE ai_providers SET base_url=? WHERE name=? AND base_url=?",
                                       (PARALLEL, "隔离本地文本", SERIAL))
                if updated.rowcount != 1 or validate(conn, ids) != PARALLEL:
                    raise ValueError("Provider did not switch")
        if not protocol.exists():
            atomic(protocol, judge)
        if not transport.exists():
            atomic(transport, dict(kind="vulkan", server=18086, created=time()))
        # Empty ledgers let the read-only monitor and reviewer start before
        # the first concurrent question returns. Existing results are preserved.
        for name in ("observations.jsonl", "jobs.jsonl"):
            if not (root/name).exists():
                (root/name).touch(exist_ok=False)


if __name__ == "__main__":
    p = argparse.ArgumentParser()
    p.add_argument("root",type=Path)
    p.add_argument("--verify",action="store_true")
    args = p.parse_args()
    prepare(args.root, verify=args.verify)
    print("Verified isolated model bindings and judge protocol" if args.verify else "Prepared isolated trial")
