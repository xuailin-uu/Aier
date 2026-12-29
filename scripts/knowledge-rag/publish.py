"""Write an inspectable interim report separately from all live experiment logs."""
import argparse
from bisect import bisect_left, bisect_right
import json
from pathlib import Path
import signal
import tempfile
import time
import traceback

from report import build, export_jsonl, read
from run import read_rows
from wire_audit import inspect


def copy_complete(source, target):
    with source.open("rb") as src, target.open("wb") as dst:
        for row in src:
            if row.endswith(b"\n"):
                dst.write(row)


def mirror(source, destination):
    """Only append completed, immutable ledger lines on the durable drive."""
    if not source.is_file():
        return
    with source.open("rb") as src, destination.open("a+b") as target:
        length = target.tell()
        if length:
            at = max(0,length-4096)
            target.seek(at)
            src.seek(at)
            tail = target.read()
            if tail!=src.read(len(tail)) or not tail.endswith(b"\n"):
                raise ValueError("Checkpoint diverged from "+source.name)
        # Source is a finished snapshot, never an in-flight write.
        for line in src:
            if not line.endswith(b"\n"):
                raise ValueError("Incomplete checkpoint line")
            target.write(line)


def checkpoint(snapshot, root, out):
    dest=out/"evidence"/"live"
    dest.mkdir(exist_ok=True,parents=True)
    for name in ("observations","judge","resources","ingest","nonpdf-steps","full-steps","activity"):
        src=snapshot/(name+".jsonl")
        mirror(src,dest/src.name)
    # Do not mirror SQLite, API credentials, chat history or other profile files.
    # These read-only summaries are all that is needed to audit a published row.
    for key in ("request-roles.jsonl","reconciliation.jsonl","stages.jsonl","boundaries.jsonl","protocol-checks.jsonl"):
        source=snapshot/key
        if source.is_file():
            content=source.read_bytes()
            if (dest/key).is_file() and (dest/key).read_bytes()==content:
                continue
            tmp=dest/(key+".pending")
            tmp.write_bytes(content)
            tmp.replace(dest/key)
    for key in ("ids.json","evidence.json","transport.json","judge-protocol.json","nonpdf-inputs.json",
                "full-inputs.json","parallel-state.json","judge-state.json"):
        source = root/key
        if source.is_file():
            tmp=dest/(key+".pending")
            tmp.write_bytes(source.read_bytes())
            tmp.replace(dest/key)


def publish(root, out, stage, phases):
    if not (root / ".isolated-rag").is_file():
        raise ValueError("No isolation marker")
    with tempfile.TemporaryDirectory(prefix="snapshot-", dir=stage) as working:
        w = Path(working)
        for name in ("ids", "evidence", "judge-protocol", "nonpdf-inputs", "full-inputs"):
            src = root / (name + ".json")
            if src.is_file():
                (w / src.name).write_bytes(src.read_bytes())
        for name in ("observations", "judge", "ingest", "stages", "reconciliation", "resources",
                     "boundaries", "protocol-checks", "nonpdf-steps", "full-steps", "activity"):
            src = root / (name + ".jsonl")
            if src.is_file():
                copy_complete(src, w / src.name)
        (w / "parsed").symlink_to(root / "parsed", target_is_directory=True)
        # Read the wire *after* the host ledger. An in-progress turn never
        # supplies a row or contributes to this snapshot's denominator.
        ids = read(w / "ids.json")
        log_dir = out / "accelerated" if read(root / "transport.json", {}).get("kind")=="vulkan" else out
        wire = sorted(read_rows(log_dir / "wire.jsonl", growing=True), key=lambda r: r["at"])
        timestamps = [r["at"] * 1000 for r in wire]
        receipts = []
        for row in read_rows(w / "observations.jsonl"):
            if row["job"]["jobId"].split(".")[0] not in phases:
                continue
            a, b = bisect_left(timestamps, row["startedAtMs"]), bisect_right(timestamps, row["finishedAtMs"])
            result = inspect(row, wire[a:b], ids)
            if result:
                receipts.append(result)
        export_jsonl(w / "wire-checks.jsonl", receipts)
        build(out / "dataset", w, w, phases, "agent", out, interim=True, storage=root)
        tmp = out / ".report.tmp"
        tmp.write_bytes((w / "report.html").read_bytes())
        tmp.replace(out / "report.html")
        if (root/"transport.json").is_file():
            checkpoint(w,root,out)
        print("Published", len(receipts), "verified exchanges", flush=True)


def main():
    p = argparse.ArgumentParser()
    p.add_argument("root", type=Path)
    p.add_argument("out", type=Path)
    p.add_argument("stage", type=Path)
    p.add_argument("--follow", action="store_true")
    args = p.parse_args()
    args.stage.mkdir(parents=True, exist_ok=True)
    root = args.root.resolve()
    closing = False

    def finish(*_):
        nonlocal closing
        closing = True

    signal.signal(signal.SIGTERM, finish)
    signal.signal(signal.SIGINT, finish)
    previous = None
    while not closing:
        phases = ["nonpdf"] + (["full"] if (root/"full-inputs.json").is_file() else [])
        inputs = [root / name for name in ("observations.jsonl", "judge.jsonl", "ingest.jsonl", "evidence.json",
                                           "reconciliation.jsonl", "full-inputs.json")]
        inputs += [Path(__file__).parent / ("report." + ext) for ext in ("js", "css", "html")]
        inputs.extend(sorted((args.out/"hardware").glob("rate-*.jsonl")))
        inputs.extend([root/"activity.jsonl",root/"parallel-state.json"])
        inputs.extend(args.out/"evidence"/("retrieval-"+phase)/"review.json" for phase in phases)
        inputs.append(args.out/"evidence/source-audit.jsonl")
        inputs.extend(sorted((args.out/"evidence").glob("repeat-*/outcomes.json")))
        state = [f.stat().st_mtime_ns if f.exists() else -1 for f in inputs]
        if state != previous:
            try:
                publish(root, args.out, args.stage, phases)
                previous = state
            except (OSError, ValueError, KeyError):
                if not args.follow:
                    raise
                traceback.print_exc()
        if not args.follow:
            break
        for _ in range(60):
            if closing:
                break
            time.sleep(1)


if __name__ == "__main__":
    main()
