"""Aggregate the portable records. Never pool different corpus phases."""
import csv
import math
from statistics import mean, median

K = (1, 3, 5, 10)
METRICS = (
    *(f"{name}@{k}" for k in (*K, "sent")
      for name in ("recall", "precision", "returnedPrecision", "rr", "ndcg", "completeEvidence")),
    "actualK", "uniqueSent", "recall@union", "falseRetrieval", "falseRetrievalAny", "contextRelevance", "answerRelevance", "ruleCorrect",
    "points", "conciseness", "exactMatch", "validCitations", "citationCoverage", "citedRelevant",
    "abstain", "clarify", "bleu", "rougeL", "interactiveQuestion","onTimePass","wallOnTimePass","overReference",
)
TIMES = ("firstRetrievalMs", "additionalRetrievalMs", "embeddingMs", "searchMs", "rerankMs", "retrievalMs", "firstMs", "postRetrievalMs",
         "promptMs", "decodeMs", "modelMs", "elapsedMs", "wallElapsedMs", "dispatchWallMs", "judgeMs")
TOTALS = ("requests", "extraRequests", "sameBody", "modelSearches", "supplementary", "modelReads",
          "readReceipts", "completedReads", "failedReads", "billedInput", "billedOutput",
          "judgeInputTokens", "judgeOutputTokens", "judgeTotalInput", "judgeTotalOutput", "judgeCalls", "judgeErrors")
CLAIMS = {
    "faithfulness": ("supportedClaims", "claimCount"),
    "citationSupport": ("coveredClaims", "attributedClaims"),
    "claimCitationCoverage": ("coveredClaims", "claimCount"),
}
PAIRED = ("strictPass", "precision@1", "recall@3", "recall@sent", "returnedPrecision@sent",
          "rr@10", "ndcg@3", "contextRelevance", "ruleCorrect", "points", "citationCoverage",
          "falseRetrieval", "firstRetrievalMs", "retrievalMs", "elapsedMs")
SMALLER = {"falseRetrieval", "firstRetrievalMs", "retrievalMs", "elapsedMs"}


def values(rows, key):
    return [r["m"][key] for r in rows if isinstance(r["m"].get(key), (int, float))
            and math.isfinite(r["m"][key])]


def divide(part, total):
    return part/total if total else None


def group_stats(planned, interim):
    executed = [r for r in planned if r["status"] != "notRun"]
    passed = sum(values(executed, "strictPass"))
    valid = sum(values(executed, "success"))
    denominator = len(executed) if interim else len(planned)
    output = dict(planned=len(planned), executed=len(executed), valid=valid, failed=len(executed)-valid,
                  notRun=len(planned)-len(executed), passed=passed, denominator=denominator,
                  passRate=divide(passed, denominator), validPassRate=divide(passed, valid),
                  audited=sum(values(executed, "audited")),confirmedFaults=sum(values(executed,"confirmedFault")),
                  afterAudit=sum(values(executed, "afterAudit")),
                  afterAuditRate=divide(sum(values(executed, "afterAudit")),denominator),
                  judged=sum(r["judge"] is not None for r in executed),
                  reused=sum(bool(r["reused"]) for r in executed),
                  unjudged=sum(bool(r["m"].get("success")) and r["judge"] is None for r in executed),
                  requestIssues=sum(bool(r["wire"] and r["wire"]["anomaly"]) for r in executed),
                  missingTrace=sum(not r["wire"] for r in executed))
    for key in METRICS:
        sample = values(executed, key)
        output[key] = mean(sample) if sample else None
        output[key+"_n"] = len(sample)
    for metric, (num, den) in CLAIMS.items():
        pairs = [(r["m"][num], r["m"][den]) for r in executed
                 if r["m"].get(num) is not None and (r["m"].get(den) or 0) > 0]
        numerator = sum(pair[0] for pair in pairs)
        total = sum(pair[1] for pair in pairs)
        output[metric] = divide(numerator, total)
        output[metric+"_num"] = numerator if total else None
        output[metric+"_n"] = total
    for key in TIMES:
        series = sorted(values(executed, key)) if key != "rerankMs" or planned[0]["g"] == "D" else []
        output[key+"_n"] = len(series)
        output[key+"_p50"] = median(series) if series else None
        output[key+"_p95"] = series[math.ceil(.95*len(series))-1] if series else None
        output[key+"_worst"] = series[-1] if series else None
    for key in TOTALS:
        series = values(executed, key)
        output[key+"_sum"] = sum(series) if series else None
        output[key+"_n"] = len(series)
    return output


