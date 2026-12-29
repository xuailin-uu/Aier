"""Single synthetic question only. No general command, file, or remote provider access."""
import argparse
import json
import os
from pathlib import Path
import shutil
import sqlite3
import subprocess
import sys

from run import read_rows
from wire_audit import inspect


def output(data):
    print(json.dumps(data, ensure_ascii=False))


def main():
    p = argparse.ArgumentParser()
    p.add_argument("data",type=Path)
    p.add_argument("db",type=Path)
    p.add_argument("run",type=Path)
    p.add_argument("action",choices=["menu","playback","live"])
    p.add_argument("--binary",type=Path)
    args=p.parse_args()
    scope=args.db.resolve()
    if not (scope/".isolated-rag").is_file():
        raise ValueError("Missing isolation marker")
    ids=json.loads((scope/"ids.json").read_text())
    case=next(r for r in read_rows(args.data/"cases.jsonl") if r["questionId"]=="Q003")
    assert case["split"]=="dev" and not case["requiresPdf"]
    libraries=[dict(id=ids["libraries"][kb["knowledgeBaseId"]],name=kb["name"],
                    embeddingModelId=ids["embedding"],embeddingDimensions=512)
               for kb in json.loads((args.data/"libraries.json").read_text())]
    allowed=[ids["libraries"][key] for key in case["knowledgeBaseIds"]]
    if args.action=="menu":
        output(dict(libraries=libraries,question=case["question"],selected=allowed))
        return
    body=json.load(sys.stdin)
    assert body["content"]==case["question"] and not body["attachmentIds"]
    selection=body["knowledge"]
    assert selection["scope"]==dict(kind="selected",ids=allowed)
    options=selection["options"]
    assert set(options).issubset({"candidateCount","topK","vectorWeight","neighborCount",
                                    "deduplicate","mode","rerankCount","rerank","rerankThreshold","threshold"})
    accelerated=(scope/"transport.json").is_file() and json.loads(
        (scope/"transport.json").read_text()).get("kind")=="vulkan"
    target=args.run.resolve()
    replay=args.action=="playback"
    if not replay:
        assert args.binary and args.binary.is_file()
        # The browser controls neither the launched program nor its arguments.
        assert options["candidateCount"]==8 and options["topK"]==2
        assert options["vectorWeight"]==0.7 and options["deduplicate"] is False
        assert options["rerank"] is True and options["rerankThreshold"]==0
        assert options["rerankCount"]==6 and options["neighborCount"]==0
        assert options.get("mode","hybrid")=="hybrid"
        target.mkdir(exist_ok=False, parents=True)
        for f in [".isolated-rag","ids.json"]:shutil.copy2(scope/f,target/f)
        with sqlite3.connect("file:"+str(scope/"isolated-rag.sqlite")+"?mode=ro",uri=True) as src:
            with sqlite3.connect(target/"isolated-rag.sqlite") as dest:
                src.backup(dest)
                endpoints={r[0] for r in dest.execute("SELECT base_url FROM ai_providers")}
                chat="http://127.0.0.1:18086/v1" if accelerated else "http://127.0.0.1:18083/v1"
                if endpoints!={"http://127.0.0.1:18082/v1",chat}:
                    raise ValueError("Unexpected model endpoint in test snapshot")
        job=dict(jobId="bridge.agent.Q003.D.1",questionId="Q003",path="agent",group="D",
                 question=body["content"],knowledgeBaseIds=case["knowledgeBaseIds"],options=options)
        (target/"jobs.jsonl").write_text(json.dumps(job,ensure_ascii=False)+"\n")
        env=dict(os.environ,TOOLBOX_RAG_RUN=str(target),TOOLBOX_RAG_DATA=str(args.data.resolve()),
                 TOOLBOX_RAG_STAGE="queries",NO_PROXY="127.0.0.1,localhost",no_proxy="127.0.0.1,localhost")
        with (target/"run.log").open("w") as log:
            subprocess.run([str(args.binary.resolve()),"knowledge_rag_local_e2e","--ignored","--nocapture"],
                           env=env,stdout=log,stderr=subprocess.STDOUT,check=True)
    if not (target/".isolated-rag").is_file():raise ValueError("Expected isolated run")
    row=next(r for r in read_rows(target/"observations.jsonl") if r["job"]["questionId"]=="Q003")
    result=row["result"]
    # The stored replay comes from a prior run of the same development case.
    if replay:
        assert options["candidateCount"]==10 and options["topK"]==3 and options["vectorWeight"]==0.7
        assert options.get("rerank",False)==row["job"]["options"]["rerank"]
    logdir=args.data.parent/"accelerated" if accelerated else args.data.parent
    wire=(target/"wire.jsonl") if replay and (target/"wire.jsonl").is_file() else (logdir/"wire.jsonl")
    audit=inspect(row,list(read_rows(wire,growing=True)),ids)
    assert audit and not audit["anomaly"],audit["anomaly"]
    assert result["storedStatus"]=="completed" and result["verifiedLocators"]>0
    with sqlite3.connect("file:"+str(target/"isolated-rag.sqlite")+"?mode=ro",uri=True) as db:
        data=db.execute("SELECT tool_calls_json,content,agent_task_id FROM ai_chat_messages WHERE id=? AND conversation_id=?",
                        (result["messageId"],result["conversationId"])).fetchone()
        user=db.execute("SELECT id,content FROM ai_chat_messages WHERE conversation_id=? AND role='user'",
                        (result["conversationId"],)).fetchone()
    calls=json.loads(data[0])
    assert data[1]==result["answer"] and user[1]==case["question"]
    docs={}
    lookup={v:k for k,v in ids["documents"].items()}
    hits=[]
    for call in calls:
        receipt=call.get("knowledge")
        if not receipt:continue
        assert receipt["selection"]["scope"]==selection["scope"]
        for k,v in options.items():assert receipt["effective"].get(k)==v,(k,v)
        if not replay:assert receipt["selection"]==selection
        for item in receipt["hits"]:
            assert item["knowledgeBaseId"] in allowed and not item["text"]
            if item.get("citation") is None:continue
            did=item["documentId"]
            source=scope/"parsed"/(lookup[did]+".txt")
            doc=source.read_text()
            start,end=item.get("startOffset"),item.get("endOffset")
            assert isinstance(start,int) and isinstance(end,int) and start<end
            snippet=doc.encode("utf-16-le")[2*start:2*end].decode("utf-16-le")
            original=next(hit for actual in result["receipts"] for hit in actual["hits"]
                          if hit.get("citation")==item["citation"] and hit["documentId"]==did and hit["chunkIndex"]==item["chunkIndex"])
            assert snippet==original["text"]
            docs[did]=doc
            hits.append({k:item[k] for k in ("knowledgeBaseId","documentId","version","startOffset","endOffset")})
    if not replay:
        (target/"boundary.json").write_text(json.dumps(dict(selection=selection,modelRequests=audit,locators=hits),ensure_ascii=False))
    output(dict(taskId=data[2],userId=user[0],query=user[1],id=result["messageId"],content=data[1],calls=calls,
                docs=docs,locators=hits,usage=result["usage"],mode=args.action,wireCount=audit["requests"]))


if __name__=="__main__":
    main()
