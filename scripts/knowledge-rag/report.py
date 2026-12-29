"""Build a self-contained, filterable report, plus separate evidence for recomputation."""
import argparse
import csv
import hashlib
import json
from collections import Counter, defaultdict
from datetime import datetime, timezone
from pathlib import Path

from aggregate import export_tables
from run import read_rows
from score import load_scored, summarize
from request_roles import reconcile, usage_index
from spot_checks import apply_audit

HERE = Path(__file__).resolve().parent
GROUPS = {"A": "不选库", "B": "纯向量", "C": "混合检索", "D": "混合 + 重排", "E": "标准证据"}


def read(path, default=None):
    return json.loads(path.read_text(encoding="utf-8-sig")) if path.exists() else default


def dump(obj):
    return json.dumps(obj, ensure_ascii=False, allow_nan=False, separators=(",", ":"))


def export_jsonl(path, rows):
    with path.open("w", encoding="utf8") as out:
        for row in rows:
            print(dump(row), file=out)


def tool_counts(wire, result):
    """Separate model proposals, including invalid calls, from stored receipts."""
    names = {"read", "read_file"}
    calls = [action for req in wire.get("requestsDetail", []) for action in req.get("modelCalls") or []]
    reads = [action for action in result.get("tools", []) if action.get("name") in names]
    hashes = wire.get("requestHashes", [])
    return dict(sameBody=len(hashes)-len(set(hashes)), modelReads=sum(t.get("name") in names for t in calls),
                readReceipts=len(reads), completedReads=sum(t["status"]=="completed" for t in reads),
                failedReads=sum(t["status"]=="failed" for t in reads),
                modelSearches=sum(t.get("name")=="knowledge_search" for t in calls))


def classify(case, metrics, evidence_used, wire, status):
    issues = []
    if status == "notRun":
        return ["未运行"]
    if not metrics.get("success"):
        return ["执行失败"]
    if wire is None:
        issues.append("链路缺证")
    elif wire["anomaly"]:
        issues.append("请求异常")
    if metrics.get("invalid"):
        issues.append("无效编号")
    if case["expectedAction"] == "abstain" and not metrics.get("abstain"):
        issues.append("未正确拒答")
    elif case["expectedAction"] == "clarify" and not metrics.get("clarify"):
        issues.append("未澄清")
    if metrics.get("interactiveQuestion") and case["expectedAction"] != "clarify":
        issues.append("多余追问")
    if evidence_used and case["evidence"] and metrics.get("recall@sent", 1) < 1:
        issues.append("漏检")
    if metrics.get("forbiddenHits"):
        issues.append("触发禁答项")
    if case["expectedAction"] == "answer" and metrics.get("points", 1) < 1:
        issues.append("缺少要点")
    if metrics.get("citationCoverage") is not None and metrics["citationCoverage"] < 1 and not (
            metrics.get("interactiveQuestion") and metrics.get("clarify") and not metrics["citations"]):
        issues.append("引文未覆盖")
    if metrics.get("faithfulness") is not None and metrics["faithfulness"] < 1:
        issues.append("裁判存疑")
    if metrics.get("reviewFlags"):
        issues.append("裁判待复核")
    return issues


def document_records(data, root):
    imports = defaultdict(list)
    for row in read_rows(root / "ingest.jsonl"):
        imports[row["source"]].append(row)
    index = {d["source"]: d for d in read_rows(root / "reconciliation.jsonl")}
    docs = {}
    for d in read_rows(data / "manifest.jsonl"):
        key = d["documentId"]
        history = imports.get(key, [])
        recent = history[-1] if history else {}
        doc = recent.get("doc", {})
        stage = recent.get("traces", [{}])[0] if recent.get("traces") else {}
        ix = index.get(key, {})
        content = root / "parsed" / (key + ".txt")
        passages = ix.get("anchors", [])
        docs[key] = dict(d, status=recent.get("status", "notRun"), engine=doc.get("engine"),
                         revision=doc.get("updatedAt"), chunks=doc.get("chunkCount"), points=ix.get("points"),
                         anchorCount=len(passages), parsedCount=sum(a["parsed"] for a in passages),
                         pointCount=sum(bool(a["pointIds"]) for a in passages), cosine=ix.get("minCosine"),
                         error=doc.get("errorMessage") or recent.get("error", {}).get("message"),
                         attempts=stage.get("attempt"), ms=stage.get("durationMs"),
                         stages=[{"stage": s["stage"], "ms": s["durationMs"], "status": s["status"]}
                                 for s in stage.get("spans", [])],
                         failures=[r.get("error", {}).get("code") or r.get("doc", {}).get("errorCode")
                                   for r in history if r["status"] == "failed"],
                         text=content.read_text() if content.is_file() else None)
    return docs


