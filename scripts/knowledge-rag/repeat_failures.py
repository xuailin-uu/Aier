"""Re-run technical failures separately. Never replace first attempts or change the base cohort."""
import argparse
from collections import deque
from concurrent.futures import ThreadPoolExecutor, wait, FIRST_COMPLETED
import fcntl
import json
from pathlib import Path
import shutil
import subprocess
import sys

from campaign import verified_inputs
from parallel import append, atomic, make_jobs, one, snapshot
from report import classify, guard_result, export_jsonl
from request_roles import reconcile, usage_index
from run import read_rows
from score import load_scored
from wire_audit import inspect


def jobs(records,data,phase,attempt):
    planned={job["jobId"]:job for g in ("BCD","AE") for job in make_jobs(data,phase,g)}
    if phase not in ("nonpdf","full") or attempt<2:
        raise ValueError("Unknown cohort or attempt")
    seen=set()
    targets={}
    for row in records:
        tag=row["job"]["jobId"]
        if tag not in planned:
            continue
        if tag in seen:
            raise ValueError("Duplicate first attempt "+tag)
        seen.add(tag)
        if row["job"]!=planned[tag]:
            raise ValueError("Attempt is not part of this frozen cohort")
        outcome=row["result"]
        status=outcome.get("status","failed")
        if status in ("completed","clarification") and (outcome.get("answer") or "").strip():
            continue
        reason=outcome.get("code") or ("emptyAnswer" if status in ("completed","clarification") else status)
        key="check."+tag.split(".",1)[1].rsplit(".",1)[0]+"."+str(attempt)
        targets[key]=(tag,dict(row["job"],jobId=key),reason)
    if seen!=set(planned):
        raise ValueError("Incomplete primary cohort")
    return targets


def run(args):
    root=args.campaign
    if args.slots<1 or args.attempt<2 or args.observe<=0 or (args.judges is not None and args.judges<1) or not (root/".isolated-rag").is_file():
        raise ValueError("Expected isolated root, positive concurrency and window, new attempt number")
    if not (root/(args.phase+".complete")).exists():
        raise ValueError("Finish the primary phase before repeating failures")
    if args.phase=="nonpdf" and (root/"full-inputs.json").exists() and not args.export_only:
        raise ValueError("The corpus has changed")
    settings=json.loads((root/(args.phase+"-inputs.json")).read_text())
    if any(settings[k]!=v for k,v in verified_inputs(args.data,args.binary).items()):
        raise ValueError("Settings do not match the frozen trial")
    lock=(root/"parallel.lock").open("a")
    fcntl.flock(lock,fcntl.LOCK_EX|fcntl.LOCK_NB)
    retry=root/f"repeat-{args.phase}-{args.attempt}"
    targets=jobs(read_rows(root/"observations.jsonl"),args.data,args.phase,args.attempt)
    if not targets:
        print("No failed runs")
        return
    run_checks(args,settings,targets,retry)


