"""Compare Qdrant candidate access on the isolated, versioned long-document fixture."""
import json
from pathlib import Path
import statistics
import sys
import time
import urllib.request

from run import read_rows


def request(url, body=None):
    raw = json.dumps(body).encode() if body is not None else None
    req = urllib.request.Request("http://127.0.0.1:" + url, data=raw, headers={"Content-Type":"application/json"})
    start = time.monotonic_ns()
    with urllib.request.urlopen(req, timeout=30) as response:
        data = response.read()
    return json.loads(data), (time.monotonic_ns()-start)/1e6, len(data)


def run(base):
    db = base/"extra"
    assert (db/".isolated-rag").is_file()
    ids = json.loads((db/"ids.json").read_text())
    doc = ids["documents"]["long"]
    lib = ids["libraries"]["east"]
    url = "16333/collections"
    suffix = "dt_" + doc.replace("-", "")
    collection, = [c["name"] for c in request(url)[0]["result"]["collections"] if c["name"].endswith(suffix)]
    url += "/" + collection
    meta = request(url)[0]["result"]
    count = meta["points_count"]
    assert count == 96
    question, = [c["question"] for c in read_rows(base/"sources-extra/cases.jsonl") if c["questionId"]=="N06"]
    vector = request("18082/v1/embeddings",dict(model="bge-small-zh-v1.5",input=[question]))[0]["data"][0]["embedding"]
    conditions = [dict(key=k,match={"value":v}) for k,v in [("knowledgeBaseId",lib),("documentId",doc)]]
    variants = [("full", count, True), ("top",10,True), ("auto",10,False)]
    rows = []
    for trial in range(6):
        offset = trial % len(variants)
        group = {}
        for key,n,exact in variants[offset:] + variants[:offset]:
            data,ms,size = request(url+"/points/query",dict(query=vector,limit=n,with_payload=False,
                with_vector=False,params=dict(exact=exact),filter={"must":conditions}))
            hits = data["result"]["points"]
            assert len(hits)==n and len(set(h["id"] for h in hits))==n
            group[key] = dict(ms=ms,bytes=size,top=[h["id"] for h in hits[:10]])
        if trial:
            rows.append(group)
    summary = {}
    for name,_,_ in variants:
        summary[name] = dict(ms=statistics.median(r[name]["ms"] for r in rows),
            bytes=statistics.median(r[name]["bytes"] for r in rows),
            sameTop10=sum(r["full"]["top"]==r[name]["top"] for r in rows))
    print(json.dumps(dict(count=count,indexed=meta["indexed_vectors_count"],rounds=rows,summary=summary),indent=2))


if __name__ == "__main__":
    run(Path(sys.argv[1]))