def resource_summary(root):
    samples = list(read_rows(root / "resources.jsonl"))
    series = defaultdict(list)
    previous = {}
    for item in samples:
        by_owner = defaultdict(lambda: [0, 0, 0, 0, 0])
        for pid, (owner, birth, cpu, threads, fds, rss, private) in item["processes"].items():
            k = (pid, birth)
            then, total = previous.get(k, (item["at"], cpu))
            pct = 100 * max(0, cpu - total) / (item["at"] - then) if item["at"] > then else 0
            previous[k] = (item["at"], cpu)
            by_owner[owner] = [a + b for a, b in zip(by_owner[owner], (pct, threads, fds, rss, private))]
        for key, values in by_owner.items():
            series[key].append(values)
    return {k: dict(samples=len(v), cpu=round(max(x[0] for x in v), 1), threads=max(x[1] for x in v),
                    fds=max(x[2] for x in v), rss=round(max(x[3] for x in v) / 2**20, 1),
                    private=round(max(x[4] for x in v) / 2**20, 1)) for k, v in series.items()}


def guard_result(row):
    budget=row.get("referenceSeconds")
    elapsed=row["result"].get("elapsedMs")
    if row["result"].get("code")=="test.timeout":
        return True
    return bool(budget is not None and elapsed is not None and elapsed > 1000*budget)


def elapsed_wall(row):
    """The host monotonic timer covers generation. The UTC span also includes setup and persisted readback."""
    start,end=row.get("startedAtMs"),row.get("finishedAtMs")
    if start is None or end is None or end<start:
        return None
    return end-start


def throughput(observations, phases, path, running=None):
    grouped = defaultdict(list)
    for r in observations:
        tag = r["job"]["jobId"].split(".")[0]
        if tag in phases and r["job"]["path"]==path:
            width = r.get("concurrency",1)
            grouped[tag,width].append((r.get("dispatched",r["startedAtMs"]/1000),
                                       r.get("workerReturned",r["finishedAtMs"]/1000),
                                       r["metrics"]["success"], r["result"].get("code")=="test.timeout",
                                       guard_result(r), r.get("observationSeconds")))
    output=[]
    for (tag, width), rows in grouped.items():
        start = min(row[0] for row in rows)
        end = max(row[1] for row in rows)
        if running and (tag,width)==running[:2]:
            end=max(end,running[2])
        elapsed = end-start
        successes = sum(row[2] for row in rows)
        output.append(dict(phase=tag,slots=width,observed=len(rows),valid=successes,first=start,last=end,
                           timeouts=sum(row[3] for row in rows),overReference=sum(row[4] for row in rows),
                           onTime=sum(row[2] and not row[4] for row in rows),
                           observationSeconds=sorted({row[5] for row in rows if row[5] is not None}),
                           wallMs=round(1000*elapsed),
                           perMinute=60*len(rows)/elapsed if elapsed>0 else None,
                           validPerMinute=60*successes/elapsed if elapsed>0 else None))
    return output


