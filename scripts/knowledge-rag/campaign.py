"""Run one fixed corpus phase and check the actual agent-model boundary.

The caller starts isolated loopback models. The runner performs no model
downloads, changes no provider settings and never imports a PDF on its own.
"""
import argparse
import hashlib
import json
import os
from pathlib import Path
import subprocess
import sys
from time import time

from run import read_rows

HERE = Path(__file__).resolve().parent
PROJECT = HERE.parents[1]


def digest(path):
    with path.open("rb") as f:
        return hashlib.file_digest(f, "sha256").hexdigest()


def verified_inputs(data, binary):
    freeze = data / "freeze.json"
    bundle = json.loads(freeze.read_text())
    for key, expected in bundle["files"].items():
        candidate = (data / key).resolve()
        if not candidate.is_relative_to(data) or digest(candidate) != expected:
            raise ValueError(f"Frozen input mismatch {key}")
    return {
        "dataset": digest(freeze), "host": digest(binary),
        "runtime": digest(PROJECT / "agent-runtime/dist/runtime.mjs"),
        "runner": digest(HERE / "run.py"), "protocol": digest(Path(__file__)),
        "guardSeconds": os.environ.get("TOOLBOX_RAG_CASE_SECONDS"),
        "profile": {"temperature": 0, "candidateCount": 10, "topK": 3, "deduplicate": True,
                    "vectorWeight": .7, "rerankCount": 10, "rerankThreshold": 0},
    }


def execute(script, log, *args):
    with log.open("a", encoding="utf8") as stream:
        subprocess.run([sys.executable, "-u", str(HERE / script), *map(str, args)],
                       cwd=PROJECT, check=True, stdout=stream, stderr=subprocess.STDOUT)


def run(args):
    data, root, binary = args.data.resolve(), args.root.resolve(), args.binary.resolve()
    phase = args.phase
    expected = [r["questionId"] for r in read_rows(data / "cases.jsonl")
                if phase == "full" or not r["requiresPdf"]]
    lock = root / (phase + "-inputs.json")
    settings = {**verified_inputs(data, binary), "questions": expected, "phase": phase}
    if lock.exists():
        if json.loads(lock.read_text()) != settings:
            raise ValueError("Phase inputs changed. Use a separate isolated result directory.")
    else:
        lock.write_text(json.dumps(settings, ensure_ascii=False, indent=2))
    events = root / (phase + "-steps.jsonl")

    def record(step, **values):
        entry = dict(at=time(), step=step, phase=phase, **values)
        with events.open("a", encoding="utf8") as stream:
            print(json.dumps(entry), file=stream)
        print(json.dumps(entry), flush=True)

    record("begin", cases=len(expected), planned=len(expected)*5)
    for families in ("BCD", "AE"):
        record("group", schemes=families)
        execute("run.py", root / f"{phase}-{families}.log",
                binary, data, root, "queries", "--label", phase, "--split", "all",
                "--route", "agent", "--variants", families, "--n", 10, "--k", 3,
                "--weight", 0.7, "--threshold", 0, *(["--pdf"] if phase == "full" else []))
        record("finished", schemes=families)
    execute("wire_audit.py", root / f"{phase}-wire.log", root, args.wire.resolve())
    execute("score.py", root / f"{phase}-score.log", data, root)
    observed = [r["job"]["jobId"] for r in read_rows(root / "observations.jsonl")
                if r["job"]["jobId"].startswith(f"{phase}.agent.")]
    planned = {f"{phase}.agent.{qid}.{g}.1" for qid in expected for g in "ABCDE"}
    if len(observed) != len(planned) or set(observed) != planned:
        raise ValueError(f"Coverage differed for {phase}: {len(set(observed) ^ planned)} cases")
    if verified_inputs(data, binary) != {k:v for k,v in settings.items() if k not in ("questions","phase")}:
        raise ValueError("Input change during measurement")
    record("complete", observations=len(observed))
    (root / (phase + ".complete")).write_text(str(len(observed)))


if __name__ == "__main__":
    ap = argparse.ArgumentParser()
    ap.add_argument("binary", type=Path)
    ap.add_argument("data", type=Path)
    ap.add_argument("root", type=Path)
    ap.add_argument("wire", type=Path)
    ap.add_argument("phase", choices=["nonpdf", "full"])
    run(ap.parse_args())
