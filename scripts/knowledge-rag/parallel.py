"""Concurrent continuation of the frozen single-tenant RAG campaign.

Each worker owns a private isolated test DB and a fixed loopback port. The job
ID travels in the test provider URL, never the model prompt. Only one thread
publishes the merged ledger. A crash after native commit can be reconciled by
replaying the worker's append-only observation, without regenerating it.
"""
import argparse
from collections import deque
from concurrent.futures import ThreadPoolExecutor, wait, FIRST_COMPLETED
import json
import os
from pathlib import Path
import shutil
import signal
import sqlite3
import subprocess
import sys
from time import time

from campaign import PROJECT, execute, verified_inputs, digest
from run import jobs, read_rows


def atomic(path, data):
    temp = path.with_suffix(".pending")
    temp.write_text(json.dumps(data,ensure_ascii=False,indent=2))
    temp.replace(path)


def append(path, item):
    with path.open("a",encoding="utf8") as stream:
        print(json.dumps(item,ensure_ascii=False,separators=(",",":")),file=stream,flush=True)


def make_jobs(data, phase, groups):
    return list(jobs(argparse.Namespace(data=data,repeat=1,pdf=phase=="full",
        split="all",ids=None,variants=groups,route="agent",label=phase,n=10,k=3,
        threshold=0,weight=.7,neighbors=None,all_libraries=False,keep_duplicates=False)))


def snapshot(root, folder):
    if not (root/".isolated-rag").is_file():
        raise ValueError("Missing isolation marker")
    if (folder/".isolated-rag").exists():
        if (folder/"ids.json").read_bytes()!=(root/"ids.json").read_bytes():
            raise ValueError("Worker identity changed")
        return
    folder.mkdir(parents=True,exist_ok=True)
    shutil.copy2(root/"ids.json",folder/"ids.json")
    with sqlite3.connect("file:"+str(root/"isolated-rag.sqlite")+"?mode=ro",uri=True) as src:
        with sqlite3.connect(folder/"isolated-rag.sqlite") as db:
            src.backup(db)
            urls={r[0] for r in db.execute("SELECT base_url FROM ai_providers")}
            if urls!={"http://127.0.0.1:18082/v1","http://127.0.0.1:18086/v1"}:
                raise ValueError("Unexpected test provider")
            if db.execute("PRAGMA integrity_check").fetchone()[0]!="ok":
                raise ValueError("Bad test snapshot")
        db.close()
    src.close()
    (folder/".isolated-rag").touch()


def one(folder, slot, job, binary, data, width, observation_seconds=None):
    tag = job["jobId"]
    if not (folder/".isolated-rag").is_file():
        raise ValueError("This is not an isolated benchmark directory")
    # Restrict the copied provider to its fixed, local capture endpoint.
    with sqlite3.connect(folder/"isolated-rag.sqlite") as db:
        new_url = f"http://127.0.0.1:{18160+slot}/turn/{tag}/v1"
        current = [r[0] for r in db.execute("SELECT base_url FROM ai_providers")
                   if r[0]!="http://127.0.0.1:18082/v1"]
        if len(current)!=1 or not (current[0]=="http://127.0.0.1:18086/v1" or
                                   current[0].startswith(f"http://127.0.0.1:{18160+slot}/turn/")):
            raise ValueError("Invalid lane provider")
        if db.execute("UPDATE ai_providers SET base_url=? WHERE base_url=?",(new_url,current[0])).rowcount!=1:
            raise ValueError("Provider binding failed")
    db.close()
    (folder/"jobs.jsonl").write_text(json.dumps(job,ensure_ascii=False)+"\n")
    env = dict(os.environ,TOOLBOX_RAG_RUN=str(folder),TOOLBOX_RAG_DATA=str(data),
               TOOLBOX_RAG_STAGE="queries",NO_PROXY="127.0.0.1,localhost",no_proxy="127.0.0.1,localhost")
    # An optional observation window leaves the original benchmark cutoff in
    # the evidence, so delayed answers can be inspected without hiding overruns.
    reference = env.get("TOOLBOX_RAG_CASE_SECONDS")
    if observation_seconds is not None:
        env["TOOLBOX_RAG_CASE_SECONDS"]=str(observation_seconds)
    timing=dict(referenceSeconds=int(reference) if reference else None,
                observationSeconds=observation_seconds or (int(reference) if reference else None))
    observations=folder/"observations.jsonl"
    offset=observations.stat().st_size if observations.exists() else 0
    start=time()
    event = dict(jobId=tag, lane=slot, concurrency=width, start=start,**timing)
    append(folder/"dispatch.jsonl",event)
    with (folder/"host.log").open("a") as f:
        rc=subprocess.run([binary,"knowledge_rag_local_e2e","--ignored","--nocapture"],
                          env=env,stdout=f,stderr=subprocess.STDOUT,cwd=PROJECT).returncode
    if not observations.is_file():
        raise RuntimeError(f"{tag}: host exit {rc} before commit")
    with observations.open("rb") as log:
        log.seek(offset)
        record=json.loads(log.read())
    if rc or record["job"]!=job:
        raise RuntimeError(f"{tag}: host exit {rc} or identity mismatch")
    record.update(lane=slot, concurrency=width, dispatched=start, workerReturned=time(), **timing)
    return record


