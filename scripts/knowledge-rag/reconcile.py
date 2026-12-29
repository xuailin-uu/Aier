"""Independently read every application-created Qdrant point and verify its vector."""
import argparse
import hashlib
import json
import math
from pathlib import Path
from statistics import mean
from urllib.request import build_opener, ProxyHandler, Request

from measures import normalized
from run import read_rows

CLIENT = build_opener(ProxyHandler({}))


def request(path, obj=None, port=16333):
    data = None if obj is None else json.dumps(obj, ensure_ascii=False).encode()
    req = Request(f"http://127.0.0.1:{port}/{path}", data=data, headers={"Content-Type": "application/json"})
    with CLIENT.open(req, timeout=120) as response:
        return json.load(response)


def points(collection):
    options = {"limit": 48, "with_vector": True, "with_payload": True}
    while True:
        page = request("collections/" + collection + "/points/scroll", options)["result"]
        yield from page["points"]
        if page["next_page_offset"] is None:
            return
        options["offset"] = page["next_page_offset"]


def audit(args):
    ids = json.loads((args.root / "ids.json").read_text())
    latest = {r["source"]: r for r in read_rows(args.root / "ingest.jsonl")}
    refs = list(read_rows(args.data / "evidence.jsonl"))
    names = [col["name"] for col in request("collections")["result"]["collections"]]
    for source in read_rows(args.data / "manifest.jsonl"):
        if not args.pdf and source["format"] == "pdf":
            continue
        key = source["documentId"]
        uid = ids["documents"][key]
        row = latest.get(key, {})
        record = {"source": key, "status": row.get("status", "notRun"), "format": source["format"]}
        if row.get("status") != "completed":
            yield record
            continue
        library = ids["libraries"][source["knowledgeBaseId"]]
        doc = row["doc"]
        assert (uid, library) == (doc["id"], doc["knowledgeBaseId"])
        assert source["sha256"] == hashlib.sha256((args.data / source["path"]).read_bytes()).hexdigest()
        collection, = [name for name in names if name.endswith("dt_" + uid.replace("-", ""))]
        config = request("collections/" + collection)["result"]["config"]["params"]["vectors"]
        assert config == {"size": 512, "distance": "Cosine"}, config
        chunks = sorted(points(collection), key=lambda p: p["id"])
        assert len(chunks) == len({point["id"] for point in chunks}) == doc["chunkCount"] > 0
        parsed = (args.root / "parsed" / (key + ".txt")).read_text()
        texts, vectors = [], []
        for point in chunks:
            payload = point["payload"]
            assert (uid, library) == (payload["documentId"], payload["knowledgeBaseId"])
            text = payload["text"]
            assert text and text.strip()
            texts.append(text)
            assert len(point["vector"]) == 512 and all(map(math.isfinite, point["vector"]))
            vectors.append(point["vector"])
        similarities = []
        if args.reembed:
            # Match the ingest batch. INT8 activation scales depend on the input batch.
            for k in range(0, len(texts), 16):
                batch = texts[k:k + 16]
                embeddings = request("v1/embeddings", {
                    "model": "bge-small-zh-v1.5", "input": batch}, port=18082)["data"]
                assert [r["index"] for r in embeddings] == list(range(len(batch)))
                for i, e in enumerate(embeddings):
                    v, w = vectors[k + i], e["embedding"]
                    assert len(v) == len(w)
                    similarities.append(sum(a*b for a, b in zip(v, w)) / math.hypot(*v) / math.hypot(*w))
        relevant = [e for e in refs if e["documentId"] == key]
        anchors = [{"question": e["questionId"], "group": e["group"],
                    "parsed": normalized(e["quote"]) in normalized(parsed),
                    "pointIds": [p["id"] for p, t in zip(chunks, texts) if normalized(e["quote"]) in normalized(t)]}
                   for e in relevant]
        record.update(documentId=uid, knowledgeBaseId=library, collection=collection, points=len(chunks),
                      fileBytes=source["sizeBytes"], pointHashes=[hashlib.sha256(t.encode()).hexdigest() for t in texts],
                      config=config, textLength=len(parsed), foundInSource=sum(t in parsed for t in texts),
                      minCosine=min(similarities, default=None), meanCosine=mean(similarities) if similarities else None,
                      anchors=anchors)
        yield record


if __name__ == "__main__":
    p = argparse.ArgumentParser()
    p.add_argument("data", type=Path)
    p.add_argument("root", type=Path)
    p.add_argument("--pdf", action="store_true")
    p.add_argument("--reembed", action="store_true")
    p.add_argument("--output", default="reconciliation.jsonl")
    args = p.parse_args()
    rows = list(audit(args))
    with (args.root / args.output).open("w", encoding="utf8") as output:
        for row in rows:
            print(json.dumps(row, ensure_ascii=False), file=output)
    anchors = [a for row in rows for a in row.get("anchors", [])]
    print("documents", len(rows), "ready", sum(r["status"] == "completed" for r in rows),
          "points", sum(r.get("points", 0) for r in rows), "anchors", len(anchors),
          "in parsed", sum(a["parsed"] for a in anchors), "in chunks", sum(bool(a["pointIds"]) for a in anchors),
          "min cosine", min((r["minCosine"] for r in rows if r.get("minCosine") is not None), default=None))
