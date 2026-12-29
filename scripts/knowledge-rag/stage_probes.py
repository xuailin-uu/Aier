"""Additional RAG checks with independent data. Never use the primary chat fixture here."""
import argparse
import hashlib
import json
from pathlib import Path
from statistics import median
import subprocess
import sys

from run import read_rows


def write(path, rows):
    path.write_text("".join(json.dumps(r, ensure_ascii=False)+"\n" for r in rows), encoding="utf8")


def fixture(data):
    data.mkdir(parents=True, exist_ok=True)
    (data/"sources").mkdir(exist_ok=True)
    books = {"east": "交通规程", "west": "现场记录"}
    (data/"libraries.json").write_text(json.dumps([
        {"knowledgeBaseId": key, "name": value} for key,value in books.items()
    ], ensure_ascii=False), encoding="utf8")
    articles = [
        ("east","route","渡口调度 v1","---\nauthor: 林声\nversion: v1\ndate: 2024-02-17\n---\n# 旧版\n榛溪渡口使用短码 FW-304，东栈桥核验。"),
        ("east","change","渡口调度 v2","---\nauthor: 江洋\nversion: v2\ndate: 2025-02-17\n---\n# 新版\n榛溪渡口使用短码 FW-408，西栈桥核验。"),
        ("west","pier","检修记录","榛溪渡口的夜间联络电台工作在第六频道。"),
        ("east","pass","桐木桥","桐木桥的限速为每小时十公里。"),
        ("west","exhibit","桥梁展","桐木桥模型的展示比例是 1 比 35。"),
        ("west","shift","清单","夜班交接由值守员填写蓝卡。"),
        ("west","ticket","验票","旅客携车时需补领黄色车票。"),
        ("east","long","航材存放手册","\n".join(
            f"## 仓库 {i}\n"+("备件需避光、保持通风，存放标签朝外。"*16)+
            ("备用探头 SKY-442 的校验间隔为十一个月。" if i==48 else f"这里存放物料 HH-{1000+i}。")
            for i in range(96))),
    ]
    manifest=[]
    for library, doc, name, text in articles:
        relative="sources/"+name+".md"
        path=data/relative
        path.write_text(text,encoding="utf8")
        manifest.append(dict(knowledgeBaseId=library, documentId=doc, path=relative,format="md",
                             sha256=hashlib.sha256(path.read_bytes()).hexdigest(),origin="synthetic"))
    write(data/"manifest.jsonl",manifest)
    questions=[
        ("标签是“change”的资料中，榛溪渡口使用什么短码？",["FW-408"],["FW-304"]),
        ("作者为“林声”的资料中，榛溪渡口使用什么短码？",["FW-304"],["FW-408"]),
        ("比较榛溪渡口 v1 和 v2 的核验地点。",["东栈桥","西栈桥"],[]),
        ("榛溪渡口夜间电台用哪个频道？旅客携车需要补领什么票？夜班交接填写什么卡？",["第六频道","黄色车票","蓝卡"],[]),
        ("桐木桥的限速是多少？",["每小时十公里"],[]),
        ("备用探头 SKY-442 的校验间隔是多久？",["十一个月"],[]),
        ("标签是“empty”的资料中，榛溪渡口使用什么短码？",[],["FW-304","FW-408"]),
        ("榛溪渡口使用的短码和夜间工作频道分别是什么？",["第六频道","FW-408"],[]),
    ]
    write(data/"cases.jsonl",[dict(questionId=f"N{i:02d}",question=q,knowledgeBaseIds=list(books),
         requiresPdf=False,split="holdout",required=want,forbidden=bad)
         for i,(q,want,bad) in enumerate(questions,1)])


def probe(binary,root,stage):
    data=root/"sources-extra"
    db=root/"extra"
    runner=Path(__file__).with_name("run.py")
    if not data.exists():
        fixture(data)
    if not (db/"stages.jsonl").exists():
        subprocess.run([sys.executable,runner,binary,data,db,"ingest"],check=True)
    rows=list(read_rows(db/"ingest.jsonl"))
    assert len(rows)==8 and all(r["status"]=="completed" for r in rows)
    cases={c["questionId"]:c for c in read_rows(data/"cases.jsonl")}
    label=f"extra{stage}"
    jobs=[]
    for trial in range(1,6):
        for key,c in cases.items():
            opt=dict(mode="hybrid",candidateCount=10)
            if stage>=3:
                opt["adaptive"]=True
            jobs.append(dict(jobId=f"{label}.retrieval.{key}.C.{trial}",path="retrieval",questionId=key,
                group="C",question=c["question"],knowledgeBaseIds=c["knowledgeBaseIds"],options=opt,all=True))
    out=root/f"s{stage}"
    out.mkdir(exist_ok=True)
    past={r["job"]["jobId"]:r for r in read_rows(db/"observations.jsonl")}
    write(db/"jobs.jsonl",[j for j in jobs if j["jobId"] not in past])
    import os
    if (db/"jobs.jsonl").stat().st_size:
        env=dict(os.environ,TOOLBOX_RAG_RUN=str(db.resolve()),TOOLBOX_RAG_DATA=str(data.resolve()),TOOLBOX_RAG_STAGE="queries")
        subprocess.run([binary,"knowledge_rag_local_e2e","--ignored","--nocapture"],env=env,check=True)
    done={r["job"]["jobId"]:r for r in read_rows(db/"observations.jsonl")}
    results=[]
    for j in jobs:
        row=done[j["jobId"]]
        assert row["job"]==j
        c=cases[j["questionId"]]
        r=row["result"]
        hits=[h for h in r.get("receipt",{}).get("hits",[]) if "citation" in h]
        text="\n".join(h["text"] for h in hits)
        ok="receipt" in r and all(w in text for w in c["required"]) and not any(w in text for w in c["forbidden"])
        results.append(dict(id=j["questionId"], passed=ok, k=len(hits), ms=r.get("elapsedMs"),
                            warnings=r.get("receipt",{}).get("warnings",[])))
    write(out/"extra-raw.jsonl",[done[j["jobId"]] for j in jobs])
    write(out/"extra.jsonl",results)
    print("N",len(results),"bad status",sum(r["ms"] is None for r in results),
          "chunks",sum(x["doc"]["chunkCount"] for x in rows))
    for q in cases:
        sub=[r for r in results if r["id"]==q]
        print(q,sum(r["passed"] for r in sub),[r["ms"] for r in sub],
              median(r["ms"] for r in sub if r["ms"] is not None) if any(r["ms"] is not None for r in sub) else None)


if __name__=="__main__":
    p=argparse.ArgumentParser()
    p.add_argument("binary",type=Path)
    p.add_argument("root",type=Path)
    p.add_argument("stage",type=int,choices=range(7))
    a=p.parse_args()
    probe(a.binary,a.root,a.stage)
