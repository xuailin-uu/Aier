# /// script
# requires-python = ">=3.12,<3.13"
# dependencies = ["datasets==5.2.0", "docker==7.1.0", "huggingface-hub==2.5.0", "swebench==5.0.2"]
# ///
"""Regrade public Bash Only logs and compare an optional project report on all 500 cases."""

import argparse
from collections import Counter
from concurrent.futures import ThreadPoolExecutor
import csv
from functools import partial
import hashlib
from importlib.metadata import version
import json
from pathlib import Path
from tempfile import NamedTemporaryFile
from time import sleep
from urllib.parse import quote, urlencode
from urllib.request import Request, urlopen
from xml.etree import ElementTree

from swebench.harness.grading import get_eval_report
from swebench.harness.run_evaluation import make_test_spec

from calibrate import DATASET, PARQUET_SHA256, REVISION, load_verified


ARCHIVE = "https://swe-bench-submissions.s3.amazonaws.com/"
REFERENCES = {
    "codex_model": ("20260219_mini-v2.0.0_gpt-5-2-codex", 364),
    "claude_model": ("20260217_mini-v2.0.0_claude-4-6-opus", 378),
}
MAX_ARCHIVE_FILE = 4 * 1024 * 1024
LOG_FILES = ("report.json", "test_output.txt")


def archive_index(cache, run, ids):
    index_path = cache / run / "index.json"
    if index_path.is_file():
        index = json.loads(index_path.read_text(encoding="utf-8"))
    else:
        prefix = f"bash-only/{run}/logs/"
        params = {"list-type": "2", "prefix": prefix}
        index = {}
        while True:
            with urlopen(ARCHIVE + "?" + urlencode(params), timeout=15) as response:
                page = ElementTree.fromstring(response.read())
            for item in page.findall(".//{*}Contents"):
                key = item.findtext("{*}Key")
                instance, _, name = key.removeprefix(prefix).partition("/")
                if name in LOG_FILES:
                    index.setdefault(instance, {})[name] = {
                        "size": int(item.findtext("{*}Size")), "etag": item.findtext("{*}ETag"),
                    }
            token = page.findtext("{*}NextContinuationToken")
            if not token:
                break
            params["continuation-token"] = token
    if set(index) != ids or any(set(files) != set(LOG_FILES) for files in index.values()):
        raise ValueError(f"Archive {run} must have both evidence files for every Verified task")
    if not index_path.exists():
        index_path.parent.mkdir(parents=True, exist_ok=True)
        index_path.write_text(json.dumps(index) + "\n", encoding="utf-8")
    return index


def fetch(cache, run, instance, name, entry):
    path = cache / run / instance / name
    if not 0 < entry["size"] <= MAX_ARCHIVE_FILE:
        raise ValueError(f"Unexpected archive object size for {run}/{instance}/{name}")
    if not path.exists():
        url = f"{ARCHIVE}bash-only/{quote(run)}/logs/{quote(instance)}/{name}"
        request = Request(url, headers={"If-Match": entry["etag"]})
        for attempt in range(3):
            try:
                with urlopen(request, timeout=15) as response:
                    content = response.read(entry["size"] + 1)
                break
            except OSError:
                if attempt == 2:
                    raise
                sleep(attempt + 1)
        if len(content) != entry["size"]:
            raise ValueError(f"Wrong archive object size for {run}/{instance}/{name}")
        path.parent.mkdir(parents=True, exist_ok=True)
        partial = path.with_suffix(".partial")
        partial.write_bytes(content)
        partial.replace(path)
    if path.stat().st_size != entry["size"]:
        raise ValueError(f"Wrong cached object size for {run}/{instance}/{name}")
    return path


def verdict(cache, run, index, row):
    instance = row["instance_id"]
    files = index[instance]
    report = fetch(cache, run, instance, "report.json", files["report.json"])
    log = fetch(cache, run, instance, "test_output.txt", files["test_output.txt"])
    original = json.loads(report.read_text(encoding="utf-8"))
    original = original.get(instance, original)
    published = original["resolved"]
    if not isinstance(published, bool):
        raise ValueError(f"Invalid published verdict for {run}/{instance}")
    # The grader needs only patch presence here. It reads test output and never
    # applies the patch or executes commands from the archived logs.
    prediction = {"instance_id": instance, "model_patch": None if original.get("patch_is_None") else ""}
    spec = make_test_spec(row)
    with log.open("rb") as handle:
        json_encoded = handle.read(1) == b'"'
    if json_encoded:
        # The archive stores some test outputs as JSON strings with escaped lines.
        decoded = json.loads(log.read_text(encoding="utf-8"))
        with NamedTemporaryFile(mode="w", encoding="utf-8", suffix=".txt") as plain:
            plain.write(decoded)
            plain.flush()
            replay = get_eval_report(spec, prediction, plain.name, include_tests_status=False)
    else:
        replay = get_eval_report(spec, prediction, str(log), include_tests_status=False)
    return published, replay[instance]["resolved"]


def verdict_pair(cache, indexes, row):
    return tuple(verdict(cache, run, indexes[run], row) for run, _ in REFERENCES.values())


def project_status(report_file, ids):
    if report_file is None:
        return dict.fromkeys(ids, "unrun")
    report = json.loads(report_file.read_text(encoding="utf-8"))
    groups = ("resolved", "unresolved", "empty_patch", "error", "incomplete")
    status = {}
    if report["total_instances"] != len(ids):
        raise ValueError("Project report must use the full Verified denominator")
    for name in groups:
        for instance in report[f"{name}_ids"]:
            if instance not in ids or instance in status:
                raise ValueError(f"Unexpected or duplicate project verdict for {instance}")
            status[instance] = name
    if set(status) != ids or report["resolved_instances"] != len(report["resolved_ids"]):
        raise ValueError("Project report does not account for all 500 tasks")
    return status


