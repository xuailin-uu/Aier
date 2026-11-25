"""Read hosted traces, grade completed T08 tasks, and keep unfinished cases in the denominator."""
import argparse
import json
from pathlib import Path

from prepare import REUSE
from run import failed_before_first_tool
from score import grade, records
from trace import expected_tool_ids, readback


def report(round_dir, upstream, deps, config):
    results = []
    for number in range(1, 16):
        case = round_dir / f"T08-{number:02}"
        if not (case / "replay.json").exists():
            results.append({"case": case.name, "status": "pending", "passed": False})
            continue
        rows = records(case / "generation.jsonl")
        if len(rows) != 2:
            results.append({"case": case.name, "status": "missing_evidence", "passed": False})
            continue
        header, end = rows
        path = case / "trace.json"
        trace = json.loads(path.read_bytes()) if path.exists() else {}
        incomplete = not trace.get("complete") or "toolIds" not in trace
        # One hosted lookup still records an outage. Regrading a task that
        # never reached a tool cannot repair its missing development work.
        if not path.exists() or (incomplete and not failed_before_first_tool(case)):
            trace = readback(config, header["task"], len(end["message"]["toolCalls"]))
            path.write_text(json.dumps(trace, indent=2))
        base = REUSE.get(number, number)
        repo = "dotenv" if base in (1, 2, 3, 6, 7) else "markdown"
        result = grade(case, deps, upstream / repo / "tests")
        if (round_dir / "stable-tool-ids").is_file():
            exact = expected_tool_ids(header["task"], end["message"]["toolCalls"])
            result["assertions"]["hosted_tool_identities"] = trace.get("toolIds") == exact
            result["passed"] = all(result["assertions"].values())
        (case / "score.json").write_text(json.dumps(result, indent=2))
        results.append(result)
    finished = sum(row["status"] != "pending" for row in results)
    passed = sum(row["passed"] for row in results)
    summary = {"finished": finished, "passed": passed, "total": 15,
               "accepted": finished == 15 and passed >= 14, "cases": results}
    (round_dir / "scores.json").write_text(json.dumps(summary, indent=2))
    print(f"{round_dir.name}: {finished}/15 finished, {passed}/15 passed", flush=True)
    return summary


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ("round_dir", "upstream", "deps", "config"):
        parser.add_argument(name, type=Path)
    args = parser.parse_args()
    report(args.round_dir, args.upstream, args.deps, args.config)
