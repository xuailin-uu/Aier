"""Run a real host, vector store and Agent against a loopback-only deterministic model.

Uses a private snapshot of a test corpus. No customer database, endpoint,
network credentials or direct filesystem tool is involved.
"""
import argparse
from contextlib import closing
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
import os
from pathlib import Path
import re
import sqlite3
import subprocess
from threading import Thread
from time import monotonic, sleep, time

from campaign import PROJECT
from parallel import snapshot
from run import read_rows


def texts(content):
    if isinstance(content,str):
        yield content
    elif isinstance(content,list):
        for item in content:
            yield from texts(item)
    elif isinstance(content,dict):
        yield from texts(content.get("text"))


class Provider(BaseHTTPRequestHandler):
    def log_message(self,*_):
        pass

    def do_POST(self):
        if self.path!="/v1/chat/completions":
            self.send_error(404)
            return
        root=self.server.root
        stage=(root/"history-step").read_text()
        body=json.loads(self.rfile.read(int(self.headers["Content-Length"])))
        content="\n".join(s for msg in body["messages"] for s in texts(msg.get("content")))
        blocks=re.findall(r"<knowledge>\s*(\{.*?\})\s*</knowledge>",content,re.S)
        bundles=[json.loads(s) for s in blocks]
        passages=[p for block in bundles for p in block.get("passages",[])]
        schemas=sum(t.get("function",{}).get("name")=="knowledge_search" for t in body.get("tools",[]))
        summary=dict(step=stage,schemas=schemas,currentPrompt=content.count("本轮限定知识库问答"),
                     materials=len(bundles),sourceCount=len(passages),
                     scopes=sorted({p["library"] for p in passages}),
                     references=[p["ref"] for p in passages],
                     priorTools=sum(m.get("role")=="tool" and '"passages"' in str(m.get("content"))
                                    for m in body["messages"]))
        with (root/"history-wire.jsonl").open("a") as stream:
            print(json.dumps(summary,ensure_ascii=False),file=stream)
        if stage=="interrupt":
            (root/"history-blocked").touch()
            until=monotonic()+90
            while not (root/"history-release").is_file():
                if monotonic()>until:
                    self.send_error(408)
                    return
                sleep(.1)
        try:
            self.send_response(200)
            self.send_header("Content-Type","text/event-stream")
            self.send_header("Connection","close")
            self.end_headers()
            if passages:
                parts=["[K","1]"," 已核对本轮依据。"]
            else:
                parts=["本轮未附加资料。"]
            for index,part in enumerate([*parts,None]):
                delta={"role":"assistant"} if index==0 else {}
                if part is not None:
                    delta["content"]=part
                packet=dict(id="fixture-history",object="chat.completion.chunk",created=int(time()),
                            model=body.get("model"),choices=[dict(index=0,delta=delta,
                            finish_reason=None if part is not None else "stop")])
                self.wfile.write(("data: "+json.dumps(packet)+"\n\n").encode())
                self.wfile.flush()
            self.wfile.write(b"data: [DONE]\n\n")
        except (BrokenPipeError,ConnectionResetError):
            if stage!="interrupt":
                raise
        finally:
            self.close_connection=True


def verify(target):
    trace=list(read_rows(target/"history-wire.jsonl"))
    done=list(read_rows(target/"history-checks.jsonl"))
    expected={"first","regenerate","switch","clear","branchClear","other","interrupt","retry","resume"}
    if {t["step"] for t in trace}!=expected:
        raise ValueError("Missing or unexpected HTTP request stage")
    first=trace[0]["scopes"]
    if len(first)!=1:
        raise ValueError("No unambiguous first scope")
    for t in trace:
        label=t["step"]
        selected=label not in {"clear","branchClear","other"}
        if (t["schemas"],t["currentPrompt"],t["materials"],t["priorTools"])!=(int(selected),int(selected),int(selected),0):
            raise ValueError("Prior tools or stale evidence on "+label)
        if selected:
            if (len(t["scopes"])!=1 or (t["scopes"]!=first)!=(label=="switch")
                    or not 1<=t["sourceCount"]<=2 or t["references"][0]!="[K1]"):
                raise ValueError("Changed scope or wrong numbering on "+label)
        elif t["references"] or t["scopes"]:
            raise ValueError("Unselected reply saw evidence")
    passed={r["check"]for r in done}
    if passed!=(expected-{"interrupt"})|{"cancel","branchHistory"}:
        raise ValueError("Host evidence incomplete")
    print("verified",len(trace),"requests",len(done),"host checks")


def main():
    parser=argparse.ArgumentParser()
    for name in ("binary","data","source","target"):
        parser.add_argument(name,type=Path)
    args=parser.parse_args()
    root=args.target.resolve()
    if root.exists() or not (args.source/".isolated-rag").exists():
        raise ValueError("Require a new test path and an isolated source")
    snapshot(args.source,root)
    with ThreadingHTTPServer(("127.0.0.1",0),Provider) as server:
        server.root=root
        host,port=server.server_address
        with closing(sqlite3.connect(root/"isolated-rag.sqlite")) as session:
            with session:
                result=session.execute("UPDATE ai_providers SET base_url=? WHERE base_url=?",
                      (f"http://{host}:{port}/v1","http://127.0.0.1:18086/v1"))
                if result.rowcount!=1:
                    raise ValueError("Not the local benchmark provider")
        listener=Thread(target=server.serve_forever)
        listener.start()
        try:
            env=dict(os.environ,TOOLBOX_RAG_RUN=str(root),TOOLBOX_RAG_DATA=str(args.data.resolve()),
                     TOOLBOX_RAG_STAGE="history",no_proxy="localhost,127.0.0.1",NO_PROXY="localhost,127.0.0.1")
            with (root/"host.log").open("w") as log:
                result=subprocess.run([args.binary.resolve(),"knowledge_rag_local_e2e","--ignored","--nocapture"],
                                      cwd=PROJECT,env=env,stdout=log,stderr=subprocess.STDOUT)
            if result.returncode:
                raise RuntimeError(f"Isolated host exit {result.returncode}. See {root/'host.log'}")
        finally:
            (root/"history-release").touch()
            server.shutdown()
            listener.join()
    verify(root)


if __name__=="__main__":
    main()
