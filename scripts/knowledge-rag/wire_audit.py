"""Compare host receipts with the downstream model HTTP trace, one turn at a time."""
import argparse
import json
from collections import Counter
from pathlib import Path

from run import read_rows


def inspect(obs, wire, ids):
    job, result = obs["job"], obs["result"]
    group = job["group"]
    selected = group in "BCD"
    agent = job["path"] == "agent"
    start, end = obs.get("startedAtMs"), obs.get("finishedAtMs")
    if not start or not end:
        return None
    # Parallel lanes tag the loopback URL. Never mix simultaneous calls by
    # wall time. Legacy single-slot observations have no lane and no tag.
    calls = [r for r in wire if start <= r["at"] * 1000 <= end
             and r.get("lane") == obs.get("lane")
             and (r.get("jobId") == job["jobId"] if "lane" in obs else "jobId" not in r)]
    receipts = result.get("receipts", [])
    anomalies = []
    if not calls:
        anomalies.append("noHttpRequest")
    if calls and any(r.get("http") != 200 for r in calls):
        anomalies.append("httpFailure")
    if calls and any(r.get("knowledgeTool") != (selected and agent) for r in calls):
        anomalies.append("toolExposure" if not selected else "toolRegistration")
    if calls and calls[0]["knowledgePrompt"] != selected:
        anomalies.append("promptScope")
    if selected and not receipts:
        anomalies.append("missingReceipt")
    if not selected and receipts:
        anomalies.append("unrequestedRetrieval")
    if group == "A" and any(c["evidence"] for c in calls):
        anomalies.append("unrequestedEvidence")
    for receipt in receipts:
        expected = (set(ids["libraries"].values()) if job.get("all")
                    else {ids["libraries"][k] for k in job["knowledgeBaseIds"]})
        if expected != {b["id"] for b in receipt["libraries"]}:
            anomalies.append("changedScope")
        if any(h["knowledgeBaseId"] not in expected for h in receipt["hits"]):
            anomalies.append("crossLibrary")
        for field, value in (job["options"] or {}).items():
            if receipt["effective"].get(field) != value:
                anomalies.append("configuration:" + field)
    if receipts and calls:
        expected = {str(h["citation"]) for h in receipts[0]["hits"] if "citation" in h}
        if expected != set(calls[0]["evidence"]):
            anomalies.append("promptRefs")
    def total(group, key):
        values = [r.get(group, {}).get(key) for r in calls]
        return sum(values) if values and all(v is not None for v in values) else None

    return dict(jobId=job["jobId"], requests=len(calls), anomaly=sorted(set(anomalies)),
                requestHashes=[c["sha256"] for c in calls],
                requestsDetail=[{k:c.get(k) for k in ("http","finish","firstMs","elapsedMs",
                                  "knowledgePrompt","knowledgeTool","evidence","modelCalls","usage")}
                                for c in calls],
                supplementary=sum(not t["preflight"] and t["name"] == "knowledge_search"
                                  for t in result.get("tools", [])),
                httpBytes=sum(r["bytes"] for r in calls), modelMs=sum(r["elapsedMs"] for r in calls) if calls else None,
                cacheTokens=total("timings", "cache_n"), promptMs=total("timings", "prompt_ms"),
                decodeMs=total("timings", "predicted_ms"), billedInput=total("usage", "prompt_tokens"),
                billedOutput=total("usage", "completion_tokens"),
                extraRequests=max(len(calls) - 1, 0) if calls else None,
                tool=bool(calls and calls[0]["knowledgeTool"]), prompt=bool(calls and calls[0]["knowledgePrompt"]),
                references=calls[0]["evidence"] if calls else None)


def main():
    p = argparse.ArgumentParser()
    p.add_argument("root", type=Path)
    p.add_argument("wire", type=Path)
    args = p.parse_args()
    ids = json.loads((args.root / "ids.json").read_text())
    requests = list(read_rows(args.wire))
    rows = []
    for row in read_rows(args.root / "observations.jsonl"):
        if row["job"]["path"] == "retrieval":
            continue
        r = inspect(row, requests, ids)
        if r:
            rows.append(r)
    with (args.root / "wire-checks.jsonl").open("w", encoding="utf8") as out:
        for row in rows:
            print(json.dumps(row, ensure_ascii=False), file=out)
    print("turns", len(rows), "requests", sum(r["requests"] for r in rows),
          "anomalies", dict(Counter(f for r in rows for f in r["anomaly"])))


if __name__ == "__main__":
    main()
