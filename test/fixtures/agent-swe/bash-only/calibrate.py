# /// script
# requires-python = ">=3.12,<3.13"
# dependencies = ["datasets==5.2.0", "docker==7.1.0", "huggingface-hub==2.5.0", "swebench==5.0.2"]
# ///
"""Calibrate the official SWE-bench grader without calling a model."""

import argparse
from dataclasses import replace
import hashlib
from importlib.metadata import version
import json
import os
from pathlib import Path
import platform
import signal
from types import SimpleNamespace
from uuid import uuid4

from datasets import load_dataset
import docker
from huggingface_hub import hf_hub_download
from swebench.harness import run_evaluation
from swebench.harness.constants import TestStatus
from swebench.harness.grading import get_logs_eval


DATASET = "SWE-bench/SWE-bench_Verified"
REVISION = "78f471bf655a3137b2e8a75af1501690ec009ec3"
PARQUET_FILE = "data/test-00000-of-00001.parquet"
PARQUET_SHA256 = "030cfd7f2a704c4c0226e7f104c725a3b41230b1d3517f9c915ad7ea5be3fa25"
INSTANCE = "sympy__sympy-20590"
BASE_COMMIT = "cffd4e0f86fefd4802349a9f9b19ed70934ea354"
IMAGE_REPOSITORY = "swebench/sweb.eval.x86_64.sympy_1776_sympy-20590"
IMAGE = IMAGE_REPOSITORY + "@sha256:bcdff110a35d19a6838fde5f678d1b5103610234bd034e5703df46878aad3b63"
LABEL = "tools-desktop.swebench-control"
TEST_TIMEOUT_SECONDS = 180


def sha256(path):
    with path.open("rb") as contents:
        return hashlib.file_digest(contents, "sha256").hexdigest()


def isolated_client(client, run_id):
    def create(**options):
        # The official grader opens SYS_ADMIN for browser cases. This SymPy case
        # runs offline and needs no added capabilities or host mounts.
        options.update(
            cap_add=[], cap_drop=["ALL"], network_mode="none",
            security_opt=["no-new-privileges:true"], pids_limit=128,
            mem_limit="2g", nano_cpus=2_000_000_000, init=True,
            labels={LABEL: run_id}, log_config={"type": "none"},
        )
        return client.containers.create(**options)

    containers = SimpleNamespace(create=create, get=client.containers.get)
    return SimpleNamespace(containers=containers, images=client.images)


def check_control(result, observed, spec, gold):
    if not result:
        return False
    tests = result.get("tests_status", {})
    fail_to_pass = {"success": spec.FAIL_TO_PASS if gold else [],
                    "failure": [] if gold else spec.FAIL_TO_PASS}
    pass_to_pass = {"success": spec.PASS_TO_PASS, "failure": []}

    def matches(group, expected):
        actual = tests.get(group, {})
        return all(key in actual and sorted(actual[key]) == sorted(ids) for key, ids in expected.items())

    expected_status = TestStatus.PASSED.value if gold else TestStatus.FAILED.value
    return (result.get("resolved") is gold and not result.get("infra_failure")
            and matches("FAIL_TO_PASS", fail_to_pass) and matches("PASS_TO_PASS", pass_to_pass)
            and all(observed.get(test) == expected_status for test in spec.FAIL_TO_PASS))


def run_control(client, spec, run_id, gold_patch=None):
    gold = gold_patch is not None
    model = "gold" if gold else "base"
    prediction = {"instance_id": INSTANCE, "model_name_or_path": model, "model_patch": gold_patch or ""}
    raw = run_evaluation.run_instance(
        spec, prediction, isolated_client(client, run_id), run_id,
        timeout=TEST_TIMEOUT_SECONDS, skip_patch=not gold,
    )
    evidence = run_evaluation.RUN_EVALUATION_LOG_DIR / run_id / model / INSTANCE
    result = raw[1][INSTANCE] if raw else None
    test_output = evidence / "test_output.txt"
    observed, parsed = get_logs_eval(spec, str(test_output)) if result else ({}, False)
    return {
        "passed": parsed and check_control(result, observed, spec, gold),
        "report": result, "evidence": str(evidence),
        "observedFailToPass": {test: observed.get(test) for test in spec.FAIL_TO_PASS},
        "testOutputSha256": sha256(test_output) if test_output.is_file() else None,
    }


