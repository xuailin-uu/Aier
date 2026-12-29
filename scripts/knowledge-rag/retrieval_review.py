"""Independent, read-only retrieval runs and comparison with Agent preflights."""
import argparse
import hashlib
import json
from pathlib import Path
import subprocess
import sys

from campaign import verified_inputs
from parallel import make_jobs, snapshot, atomic
from run import read_rows
from score import load_scored, summarize


def signature(receipt):
    """Exclude wall-clock times and scores. Include versions, content, rank and citation."""
    fields = ("knowledgeBaseId", "documentId", "version", "chunkIndex", "location",
              "startOffset", "endOffset", "text", "rank", "rerankRank", "citation")
    stable = dict(query=receipt["query"], effective=receipt["effective"],
                  libraries=sorted(lib["id"] for lib in receipt["libraries"]),
                  hits=[{k:h.get(k) for k in fields} for h in receipt["hits"]])
    return hashlib.sha256(json.dumps(stable, sort_keys=True, ensure_ascii=False).encode()).hexdigest()


def compare(rows, observations, phase):
    matched, different, absent = [], [], []
    digest = {(x["job"]["questionId"],x["job"]["group"]):signature(x["result"]["receipt"])
              for x in rows if "receipt" in x["result"]}
    for row in observations:
        j=row["job"]
        if not j["jobId"].startswith(phase+".") or j["path"]!="agent" or j["group"] not in "BCD":
            continue
        reference=digest.get((j["questionId"],j["group"]))
        actual=row["result"].get("receipts",[])
        if not reference or not actual:
            absent.append(j["jobId"])
        elif signature(actual[0]) != reference:
            different.append(j["jobId"])
        else:
            matched.append(j["jobId"])
    return dict(same=len(matched),different=different,unavailable=absent)


def export(data, campaign, folder, output, phase):
    plan = make_jobs(data,phase,"BCD")
    expected = {j["jobId"].replace(phase+".agent.","sweep"+phase+".retrieval."):j for j in plan}
    rows = list(load_scored(data,folder))
    if {r["job"]["jobId"] for r in rows} != set(expected):
        raise ValueError("Cannot publish an incomplete retrieval pass")
    for row in rows:
        job=row["job"]
        if dict(expected[job["jobId"]],jobId=job["jobId"],path="retrieval")!=job:
            raise ValueError("Pass options differ from Agent plan")
        if "receipt" in row["result"]:
            effective=row["result"]["receipt"]["effective"]
            if any(effective.get(k)!=v for k,v in job["options"].items()):
                raise ValueError("Different options on the wire")
    current=compare(rows,read_rows(campaign/"observations.jsonl",growing=True),phase)
    cohorts={}
    for key,include in (
        ("all",lambda c:True),("holdout",lambda c:c["split"]=="holdout"),
        ("dev",lambda c:c["split"]=="dev"),("markdown",lambda c:"md" in c["formats"]),
        ("pdf",lambda c:"pdf" in c["formats"])):
        subset=[row for row in rows if include(row["case"])]
        if not subset:
            continue
        by_question={r["case"]["questionId"]:r["case"] for r in subset}
        positive=[v for v in by_question.values() if v["evidence"]]
        units=sum(min(3,len({u["group"] for u in v["evidence"]})) for v in positive)
        stats=[s for s in summarize(subset) if s["split"]=="all"]
        cohorts[key]=dict(questions=len(by_question), positive=len(positive), units=units, groups=stats)
    settings=json.loads((campaign/(phase+"-inputs.json")).read_text())
    summary=dict(phase=phase, dataset=settings["dataset"], host=settings["host"], profile=settings["profile"],
                 checks=current, planned=len(plan), executed=len(rows), cohorts=cohorts)
    output.mkdir(exist_ok=True,parents=True)
    for basename in ("observations.jsonl","metrics.csv","summary.json"):
        source=folder/basename
        target=output/basename
        if not target.exists():
            tmp=target.with_suffix(".pending")
            tmp.write_bytes(source.read_bytes())
            tmp.replace(target)
        elif source.read_bytes()!=target.read_bytes():
            raise ValueError("Refusing to overwrite a previous retrieval export")
    atomic(output/"review.json",summary)
    print(phase,len(rows),"checked",current["same"],"differences",len(current["different"]),
          "missing",len(current["unavailable"]))
    for s in cohorts["all"]["groups"]:
        print(s["group"],s["successes"],"/",s["count"],{
            k:round(s["fields"][k]["mean"],4) for k in ("precision@1","recall@3","precision@3",
              "returnedPrecision@sent","recall@sent","rr@10","ndcg@3","falseRetrieval") if k in s["fields"]})
    return summary


def main():
    cli=argparse.ArgumentParser()
    for name in ("binary","data","campaign","folder","output"):
        cli.add_argument(name,type=Path)
    cli.add_argument("phase",choices=["nonpdf","full"])
    cli.add_argument("--export-only",action="store_true")
    args=cli.parse_args()
    frozen=json.loads((args.campaign/(args.phase+"-inputs.json")).read_text())
    if any(frozen[k]!=v for k,v in verified_inputs(args.data,args.binary).items()):
        raise ValueError("The model profile or retrieval corpus changed")
    if not args.export_only:
        if args.folder.resolve()==args.campaign.resolve():
            raise ValueError("A private copy of the campaign is required")
        snapshot(args.campaign,args.folder)
        here=Path(__file__).parent
        subprocess.run([sys.executable,here/"run.py",args.binary,args.data,args.folder,"queries",
                        "--label","sweep"+args.phase,"--route","retrieval","--split","all",
                        "--variants","BCD","--n","10","--k","3","--weight","0.7","--threshold","0",
                        *(["--pdf"] if args.phase=="full" else [])],check=True)
        subprocess.run([sys.executable,here/"score.py",args.data,args.folder],check=True)
    export(args.data,args.campaign,args.folder,args.output,args.phase)


if __name__=="__main__":
    main()
