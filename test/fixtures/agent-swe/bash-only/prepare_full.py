# /// script
# requires-python = ">=3.12,<3.13"
# dependencies = ["datasets==5.2.0", "docker==7.1.0", "huggingface-hub==2.5.0", "swebench==5.0.2"]
# ///
"""Export the 500 model-facing task inputs without reference answers or scores."""

import argparse
import json
from pathlib import Path

from calibrate import DATASET, REVISION, load_verified


def prepare(output):
    fields = ("instance_id", "repo", "base_commit", "image", "problem_statement")
    cases = sorted(load_verified().select_columns(list(fields)), key=lambda row: row["instance_id"])
    output.mkdir(parents=True, exist_ok=False)
    for case in cases:
        instance = case["instance_id"]
        (output / f"{instance}.json").write_text(json.dumps(case, ensure_ascii=False) + "\n", encoding="utf-8")
    manifest = {"dataset": DATASET, "revision": REVISION, "instances": [case["instance_id"] for case in cases]}
    (output / "manifest.json").write_text(json.dumps(manifest, indent=2) + "\n", encoding="utf-8")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--output", type=Path, required=True, help="New directory for model inputs")
    prepare(parser.parse_args().output)


if __name__ == "__main__":
    main()
