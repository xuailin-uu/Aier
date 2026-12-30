"""Compare a translated PDF with an original and a reviewed per-page edit map."""
import argparse
import hashlib
import json
from pathlib import Path
import re

import numpy as np
import pymupdf as pdf


def render(page, scale):
    pix = page.get_pixmap(matrix=pdf.Matrix(scale, scale), colorspace=pdf.csRGB, alpha=False)
    return np.frombuffer(pix.samples, dtype=np.uint8).reshape(pix.height, pix.width, 3)


def compare(before, after, edits, scale):
    if any(getattr(before, key) != getattr(after, key)
           for key in ("mediabox", "cropbox", "rotation", "rect")):
        raise ValueError(f"page {before.number + 1}: geometry changed")
    changed = np.any(render(before, scale) != render(after, scale), axis=2)
    total = int(changed.sum())
    for edit in edits:
        for key in ("original", "translated"):
            rect = pdf.Rect(edit[key])
            if rect.is_empty or rect.is_infinite or not rect.intersects(before.rect):
                raise ValueError(f"page {before.number + 1}: invalid edit bounds")
            box = (rect * scale).irect
            # Allow for antialiasing around the declared glyph bounds.
            changed[max(0, box.y0 - 2):box.y1 + 2, max(0, box.x0 - 2):box.x1 + 2] = False
    return {"changed": total, "outside": int(changed.sum())}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("original", type=Path)
    parser.add_argument("result", type=Path)
    parser.add_argument("map", type=Path, help="JSON pages with 1-based page and edits[{original,translated}] in points")
    args = parser.parse_args()
    plan = json.loads(args.map.read_text(encoding="utf-8"))
    if plan.get("sourceSHA256") and hashlib.sha256(args.original.read_bytes()).hexdigest() != plan["sourceSHA256"]:
        raise ValueError("edit map belongs to another source")
    passed = True
    with pdf.open(args.original, filetype="pdf") as src, pdf.open(args.result) as dst:
        if len(src) != len(dst) or len(src) != len(plan["pages"]):
            raise ValueError("page count changed or incomplete edit map")
        for index, item in enumerate(plan["pages"]):
            if item["page"] != index + 1:
                raise ValueError("out-of-order edit map")
            old, new = src[index], dst[index]
            checks = [compare(old, new, item["edits"], scale) for scale in (2, 4)]
            han = len(re.findall(r"[\u3400-\u9fff\uf900-\ufaff]", new.get_text()))
            passed &= not han and all(not check["outside"] for check in checks)
            print(json.dumps({"page": index + 1, "remainingHan": han, "144dpi": checks[0], "288dpi": checks[1]}))
    return 0 if passed else 1


if __name__ == "__main__":
    raise SystemExit(main())