def load_verified():
    parquet = Path(hf_hub_download(DATASET, PARQUET_FILE, repo_type="dataset", revision=REVISION, token=False))
    if sha256(parquet) != PARQUET_SHA256:
        raise ValueError("Frozen dataset digest mismatch")
    data = load_dataset("parquet", data_files={"test": str(parquet)}, split="test")
    if len(data) != 500 or len(set(data["instance_id"])) != 500:
        raise ValueError("Expected 500 distinct Verified instances")
    return data


def calibrate(output):
    data = load_verified()
    case, = [row for row in data if row["instance_id"] == INSTANCE]
    if case["base_commit"] != BASE_COMMIT or case["image"] != IMAGE_REPOSITORY + ":latest":
        raise ValueError("Frozen dataset metadata mismatch")
    spec = replace(run_evaluation.make_test_spec(case), image=IMAGE)
    if not case["patch"].strip() or not spec.FAIL_TO_PASS or not spec.PASS_TO_PASS:
        raise ValueError("Gold patch and both test groups are required")

    run_id = "toolbox-calibration-" + uuid4().hex
    report = {
        "kind": "grader-calibration", "runId": run_id, "dataset": DATASET,
        "revision": REVISION, "parquetSha256": PARQUET_SHA256, "split": "test", "datasetSize": len(data),
        "instanceId": INSTANCE, "baseCommit": BASE_COMMIT, "image": IMAGE,
        "goldPatchSha256": hashlib.sha256(case["patch"].encode()).hexdigest(),
        "versions": {name: version(name) for name in ("swebench", "datasets", "docker", "huggingface-hub")},
        "python": platform.python_version(), "testTimeoutSeconds": TEST_TIMEOUT_SECONDS,
        "modelRequests": 0, "controls": {},
    }
    client = docker.from_env(timeout=30)

    def owned_containers():
        return [
            container for model in ("base", "gold")
            for container in client.containers.list(all=True, filters={"label": f"{LABEL}={run_id}-{model}"})
        ]

    try:
        image = client.images.get(IMAGE)
        if image.attrs.get("Config", {}).get("Volumes"):
            raise ValueError("Calibration image must have no declared volumes")
        report["imageId"] = image.id
        report["dockerEngine"] = client.version()["Version"]
        report["controls"]["base"] = run_control(client, spec, run_id + "-base")
        report["controls"]["gold"] = run_control(client, spec, run_id + "-gold", case["patch"])
    finally:
        report["forcedContainerRemovals"] = []
        report["remainingContainers"] = None
        try:
            for container in owned_containers():
                container.remove(force=True)
                report["forcedContainerRemovals"].append(container.name)
            report["remainingContainers"] = [container.name for container in owned_containers()]
        finally:
            client.close()
            (output / "calibration.json").write_text(json.dumps(report, indent=2) + "\n", encoding="utf-8")
    return report["remainingContainers"] == [] and all(item["passed"] for item in report["controls"].values())


def terminate(_signum, _frame):
    raise KeyboardInterrupt


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--output", type=Path, required=True, help="New directory for evidence")
    output = parser.parse_args().output.resolve()
    output.mkdir(parents=True, exist_ok=False)
    # The official evaluator derives all paths from its working directory.
    os.chdir(output)
    signal.signal(signal.SIGTERM, terminate)
    passed = calibrate(output)
    print(output / "calibration.json")
    return 0 if passed else 1


if __name__ == "__main__":
    raise SystemExit(main())
