"""Build the offload retest from the original sealed exam, without credentials."""
import json
import sys
from pathlib import Path

from comparison_cases import LANES, compact, digest, fixture
from comparison_holdout import question

root = Path(__file__).resolve().parents[3]
records = root / "docs/measurements/context-prompt-2026-11-26"
manifest = json.loads((records / "manifest.json").read_text(encoding="utf-8"))
samples = json.loads((records / "样本.json").read_text(encoding="utf-8"))
cases = []
for index in range(3):
    case = fixture(index)
    assert digest(compact(case["packets"] + [case["tail"]])) == manifest["cases"][index]["history"]
    prompt, expected = question(index)
    rows = [r for r in samples if r["index"] == index]
    summaries = {
        lane: {
            r["group"]: next(s["output"]["content"] for s in r["steps"] if s["stage"] == "summary2")
            for r in rows if r["lane"] == lane and r["group"] != "full"
        } for lane in LANES
    }
    cases.append(dict(name=case["case"], packets=case["packets"], tail=case["tail"],
                      question=prompt, expected=expected, batch=(1, 2, 1)[index], summaries=summaries))
output = Path(sys.argv[1])
with output.open("x", encoding="utf-8") as target:
    json.dump(cases, target, ensure_ascii=False)
