"""Bounded blind scoring with one owner of the verdict ledger.

Shards only differ in scheduling. The rubric, grammar, counter validation
and model payload come from the locked single-request implementation.
"""
import argparse
from concurrent.futures import ThreadPoolExecutor, FIRST_COMPLETED, wait
from copy import deepcopy
import fcntl
import hashlib
import json
from pathlib import Path
import signal
import time

from judge import MODEL, RUBRIC, payload, request, validate
from run import read_rows
from score import load_scored


def submit(body, port):
    begin = time.time()
    result = {"started":begin}
    try:
        choice, usage = request(body, port)
        result["usage"] = usage
        text = choice["message"]["content"]
        result["raw"] = text
        if choice.get("finish_reason") != "stop":
            raise ValueError("incomplete judge response")
        result["verdict"] = json.loads(text)
        del result["raw"]
    except (KeyError,OSError,ValueError,IndexError,TypeError,OverflowError) as exc:
        result["error"] = str(exc)
    result["ms"] = round(1000*(time.time()-begin),2)
    return result


def make_entry(row, key, response, slots):
    record={"jobId":row["job"]["jobId"],"hash":key,"model":MODEL,"concurrency":slots,**deepcopy(response)}
    if "error" in record:
        return record
    try:
        # A cached verdict must be joined to the current answer's own citation IDs.
        metrics, facts = validate(row,record["verdict"])
        metrics.update(judgeInputTokens=record["usage"]["prompt_tokens"],
                       judgeOutputTokens=record["usage"]["completion_tokens"])
        record.update(metrics=metrics,facts=facts)
    except (KeyError,OSError,ValueError,IndexError,TypeError,OverflowError) as exc:
        record["error"] = str(exc)
    return record


def main(args):
    root=args.root.resolve()
    if not (root/".isolated-rag").exists() or args.slots<1:
        raise ValueError("Missing isolation or invalid concurrency")
    owner=(root/"grading.lock").open("a")
    fcntl.flock(owner,fcntl.LOCK_EX | fcntl.LOCK_NB)
    protocol=json.loads((root/"judge-protocol.json").read_text())
    if protocol!={"model":MODEL,"rubric":RUBRIC,"temperature":0,
                  "implementationSha256":hashlib.sha256(Path(__file__).with_name("judge.py").read_bytes()).hexdigest()}:
        raise ValueError("Judge changed during the campaign")
    logfile=root/"judge.jsonl"
    old=[r for r in read_rows(logfile) if "metrics" in r]
    cache={r["hash"]:r for r in old if "reuse" not in r}
    done={r["jobId"]:r["hash"] for r in old}
    attempted=set()
    stopping=False
    def stop(*_):
        nonlocal stopping
        stopping=True
    signal.signal(signal.SIGTERM,stop)
    signal.signal(signal.SIGINT,stop)
    signal.signal(signal.SIGUSR1,stop)

    def selected(job):
        tag=job["jobId"]
        return (job["path"]=="agent" and tag.split(".")[0] in args.labels
                and tag not in attempted and (not args.ids or job["questionId"] in args.ids))

    def commit(record):
        if "metrics" in record:
            cache.setdefault(record["hash"],record)
            done[record["jobId"]]=record["hash"]
        with logfile.open("a") as f:
            print(json.dumps(record,ensure_ascii=False),file=f,flush=True)
        print(record["jobId"],record["ms"],record.get("error",
              record.get("metrics",{}).get("faithfulness")),flush=True)

    def reuse(row,key):
        entry=cache[key]
        info=dict(reuse=entry["jobId"],verdict=entry["verdict"],ms=0,
                  usage={"prompt_tokens":0,"completion_tokens":0})
        commit(make_entry(row,key,info,args.slots))

    flights={}
    joined={}
    def status():
        state={"slots":args.slots,"active":len(flights),"started":time.time(),
               "waitingOnSameInput":sum(map(len,joined.values()))}
        tmp=root/"judge-state.next"
        tmp.write_text(json.dumps(state))
        tmp.replace(root/"judge-state.json")

    def complete():
        ready,_=wait(flights,return_when=FIRST_COMPLETED)
        for f in ready:
            row,key=flights.pop(f)
            rec=make_entry(row,key,f.result(),args.slots)
            commit(rec)
            for waiting in joined.pop(key):
                if key in cache:
                    reuse(waiting,key)
                else:
                    commit(dict(jobId=waiting["job"]["jobId"],hash=key,model=MODEL,concurrency=args.slots,
                                reuse=rec["jobId"],error="same adjudication failed",ms=0))
        status()

    status()
    last_size=-1
    with ThreadPoolExecutor(max_workers=args.slots) as pool:
        while not stopping:
            finished=not args.follow or args.follow.is_file()
            size=(root/"observations.jsonl").stat().st_size
            if size!=last_size or finished:
                last_size=size
                rows=load_scored(args.data,root,select=selected,growing=not finished)
                for row in rows:
                    if stopping:break
                    tag=row["job"]["jobId"]
                    attempted.add(tag)
                    if not row["metrics"]["success"]:
                        continue
                    body=json.dumps(payload(row),ensure_ascii=False,separators=(",",":")).encode()
                    key=hashlib.sha256(body).hexdigest()
                    if tag in done:
                        if done[tag]!=key:
                            raise ValueError("judge input changed for "+tag)
                        continue
                    while len(flights)>=args.slots and not stopping:
                        complete()
                    if stopping:break
                    if key in cache:
                        reuse(row,key)
                    elif key in joined:
                        joined[key].append(row)
                    else:
                        joined[key]=[]
                        flights[pool.submit(submit,body,args.port)]=(row,key)
                        status()
            while flights:
                complete()
            if finished or stopping:break
            time.sleep(3)


if __name__=="__main__":
    p=argparse.ArgumentParser()
    p.add_argument("data",type=Path)
    p.add_argument("root",type=Path)
    p.add_argument("--labels",nargs="+",required=True)
    p.add_argument("--ids",nargs="+")
    p.add_argument("--slots",type=int,required=True)
    p.add_argument("--port",type=int,default=18084)
    p.add_argument("--follow",type=Path)
    main(p.parse_args())
