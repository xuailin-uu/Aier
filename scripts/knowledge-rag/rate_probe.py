"""Rate test using an equal batch of synthetic prompts, separate from quality scoring."""
import argparse
from concurrent.futures import ThreadPoolExecutor
import http.client
import json
from pathlib import Path
import statistics
import time
import threading


def call(i, lane, args):
    begin = time.monotonic()
    q = f"单号 XY{args.block}{i:03d}。列出这份虚构的入库清单中需要复核的字段，并说明如何对照两处来源。\n"
    text = "".join(f"记录 {i}-{k} 已登记仓号、批次和到货件数，数量 {11*k+i}，附件附复核单。\n" for k in range(args.rows))
    payload = {"model":args.model, "temperature":0, "stream":False, "ignore_eos":True,
               "max_tokens":args.output, "messages":[{"role":"user","content":q+text}]}
    c = http.client.HTTPConnection("127.0.0.1",args.port+(lane if args.stripe else 0),timeout=180)
    try:
        c.request("POST","/v1/chat/completions",json.dumps(payload,ensure_ascii=False).encode(),
                  {"Content-Type":"application/json"})
        response=c.getresponse()
        data=json.loads(response.read())
        if response.status!=200:
            raise ValueError(f"server error {response.status}")
        usage=data["usage"]
        return dict(i=i,lane=lane,ms=round(1000*(time.monotonic()-begin),1),
                    full=usage["prompt_tokens"],processed=data.get("timings",{}).get("prompt_n"),
                    generated=usage["completion_tokens"])
    except (OSError,ValueError,KeyError,http.client.HTTPException) as exc:
        return dict(i=i,lane=lane,error=type(exc).__name__)
    finally:
        c.close()


def sample(width,args,warm=False):
    ready=threading.Barrier(width)
    def work(lane):
        ready.wait()
        return [call(i,lane,args) for i in range(lane,args.n if not warm else width,width)]
    start=time.time()
    with ThreadPoolExecutor(max_workers=width) as threads:
        rows=[r for group in threads.map(work,range(width)) for r in group]
    elapsed=time.time()-start
    valid=[r for r in rows if "error" not in r and r["generated"]==args.output]
    info=dict(model=args.model,start=start,seconds=round(elapsed,3),warm=warm,width=width,planned=len(rows),
              valid=len(valid),requestsPerMinute=round(len(valid)*60/elapsed,2),
              decodePerSecond=round(sum(r["generated"]for r in valid)/elapsed,2),
              medianMs=statistics.median(r["ms"] for r in valid) if valid else None)
    with args.file.open("a") as f:
        print(json.dumps({**info,"samples":rows}),file=f,flush=True)
    print(json.dumps(info),flush=True)
    return info


if __name__=="__main__":
    p=argparse.ArgumentParser()
    p.add_argument("file",type=Path)
    p.add_argument("--model",default="qwen3-1.7b")
    p.add_argument("--port",type=int,default=18140)
    p.add_argument("--stripe",action="store_true")
    p.add_argument("--width",type=int,nargs="+",default=[1,2,3])
    p.add_argument("--rows",type=int,default=12)
    p.add_argument("--output",type=int,default=32)
    p.add_argument("--n",type=int,default=6)
    args=p.parse_args()
    args.block = 0
    sample(max(args.width),args,True)
    for block, width in enumerate(args.width,1):
        # Distinct prefixes prevent a full prompt-cache hit after warm-up.
        args.block = block
        sample(width,args)
