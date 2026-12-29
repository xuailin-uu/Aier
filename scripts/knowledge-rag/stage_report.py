"""Build a standalone stage comparison from measures.score JSONL records."""
import argparse
from hashlib import sha256
import json
import os
from pathlib import Path
import re

HERE = Path(__file__).resolve().parent
STAGES = {
    "s0": "优化前",
    "s1": "回答与引用",
    "s2": "版本与增量",
    "s3": "证据选择",
    "s4": "混合检索",
    "s5": "补查与规模",
    "s6": "歧义澄清",
}


def read(path):
    return path.read_text(encoding="utf-8")


def cohort(job, stage):
    prefix = re.split(r"[./]", job["jobId"])[0]
    family = prefix.removesuffix(stage[1:])
    label = {"s": "选定库", "all": "全部库", "rank": "重排"}.get(family, family)
    if job.get("all") and label != "全部库":
        label += " · 全部库"
    trial = re.search(r"[./](\d+)$", job["jobId"])
    if trial and trial[1] != "1":
        label += " · 第 " + trial[1] + " 轮"
    if job["group"] != "C" and not (family == "rank" and job["group"] == "D"):
        label += " · " + job["group"]
    return label


def history(root):
    source = root.parent.parent / "RAG-01a2b579/report.html"
    if not source.exists():
        return {}
    raw = read(source).split('id="evidence">', 1)[1].split("</script>", 1)[0]
    bundle = json.loads(raw)
    runs = [row for row in bundle["runs"] if row["phase"] == "nonpdf"]
    groups = {}
    for split in ("holdout", "dev", "all"):
        groups[split] = {}
        for group in "ABCDE":
            metrics = [r["m"] for r in runs if r["g"] == group and (
                split == "all" or bundle["cases"][r["q"]]["split"] == split)]
            groups[split][group] = dict(n=len(metrics), **{
                key: sum(m.get(key) or 0 for m in metrics)
                for key in ("success", "strictPass", "afterAudit")
            })
    return groups


def resources(path):
    if not path.is_file():
        return {}
    samples = [json.loads(line) for line in read(path).splitlines()]
    if not samples:
        return {}
    hosts = [s["host"] for s in samples if s.get("host") and s["host"]["rssKiB"]]
    services = [[p for p in s.get("services", []) if p] for s in samples]
    return dict(samples=len(samples), window=samples[-1]["at"]-samples[0]["at"],
                hostCpu=max((s["cpuTicks"] for s in hosts), default=0) / os.sysconf("SC_CLK_TCK"),
                servicePeak=max(sum(p["rssKiB"] for p in row) for row in services),
                **{key: max((p[key] for p in hosts), default=None)
                   for key in ("threads", "fds", "rssKiB")})


