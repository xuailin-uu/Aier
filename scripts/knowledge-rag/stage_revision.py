"""Read only the test's own log and local ONNX input counts. No model calls."""
from pathlib import Path
import sys,json
def lines(path):
    return [json.loads(l) for l in Path(path).read_text().splitlines() if l.strip()]
probe=lines(sys.argv[1])[-7:]
inference=lines(sys.argv[2])
phases={x['phase']:x for x in probe}
assert list(phases)==['initial','same','edited','rollback','tags','read','delete']
def count(r):
    rows=[i for i in inference if r['startMs'] <= i['at']*1000 < r['endMs']+1 and i['path']=='/v1/embeddings']
    assert all(i.get('ok') for i in rows)
    return sum(i['inputs'] for i in rows)
counts={k:count(v) for k,v in phases.items() if 'startMs' in v}
assert counts['initial']==phases['initial']['chunks'],counts
assert counts['edited']==1,counts
assert all(counts[k]==0 for k in ('same','rollback','tags')),counts
print(json.dumps({'actualEmbeddingInputs':counts,'reused':counts['initial']-counts['edited'],'checks':probe},ensure_ascii=False,indent=2))