def independent_reviews(out, phases, inputs):
    result=[]
    for phase in phases:
        review=read(out/"evidence"/("retrieval-"+phase)/"review.json")
        if review is None:
            continue
        settings=inputs[phase]
        if (review["phase"]!=phase or review["profile"]!=settings["profile"]
                or review["dataset"]!=settings["dataset"] or review["host"]!=settings["host"]
                or review["executed"]!=review["planned"]
                or len(settings["questions"])*3!=review["planned"]):
            raise ValueError("Retrieval review differs from frozen campaign")
        result.append(review)
    return result


def rate_probes(directory):
    # The load profile changes across probes. Keep their token counts and
    # completed denominators separate from production-shaped Agent turns.
    files = {"rate-gen.jsonl": "显卡 · 独立缓存", "rate-judge.jsonl": "CPU · 独立缓存",
             "rate-gen-shared.jsonl": "显卡 · 共享缓存", "rate-gen-long.jsonl": "显卡 · 长输入"}
    runs=[]
    for filename,label in files.items():
        for r in read_rows(directory / filename, growing=True):
            if not r["warm"]:
                samples = [s for s in r["samples"] if "generated" in s]
                prompt = sum(s["full"] for s in samples)
                tokens = sum(s["generated"] for s in samples)
                runs.append(dict(r,scenario=label,inputTokens=prompt,outputTokens=tokens,
                                 averageInput=round(prompt/len(samples)) if samples else None))
    return runs


def native_summary(directory):
    # Only the test-owned native inferencers are sampled here. Layer GPU/CPU
    # benchmark rates separately from per-turn latency, which includes retries.
    stats = {}
    for kind in ("gen", "judge"):
        previous = {}
        rates = []
        count = handles = resident = private = 0
        for row in read_rows(directory / f"{kind}-samples.jsonl", growing=True):
            pid, at, cpu = row["pid"], row["at"], row["cpuSeconds"]
            if pid in previous:
                earlier, consumed = previous[pid]
                if at > earlier and cpu >= consumed:
                    rates.append(100 * (cpu-consumed) / (at-earlier))
            previous[pid] = (at, cpu)
            count += 1
            handles = max(handles, row["handles"])
            resident = max(resident, row["workingSet"])
            private = max(private, row["privateCommit"])
        if count:
            stats[kind] = dict(samples=count, processes=len(previous), handles=handles,
                               workingSet=round(resident/2**20, 1), privateCommit=round(private/2**20, 1),
                               peakCpu=round(max(rates), 1) if rates else None)
    return stats


def checked_repeats(evidence_dir,phases,rows,experiments):
    """A separate recovery cohort cannot borrow an output, change the plan or repair the primary denominator."""
    repeats=[]
    for stage in phases:
        for source_path in sorted((evidence_dir/"evidence").glob("repeat-"+stage+"-*/outcomes.json")):
            repeat=read(source_path)
            path=source_path.parent
            spec=read(path/"retry-inputs.json",{})
            n=repeat["attempt"]
            if (type(n) is not int or n<2 or path.name!=f"repeat-{stage}-{n}" or repeat["phase"]!=stage
                    or spec.get("phase")!=stage or spec.get("attempt")!=n or spec.get("settings")!=experiments[stage]):
                raise ValueError("Retry does not use the primary profile")
            planned={key for key,r in rows.items() if key.startswith(stage+".agent.") and not r["metrics"]["success"]}
            retry_rows=list(read_rows(path/"observations.jsonl"))
            seen={r["job"]["jobId"]:r for r in retry_rows}
            if (not planned or len(planned)!=len(repeat["records"]) or len(retry_rows)!=len(seen)
                    or {r["id"] for r in repeat["records"]}!=planned or {r["check"] for r in repeat["records"]}!=set(seen)
                    or set(seen)!=set(spec["targets"])):
                raise ValueError("Incomplete or repeated failure coverage")
            for change in repeat["records"]:
                key=change["check"]
                tag=change["id"]
                trial=seen[key]
                result=trial["result"]
                job=dict(rows[tag]["job"],jobId=key)
                ok=int(result.get("status") in ("completed","clarification") and bool((result.get("answer") or "").strip()))
                if (key!="check."+tag.split(".",1)[1].rsplit(".",1)[0]+"."+str(n)
                        or spec["targets"][key]!=[tag,job,change["reason"]] or trial["job"]!=job
                        or result.get("status","failed")!=change["status"] or result.get("code")!=change["code"]
                        or result.get("answer","")!=change["output"] or result.get("elapsedMs")!=change["elapsedMs"]
                        or ok!=change["success"] or guard_result(trial)!=change["overReference"]):
                    raise ValueError("Repeat differs from its source record")
            repeats.append(repeat)
    return repeats


