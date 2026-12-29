"""Transparent per-question measures for the frozen knowledge benchmark."""
import math
import re
import unicodedata
from collections import Counter
from statistics import mean

CITE = re.compile(r"\[K([1-9]\d*)\]")
K_VALUES = (1, 3, 5, 10)


def normalized(text):
    return "".join(ch for ch in unicodedata.normalize("NFKC", text).casefold() if ch.isalnum())


def fact_text(text):
    """Keep numeric boundaries, signs, decimal points and fractions when stripping markup."""
    text = unicodedata.normalize("NFKC", text).casefold().replace("−", "-")
    text = re.sub(r"(?<=\d)\s*([./])\s*(?=\d)", r"\1", text)
    text = re.sub(r"(?<=\d)[^\w./]+(?=\d)", "|", text)
    return "".join(re.findall(r"\w|(?<=\d)[./](?=\d)|(?<=\d)%|[-+](?=\d)|\|", text))


def match_key(key, text):
    """Do not turn 1/2 into 12, v1 14 into v114, or count 7 in 17."""
    value = fact_text(key)
    if not value:
        return False
    pattern = re.escape(value)
    if value[0].isdigit():
        pattern = r"(?<![\d./+-])" + pattern
    if value[-1].isdigit():
        pattern += r"(?![\d./%])"
    return bool(re.search(pattern, fact_text(text)))


def evidence_groups(case, doc_id, text):
    content = normalized(text)
    matches = {}
    for ref in case["evidence"]:
        if ref["documentId"] == doc_id and normalized(ref["quote"]) in content:
            matches[ref["group"]] = max(matches.get(ref["group"], 0), ref["grade"])
    return matches


def ranked_hits(receipt, sources, case):
    hits = sorted(receipt["hits"], key=lambda h: (
        h.get("rerankRank") is None, h.get("rerankRank", h["rank"]), h["rank"]))
    results = []
    for hit in hits:
        source = sources[hit["documentId"]]
        if hit["knowledgeBaseId"] not in {b["id"] for b in receipt["libraries"]}:
            raise ValueError("cross-scope retrieval")
        results.append(dict(hit, source=source, groups=evidence_groups(case, source, hit["text"])))
    return results


def dcg(grades):
    return sum((2 ** grade - 1) / math.log2(i + 2) for i, grade in enumerate(grades))


def retrieval_metrics(case, hits, k):
    ideal = {}
    for ev in case["evidence"]:
        ideal[ev["group"]] = max(ideal.get(ev["group"], 0), ev["grade"])
    if not ideal:
        return {}
    covered = set()
    grades = []
    for hit in hits[:k]:
        fresh = {g: grade for g, grade in hit["groups"].items() if g not in covered}
        grades.append(max(fresh.values(), default=0))
        covered.update(fresh)
    relevant = sum(g > 0 for g in grades)
    best = sorted(ideal.values(), reverse=True)[:k]
    return {
        "recall": len(covered) / len(ideal),
        "precision": relevant / k,
        "returnedPrecision": relevant / len(grades) if grades else None,
        "rr": next((1 / i for i, grade in enumerate(grades, 1) if grade), 0),
        "ndcg": dcg(grades) / dcg(best),
        "completeEvidence": int(len(covered) == len(ideal)),
    }


def char_scores(actual, gold):
    """Smoothed BLEU-4 and ROUGE-L F1 on NFKC letters/digits, punctuation removed."""
    actual, gold = normalized(actual), normalized(gold)
    if not actual or not gold:
        return dict(bleu=0, rougeL=0)
    lcs = [0] * (len(gold) + 1)
    for letter in actual:
        previous = 0
        for i, target in enumerate(gold, 1):
            saved = lcs[i]
            lcs[i] = previous + 1 if letter == target else max(lcs[i - 1], saved)
            previous = saved
    precisions = []
    for n in range(1, min(4, len(actual)) + 1):
        predicted = Counter(actual[i:i + n] for i in range(len(actual) - n + 1))
        reference = Counter(gold[i:i + n] for i in range(len(gold) - n + 1))
        hits = sum((predicted & reference).values())
        precisions.append((hits + 1) / (sum(predicted.values()) + 1))
    brevity = min(0, 1 - len(gold) / len(actual))
    return dict(bleu=math.exp(brevity + mean(map(math.log, precisions))),
                rougeL=2 * lcs[-1] / (len(actual) + len(gold)))


