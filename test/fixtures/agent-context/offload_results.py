"""Independently score the sealed fourth question and optionally reconcile sanitized traces."""
import argparse
import datetime as dt
import json
import statistics
import time
import urllib.request
from pathlib import Path

from compare_prompts import env_file
from comparison_cases import compact, digest
from comparison_holdout import question
from comparison_traces import post
from readback import NoRedirect, reader

parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument("directory", type=Path)
parser.add_argument("--environment", type=Path, help="Upload allowlisted metrics to the isolated LangSmith project")
args = parser.parse_args()
directory = args.directory
runs = [json.loads(line) for line in (directory / "replies.jsonl").read_text(encoding="utf-8").splitlines()]
data = json.loads((directory / "cases.json").read_text(encoding="utf-8"))
seal_path = Path(__file__).resolve().parents[3] / "docs/measurements/context-prompt-2026-11-26/盲查指纹.json"
seal = json.loads(seal_path.read_text(encoding="utf-8"))
agent_groups = ["full", "current", "bare-file", "legacy-file", "current-file"]
keys = {(i, lane, group) for i in range(3) for lane in ("chat", "agent_host", "agent_graph")
        for group in (agent_groups[:2] if lane == "chat" else agent_groups)}
assert len(runs) == len(keys) and {(r["index"], r["lane"], r["group"]) for r in runs} == keys
assert len({s["id"] for r in runs for s in r["requests"]}) == sum(len(r["requests"]) for r in runs)
for run in runs:
    index = run["index"]
    prompt, expected = question(index)
    assert digest(compact((prompt, expected))) == seal["questions"][index]
    assert data[index]["question"] == prompt and expected == data[index]["expected"]
    assert "error" not in run and run["requests"]
    assert all(s["input"] + s["output"] == s["total"] for s in run["requests"])
    assert sum(run["answer"].get(k) == v for k, v in expected.items()) == run["hits"]
    assert sum(k in run["answer"] and run["answer"][k] is None for k in expected) == run["unknown"]
    assert all(c["bytes"] <= 2048 for c in run["calls"])
    required = "/large_tool_results/batch-" + str(data[index]["batch"]) + ".txt"
    correct_read = any(c["hit"] and c["name"] == "read_file" and c["args"]["file_path"] == required
                       and 1 <= c["args"]["limit"] <= 8 for c in run["calls"])
    assert run["proof"] == (correct_read and any(c["name"] == "grep" for c in run["calls"]))

def metrics(rows):
    inputs = sum(s["input"] for r in rows for s in r["requests"])
    outputs = sum(s["output"] for r in rows for s in r["requests"])
    return dict(fields=sum(r["hits"] for r in rows), unknown=sum(r["unknown"] for r in rows),
                proof=sum(r["proof"] for r in rows), runs=len(rows),
                llm=sum(len(r["requests"]) for r in rows), tools=sum(len(r["calls"]) for r in rows),
                input=inputs, output=outputs, total=inputs+outputs, standardUsd=(inputs*2+outputs*10)/1e6,
                medianSeconds=statistics.median(r["ms"] for r in rows)/1000, worstSeconds=max(r["ms"] for r in rows)/1000)

def selected(group):
    return sorted((r for r in runs if r["group"] == group and r["lane"] != "chat"), key=lambda r: (r["index"], r["lane"]))

def comparison(group, base):
    target, baseline = selected(group), selected(base)
    current, other = metrics(target), metrics(baseline)
    return dict(totalTokenChangePct=round(100*(current["total"]/other["total"]-1),1),
                costChangePct=round(100*(current["standardUsd"]/other["standardUsd"]-1),1),
                pairedTimeChangePct=round(100*statistics.median(a["ms"]/b["ms"]-1 for a,b in zip(target,baseline)),1))

report = {"agent": {group: metrics(selected(group)) for group in agent_groups},
          "chat": {g: metrics([r for r in runs if r["group"] == g and r["lane"] == "chat"]) for g in agent_groups[:2]},
          "currentFileComparedWith": {group: comparison("current-file", group) for group in agent_groups[:-1]},
          "all": metrics(runs)}
# Join only the two Agent lanes by case and strategy, preserving the original first three questions.
previous = json.loads((seal_path.parent / "样本.json").read_text(encoding="utf-8"))
four = {}
for group in agent_groups:
    rows = selected(group)
    cumulative_input = cumulative_output = 0
    elapsed = []
    for r in rows:
        source, = (old for old in previous if (old["index"], old["lane"], old["group"]) ==
                   (r["index"], r["lane"], group.split("-")[0]))
        leaves = [s["usage"] for s in source["steps"] if s["kind"] == "llm"]
        cumulative_input += sum(u["prompt_tokens"] for u in leaves) + sum(s["input"] for s in r["requests"])
        cumulative_output += sum(u["completion_tokens"] for u in leaves) + sum(s["output"] for s in r["requests"])
        elapsed.append(source["ms"] + r["ms"])
    four[group] = dict(total=cumulative_input+cumulative_output, standardUsd=(2*cumulative_input+10*cumulative_output)/1e6,
                       medianSeconds=statistics.median(elapsed)/1000, pairedMs=elapsed)
report["fourQuestionAgent"] = four
if args.environment:
    config = env_file(args.environment)
    reader(args.environment)  # Validate the exact approved host before sending anything.
    upload = {"endpoint": config["LANGSMITH_CODEX_ENDPOINT"].rstrip("/"),
              "client": urllib.request.build_opener(NoRedirect()), "headers": {
                  "Content-Type": "application/json", "x-api-key": config["LANGSMITH_CODEX_API_KEY"]}}
    if config.get("LANGSMITH_CODEX_WORKSPACE_ID"):
        upload["headers"]["x-tenant-id"] = config["LANGSMITH_CODEX_WORKSPACE_ID"]
    entries = []
    for r in runs:
        start = dt.datetime.fromisoformat(r["when"].replace("Z", "+00:00"))
        end = start + dt.timedelta(milliseconds=r["ms"])
        entries.append({"id": r["id"], "trace_id": r["id"], "name": "T09 file offload holdout",
                        "run_type": "chain", "session_name": config["LANGSMITH_CODEX_PROJECT"],
                        "dotted_order": start.strftime("%Y%m%dT%H%M%S%fZ") + r["id"],
                        "start_time": r["when"], "end_time": end.isoformat(),
                        "inputs": {"case": r["name"], "lane": r["lane"], "group": r["group"]},
                        "outputs": {"answer": r["answer"], "proof": r["proof"], "metrics": metrics([r]),
                                    "requestIds": [s["id"] for s in r["requests"]]}})
    ids = [row["id"] for row in entries]
    query = {"id": ids, "limit": len(ids), "select": ["id","inputs","outputs","end_time","session_id","app_path"]}
    fetched = {row["id"]: row for row in post(upload, "/runs/query", query)["runs"]}
    pending = [row for row in entries if row["id"] not in fetched]
    if pending:
        post(upload, "/runs/batch", {"post": pending})
    for attempt in range(12):
        fetched = {row["id"]: row for row in post(upload, "/runs/query", query)["runs"]}
        if set(fetched) == set(ids) and all(row.get("end_time") for row in fetched.values()):
            break
        time.sleep(2)
    for row in entries:
        receipt = fetched[row["id"]]
        assert receipt["inputs"] == row["inputs"] and receipt["outputs"] == row["outputs"] and receipt["end_time"]
    assert len({row["session_id"] for row in fetched.values()}) == 1
    report["hosted"] = {rid: fetched[rid]["app_path"] for rid in ids}
print(json.dumps(report, ensure_ascii=False, indent=2))