def run_checks(args,settings,targets,retry):
    """Run isolated secondary measurements while the caller owns the campaign lock."""
    root=args.campaign
    retry.mkdir(exist_ok=True)
    for name in ("ids.json","judge-protocol.json"):
        target=retry/name
        if not target.exists():
            shutil.copy2(root/name,target)
        elif target.read_bytes()!=(root/name).read_bytes():
            raise ValueError("Retry corpus changed")
    (retry/".isolated-rag").touch()
    ledger=retry/"observations.jsonl"
    done={r["job"]["jobId"] for r in read_rows(ledger)}
    count=min(args.slots,len(targets))
    record=dict(phase=args.phase,attempt=args.attempt,slots=count,observe=args.observe,
                targets=targets,settings=settings)
    spec=retry/"retry-inputs.json"
    if spec.exists() and json.loads(spec.read_text())!=json.loads(json.dumps(record)):
        raise ValueError("Repeat configuration changed")
    atomic(spec,record)
    if not args.export_only:
        # Isolate writes from the live ledger. In particular, a failed question
        # may have a pending Agent checkpoint. Start from the clean source.
        folders=[retry/"parallel-check"/f"lane-{i}" for i in range(count)]
        for folder in folders:
            snapshot(root,folder)
            dispatch={r["jobId"]:r for r in read_rows(folder/"dispatch.jsonl")}
            for row in read_rows(folder/"observations.jsonl"):
                key=row["job"]["jobId"]
                if key not in targets or row["job"]!=targets[key][1]:
                    raise ValueError("Unexpected job in repeat folder")
                if key not in done:
                    call=dispatch[key]
                    row.update(lane=call["lane"],concurrency=call["concurrency"],dispatched=call["start"],
                               recovered=True,referenceSeconds=call["referenceSeconds"],
                               observationSeconds=call["observationSeconds"])
                    append(ledger,row)
                    done.add(key)
        pending=deque(key for key in targets if key not in done)
        free=deque(range(count))
        active={}
        with ThreadPoolExecutor(max_workers=count) as pool:
            while active or pending:
                while pending and free:
                    key,i=pending.popleft(),free.popleft()
                    future=pool.submit(one,folders[i],i,targets[key][1],args.binary,args.data,count,args.observe)
                    active[future]=i
                ready,_=wait(active,return_when=FIRST_COMPLETED)
                for future in ready:
                    free.append(active.pop(future))
                    row=future.result()
                    append(ledger,row)
                    print(row["job"]["jobId"],row["result"].get("status"),row["result"].get("elapsedMs"),flush=True)
        if args.judges:
            subprocess.run([sys.executable,Path(__file__).with_name("parallel_judge.py"),args.data,retry,
                            "--labels","check","--slots",str(args.judges)],check=True)
    observed=list(read_rows(ledger))
    if len(observed)!=len(targets) or {r["job"]["jobId"] for r in observed}!=set(targets):
        raise ValueError("Incomplete repeat")
    roles=usage_index(retry,observed,["check"])
    scored={r["job"]["jobId"]:r for r in load_scored(args.data,retry)}
    meta=json.loads((retry/"ids.json").read_text())
    wire=[r for r in read_rows(args.wire) if r.get("jobId") in targets]
    results=[]
    receipts=[]
    for row in observed:
        key=row["job"]["jobId"]
        original,config,reason=targets[key]
        if config!=row["job"]:
            raise ValueError("Job settings changed on repeat")
        receipt=reconcile(inspect(row,wire,meta),roles.get(key))
        receipts.append(receipt)
        s=scored[key]
        outcome=s["result"]
        m=s["metrics"]
        flags=classify(s["case"],m,config["group"] in "BCD",receipt,outcome.get("status","failed"))
        results.append(dict(id=original,check=key,reason=reason,status=outcome.get("status","failed"),
                            code=outcome.get("code"),output=outcome.get("answer",""),elapsedMs=outcome.get("elapsedMs"),
                            success=m["success"],rule=m.get("endToEnd"),recall=m.get("recall@sent"),
                            overReference=guard_result(row),billedInput=receipt["billedInput"],
                            billedOutput=receipt["billedOutput"],graded="judge" in s,
                            faithfulness=m.get("faithfulness"),requests=receipt["requests"],
                            protocol=receipt["anomaly"],flags=flags))
    out=args.output
    out.mkdir(exist_ok=True,parents=True)
    for name in ("observations.jsonl","retry-inputs.json","judge.jsonl","judge-protocol.json"):
        if (retry/name).is_file():
            shutil.copy2(retry/name,out/name)
    export_jsonl(out/"wire-checks.jsonl",receipts)
    export_jsonl(out/"wire.jsonl",wire)
    atomic(out/"outcomes.json",dict(phase=args.phase,attempt=args.attempt,records=results))
    print("Repeat outputs",sum(r["success"]for r in results),"/",len(results),flush=True)


if __name__=="__main__":
    parser=argparse.ArgumentParser()
    for key in ("binary","data","campaign","wire","output"):
        parser.add_argument(key,type=Path)
    parser.add_argument("phase",choices=["nonpdf","full"])
    parser.add_argument("--slots",required=True,type=int)
    parser.add_argument("--attempt",required=True,type=int)
    parser.add_argument("--observe",required=True,type=int)
    parser.add_argument("--judges",type=int)
    parser.add_argument("--export-only",action="store_true")
    run(parser.parse_args())
