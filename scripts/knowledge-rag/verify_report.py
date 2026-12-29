"""Verify a completed or intentionally partial offline publication against raw logs.

Data consistency and measured product defects have separate outcomes. No
WebView, production store or model request is needed to check a publication.
"""
import argparse
from collections import Counter, defaultdict
import csv
import hashlib
import json
from math import isclose, ceil
from pathlib import Path
import re
from statistics import mean, median

from run import read_rows


def verify(condition, where):
    if not condition:
        raise ValueError(f"Report mismatch at {where}")


def digest(data):
    return hashlib.sha256(data).hexdigest()


def index(rows, key):
    result = {}
    for row in rows:
        verify(row[key] not in result, "duplicate "+row[key])
        result[row[key]] = row
    return result


def rows_csv(path):
    with path.open(encoding="utf-8-sig", newline="") as f:
        yield from csv.DictReader(f)


def match(actual, expected, label):
    if expected is None:
        verify(actual in (None, ""), label)
    elif isinstance(expected, (float, int)):
        verify(actual not in (None, "") and isclose(float(actual), expected, rel_tol=1e-10, abs_tol=1e-10), label)
    else:
        verify(actual == expected, label)


def verify_aggregate(out, bundle):
    runs, cases, meta = bundle["runs"], bundle["cases"], bundle["meta"]
    diagnostics = {r["q"] for mode in ("previousProtocol","cpuDiagnostic")
                   for r in meta["tests"].get(mode, {}).get("records", [])}
    by_split = defaultdict(list)
    for row in runs:
        q = row["q"]
        split = cases[q]["split"]
        for tag in ["all", split] + (["fresh"] if split=="holdout" and q not in diagnostics else []):
            by_split[(row["phase"], tag, row["g"])].append(row)
    checked = set()
    for summary in rows_csv(out/"summary.csv"):
        key = (summary["phase"],summary["split"],summary["group"])
        verify(key not in checked and key in by_split, key)
        checked.add(key)
        records = by_split[key]
        ran = [r for r in records if r["status"]!="notRun"]
        passed = sum(r["m"].get("strictPass") == 1 for r in ran)
        success = sum(r["m"].get("success") == 1 for r in ran)
        den = len(ran) if meta["interim"] else len(records)
        for name, value in dict(planned=len(records), executed=len(ran), valid=success,
                                failed=len(ran)-success, notRun=len(records)-len(ran), passed=passed,
                                passRate=passed/den if den else None, denominator=den,
                                audited=sum(bool(r["audit"]) for r in ran),
                                confirmedFaults=sum(r["m"]["confirmedFault"] for r in ran),
                                afterAudit=sum(r["m"]["afterAudit"] for r in ran),
                                afterAuditRate=sum(r["m"]["afterAudit"] for r in ran)/den if den else None,
                                judged=sum(r["judge"] is not None for r in ran)).items():
            match(summary[name], value, (key, name))
        for field in ("recall@3", "precision@3", "rr@10", "ndcg@3", "returnedPrecision@sent",
                      "recall@sent", "points", "ruleCorrect", "answerRelevance", "contextRelevance"):
            samples = [r["m"][field] for r in ran if r["m"].get(field) is not None]
            match(summary[field+"_n"], len(samples), (key,field,"n"))
            match(summary[field], mean(samples) if samples else None, (key,field))
        for field in ("firstRetrievalMs","retrievalMs","elapsedMs","firstMs","judgeMs"):
            samples = sorted(r["m"][field] for r in ran if r["m"].get(field) is not None)
            match(summary[field+"_n"], len(samples), (key,field,"n"))
            match(summary[field+"_p50"], median(samples) if samples else None, (key,field,"p50"))
            match(summary[field+"_p95"], samples[ceil(len(samples)*.95)-1] if samples else None, (key,field,"p95"))
            match(summary[field+"_worst"], max(samples, default=None), (key,field,"worst"))
        counts = [r["m"] for r in ran if r["m"].get("supportedClaims") is not None]
        total = sum(item["claimCount"] for item in counts)
        match(summary["faithfulness_n"], total, (key, "claim denominator"))
        match(summary["faithfulness"], sum(item["supportedClaims"] for item in counts)/total if total else None,
              (key,"claim support"))
    verify(checked == set(by_split), "summary coverage")
    comparisons = 0
    for comp in rows_csv(out/"comparisons.csv"):
        qsets = []
        g1, g2, metric = comp["baseline"], comp["alternative"], comp["metric"]
        for g in (g1,g2):
            qsets.append({r["q"]:r["m"][metric] for r in by_split[(comp["phase"],comp["split"],g)]
                          if r["m"].get(metric) is not None and r["status"]!="notRun"})
        delta = {q:qsets[1][q]-qsets[0][q] for q in qsets[1].keys() & qsets[0].keys()}
        match(comp["n"], len(delta), (comp["phase"], comp["split"], g1,g2,metric))
        match(comp["meanChange"], mean(delta.values()), ("change",metric))
        sign = -1 if metric.endswith("Ms") or metric=="falseRetrieval" else 1
        for label, suffix, scale in (("improved","wins",sign),("regressed","losses",-sign)):
            ids = {q for q,d in delta.items() if d*scale>0}
            match(comp[suffix], len(ids), ("count",label,metric))
            verify(set(comp[label].split()) == ids, (label,metric))
        comparisons += 1
    slices = 0
    for part in rows_csv(out/"slices.csv"):
        def belongs(q):
            c = cases[q]
            return part["slice"] in ({"all", "kind."+c["kind"]} | {"format."+f for f in c["formats"]}
                                     | ({"crossLibrary"} if len(c["knowledgeBaseIds"])>1 else set())
                                     | ({"injection"} if any(bundle["docs"][key].get("adversarial")
                                                              for key in c["sourceDocumentIds"]) else set()))
        group = by_split[part["phase"],part["split"],part["group"]]
        segment = [r for r in group if belongs(r["q"])]
        match(part["planned"],len(segment),("slice",part["slice"]))
        match(part["passed"],sum(r["m"].get("strictPass")==1 for r in segment),("slice",part["slice"]))
        slices += 1
    return dict(summaries=len(checked), pairedRows=comparisons, sliceRows=slices)


