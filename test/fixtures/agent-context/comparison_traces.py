"""Publish synthetic measured requests after timing, then reconcile the hosted LLM leaves."""
import argparse
import datetime as dt
import json
import time
import urllib.error
import urllib.request
from pathlib import Path
from uuid import UUID

from compare_prompts import env_file
from comparison_cases import compact
from readback import NoRedirect, reader


def order(row):
    moment = dt.datetime.fromisoformat(row["start"])
    return moment.strftime("%Y%m%dT%H%M%S%fZ") + row["id"]


def usage_metadata(usage):
    out = {"input_tokens":usage["prompt_tokens"],"output_tokens":usage["completion_tokens"],
           "total_tokens":usage["total_tokens"]}
    cached = (usage.get("prompt_tokens_details") or {}).get("cached_tokens")
    if cached is not None:
        out["input_token_details"] = {"cache_read":cached}
    return out


def records(run, project, fingerprint):
    root = run["id"]
    common = {"runKind":"live-test","suiteVersion":run.get("suite","context-prompt-2026-11-26"),"taskTags":["T09"],
              "build":"e35a98e","caseId":run["case"],"seed":run["index"],"fixtureHash":fingerprint,
              "attempt":1,"lane":run["lane"],"group":run["group"],"thread_id":root}
    parent = {"id":root,"trace_id":root,"dotted_order":order(run),"session_name":project,
              "name":run.get("suite","T09 context prompt comparison"),"run_type":"chain","start_time":run["start"],"end_time":run["end"],
              "inputs":{"case":run["case"],"group":run["group"],"lane":run["lane"]},
              "outputs":{"answers":run["answers"],"score":run["score"]},"extra":{"metadata":common}}
    rows = [parent]
    for n, step in enumerate(run["steps"]):
        result = {"result":step.get("response")}
        if step.get("usage"):
            result["usage_metadata"] = usage_metadata(step["usage"])
        extra = dict(common,step=n)
        if step["kind"]=="llm":
            extra["ls_model_name"] = run["model"]
        row = {"id":step["id"],"trace_id":root,"parent_run_id":root,"session_name":project,
               "dotted_order":order(run)+"."+order(step),"run_type":step["kind"],"name":step["stage"],
               "start_time":step["start"],"end_time":step["end"],"inputs":step["input"],
               "outputs":result,"extra":{"metadata":extra}}
        if step.get("error"):
            row["error"]=step["error"]
        rows.append(row)
    if run.get("error"):
        parent["error"]=run["error"]
    return rows


def post(upload, resource, payload):
    request=urllib.request.Request(upload["endpoint"]+resource,data=compact(payload).encode(),headers=upload["headers"])
    for attempt in range(5):
        try:
            with upload["client"].open(request,timeout=30) as reply:
                body=reply.read()
                return json.loads(body) if body else {}
        except urllib.error.HTTPError as error:
            if error.code not in (408,429,500,502,503,504) or attempt==4:
                raise
            delay=error.headers.get("Retry-After")
            time.sleep(float(delay) if delay and delay.isdigit() else min(60,5*2**attempt))
        except (OSError,TimeoutError):
            if attempt==4:
                raise
            time.sleep(2**attempt)


def transfer(run, manifest, upload):
    rows=records(run,upload["project"],manifest["cases"][run["index"]]["history"])
    root=rows[0]["id"]
    try:
        post(upload,"/runs/batch",{"post":rows,"patch":[]})
    except urllib.error.HTTPError as error:
        # A previous upload may already have completed before its readback was throttled.
        if error.code!=409:
            raise
    deadline=time.monotonic()+120
    ids=[r["id"] for r in rows]
    while True:
        result=post(upload,"/runs/query",{"id":ids,"limit":len(ids),
            "select":["id","trace_id","parent_run_id","end_time","inputs","outputs","total_cost","status","session_id"]})
        returned={r["id"]:r for r in result["runs"]}
        if set(returned)==set(ids) and all(r.get("end_time") for r in returned.values()):
            metered=[s["id"] for s in run["steps"] if s.get("usage")]
            if all(returned[i].get("total_cost") is not None for i in metered) or time.monotonic()>deadline-3:
                break
        if time.monotonic()>deadline:
            raise TimeoutError("hosted_trace_incomplete")
        time.sleep(3)
    top=returned[root]
    assert top["outputs"]["score"]==run["score"]
    register = []
    for step in run["steps"]:
        child = returned[step["id"]]
        assert child["parent_run_id"]==root and child["trace_id"]==root and child.get("end_time")
        assert child["inputs"]==step["input"] and child["outputs"]["result"]==step["response"]
        if step.get("usage"):
            assert child["outputs"]["usage_metadata"]==usage_metadata(step["usage"])
        register.append({"id":step["id"],"kind":step["kind"],"hostedUsd":child.get("total_cost"),"status":child["status"]})
    return {"id":root,"tracePath":top.get("app_path"),"projectId":top["session_id"],"leaves":register}


def main():
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument("directory",type=Path)
    parser.add_argument("--environment",required=True,type=Path)
    parser.add_argument("--follow",action="store_true")
    args=parser.parse_args()
    config=env_file(args.environment)
    endpoint=config["LANGSMITH_CODEX_ENDPOINT"].rstrip("/")
    reader(args.environment)  # Validates the exact hosted endpoint before any transmission.
    headers={"Content-Type":"application/json","x-api-key":config["LANGSMITH_CODEX_API_KEY"]}
    if config.get("LANGSMITH_CODEX_WORKSPACE_ID"):
        headers["x-tenant-id"]=str(UUID(config["LANGSMITH_CODEX_WORKSPACE_ID"]))
    upload={"client":urllib.request.build_opener(NoRedirect()),"endpoint":endpoint,"headers":headers,
            "project":config["LANGSMITH_CODEX_PROJECT"]}
    out=args.directory/"hosted.jsonl"
    done={v["id"] for v in map(json.loads,out.read_text().splitlines())} if out.exists() else set()
    manifest=json.loads((args.directory/"manifest.json").read_text())
    idle=time.monotonic()
    while True:
        for run in map(json.loads,(args.directory/"runs.jsonl").read_text(encoding="utf-8").splitlines()):
            if run["id"] in done:
                continue
            result=transfer(run,manifest,upload)
            with out.open("a",encoding="utf-8") as f:
                f.write(compact(result)+"\n")
            done.add(run["id"])
            print("verified",len(done),run["id"],len(result["leaves"]),flush=True)
            idle=time.monotonic()
        if not args.follow or len(done)==36:
            return
        if time.monotonic()-idle>450:
            raise TimeoutError("no new completed workflows")
        time.sleep(3)


if __name__=="__main__":
    main()