def load_bundle(root):
    stages, cases, runs, texts = [], {}, [], {}
    notes = json.loads(read(root / "notes.json")) if (root / "notes.json").is_file() else {}
    keys = set()
    for stage, title in STAGES.items():
        source = root / stage / "scores.jsonl"
        if not source.is_file():
            continue
        data = source.read_bytes()
        manifest = source.with_name("manifest.json")
        meta = json.loads(read(manifest)) if manifest.is_file() else {}
        planned = source.with_name("planned.jsonl")
        expected = [json.loads(line) for line in read(planned).splitlines()] if planned.is_file() else None
        observed = []
        stages.append(dict(id=stage, manifest=meta, title=title, note=notes.get(stage, ""),
                           resources=resources(source.with_name("resources.jsonl")),
                           digest=sha256(data).hexdigest()))
        probes = source.with_name("extra.jsonl")
        if probes.is_file():
            extra = [json.loads(line) for line in read(probes).splitlines()]
            questions = [json.loads(line) for line in read(root / "extra-cases.jsonl").splitlines()]
            if len(extra) != 40 or any(sum(r["id"] == c["questionId"] for r in extra) != 5 for c in questions):
                raise ValueError("Incomplete extra probes")
            stages[-1]["extra"] = extra
        for line in data.splitlines():
            row = json.loads(line)
            j, c, m, result = (row[key] for key in ("job", "case", "metrics", "result"))
            observed.append(j)
            q = c["questionId"]
            group = cohort(j, stage)
            key = (stage, group, j["path"], q)
            if key in keys or j["questionId"] != q or cases.setdefault(q, c) != c:
                raise ValueError(f"Duplicate or mismatched case in {source}: {j['jobId']}")
            keys.add(key)
            bad_answer = j["path"] == "chat" and m.get("endToEnd") not in (0, 1)
            if m["success"] not in (0, 1) or bad_answer:
                raise ValueError(f"Incomplete score for {j['jobId']}")
            receipts = result.get("receipts", [])
            if result.get("receipt"):
                receipts = [result["receipt"]]
            hits = []
            for h in row["ranks"]:
                item = {k: h[k] for k in ("citation", "source", "documentName", "version",
                        "chunkIndex", "location", "groups", "rank", "rerankRank", "score",
                        "rerankScore", "startOffset", "endOffset") if k in h}
                item["text"] = texts.setdefault(h["text"], len(texts))
                hits.append(item)
            calls = [{k: call[k] for k in ("model", "sha256", "evidence", "http", "firstMs",
                      "elapsedMs", "temperature", "usage", "tools", "modelCalls", "finish", "error") if k in call}
                     for call in row.get("calls", [])]
            if j["path"] == "chat" and c["expectedAction"] != "clarify" and m["success"]:
                m["unexpectedQuestion"] = int(result.get("status") == "clarification")
            if "calls" in row:
                m["requests"] = len(calls)
                for field, key in [("prompt_tokens", "wireIn"), ("completion_tokens", "wireOut")]:
                    amounts = [(c.get("usage") or {}).get(field) for c in calls]
                    if amounts and all(isinstance(n, int) for n in amounts):
                        m[key] = sum(amounts)
            runs.append(dict(calls=calls, stage=stage, group=group, path=j["path"], q=q, id=j["jobId"],
                             questions=(result.get("questionPanel") or {}).get("questions", []),
                             m=m, hits=hits, answer=result.get("answer") or "",
                             error=result.get("error"), code=result.get("code"),
                             status=result.get("status"), options=j.get("options"),
                             receipts=[{k: r[k] for k in ("query", "effective", "warnings",
                                       "fetchedCount", "evidenceCount", "elapsedMs") if k in r}
                                       for r in receipts]))
        if expected is not None and observed != expected:
            raise ValueError(f"Incomplete or reordered records in {source}")
    if len({s["manifest"].get("dataset") for s in stages if s["manifest"]}) > 1:
        raise ValueError("Mismatched dataset fingerprints")
    if not runs:
        raise ValueError(f"No scored rows in {root}/s[0-6]/scores.jsonl")
    extra_cases = root / "extra-cases.jsonl"
    revision = root / "revision.json"
    supplement = root / "supplement.json"
    return dict(supplement=json.loads(read(supplement)) if supplement.is_file() else {}, extraCases=[json.loads(line) for line in read(extra_cases).splitlines()] if extra_cases.is_file() else [],
                revision=json.loads(read(revision)) if revision.is_file() else None, history=history(root), stages=stages, cases=cases, runs=runs, texts=list(texts))


def build(root):
    bundle = load_bundle(root.resolve())
    template = read(HERE / "report.html")
    start = template.index('<nav class="wrap"')
    end = template.index('<footer class="wrap"', start)
    html = template[:start].replace("RAG 验收报告", "RAG 分阶段测评")
    html += read(HERE / "stage-report.html") + template[end:]
    html = html.replace("/*RAG_STYLE*/", read(HERE / "report.css") + read(HERE / "stage-report.css"))
    html = html.replace("/*RAG_SCRIPT*/", read(HERE / "stage-report.js"))
    raw = json.dumps(bundle, ensure_ascii=False, allow_nan=False, separators=(",", ":"))
    output = root / "report.html"
    pending = root / "report.html.pending"
    pending.write_text(html.replace("__BUNDLE__", raw.replace("<", "\\u003c")), encoding="utf-8")
    pending.replace(output)
    print(output, len(bundle["stages"]), "stages,", len(bundle["runs"]), "records")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("root", type=Path)
    build(parser.parse_args().root)