def check(data, root, out, *, allow_partial=False, wire=None):
    html = (out/"report.html").read_text()
    match_obj = re.search(r'<script type="application/json" id="evidence">(.*?)</script>', html, re.S)
    verify(match_obj and "<" not in match_obj[1] and "&" not in match_obj[1], "embedded data escaping")
    bundle = json.loads(match_obj[1])
    meta, docs, cases = bundle["meta"], bundle["docs"], bundle["cases"]
    runs = index(bundle["runs"], "id")
    verify(meta == json.loads((out/"experiment.json").read_text()),"experiment.json")
    verify(meta["sourceSHA"] == digest((data/"freeze.json").read_bytes()),"manifest digest")
    verify(meta["hashes"] == json.loads((data/"freeze.json").read_text()),"manifest")
    for name, expected in meta["hashes"]["files"].items():
        path = (data/name).resolve()
        verify(path.is_relative_to(data.resolve()) and digest(path.read_bytes()) == expected, name)
    verify(cases == index(read_rows(data/"cases.jsonl"), "questionId"), "frozen questions")
    verify(set(docs) == set(index(read_rows(data/"manifest.jsonl"), "documentId")), "document IDs")
    expected = {f"{phase}.{meta['route']}.{q}.{group}.1" for phase in meta["phases"] for q,c in cases.items()
                if phase == "full" or not c["requiresPdf"] for group in meta["groups"]}
    verify(set(runs) == expected, "all planned question-group pairs")
    ids = json.loads((root/"ids.json").read_text())
    for phase in meta["phases"]:
        lock = json.loads((root/f"{phase}-inputs.json").read_text())
        verify(lock==meta["experiments"][phase] and lock["dataset"]==meta["sourceSHA"], (phase,"frozen profile"))
    doc_export = index(read_rows(out/"documents.jsonl"), "documentId")
    verify(doc_export == {d:{k:v for k,v in row.items() if k!="text"} for d,row in docs.items()}, "documents.jsonl")
    body = {}
    for doc, row in docs.items():
        src = (data/row["path"]).resolve()
        verify(src.is_relative_to(data.resolve()) and row["sha256"]==digest(src.read_bytes()), ("source",doc))
        if row["text"] is not None:
            verify((root/"parsed"/(doc+".txt")).read_text()==row["text"],("parsed",doc))
            body[doc] = row["text"].encode("utf-16-le")
    result = Counter()
    failures = Counter()
    serial = []
    requests = defaultdict(list)
    if wire is not None:
        for req in read_rows(wire):
            if "jobId" in req:
                requests[req["jobId"]].append(req)
            else:
                serial.append(req)
    raw_ids = set()
    for row in read_rows(root/"observations.jsonl"):
        tag = row["job"]["jobId"]
        if tag not in runs:
            continue
        verify(tag not in raw_ids,(tag,"repeated raw observation"))
        raw_ids.add(tag)
        target = runs[tag]
        if wire is not None:
            if "lane" in row:
                calls = requests[tag]
                verify(all(req["lane"]==row["lane"] and row["startedAtMs"]<=1000*req["at"]<=row["finishedAtMs"]
                           for req in calls),(tag,"per-lane capture"))
                result["parallelTurns"]+=1
            else:
                calls = [req for req in serial if row["startedAtMs"]<=1000*req["at"]<=row["finishedAtMs"]]
            verify(target["wire"] is not None and [c["sha256"] for c in calls]==target["wire"]["requestHashes"],
                   (tag,"ordered HTTP requests"))
            verify(target["m"]["concurrency"]==row.get("concurrency",1) and
                   target["m"]["lane"]==row.get("lane"),(tag,"worker identity"))
            if calls and target["g"] in "AE":
                if any(c.get("knowledgeTool") or c.get("knowledgePrompt") for c in calls):
                    failures["unexpectedKnowledgeExposure"]+=1
                    verify(not target["m"]["strictPass"],(tag,"unexpected exposure passed"))
        verify(target["q"]==row["job"]["questionId"] and target["g"]==row["job"]["group"],(tag,"job"))
        raw = row["result"]
        verify(target["status"]==raw.get("status","failed") and target["answer"]==raw.get("answer",""),(tag,"answer"))
        verify(target["answerSHA"]==digest(target["answer"].encode()),(tag,"answer digest"))
        match(target["m"].get("elapsedMs"),raw.get("elapsedMs"),(tag,"time"))
        verify(target["tools"]==raw.get("tools",[]),(tag,"stored tools"))
        q = cases[target["q"]]
        allowed = {ids["libraries"][k] for k in q["knowledgeBaseIds"]}
        seen = {}
        sent = 0
        for receipt, saved in zip(target["receipts"], raw.get("receipts",[]), strict=True):
            verify(receipt["effective"]==saved["effective"] and receipt["query"]==saved["query"],(tag,"parameters"))
            verify({lib["id"] for lib in receipt["libraries"]} == allowed,(tag,"library scope"))
            for h, source in zip(receipt["hits"],saved["hits"],strict=True):
                verify(source["knowledgeBaseId"] in allowed and ids["documents"][h["doc"]]==source["documentId"],
                       (tag,"candidate ownership"))
                text = bundle["texts"][h["text"]]
                verify(text==source["text"],(tag,"candidate text"))
                if h.get("startOffset") is not None and h.get("endOffset") is not None:
                    left,right = h["startOffset"]*2,h["endOffset"]*2
                    raw_text=body[h["doc"]]
                    verify(0<=left<right<=len(raw_text) and text==raw_text[left:right].decode("utf-16-le"),
                           (tag,"UTF-16 locator",h["doc"]))
                    result["candidateLocators"] += 1
                else:
                    result["withoutOffsets"] += 1
                if h.get("citation") is not None:
                    key = str(h["citation"])
                    address = (h["doc"],h["chunkIndex"])
                    verify(seen.setdefault(key,address)==address,(tag,"citation rebound",key))
                    ref = target["refs"][key]
                    verify(ref["doc"]==h["doc"] and bundle["texts"][ref["text"]]==text,(tag,"citation",key))
                    sent += 1
                result["candidateHits"] += 1
            result["retrievals"] += 1
        if target["g"] in "BCD":
            verify(set(seen)==set(target["refs"]),(tag,"new evidence"))
            match(target["verified"], sent if target["verified"] is not None else None,(tag,"rehydrated"))
        if target["g"]=="A":
            verify(not target["refs"],(tag,"unexpected evidence"))
        if target["g"]=="E":
            for key,ref in target["refs"].items():
                required=q["evidence"][int(key)-1]
                verify((ref["doc"],bundle["texts"][ref["text"]])==(required["documentId"],required["quote"]),
                       (tag,"oracle source"))
        elapsed=raw.get("elapsedMs")
        over=(raw.get("code")=="test.timeout" or (row.get("referenceSeconds") is not None and
               elapsed is not None and elapsed>1000*row["referenceSeconds"]))
        verify(target["m"]["overReference"]==int(over),(tag,"original time guard"))
        wall=row["finishedAtMs"]-row["startedAtMs"]
        expected_wall=wall if wall>=0 else None
        verify(target["m"]["wallElapsedMs"]==expected_wall,(tag,"UTC wall duration"))
        verify(target["m"]["wallOnTimePass"]==(int(bool(target["m"]["strictPass"]) and wall<=360000)
               if expected_wall is not None else None),(tag,"wall time pass"))
        if expected_wall is not None and wall>360000 and not over:
            result["additionalWallOverruns"]+=1
        verify(target["m"]["onTimePass"]==int(bool(target["m"]["strictPass"]) and not over),
               (tag,"delayed answer counted as on time"))
        if over:
            result["overReference"]+=1
        if target["wire"]:
            failures.update(target["wire"]["anomaly"])
            if target["wire"]["anomaly"]:
                verify(not target["m"]["strictPass"], (tag,"protocol error marked as pass"))
            result["modelRequests"] += target["wire"]["requests"]
        result["sentLocators"] += sent
        result["executed"] += 1
        result["valid"] += int(bool(target["m"]["success"]))
        result["rulePass"] += int(bool(target["m"]["strictPass"]))
    executed = {tag for tag,r in runs.items() if r["status"]!="notRun"}
    verify(result["executed"]==len(executed) and executed==raw_ids,"executed count")
    verify(allow_partial or executed==expected,"missing runs")
    from request_roles import reconcile
    roles={r["jobId"]:r["usage"] for r in read_rows(out/"request-roles.jsonl")}
    for entry in read_rows(root/"wire-checks.jsonl"):
        if entry["jobId"] in runs:
            key=entry["jobId"]
            reviewed=reconcile(entry,roles.get(key))
            verify(reviewed==runs[key]["wire"],(key,"wire record"))
            if "hostSteps" in reviewed:
                result["hostTraces"]+=1
                result["summaryCalls"]+=len(reviewed["summarySteps"])
            if reviewed["anomaly"]!=entry["anomaly"]:
                verify(reviewed["rawAnomaly"]==entry["anomaly"] and
                       set(entry["anomaly"])-set(reviewed["anomaly"])=={"toolRegistration"},
                       (key,"raw evidence lost"))
                for i,request in enumerate(entry["requestsDetail"]):
                    if not request["knowledgeTool"]:
                        step=roles[key][i]
                        verify(step["kind"]=="summary" and step["outcome"]=="completed"
                               and step["input"]==request["usage"]["prompt_tokens"]
                               and step["output"]==request["usage"]["completion_tokens"],
                               (key,i,"unverified summary"))
            result["traceRows"]+=1
    for grade in read_rows(root/"judge.jsonl"):
        tag = grade["jobId"]
        if tag not in runs:
            continue
        if "metrics" in grade:
            verify(grade["verdict"]==runs[tag]["judge"] and grade["facts"]==runs[tag]["facts"],(tag,"judge"))
            verify(all(runs[tag]["m"][k]==v for k,v in grade["metrics"].items()),(tag,"judge metrics"))
            result["judged"] += 1
            result["reused"] += int("reuse" in grade)
        else:
            result["judgeFailures"] += 1
    audit=index(read_rows(out/"source-audit.jsonl"),"id")
    verify(audit=={key:r["audit"] for key,r in runs.items() if r["audit"]},"audit export")
    for key in executed:
        row=runs[key]
        m=row["m"]
        found=audit.get(key)
        blocked=bool(found and found["finding"] in {"错引已核实","无据断言已核实"})
        verify(m["confirmedFault"]==int(blocked) and m["audited"]==int(found is not None),(key,"audit status"))
        verify(m["afterAudit"]==int(bool(m["strictPass"]) and not blocked),(key,"audit must only subtract"))
        if found:
            refs={k:[ref["doc"],digest(bundle["texts"][ref["text"]].encode())] for k,ref in row["refs"].items()}
            binding=digest(json.dumps([key,digest(row["answer"].encode()),refs],sort_keys=True).encode())
            verify(found["binding"]==binding and found["finding"] in row["flags"],(key,"audit binding"))
        result["afterAudit"]+=m["afterAudit"]
        result["confirmedFaults"]+=int(blocked)
    result["audited"]=len(audit)
    portable_ids = set()
    for row in read_rows(out/"scores.jsonl"):
        tag = row["id"]
        verify(tag not in portable_ids, ("duplicate JSONL score",tag))
        portable_ids.add(tag)
        for query in row["receipts"]:
            for h in query["hits"]:
                h["text"] = digest(h["text"].encode())
        for ref in row["refs"].values():
            ref["text"] = digest(ref["text"].encode())
        original = json.loads(json.dumps(runs[tag]))
        for query in original["receipts"]:
            for h in query["hits"]:
                h["text"] = digest(bundle["texts"][h["text"]].encode())
        for ref in original["refs"].values():
            ref["text"] = digest(bundle["texts"][ref["text"]].encode())
        verify(original==row,(tag,"portable scores"))
        result["scoreRows"] += 1
    csv_rows = index(rows_csv(out/"answers.csv"),"id")
    verify(set(csv_rows)==expected and result["scoreRows"]==len(expected),"CSV coverage")
    for tag,row in csv_rows.items():
        run = runs[tag]
        verify(row["state"]==run["status"] and row["flags"]==",".join(run["flags"]),(tag,"CSV classification"))
        for name,value in run["m"].items():
            verify((json.loads(row[name]) if row[name] else None)==value,(tag,"CSV",name))
    return dict(consistent=True, partial=executed!=expected, reportSHA256=digest(html.encode()),
                planned=len(expected), sources=len(docs), questions=len(cases), checkedFiles=len(meta["hashes"]["files"]),
                **result, recordedAnomalies=dict(failures), **verify_aggregate(out,bundle))


if __name__ == "__main__":
    p = argparse.ArgumentParser()
    p.add_argument("data",type=Path)
    p.add_argument("root",type=Path)
    p.add_argument("out",type=Path)
    p.add_argument("--allow-partial",action="store_true")
    p.add_argument("--wire",type=Path)
    args = p.parse_args()
    print(json.dumps(check(args.data,args.root,args.out,allow_partial=args.allow_partial,wire=args.wire),
                     ensure_ascii=False,indent=2))