def build(data, root, out, phases, path, evidence_dir, *, interim=False, storage=None):
    uid = read(root / "ids.json")
    source = {v: k for k, v in uid["documents"].items()}
    libs = {r["knowledgeBaseId"]: r["name"] for r in read(data / "libraries.json")}
    cases = {q["questionId"]: q for q in read_rows(data / "cases.jsonl")}
    # Preserve scheduler metadata separately from the frozen scoring functions.
    observed_jobs = {r["job"]["jobId"]:{key:r[key] for key in (
        "lane","concurrency","dispatched","workerReturned","startedAtMs","finishedAtMs",
        "referenceSeconds","observationSeconds") if key in r}
        for r in read_rows(root/"observations.jsonl")}
    observations = list(load_scored(data, root))
    for item in observations:
        item.update(observed_jobs[item["job"]["jobId"]])
    usage=usage_index(storage or root,observations,phases)
    wire = {r["jobId"]: reconcile(r,usage.get(r["jobId"])) for r in read_rows(root / "wire-checks.jsonl")}
    rows = {r["job"]["jobId"]: r for r in observations}
    judge_events = defaultdict(list)
    for record in read_rows(root / "judge.jsonl"):
        if record["jobId"].split(".")[0] in phases:
            judge_events[record["jobId"]].append(record)
    documents = document_records(data, root)
    texts, idx = [], {}

    def store(text):
        if text not in idx:
            idx[text] = len(texts)
            texts.append(text)
        return idx[text]

    runs = []
    for phase in phases:
        for qid, case in cases.items():
            if phase != "full" and case["requiresPdf"]:
                continue
            for group in GROUPS:
                tag = f"{phase}.{path}.{qid}.{group}.1"
                row = rows.get(tag, {})
                result = row.get("result", {})
                t = wire.get(tag)
                metrics = dict(row.get("metrics", {}))
                if row:
                    metrics["concurrency"] = row.get("concurrency",1)
                    metrics["lane"] = row.get("lane")
                    metrics["overReference"]=int(guard_result(row))
                    metrics["observationSeconds"]=row.get("observationSeconds")
                    metrics["wallElapsedMs"]=elapsed_wall(row)
                    metrics["dispatchWallMs"]=(round((row["workerReturned"]-row["dispatched"])*1000)
                        if "workerReturned" in row and "dispatched" in row and row["workerReturned"]>=row["dispatched"]
                        else None)
                if t:
                    metrics.update(tool_counts(t, result))
                    if "hostSteps" in t:
                        metrics["summaryCalls"]=len(t["summarySteps"])
                        metrics["hostFailedCalls"]=sum(s["outcome"]=="failed" for s in t["hostSteps"])
                        metrics["agentCalls"]=len(t["hostSteps"])-metrics["summaryCalls"]
                    metrics.update({k: t[k] for k in ["modelMs", "promptMs", "decodeMs", "requests", "extraRequests",
                                    "supplementary", "cacheTokens", "billedInput", "billedOutput"]})
                receipts = []
                for r in result.get("receipts", []):
                    items = []
                    for hit in r["hits"]:
                        item = {k: v for k, v in hit.items() if k not in
                                ("documentName", "knowledgeBaseId", "documentId", "text")}
                        item.update(doc=source[hit["documentId"]], text=store(hit["text"]))
                        items.append(item)
                    receipts.append(dict(query=r["query"], effective=r["effective"], libraries=r["libraries"],
                                         hits=items, warnings=r.get("warnings", []),
                                         timings=[r["embeddingMs"], r["searchMs"], r["rerankMs"], r["elapsedMs"]]))
                if receipts:
                    metrics.update(firstRetrievalMs=receipts[0]["timings"][3],
                                   additionalRetrievalMs=sum(r["timings"][3] for r in receipts[1:]),
                                   uniqueSent=len(row.get("passages", {})))
                    required = {v["group"] for v in case["evidence"]}
                    if required:
                        seen = set().union(*(v["groups"] for v in row.get("passages", {}).values()))
                        metrics["recall@union"] = len(seen & required)/len(required)
                    else:
                        metrics["falseRetrievalAny"] = int(metrics["uniqueSent"] > 0)
                attempts = [x for x in judge_events.get(tag, []) if "reuse" not in x]
                if attempts:
                    metrics.update(judgeMs=sum(v["ms"] for v in attempts), judgeCalls=len(attempts),
                                   judgeErrors=sum("error" in v for v in attempts))
                    for key, column in [("prompt_tokens", "judgeTotalInput"), ("completion_tokens", "judgeTotalOutput")]:
                        billed = [v["usage"][key] for v in attempts if key in v.get("usage", {})]
                        metrics[column] = sum(billed) if billed else None
                status = result.get("status", "failed" if row else "notRun")
                problems = classify(case, metrics, group in "BCD", t, status)
                judge = row.get("judge", {})
                final = metrics.get("endToEnd") == 1 and not (
                    set(problems) & {"链路缺证", "请求异常", "无效编号", "多余追问", "执行失败"})
                metrics["strictPass"] = int(final) if row else None
                metrics["onTimePass"] = int(final and not guard_result(row)) if row else None
                wall=metrics.get("wallElapsedMs")
                metrics["wallOnTimePass"] = int(final and wall<=360_000) if wall is not None else None
                runs.append(dict(id=tag, q=qid, g=group, phase=phase, m=metrics, flags=problems,
                                 answerSHA=hashlib.sha256((result.get("answer") or "").encode()).hexdigest(),
                                 status=status, answer=result.get("answer", ""), code=result.get("code"),
                                 error=result.get("error"), tools=result.get("tools", []),
                                 verified=result.get("verifiedLocators"), receipts=receipts, wire=t,
                                 judge=judge.get("verdict"), facts=judge.get("facts"), reused=judge.get("reuse"),
                                 judgeLog=[{k:v.get(k) for k in ("hash","ms","usage","model","error","reuse")}
                                           for v in judge_events.get(tag, [])],
                                 refs={str(k): {"doc": v["source"], "text": store(v["text"]),
                                       "groups": list(v["groups"])} for k, v in row.get("passages", {}).items()}))
    apply_audit(evidence_dir/"evidence/source-audit.jsonl", runs, texts, phases)
    counts = Counter(r["id"] for r in runs)
    if not all(n == 1 for n in counts.values()):
        raise ValueError("Repeated run IDs")
    other = [r for r in observations if r["job"]["jobId"] not in counts]
    studies = summarize(other)
    tests = read(root / "evidence.json", {})
    experiments={k:read(root/(k+"-inputs.json")) for k in phases}
    live = read((storage or root)/"parallel-state.json",{}) if interim else {}
    running = (live["phase"],live["slots"],datetime.now(timezone.utc).timestamp()) if live.get("active") else None
    repeats=checked_repeats(evidence_dir,phases,rows,experiments)
    meta = dict(timestamp=datetime.now(timezone.utc).isoformat(timespec="seconds"),repeats=repeats,
                platform=("WSL 22.04 + Windows · Iris Xe Vulkan" if tests.get("transport")=="vulkan"
                          else "WSL Ubuntu 22.04 · CPU"), route=path, interim=interim,
                experiments=experiments,
                reviews=independent_reviews(evidence_dir,phases,experiments),
                groups=GROUPS, phases=phases, corpus=read(data / "distribution.json"),
                hashes=read(data / "freeze.json"), tests=tests,
                libraries=libs, sourceSHA=hashlib.sha256((data / "freeze.json").read_bytes()).hexdigest(),
                protocol=read(root / "judge-protocol.json"),
                ingest=list(read_rows(root / "stages.jsonl")), resources=resource_summary(root),
                native=native_summary(evidence_dir / "hardware") if tests.get("transport")=="vulkan" else {},
                throughput=throughput(observations,phases,path,running),
                probes=rate_probes(evidence_dir/"hardware"),
                boundaries=list(read_rows(root / "boundaries.jsonl")),
                fixture=list(read_rows(root / "protocol-checks.jsonl")),
                performance=[read(evidence_dir / "ui" / f"perf-{mode}.json", {}).get("summary")
                             for mode in ("baseline", "updated")],
                feedback=read(root / "feedback.json", []), studies=studies,
                feedbackId=hashlib.sha256(dump([uid["libraries"], path]).encode()).hexdigest(),
                judgeAttempts=sum("reuse" not in v for trials in judge_events.values() for v in trials),
                judgeFailures=sum("error" in v for trials in judge_events.values() for v in trials))
    bundle = dict(meta=meta, cases=cases, docs=documents, runs=runs, texts=texts)
    out.mkdir(parents=True, exist_ok=True)
    export_jsonl(out / "request-roles.jsonl", (dict(jobId=key,usage=value) for key,value in usage.items()))
    if not interim:
        export_jsonl(out / "source-audit.jsonl", (r["audit"] for r in runs if r["audit"]))
        export_tables(bundle, out)
    # Each reference is resolved to its own original passage in the portable JSONL.
    export_jsonl(out / "scores.jsonl", ({**r, "receipts": [
        {**receipt, "hits": [{**h, "text": texts[h["text"]]} for h in receipt["hits"]]}
        for receipt in r["receipts"]], "refs": {k: {**v, "text": texts[v["text"]]} for k, v in r["refs"].items()}}
        for r in runs))
    export_jsonl(out / "documents.jsonl", ({k: v for k, v in d.items() if k != "text"} for d in documents.values()))
    (out / "experiment.json").write_text(dump(meta), encoding="utf8")
    with (out / "answers.csv").open("w", encoding="utf-8-sig", newline="") as stream:
        fields = sorted(set().union(*(r["m"].keys() for r in runs)))
        writer = csv.writer(stream)
        writer.writerow(["id", "phase", "question", "group", "split", "kind", "formats", "state", "flags", *fields])
        for r in runs:
            c = cases[r["q"]]
            writer.writerow([r["id"], r["phase"], r["q"], r["g"], c["split"], c["kind"], ",".join(c["formats"]),
                             r["status"], ",".join(r["flags"]),
                             *(dump(r["m"][key]) if key in r["m"] and r["m"][key] is not None else "" for key in fields)])
    template = (HERE / "report.html").read_text(encoding="utf8")
    encoded = dump(bundle).replace("&", "\\u0026").replace("<", "\\u003c").replace(">", "\\u003e")
    html = template.replace("/*RAG_STYLE*/", (HERE / "report.css").read_text(encoding="utf8"))
    html = html.replace("/*RAG_SCRIPT*/", (HERE / "report.js").read_text(encoding="utf8"))
    html = html.replace("__BUNDLE__", encoded)
    (out / "report.html").write_text(html, encoding="utf8")
    print("cases", len(cases), "planned", len(runs), "executed", sum(r["status"] != "notRun" for r in runs),
          "html bytes", len(html.encode()), "sha256", hashlib.sha256(html.encode()).hexdigest())


if __name__ == "__main__":
    p = argparse.ArgumentParser()
    p.add_argument("data", type=Path)
    p.add_argument("root", type=Path)
    p.add_argument("out", type=Path)
    p.add_argument("--phases", nargs="+", default=["nonpdf", "full"])
    p.add_argument("--route", default="agent")
    p.add_argument("--evidence-dir", type=Path)
    opt = p.parse_args()
    build(opt.data, opt.root, opt.out, opt.phases, opt.route, opt.evidence_dir or opt.data.parent)
