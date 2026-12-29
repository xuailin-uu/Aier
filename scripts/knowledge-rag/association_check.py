"""Pair a prespecified citation-review build with exposed examples. No primary edits."""
import argparse
import fcntl
import json
from pathlib import Path

from campaign import verified_inputs
from parallel import atomic, make_jobs
from repeat_failures import run_checks
from retrieval_review import signature
from run import read_rows


def selected_jobs(records, data, picks, attempt):
    if attempt <= 3 or set(picks) != {"known","control"}:
        raise ValueError("Use a separate identity for diagnostic pairs")
    planned = {j["jobId"]:j for parts in ("BCD","AE") for j in make_jobs(data,"full",parts)}
    collected = set()
    for row in records:
        tag = row["job"]["jobId"]
        if not tag.startswith("full."):
            continue
        if tag in collected or planned.get(tag) != row["job"]:
            raise ValueError("Full cohort job changed or duplicated")
        collected.add(tag)
    if collected != set(planned):
        raise ValueError("Full cohort is incomplete")
    targets = {}
    for label in ("known","control"):
        if not isinstance(picks[label],list) or not picks[label]:
            raise ValueError("Both diagnostic groups are required")
        for key in picks[label]:
            original = f"full.agent.{key}.1"
            probe = f"check.agent.{key}.{attempt}"
            if probe in targets or original not in planned or planned[original]["group"] not in "BCD":
                raise ValueError("Use unique full-corpus retrieval pairs")
            targets[probe] = (original,dict(planned[original],jobId=probe),label)
    return targets


def validate_change(expected, actual, candidate):
    if expected["runtime"] == candidate or dict(expected,runtime=candidate) != actual:
        raise ValueError("Only the prespecified runtime change is allowed")


def pair_results(args, targets):
    paired = []
    original_ids = {item[0] for item in targets.values()}
    before = {r["job"]["jobId"]:r["result"] for r in read_rows(args.campaign/"observations.jsonl")
              if r["job"]["jobId"] in original_ids}
    after = {r["job"]["jobId"]:r["result"] for r in read_rows(args.output/"observations.jsonl")}
    results = json.loads((args.output/"outcomes.json").read_text())["records"]
    for outcome in results:
        key = outcome["check"]
        source, _, label = targets[key]
        left, right = before[source], after[key]
        a, b = left.get("receipts"), right.get("receipts")
        same = signature(a[0]) == signature(b[0]) if a and b else None
        paired.append(dict(source=source,check=key,category=label,preflightMatches=same,
                           before=left.get("answer"),after=right.get("answer"),
                           originalStatus=left.get("status"),newStatus=right.get("status"),
                           protocol=outcome["protocol"],graded=outcome["graded"]))
    if len(paired) != len(targets) or {p["check"] for p in paired} != set(targets):
        raise ValueError("Incomplete diagnostic ledger")
    atomic(args.output/"pairs.json",paired)
    print("Preflight matches",sum(p["preflightMatches"] is True for p in paired),"/",len(paired))


def main():
    ap = argparse.ArgumentParser()
    for key in ("binary","data","campaign","wire","output","plan"):
        ap.add_argument(key,type=Path)
    ap.add_argument("--export-only",action="store_true")
    args = ap.parse_args()
    root = args.campaign
    if not all((root/x).is_file() for x in (".isolated-rag","full.complete","nonpdf.complete")):
        raise ValueError("Complete both primary cohorts first")
    if args.output.resolve().is_relative_to(root.resolve()) or args.output.name.startswith("repeat-"):
        raise ValueError("Keep diagnostic exports outside primary and retry records")
    with (root/"parallel.lock").open("a") as lock:
        fcntl.flock(lock,fcntl.LOCK_EX|fcntl.LOCK_NB)
        plan = json.loads(args.plan.read_text())
        args.phase = "full"
        args.slots, args.attempt = plan["slots"], plan["attempt"]
        args.observe, args.judges = plan["observationSeconds"], plan["judges"]
        if min(args.slots,args.observe,args.judges) <= 0:
            raise ValueError("Positive concurrency, observation period and judge count required")
        primary = json.loads((root/"full-inputs.json").read_text())
        expected = {k:v for k,v in primary.items() if k not in ("questions","phase")}
        if expected["runtime"] != plan["original"] or expected["dataset"] != plan["dataset"]:
            raise ValueError("Plan identifies a different experiment")
        validate_change(expected,verified_inputs(args.data,args.binary),plan["candidate"])
        targets = selected_jobs(read_rows(root/"observations.jsonl"),args.data,plan["picks"],args.attempt)
        run_checks(args,dict(primary,diagnostic=plan),targets,root/f"association-{args.attempt}")
        validate_change(expected,verified_inputs(args.data,args.binary),plan["candidate"])
        pair_results(args,targets)


if __name__=="__main__":
    main()
