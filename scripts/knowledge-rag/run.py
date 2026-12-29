"""Prepare balanced, resumable runs against the ignored Rust desktop integration test."""
import argparse
import json
import os
import subprocess
from pathlib import Path


def read_rows(path, *, growing=False):
    if path.is_file():
        with path.open("rb") as stream:
            for line in stream:
                # Concurrent observation writes become visible on the next pass.
                # The final read always validates even a trailing incomplete line.
                if growing and not line.endswith(b"\n"):
                    break
                if line.strip():
                    yield json.loads(line)


def jobs(args):
    cases = list(read_rows(args.data / "cases.jsonl"))
    for repeat in range(args.repeat):
        for i, case in enumerate(cases):
            if case["requiresPdf"] and not args.pdf:
                continue
            if args.split != "all" and case["split"] != args.split:
                continue
            if args.ids and case["questionId"] not in args.ids:
                continue
            variants = list(args.variants)
            shift = (i + repeat) % len(variants)
            for group in variants[shift:] + variants[:shift]:
                job_id = f'{args.label}.{args.route}.{case["questionId"]}.{group}.{repeat+1}'
                question = case["question"]
                if group == "E":
                    # Only the annotated source quotes, never the answer or scoring rubric.
                    snippets = [dict(ref=f"[K{n}]", text=ref["quote"])
                                for n, ref in enumerate(case["evidence"], 1)]
                    question += "\n\n仅根据以下原文回答问题，逐项标注 [K1] 格式的证据编号。没有依据时说明无法核实，歧义时澄清。\n"
                    question += json.dumps(snippets, ensure_ascii=False)
                    question += "\n请按来源分行。每行开头复制该条原文的 ref，保留方括号和大写 K，然后写出它支持的事实。只答所问，禁止猜测。"
                    if not snippets:
                        question += "没有提供证据。请明确说明无法从资料核实。"
                options = None
                if group in "BCD":
                    options = dict(mode="vector" if group == "B" else "hybrid",
                                   candidateCount=args.n, topK=args.k,
                                   rerank=group == "D", deduplicate=not args.keep_duplicates)
                    if args.neighbors is not None:
                        options["neighborCount"] = args.neighbors
                    if group != "B":
                        options["vectorWeight"] = args.weight
                    if group == "D":
                        options["rerankCount"] = args.n
                        if args.threshold is not None:
                            options["rerankThreshold"] = args.threshold
                item = dict(jobId=job_id, questionId=case["questionId"], group=group, path=args.route,
                            question=question, knowledgeBaseIds=case["knowledgeBaseIds"], options=options)
                if args.all_libraries and options is not None:
                    item["all"] = True
                yield item


def execute(args):
    root = args.root.resolve()
    marker = root / ".isolated-rag"
    if not root.exists():
        root.mkdir(parents=True)
        marker.touch()
    if not marker.exists():
        raise RuntimeError("choose an empty, new run path")
    if args.stage == "queries":
        done = {r["job"]["jobId"]: r["job"] for r in read_rows(root / "observations.jsonl")}
        with (root / "jobs.jsonl").open("w", encoding="utf8") as out:
            for job in jobs(args):
                old = done.get(job["jobId"])
                if old is not None:
                    if old != job:
                        raise ValueError("job changed, supply a new label: " + job["jobId"])
                    continue
                print(json.dumps(job, ensure_ascii=False), file=out)
    env = dict(os.environ, TOOLBOX_RAG_RUN=str(root), TOOLBOX_RAG_DATA=str(args.data.resolve()),
               TOOLBOX_RAG_STAGE=args.stage, NO_PROXY="127.0.0.1,localhost", no_proxy="127.0.0.1,localhost")
    if args.stage == "queries":
        planned = list(jobs(args))
        if not planned:
            raise ValueError("requested filters select no cases")
        if len({r["jobId"] for r in planned}) != len(planned):
            raise ValueError("repeated job IDs")
        with (root / "plans.jsonl").open("a", encoding="utf8") as out:
            print(json.dumps({"planned": [row["jobId"] for row in planned],
                              "options": vars(args)}, default=str, ensure_ascii=False), file=out)
    subprocess.run([args.binary.resolve(), "knowledge_rag_local_e2e", "--ignored", "--nocapture"],
                   env=env, check=True)
    if args.stage == "queries":
        observed = {r["job"]["jobId"] for r in read_rows(root / "observations.jsonl")}
        missing = [j["jobId"] for j in jobs(args) if j["jobId"] not in observed]
        if missing:
            raise RuntimeError(missing)


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("binary", type=Path)
    parser.add_argument("data", type=Path)
    parser.add_argument("root", type=Path)
    parser.add_argument("stage", choices=["ingest", "queries", "pdf", "checks"])
    parser.add_argument("--label", default="nonpdf")
    parser.add_argument("--split", choices=["dev", "holdout", "all"], default="dev")
    parser.add_argument("--route", choices=["retrieval", "chat", "agent"], default="retrieval")
    parser.add_argument("--variants", default="BCD")
    parser.add_argument("--ids", nargs="+")
    parser.add_argument("--pdf", action="store_true")
    parser.add_argument("--repeat", type=int, default=1)
    parser.add_argument("--n", type=int, default=10)
    parser.add_argument("--k", type=int, default=3)
    parser.add_argument("--weight", type=float, default=0.7)
    parser.add_argument("--threshold", type=float)
    parser.add_argument("--neighbors", type=int)
    parser.add_argument("--all-libraries", action="store_true")
    parser.add_argument("--keep-duplicates", action="store_true")
    args = parser.parse_args()
    valid = "BCD" if args.route == "retrieval" else "ABCDE"
    if not args.variants or not set(args.variants) <= set(valid):
        parser.error(f"valid variants for this path: {valid}")
    execute(args)