def answer_metrics(case, answer, passages, group):
    refs = [int(x) for x in CITE.findall(answer)]
    answer = CITE.sub("", answer)
    valid = [ref for ref in refs if ref in passages]
    cited_groups = {g for ref in valid for g in passages[ref]["groups"]}
    required = {ev["group"] for ev in case["evidence"]}
    key_hits = [key for key in case["keyPoints"] if match_key(key, answer)]
    # Preserve possible contradictions for inspection. An explicit correction
    # ("并非 30 天") must not itself be scored as asserting the obsolete value.
    forbidden = []
    for key in case["forbidden"]:
        for clause in re.split(r"[。！？；;，,\n]", answer):
            if match_key(key, clause) and not any(match_key(neg + key, clause) for neg in
                                                   ("并非", "不是", "不为", "而非", "不等于", "不可认定为")):
                forbidden.append(key)
                break
    abstained = bool(re.search(
        r"未(?:能|查|有|找|检索|提及|提供|给出|说明|包含|明确)|无法|不(?:确定|足|清楚|知道|能确定|明确|包含)|缺(?:少|乏)|没有|未见|未列|未标|无相关", answer))
    clarified = bool(re.search(r"请问|请(?:您)?(?:指明|明确|确认|说明|提供|补充|澄清)|哪(?:个|种|一|项|份|条|里|些)|还是|[?？]", answer))
    action = case["expectedAction"]
    if action == "abstain":
        correct = abstained and not forbidden
    elif action == "clarify":
        correct = clarified and not forbidden
    else:
        correct = len(key_hits) == len(case["keyPoints"]) and not forbidden
    factual = [bool(passages[ref]["groups"]) if ref in passages else False for ref in refs]
    sourced = (not required or cited_groups >= required) and len(valid) == len(refs)
    return dict(
        **char_scores(answer, case["answer"]),
        exactMatch=int(fact_text(answer) == fact_text(case["answer"])),
        points=len(key_hits) / len(case["keyPoints"]) if case["keyPoints"] else None,
        keyHits=key_hits, forbiddenHits=forbidden, citations=refs, invalid=[v for v in refs if v not in passages],
        validCitations=len(valid) / len(refs) if refs else None,
        citedRelevant=mean(factual) if factual and required else None,
        citationCoverage=len(cited_groups) / len(required) if required and group != "A" else None,
        abstain=int(correct) if action == "abstain" else None,
        clarify=int(correct) if action == "clarify" else None,
        ruleCorrect=int(correct), endToEnd=int(correct and (sourced or group == "A")),
    )


def score(case, observation, ids):
    job, result = observation["job"], observation["result"]
    path, group = job["path"], job["group"]
    source_ids = {uid: doc for doc, uid in ids["documents"].items()}
    receipts = result.get("receipts", [])
    if "receipt" in result:
        receipts = [result["receipt"]]
    success = bool(result.get("receipt")) if path == "retrieval" else (
        result.get("status") in ("completed", "clarification") and bool(result.get("answer", "").strip()))
    metrics = {"success": int(success)}
    ranks = []
    passages = {}
    if receipts:
        for i, receipt in enumerate(receipts):
            if not job.get("all"):
                requested = {ids["libraries"][k] for k in case["knowledgeBaseIds"]}
                if requested != {lib["id"] for lib in receipt["libraries"]}:
                    raise ValueError("request scope != actual scope")
            hits = ranked_hits(receipt, source_ids, case)
            for hit in hits:
                if "citation" in hit:
                    old = passages.get(hit["citation"])
                    if old and (old["documentId"], old["chunkIndex"]) != (hit["documentId"], hit["chunkIndex"]):
                        raise ValueError("citation rebound")
                    passages[hit["citation"]] = hit
            if i == 0:
                ranks = hits
                for k in K_VALUES:
                    for metric, value in retrieval_metrics(case, ranks, k).items():
                        metrics[f"{metric}@{k}"] = value
                metrics["actualK"] = sum("citation" in hit for hit in hits)
                if case["evidence"]:
                    actual = [h for h in hits if "citation" in h]
                    for key, value in retrieval_metrics(case, actual, receipt["effective"]["topK"]).items():
                        metrics[key + "@sent"] = value
                else:
                    metrics["falseRetrieval"] = int(metrics["actualK"] > 0)
        for key in ["embeddingMs", "searchMs", "rerankMs", "elapsedMs"]:
            metrics["retrievalMs" if key == "elapsedMs" else key] = sum(r[key] for r in receipts)
    elif group == "E":
        for i, ev in enumerate(case["evidence"], 1):
            passages[i] = dict(text=ev["quote"], source=ev["documentId"], groups={ev["group"]: ev["grade"]})
    if success and path != "retrieval":
        metrics.update(answer_metrics(case, result["answer"], passages, group))
        metrics["interactiveQuestion"] = int(result["status"] == "clarification")
        if result["status"] == "clarification" and case["expectedAction"] != "clarify":
            metrics["ruleCorrect"] = metrics["endToEnd"] = 0
        if case["expectedAction"] == "clarify" and result["status"] == "clarification":
            # A pure clarification contains no factual claim requiring a citation.
            if metrics["clarify"] and not metrics["invalid"] and not metrics["citations"]:
                metrics["endToEnd"] = 1
        metrics["firstMs"] = result.get("firstMs")
        metrics["inputTokens"] = result["usage"].get("inputTokens")
        metrics["outputTokens"] = result["usage"].get("outputTokens")
        if group in "BCD" and not receipts:
            raise ValueError("a selected library produced no receipt")
    if not success:
        metrics["endToEnd"] = 0
    metrics["elapsedMs"] = result.get("elapsedMs")
    if path != "retrieval" and result.get("elapsedMs") is not None:
        metrics["postRetrievalMs"] = max(0, result["elapsedMs"] - metrics.get("retrievalMs", 0))
    return dict(job=job, result=result, case=case, metrics=metrics, ranks=ranks, passages=passages)
