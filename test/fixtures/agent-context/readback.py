"""Reconcile the two live_agent_long_context tasks against their hosted LangSmith runs."""

import argparse
import json
import time
import urllib.error
import urllib.request
from decimal import Decimal
from pathlib import Path
from uuid import UUID


class NoRedirect(urllib.request.HTTPRedirectHandler):
    def redirect_request(self, req, fp, code, msg, headers, newurl):
        return None


def reader(path):
    config = {}
    for line in path.read_text(encoding="utf-8-sig").splitlines():
        key, sep, val = line.partition("=")
        if sep and key.strip().startswith("LANGSMITH_CODEX_"):
            config[key.strip()] = val.strip().strip("'\x22")
    endpoint = config["LANGSMITH_CODEX_ENDPOINT"].rstrip("/")
    hosts = ["api", "eu.api", "apac.api", "aws.api"]
    if endpoint not in {f"https://{host}.smith.langchain.com" for host in hosts}:
        raise ValueError("Unsupported LangSmith endpoint")
    headers = {"x-api-key": config["LANGSMITH_CODEX_API_KEY"]}
    if tenant := config.get("LANGSMITH_CODEX_WORKSPACE_ID"):
        headers["x-tenant-id"] = tenant
    client = urllib.request.build_opener(NoRedirect())

    def read(run):
        request = urllib.request.Request(f"{endpoint}/runs/{UUID(run)}", headers=headers)
        with client.open(request, timeout=15) as response:
            return json.load(response)

    return read


def reconcile(read, local):
    task = local["task"]
    expected = len(local["usage"]) + len(local["calls"])
    deadline = time.monotonic() + 100
    while time.monotonic() < deadline:
        try:
            root = read(task)
            ids = root.get("child_run_ids") or []
            if root.get("end_time") and len(ids) == expected:
                children = [read(run) for run in ids]
                if all(c.get("end_time") for c in children):
                    break
        except urllib.error.HTTPError as exc:
            if exc.code not in {404, 429, 502, 503, 504}:
                raise
        except (TimeoutError, urllib.error.URLError):
            pass
        time.sleep(2)
    else:
        raise RuntimeError(f"Incomplete hosted trace for {task}, expected {expected} children")

    assert root["id"] == task and root["status"] == "success"
    assert root["outputs"]["answer"] == local["answer"]
    for row in [root, *children]:
        metadata = row["extra"]["metadata"]
        assert metadata["runKind"] == "live-test" and metadata["thread_id"] == local["thread"]
        assert row["trace_id"] == task and row["status"] == "success"
    assert all(c["parent_run_id"] == task and c["inputs"] and c["outputs"] for c in children)
    tools = {c["inputs"]["tool_call_id"]: c for c in children if c["run_type"] == "tool"}
    assert set(tools) == {c["id"] for c in local["calls"]}
    for call in local["calls"]:
        assert tools[call["id"]]["name"] == call["name"]
    leaves = {c["extra"]["metadata"]["step"]: c for c in children if c["run_type"] == "llm"}
    assert len(leaves) == len(local["usage"])
    steps = []
    for step, summary, outcome, inputs, outputs in local["usage"]:
        row = leaves[step]
        usage = row["outputs"]["usage_metadata"]
        assert outcome == "completed" and usage["input_tokens"] == inputs and usage["output_tokens"] == outputs
        assert (row["name"] == "context_summary") == summary
        if local["turn"] == 2 and not summary:
            assert root["inputs"]["question"] in json.dumps(row["inputs"], ensure_ascii=False)
        steps.append({"step": step, "id": row["id"], "summary": summary, "input": inputs, "output": outputs,
                      "cache": usage.get("input_token_details"), "hostedCostUsd": row.get("total_cost")})
    if local["turn"] == 2:
        pages = [json.loads(tools[c["id"]]["outputs"]["output"]) for c in local["calls"]]
        assert len(pages) == 2 and pages[0]["offset"] == 0 and pages[1]["offset"] == pages[0]["next"]
        assert "field=item_date" not in pages[0]["text"] and "field=item_date reason=EMPTY" in pages[1]["text"]
    costs = [s["hostedCostUsd"] for s in steps]
    path = root.get("app_path")
    return {"task": task, "thread": local["thread"], "turn": local["turn"], "answer": local["answer"],
            "elapsedMs": local["elapsedMs"], "tracePath": path, "projectId": root["session_id"],
            "expectedRuns": 1 + expected, "readRuns": 1 + len(children), "modelCalls": steps,
            "tools": [{"name": c["name"], "call": c["id"], "run": tools[c["id"]]["id"]} for c in local["calls"]],
            "hostedCostUsd": str(sum(Decimal(str(c)) for c in costs)) if all(c is not None for c in costs) else None}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("environment", type=Path)
    parser.add_argument("host_log", type=Path)
    args = parser.parse_args()
    lines = args.host_log.read_text(encoding="utf-8-sig").splitlines()
    rows = [json.loads(line.split("T09_RESULT ", 1)[1]) for line in lines if "T09_RESULT " in line]
    assert [r["turn"] for r in rows] == [1, 2] and rows[0]["thread"] == rows[1]["thread"]
    read = reader(args.environment)
    print(json.dumps([reconcile(read, row) for row in rows], ensure_ascii=False, indent=2))


if __name__ == "__main__":
    main()