def compare(rows, first, last):
    # Only pair the exact same question. Never approximate missing quality scores.
    before = {r["q"]: r["m"] for r in rows if r["g"] == first and r["status"] != "notRun"}
    later = {r["q"]: r["m"] for r in rows if r["g"] == last and r["status"] != "notRun"}
    for key in PAIRED:
        pairs = [(q, before[q][key], later[q][key]) for q in sorted(before.keys() & later.keys())
                 if before[q].get(key) is not None and later[q].get(key) is not None]
        if not pairs:
            continue
        direction = -1 if key in SMALLER else 1
        better = [q for q, x, y in pairs if (y-x)*direction > 0]
        worse = [q for q, x, y in pairs if (y-x)*direction < 0]
        yield dict(baseline=first, alternative=last, metric=key, n=len(pairs),
                   firstMean=mean(x for _, x, _ in pairs), lastMean=mean(y for _, _, y in pairs),
                   meanChange=mean(y-x for _, x, y in pairs),
                   unit="ms" if key.endswith("Ms") else "ratio", goal="lower" if direction == -1 else "higher",
                   wins=len(better), losses=len(worse), ties=len(pairs)-len(better)-len(worse),
                   improved=" ".join(better), regressed=" ".join(worse))


def tables(bundle):
    meta, cases, runs = bundle["meta"], bundle["cases"], bundle["runs"]
    seen = {r["q"] for trial in ("cpuDiagnostic", "previousProtocol")
            for r in meta["tests"].get(trial, {}).get("records", [])}
    cohorts = {
        "all": set(cases),
        "dev": {q for q, c in cases.items() if c["split"] == "dev"},
        "holdout": {q for q, c in cases.items() if c["split"] == "holdout"},
    }
    cohorts["fresh"] = cohorts["holdout"] - seen
    slices = {"all": set(cases)}
    for key, condition in (("kind", "kind"), ("format", "formats")):
        for q, c in cases.items():
            props = c[condition] if key == "format" else [c[condition]]
            for value in props:
                slices.setdefault(key+"."+value, set()).add(q)
    slices["crossLibrary"] = {q for q,c in cases.items() if len(c["knowledgeBaseIds"]) > 1}
    slices["injection"] = {q for q,c in cases.items() if any(
        bundle["docs"][d].get("adversarial") for d in c["sourceDocumentIds"])}
    summaries, changes, breakdowns = [], [], []
    for phase in meta["phases"]:
        phase_rows = [r for r in runs if r["phase"] == phase]
        for split, questions in cohorts.items():
            rows = [r for r in phase_rows if r["q"] in questions]
            for g in meta["groups"]:
                group = [r for r in rows if r["g"] == g]
                if not group:
                    continue
                label = dict(phase=phase, split=split, group=g)
                summaries.append(dict(**label, **group_stats(group, meta["interim"])))
                for tag, ids in sorted(slices.items()):
                    part = [r for r in group if r["q"] in ids]
                    if not part:
                        continue
                    ran = [r for r in part if r["status"] != "notRun"]
                    n = len(ran) if meta["interim"] else len(part)
                    passed = sum(values(ran, "strictPass"))
                    details = dict(**label, slice=tag, planned=len(part), executed=len(ran),
                                   valid=sum(values(ran,"success")), passed=passed, denominator=n,
                                   passRate=divide(passed,n))
                    for k in ("recall@sent", "returnedPrecision@sent", "points", "ruleCorrect", "elapsedMs"):
                        vals = values(ran,k)
                        details[k+"_n"] = len(vals)
                        details[k] = (median(vals) if k=="elapsedMs" else mean(vals)) if vals else None
                    breakdowns.append(details)
            for first, last in ("AB","BC","BD","CD","DE"):
                for diff in compare(rows, first, last):
                    changes.append(dict(phase=phase,split=split,**diff))
    return {"summary": summaries, "comparisons": changes, "slices": breakdowns}


def export_tables(bundle, out):
    for name, rows in tables(bundle).items():
        if not rows:
            continue
        with (out / f"{name}.csv").open("w", encoding="utf-8-sig", newline="") as f:
            writer = csv.DictWriter(f, fieldnames=list(rows[0]))
            writer.writeheader()
            writer.writerows(rows)
