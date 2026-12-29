from pathlib import Path
import json
import sys
from run import read_rows

root=Path(sys.argv[1])
stats={}
parents=list(read_rows(root/"parents.jsonl"))
if parents:
    parent,child=parents[-2:]
    def match(row):
        return next(h for h in row["result"]["receipt"]["hits"] if "citation" in h and "SKY-442" in h["text"])
    a,b=match(parent),match(child)
    assert a["documentId"]==b["documentId"] and a["version"]==b["version"]
    assert a["startOffset"]<=b["startOffset"]<b["endOffset"]<=a["endOffset"]
    assert b["text"] in a["text"] and len(b["text"])<len(a["text"])
    stats["parent"]=[{k:h[k] for k in ("startOffset","endOffset","location","text")} for h in (a,b)]
for file in ("scale","focus"):
    path=root/(file+".json")
    if path.exists():
        stats[file]=json.loads(path.read_text())
if "focus" in stats:
    stats["focus"]=[{"inputs":r["inputs"],"cited":r["cited"],"question":r["observation"]["job"]["question"]} for r in stats["focus"]]
(root/"supplement.json").write_text(json.dumps(stats,ensure_ascii=False,indent=2))
