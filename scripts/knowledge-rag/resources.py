"""Low-frequency Linux sampling for the isolated process tree. No command arguments are logged."""
import argparse
import json
import os
import signal
import time
from pathlib import Path

stop = False


def finish(*_):
    global stop
    stop = True


def collect(root):
    processes = {}
    for proc in Path("/proc").iterdir():
        if not proc.name.isnumeric():
            continue
        try:
            stat = (proc / "stat").read_text().rsplit(") ", 1)[1].split()
            parent = int(stat[1])
            processes[int(proc.name)] = (parent, float(int(stat[11]) + int(stat[12])) / os.sysconf("SC_CLK_TCK"),
                                        int(stat[17]), int(stat[21]) * os.sysconf("SC_PAGE_SIZE"), int(stat[19]))
        except (ValueError, FileNotFoundError, PermissionError, IndexError, ProcessLookupError):
            pass
    names = {}
    for pid, data in processes.items():
        try:
            cmd = (Path("/proc") / str(pid) / "cmdline").read_bytes().split(b"\0")
        except OSError:
            continue
        if not cmd:
            continue
        args = b" ".join(cmd)
        if b"llama-server" in cmd[0] and any(x in cmd for x in (b"18081", b"18084")):
            names[pid] = "judge" if b"18084" in cmd else "generator"
        elif b"qdrant" in cmd[0] and b"--disable-telemetry" in cmd:
            names[pid] = "vectors"
        elif len(cmd) > 1 and cmd[1].endswith(b"knowledge-rag/local_models.py"):
            names[pid] = "embedding"
        elif len(cmd) > 1 and cmd[1].endswith(b"knowledge-rag/accelerator.py"):
            names[pid] = "bridgeJudge" if b"judge" in cmd else "bridgeGen"
        elif len(cmd) > 1 and cmd[1].endswith(b"knowledge-rag/capture.py"):
            names[pid] = "capture"
        elif b"knowledge_rag_local_e2e" in cmd and b"tools_desktop_lib-" in cmd[0]:
            names[pid] = "host"
        elif len(cmd) > 1 and cmd[1].endswith(b"knowledge-rag/judge.py") and root in args:
            names[pid] = "evaluator"
    while True:
        children = {pid: "worker" for pid, (parent, *_) in processes.items() if parent in names and pid not in names}
        if not children:
            break
        names.update(children)
    result = {}
    for pid, name in names.items():
        _, cpu, threads, rss, started = processes[pid]
        proc = Path("/proc") / str(pid)
        try:
            fds = len(list((proc / "fd").iterdir()))
            private = sum(int(line.split()[1]) for line in (proc / "smaps_rollup").read_text().splitlines()
                          if line.startswith(("Private_Dirty:", "Private_Clean:"))) * 1024
        except OSError:
            continue
        result[str(pid)] = [name, started, round(cpu, 3), threads, fds, rss, private]
    return result


if __name__ == "__main__":
    p = argparse.ArgumentParser()
    p.add_argument("root", type=Path)
    args = p.parse_args()
    signal.signal(signal.SIGTERM, finish)
    signal.signal(signal.SIGINT, finish)
    with (args.root / "resources.jsonl").open("a", encoding="utf8") as out:
        while not stop:
            print(json.dumps({"at": round(time.time(), 3), "processes": collect(os.fsencode(args.root))},
                             separators=(",", ":")), file=out, flush=True)
            time.sleep(5)
