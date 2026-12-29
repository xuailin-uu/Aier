"""Score captured results and preserve raw, per-question and aggregate layers."""
import argparse
import csv
import json
import math
import statistics
from collections import defaultdict
from pathlib import Path

from measures import score
from run import read_rows


def summarize(results):
    grouped = defaultdict(list)
    for row in results:
        job = row["job"]
        label = job["jobId"].split(".", 1)[0]
        for split in [row["case"]["split"], "all"]:
            grouped[label, job["path"], job["group"], split].append(row["metrics"])
    output = []
    for (label, path, group, split), metrics in sorted(grouped.items()):
        values = defaultdict(list)
        for metrics_row in metrics:
            for key, value in metrics_row.items():
                if isinstance(value, (int, float)) and math.isfinite(value):
                    values[key].append(value)
        fields = {}
        for key, numbers in sorted(values.items()):
            stats = {"n": len(numbers), "mean": statistics.mean(numbers)}
            if key.endswith("Ms"):
                stats.update(min=min(numbers), p50=statistics.median(numbers), max=max(numbers),
                             p95=sorted(numbers)[math.ceil(len(numbers) * .95) - 1])
            fields[key] = stats
        output.append(dict(label=label, path=path, group=group, split=split, count=len(metrics),
                           successes=sum(values["success"]), fields=fields))
    return output


def load_scored(data, root, *, select=None, growing=False):
    ids = json.loads((root / "ids.json").read_text())
    cases = {row["questionId"]: row for row in read_rows(data / "cases.jsonl")}
    judges = {row["jobId"]: row for row in read_rows(root / "judge.jsonl", growing=growing)
              if "metrics" in row} if not select else {}
    seen = set()
    for observation in read_rows(root / "observations.jsonl", growing=growing):
        job = observation["job"]
        if select and not select(job):
            continue
        if job["jobId"] in seen:
            raise ValueError("duplicate job " + job["jobId"])
        seen.add(job["jobId"])
        row = score(cases[job["questionId"]], observation, ids)
        if job["jobId"] in judges:
            row["judge"] = judges[job["jobId"]]
            row["metrics"].update(row["judge"]["metrics"])
        yield row


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("data", type=Path)
    parser.add_argument("root", type=Path)
    args = parser.parse_args()
    rows = list(load_scored(args.data, args.root))
    if not rows:
        raise ValueError("No observations to score")
    summary = summarize(rows)
    (args.root / "summary.json").write_text(json.dumps(summary, ensure_ascii=False, indent=2))
    with (args.root / "metrics.csv").open("w", newline="", encoding="utf-8-sig") as f:
        fields = ["jobId", "questionId", "group", "path", "split", "kind"] + sorted(
            set().union(*(r["metrics"] for r in rows)))
        writer = csv.DictWriter(f, fields)
        writer.writeheader()
        for row in rows:
            job, case = row["job"], row["case"]
            writer.writerow({**{k: job[k] for k in fields[:4]}, "split": case["split"], "kind": case["kind"],
                             **{k: json.dumps(v, ensure_ascii=False) if isinstance(v, list) else v
                                for k, v in row["metrics"].items()}})
    keys = ["recall@1", "recall@3", "ndcg@3", "recall@sent", "ruleCorrect", "endToEnd", "elapsedMs"]
    print("label route group split success", *keys)
    for row in summary:
        fields = row["fields"]
        print(row["label"], row["path"], row["group"], row["split"],
              f'{row["successes"]}/{row["count"]}',
              *[round(fields[key].get("p50", fields[key]["mean"]), 4) if key in fields else "-" for key in keys])


if __name__ == "__main__":
    main()
