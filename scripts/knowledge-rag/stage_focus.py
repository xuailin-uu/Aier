"""Check focused-query execution through host receipts and local embedding logs."""
import json
import os
from pathlib import Path
import subprocess
import sys

from run import read_rows


def main(host, root, activity, output, label):
    db = root/"extra"
    data = root/"sources-extra"
    if not (db/".isolated-rag").is_file():
        raise ValueError("isolated fixture missing")
    question = next(c["question"] for c in read_rows(data/"cases.jsonl") if c["questionId"]=="N04")
    cases = [
        (question, False, 1, None),
        (question, True, 1, None),
        ('标签是“pier”的资料中，'+question,True,3, "pier"),
        ("桐木桥的限速是多少？",True,1,None),
    ]
    jobs = [dict(jobId=f"{label}.retrieval.F{i}.C.1",path="retrieval",questionId=f"F{i}",group="C",
                 question=q,knowledgeBaseIds=["east","west"],options=dict(adaptive=on,topK=k,
                 mode="hybrid",candidateCount=10),all=True)
            for i,(q,on,k,_) in enumerate(cases)]
    ids = json.loads((db/"ids.json").read_text())
    old = {r["job"]["jobId"]:r for r in read_rows(db/"observations.jsonl")}
    if not all(j["jobId"] in old for j in jobs):
        (db/"jobs.jsonl").write_text("".join(json.dumps(j, ensure_ascii=False)+"\n" for j in jobs if j["jobId"] not in old))
        env = dict(os.environ, TOOLBOX_RAG_RUN=str(db.resolve()), TOOLBOX_RAG_DATA=str(data.resolve()),
                   TOOLBOX_RAG_STAGE="queries")
        subprocess.run([host,"knowledge_rag_local_e2e","--ignored","--nocapture"],env=env,check=True)
    current = {r["job"]["jobId"]:r for r in read_rows(db/"observations.jsonl")}
    logs = list(read_rows(activity))
    checks = []
    for j,case in zip(jobs,cases):
        r = current[j["jobId"]]
        assert j == r["job"]
        receipt = r["result"]["receipt"]
        chosen = [h for h in receipt["hits"] if "citation" in h]
        assert chosen and len(chosen) <= case[2]
        if case[3]:
            assert all(h["documentId"]==ids["documents"][case[3]] for h in receipt["hits"])
        calls = [x for x in logs if r["startedAtMs"]<=x["at"]*1000<r["finishedAtMs"]+1 and x["path"]=="/v1/embeddings"]
        assert all(x["ok"] for x in calls)
        checks.append(dict(inputs=sum(x["inputs"] for x in calls),cited=len(chosen),observation=r))
    output.write_text(json.dumps(checks,ensure_ascii=False,indent=2))
    actual = [check["inputs"] for check in checks]
    print("embedding inputs",actual)
    assert actual==[1,2,2,1]


if __name__=="__main__":
    main(*map(Path,sys.argv[1:5]),sys.argv[5])