def project_case_status(files, ids):
    status = dict.fromkeys(ids, "incomplete")
    patches = dict.fromkeys(ids, "incomplete")
    seen = set()
    for path in files:
        result = json.loads(path.read_text(encoding="utf-8"))
        instance = result["instanceId"]
        if instance not in ids or instance in seen or result["revision"] != REVISION:
            raise ValueError(f"Unexpected, duplicate or out-of-version project case for {instance}")
        seen.add(instance)
        if not result["modelRequests"]:
            continue
        if result.get("remainingContainers") != []:
            verdict = "error"
        elif result.get("testInfrastructureChanges"):
            verdict = "invalid_patch"
        elif result.get("emptyPatch"):
            verdict = "empty_patch"
        elif not result.get("judge"):
            verdict = "error"
        else:
            verdict = "resolved" if result["judge"].get("resolved") is True else "unresolved"
        completed = result.get("terminal", {}).get("type") == "done"
        if result["resolved"] is True and (verdict != "resolved" or not completed):
            raise ValueError(f"Project resolution lacks a positive official verdict or clean terminal for {instance}")
        patches[instance] = verdict
        status[instance] = verdict if completed else "error"
    return status, patches


def paired(left, right):
    if left and right:
        return "both"
    if left:
        return "left_only"
    if right:
        return "right_only"
    return "neither"


def compare(cache, output, project_file, project_cases):
    suite = sorted(load_verified(), key=lambda row: row["instance_id"])
    ids = {row["instance_id"] for row in suite}
    project, patches = project_case_status(project_cases, ids) if project_cases else (project_status(project_file, ids), None)
    indexes = {run: archive_index(cache, run, ids) for run, _ in REFERENCES.values()}
    columns = ["instance_id", "repo", "base_commit", "image_tag", "issue_sha256",
               "codex_published", "codex_regraded", "claude_published", "claude_regraded", "project"]
    counts = {key: Counter() for key in REFERENCES}
    project_pairs = {key: Counter() for key in REFERENCES} if project_file or project_cases else None
    patch_pairs = {key: Counter() for key in REFERENCES} if patches else None
    repos = {}
    pairs = Counter()
    with (output / "cases.csv").open("x", encoding="utf-8", newline="") as handle, ThreadPoolExecutor(max_workers=12) as pool:
        writer = csv.writer(handle, lineterminator="\n")
        writer.writerow(columns + (["project_patch"] if patches else []))
        jobs = pool.map(partial(verdict_pair, cache, indexes), suite)
        for index, (row, (codex, claude)) in enumerate(zip(suite, jobs, strict=True), 1):
            instance = row["instance_id"]
            writer.writerow([instance, row["repo"], row["base_commit"], row["image"],
                             hashlib.sha256(row["problem_statement"].encode()).hexdigest(),
                             *map(int, (*codex, *claude)), project[instance]] + ([patches[instance]] if patches else []))
            pair = paired(codex[0], claude[0])
            pairs[pair] += 1
            repos.setdefault(row["repo"], Counter())[pair] += 1
            for key, (published, regraded) in zip(REFERENCES, (codex, claude), strict=True):
                counts[key].update({"publishedResolved": published, "regradedResolved": regraded,
                                    "agreements": published == regraded, "reviewed": 1})
                if project_pairs is not None and project[instance] != "incomplete":
                    project_pairs[key][paired(project[instance] == "resolved", published)] += 1
                if patch_pairs is not None and patches is not None and patches[instance] != "incomplete":
                    patch_pairs[key][paired(patches[instance] == "resolved", published)] += 1
            if index % 100 == 0:
                print(f"Compared {index}/{len(suite)} task pairs", flush=True)

    references = {key: {"run": run, **counts[key]} for key, (run, _) in REFERENCES.items()}
    summary = {
        "dataset": DATASET, "revision": REVISION, "parquetSha256": PARQUET_SHA256,
        "denominator": len(suite), "harness": "mini-SWE-agent 2.0.0",
        "graderVersion": version("swebench"), "references": references,
        "publishedPairsOrder": list(REFERENCES), "publishedPairs": pairs, "publishedPairsByRepository": repos,
        "project": {
            "statusCounts": Counter(project.values()),
            "pairsWithProjectAsLeft": project_pairs,
        },
    }
    if patches:
        summary["project"]["patchStatusCounts"] = Counter(patches.values())
        summary["project"]["pairsWithProjectPatchAsLeft"] = patch_pairs
    (output / "comparison.json").write_text(json.dumps(summary, indent=2) + "\n", encoding="utf-8")
    if any(counts[key]["publishedResolved"] != expected for key, (_, expected) in REFERENCES.items()):
        raise ValueError("Archived reports do not match the published totals")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--cache", type=Path, required=True, help="Directory for public reference logs")
    parser.add_argument("--output", type=Path, required=True, help="New directory for comparison output")
    project = parser.add_mutually_exclusive_group()
    project.add_argument("--project-report", type=Path, help="Full official SWE-bench evaluator report")
    project.add_argument("--project-case", action="append", type=Path, help="Project case result, repeat for multiple cases")
    args = parser.parse_args()
    args.output.mkdir(parents=True, exist_ok=False)
    compare(args.cache, args.output, args.project_report, args.project_case)


if __name__ == "__main__":
    main()
