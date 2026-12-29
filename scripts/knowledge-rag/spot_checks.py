"""Analyst spot checks, bound to an exact answer and the numbered passages seen.

The dataset, blind verdict, initial scoring and first-attempt denominator stay
unchanged. An audit can flag an error, never grant a pass to a failed turn.
"""
import hashlib
import json

from run import read_rows

FAILURES = {"错引已核实", "无据断言已核实"}
TYPES = FAILURES | {"规则误扣", "裁判分歧", "遗漏已核实"}


def digest(text):
    return hashlib.sha256(text.encode("utf8")).hexdigest()


def binding(row, texts=None):
    def original(ref):
        return ref["text"] if texts is None else texts[ref["text"]]
    sources = {k: [v["doc"], digest(original(v))] for k, v in row["refs"].items()}
    return digest(json.dumps([row["id"], row["answerSHA"], sources], sort_keys=True))


def apply_audit(path, runs, texts, phases):
    notes = {}
    for raw in read_rows(path):
        if raw["id"].split(".")[0] not in phases:
            continue
        if (raw["id"] in notes or raw["finding"] not in TYPES or not raw["reason"].strip()
                or not raw.get("binding")):
            raise ValueError("Invalid or duplicate audit note")
        notes[raw["id"]] = raw
    for row in runs:
        note = notes.pop(row["id"], None)
        if note and (row["status"] == "notRun" or binding(row, texts) != note["binding"]):
            raise ValueError("Audit belongs to another answer or evidence: " + row["id"])
        row["audit"] = note
        if row["status"] == "notRun":
            continue
        m = row["m"]
        if note:
            row["flags"].append(note["finding"])
        if "\ufffd" in (row.get("answer") or ""):
            row["flags"].append("含替换字符")
        m["audited"] = int(bool(note))
        m["confirmedFault"] = int(bool(note and note["finding"] in FAILURES))
        # This is an upper bound. Absence of a note does not mean that this
        # answer, its extra claims or all its references were verified.
        m["afterAudit"] = int(bool(m["strictPass"]) and not m["confirmedFault"])
    if notes:
        raise ValueError("Unknown audit subjects: " + ", ".join(notes))