def main(args):
    root, binary, data, wire = (p.resolve() for p in (args.root,args.binary,args.data,args.wire))
    if not (root/".isolated-rag").is_file() or args.slots<1:
        raise ValueError("Need isolated campaign and positive worker count")
    import fcntl
    lockfile = (root/"parallel.lock").open("a")
    fcntl.flock(lockfile,fcntl.LOCK_EX | fcntl.LOCK_NB)
    phase=args.phase
    d=root/("parallel-"+phase)
    d.mkdir(exist_ok=True)
    markers=root/(phase+"-steps.jsonl")
    settings={**verified_inputs(data,binary),"questions":[c["questionId"] for c in read_rows(data/"cases.jsonl")
              if phase=="full" or not c["requiresPdf"]],"phase":phase}
    locked=root/(phase+"-inputs.json")
    if locked.exists() and json.loads(locked.read_text())!=settings:
        raise ValueError("Frozen model, dataset or benchmark code changed")
    if not locked.exists():
        atomic(locked,settings)
    manifest={name:digest(Path(__file__).parent/name) for name in (
        "parallel.py","accelerator.py","capture.py","wire_audit.py","run.py","campaign.py")}
    serial=[row for row in read_rows(root/"observations.jsonl") if row["job"]["jobId"].startswith(phase+".")]
    observed={row["job"]["jobId"] for row in serial}
    if len(observed)!=len(serial):
        raise ValueError("Repeated entries in merged ledger")
    all_jobs={groups:make_jobs(data,phase,groups) for groups in ("BCD","AE")}
    plan={job["jobId"]:job for group in all_jobs.values() for job in group}
    if len(plan)!=len(settings["questions"])*5 or any(r["job"]!=plan[r["job"]["jobId"]] for r in serial):
        raise ValueError("Continuation differs from the frozen serial jobs")
    def record(step,**fields):
        event=dict(at=time(),step=step,phase=phase,**fields)
        append(markers,event)
        print(step,fields.get("observations",""),fields.get("schemes",""),flush=True)
    stopping=False

    def stop(*_):
        nonlocal stopping
        stopping=True
    signal.signal(signal.SIGTERM,stop)
    signal.signal(signal.SIGINT,stop)
    signal.signal(signal.SIGUSR1,stop)

    def commit(row):
        tag=row["job"]["jobId"]
        if tag in observed or row["job"]!=plan.get(tag):
            raise ValueError("Duplicate or unknown turn "+tag)
        result=row["result"]
        append(root/"observations.jsonl",row)
        observed.add(tag)
        print(row["lane"],tag,result.get("status","failed"),result.get("elapsedMs"),result.get("code"),flush=True)

    # A worker file can already hold a committed result when the coordinator
    # was interrupted. Keep the original timestamps and slot identity.
    for folder in sorted(d.glob("lane-*")):
        if not (folder/".isolated-rag").is_file():
            continue
        dispatch={r["jobId"]:r for r in read_rows(folder/"dispatch.jsonl")}
        for row in read_rows(folder/"observations.jsonl"):
            tag=row["job"]["jobId"]
            if tag not in observed:
                info=dispatch[tag]
                row.update(lane=info["lane"],concurrency=info["concurrency"],dispatched=info["start"],recovered=True,
                           referenceSeconds=info.get("referenceSeconds"),observationSeconds=info.get("observationSeconds"))
                commit(row)
    workers=[d/f"lane-{i}" for i in range(args.slots)]
    for folder in workers:
        snapshot(root,folder)
    state=root/"parallel-state.json"
    running={}
    def status():
        atomic(state,dict(phase=phase,slots=args.slots,at=time(),done=len(observed),planned=len(plan),
                          draining=stopping,active=sorted(running.values(),key=lambda item:item["lane"])))
    if args.observation_seconds is not None and args.observation_seconds<=0:
        raise ValueError("An explicit observation window must be positive")
    record("parallel",slots=args.slots,observations=len(observed),sha256=manifest,
           referenceSeconds=settings["guardSeconds"],observationSeconds=args.observation_seconds)
    with ThreadPoolExecutor(max_workers=args.slots) as pool:
        for groups, batch in all_jobs.items():
            queue=deque(j for j in batch if j["jobId"] not in observed)
            if not queue:
                continue
            record("group",schemes=groups,slots=args.slots)
            todo=root/"jobs.next"
            with todo.open("w") as f:
                for job in queue:print(json.dumps(job,ensure_ascii=False),file=f)
            todo.replace(root/"jobs.jsonl")
            append(root/"plans.jsonl",dict(planned=[j["jobId"] for j in batch],
                   options=dict(phase=phase,variants=groups,slots=args.slots,profile=settings["profile"])))
            free=deque(range(args.slots))
            errors=[]
            while running or (queue and not stopping):
                while free and queue and not stopping:
                    slot=free.popleft()
                    job=queue.popleft()
                    running[pool.submit(one,workers[slot],slot,job,binary,data,args.slots,args.observation_seconds)]=dict(
                        lane=slot,jobId=job["jobId"],started=time())
                status()
                if not running:break
                ready,_=wait(running,return_when=FIRST_COMPLETED)
                for future in ready:
                    info=running.pop(future)
                    free.append(info["lane"])
                    try:
                        commit(future.result())
                    except Exception as exc:
                        stopping=True
                        errors.append(str(exc))
                        record("workerError",jobId=info["jobId"],message=str(exc))
                status()
            if errors:
                raise RuntimeError(errors)
            if stopping:
                record("drained",observations=len(observed))
                return
            record("finished",schemes=groups,slots=args.slots)
    execute("wire_audit.py",root/f"{phase}-wire.log",root,wire)
    execute("score.py",root/f"{phase}-score.log",data,root)
    if observed!=set(plan):
        raise ValueError("Unexpected coverage")
    if {**verified_inputs(data,binary),"questions":settings["questions"],"phase":phase}!=settings:
        raise ValueError("Inputs changed during measurement")
    if any(digest(Path(__file__).parent/k)!=v for k,v in manifest.items()):
        raise ValueError("Worker protocol changed during measurement")
    record("complete",observations=len(observed))
    (root/(phase+".complete")).write_text(str(len(observed)))


if __name__=="__main__":
    parser=argparse.ArgumentParser()
    for key in ("binary","data","root","wire"):
        parser.add_argument(key,type=Path)
    parser.add_argument("phase",choices=["nonpdf","full"])
    parser.add_argument("--slots",required=True,type=int)
    parser.add_argument("--observation-seconds",type=int,
                        help="Extra wall time for pressure testing. Report the initial guard separately.")
    main(parser.parse_args())
