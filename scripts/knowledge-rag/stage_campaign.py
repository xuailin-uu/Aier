"""Paired RAG campaign. Run with a private WSL host, local model and fresh Qdrant only."""
from pathlib import Path
from collections import Counter
import argparse
import hashlib
import json
import os
import subprocess
import time

from measures import score
from run import read_rows


def read(path):
    return json.loads(path.read_text(encoding="utf-8"))


def write_rows(path, rows):
    with path.open("w", encoding="utf-8") as out:
        for row in rows:
            print(json.dumps(row, ensure_ascii=False, allow_nan=False), file=out)


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def schedule(cases, index):
    quota = Counter()
    for case in cases.values():
        qid = case["questionId"]
        item = dict(questionId=qid, question=case["question"], knowledgeBaseIds=case["knowledgeBaseIds"],
                    group="C", path="retrieval", options=dict(mode="hybrid", candidateCount=10))
        if index >= 3:
            item["options"]["adaptive"] = True
        yield dict(item, jobId=f"s{index}.retrieval.{qid}.C.1")
        if case["split"] != "holdout":
            continue
        quota[case["kind"]] += 1
        if quota[case["kind"]] <= 3:
            yield dict(item, path="chat", jobId=f"s{index}.chat.{qid}.C.1")
            yield dict(item, all=True, jobId=f"all{index}.retrieval.{qid}.C.1")
        if quota[case["kind"]] == 1:
            yield dict(item, group="D", jobId=f"rank{index}.retrieval.{qid}.D.1",
                       options=dict(item["options"], topK=3, rerank=True, rerankThreshold=0, rerankCount=10))


def proc_info(pid):
    path = Path("/proc") / str(pid)
    try:
        raw = (path/"stat").read_text().split(") ",1)[1].split()
        return dict(pid=pid, cpuTicks=int(raw[11])+int(raw[12]), threads=int(raw[17]),
                    rssKiB=int(raw[21])*os.sysconf("SC_PAGE_SIZE")//1024, fds=len(list((path/"fd").iterdir())))
    except (FileNotFoundError, ProcessLookupError):
        return None


def run(args):
    out = args.output / f"s{args.index}"
    out.mkdir(exist_ok=True, parents=True)
    data, db = args.data.resolve(), args.db.resolve()
    if not (db/".isolated-rag").is_file():
        raise ValueError("Missing isolated benchmark marker")
    for name, sha in read(data/"freeze.json")["files"].items():
        if digest(data/name) != sha:
            raise ValueError(f"Corpus changed: {name}")
    cases = {c["questionId"]:c for c in read_rows(data/"cases.jsonl") if not c["requiresPdf"]}
    ids = read(db/"ids.json")
    docs = list(read_rows(db/"reconciliation.jsonl"))
    if len(docs)!=92 or any(d["status"]!="completed" for d in docs):
        raise ValueError("ingestion not complete")
    planned = list(schedule(cases,args.index))
    counts = Counter(j["jobId"].split(".")[0]+"."+j["path"] for j in planned)
    if len(planned)!=168 or len(set(j["jobId"] for j in planned))!=168:
        raise ValueError(counts)
    binary = args.binary.resolve()
    meta = dict(host=digest(binary), dataset=digest(data/"freeze.json"), ids=digest(db/"ids.json"),
                driver=digest(Path(__file__)), counts=counts)
    meta_path = out/"manifest.json"
    if meta_path.exists() and meta!=read(meta_path):
        raise ValueError("Source or profile changed, use a new output directory")
    meta_path.write_text(json.dumps(meta,indent=2))
    write_rows(out/"planned.jsonl",planned)
    def completed():
        subset = {j["jobId"]:j for j in planned}
        done = {}
        for row in read_rows(db/"observations.jsonl"):
            key = row["job"]["jobId"]
            if key not in subset:
                continue
            if row["job"]!=subset[key] or key in done:
                raise ValueError(key)
            done[key] = row
        return done
    todo = [j for j in planned if j["jobId"] not in completed()]
    if todo:
        write_rows(db/"jobs.jsonl",todo)
        env = dict(os.environ,TOOLBOX_RAG_RUN=str(db),TOOLBOX_RAG_DATA=str(data),TOOLBOX_RAG_STAGE="queries",
                   TOOLBOX_RAG_CASE_SECONDS="360",NO_PROXY="127.0.0.1,localhost",no_proxy="127.0.0.1,localhost")
        pids = [int(p) for p in (db.parent/"services.pid").read_text().split()]
        with (out/"process.log").open("a") as log, (out/"resources.jsonl").open("a") as trace:
            with subprocess.Popen([binary,"knowledge_rag_local_e2e","--ignored","--nocapture"],
                                  stdout=log,stderr=subprocess.STDOUT,env=env) as host:
                while True:
                    state = dict(at=time.time(),host=proc_info(host.pid),services=[proc_info(pid) for pid in pids])
                    print(json.dumps(state),file=trace,flush=True)
                    if host.poll() is not None:
                        break
                    time.sleep(0.5)
                if host.returncode:
                    raise RuntimeError(f"Host exit {host.returncode}")
    done = completed()
    rows = [done[j["jobId"]] for j in planned]
    write_rows(out/"observations.jsonl",rows)
    scores = []
    wire = list(read_rows(args.output/"wire.jsonl"))
    for row in rows:
        j = row["job"]
        scored = score(cases[j["questionId"]],row,ids)
        if j["path"]=="chat":
            calls = [r for r in wire if row["startedAtMs"]<=r["at"]*1000<=row["finishedAtMs"]]
            scored["calls"] = calls
            if scored["metrics"]["success"] and (not calls or any(r.get("http")!=200 for r in calls)):
                raise ValueError("missing model call or unsuccessful request "+j["jobId"])
        scores.append(scored)
    write_rows(out/"scores.jsonl",scores)
    for key in counts:
        items=[s["metrics"] for s in scores if s["job"]["jobId"].startswith(key+".")]
        print(key,len(items),{m:(sum(v),len(v)) for m in ("success","endToEnd","completeEvidence@sent","falseRetrieval","actualK","inputTokens","outputTokens")
                              if (v:=[r[m] for r in items if r.get(m) is not None])})


if __name__=="__main__":
    cli=argparse.ArgumentParser()
    for name in ("binary","data","db","output"):
        cli.add_argument(name,type=Path)
    cli.add_argument("index",type=int,choices=range(7))
    run(cli.parse_args())
