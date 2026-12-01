# /// script
# requires-python = ">=3.12,<3.13"
# dependencies = ["datasets==5.2.0", "docker==7.1.0", "huggingface-hub==2.5.0", "swebench==5.0.2"]
# ///
"""Run the frozen Verified suite, keeping one resumable case and image lease at a time."""

import argparse
from collections import Counter
import csv
from datetime import datetime, timezone
import fcntl
from hashlib import sha256 as hash_bytes
import json
from pathlib import Path
import re
from shutil import disk_usage
import signal
import subprocess
import sys
from time import sleep
from uuid import uuid4

import docker

from calibrate import DATASET, LABEL, PARQUET_SHA256, REVISION, load_verified, sha256, terminate
from run_project import read_model_config


HERE = Path(__file__).resolve().parent
FIRST_CASES = ("sympy__sympy-12096", "sympy__sympy-15875")
IMAGE_SECONDS = 900
CASE_WALL_SECONDS = 1080
MIN_FREE_BYTES = 20 * 1024**3
CASE_SUFFIXES = ("-source", "-work", "-score")
PROVIDER_FAILURES = {"ai.network_failed", "ai.provider_unavailable", "ai.agent_timeout",
                     "ai.model_dns_failed", "ai.rate_limited", "ai.authentication_failed", "ai.insufficient_quota"}


def now():
    return datetime.now(timezone.utc).isoformat(timespec="seconds")


def save(path, record):
    temporary = path.with_suffix(".partial")
    with temporary.open("w", encoding="utf-8") as out:
        json.dump(record, out, indent=2)
        out.write("\n")
    temporary.replace(path)


def read(path):
    return json.loads(path.read_text(encoding="utf-8")) if path.is_file() else None


def run_child(command, log, timeout):
    with subprocess.Popen(command, stdout=log, stderr=subprocess.STDOUT) as child:
        try:
            return child.wait(timeout=timeout)
        except BaseException:
            child.terminate()
            try:
                child.wait(timeout=15)
            except subprocess.TimeoutExpired:
                child.kill()
                child.wait()
            raise


def select_scope(output, baseline, limit):
    suite = read(output / "suite.json")
    instances = [row["instance_id"] for row in suite["cases"]]
    if not 0 < limit <= len(instances) or len(instances) != len(set(instances)):
        raise ValueError("Selection limit must fit the frozen suite")
    with baseline.open(encoding="utf-8", newline="") as source:
        reference = {row["instance_id"]: row for row in csv.DictReader(source)}
    if any(instance not in reference or not reference[instance]["repo"] for instance in instances):
        raise ValueError("Repository coverage is incomplete in the public baseline")
    retained = [instance for instance in instances if (output / "cases" / instance).is_dir()]
    if len(retained) > limit:
        raise ValueError("Selection cannot omit an already-started case")

    seed = f"{REVISION}:scope:{limit}"
    population = Counter(reference[instance]["repo"] for instance in instances)
    counts = Counter(reference[instance]["repo"] for instance in retained)
    remaining = {}
    for instance in set(instances) - set(retained):
        remaining.setdefault(reference[instance]["repo"], []).append(instance)
    for candidates in remaining.values():
        candidates.sort(key=lambda instance: hash_bytes(f"{seed}:{instance}".encode()).digest(), reverse=True)
    selected = retained.copy()
    while len(selected) < limit:
        repo = min((repo for repo, cases in remaining.items() if cases), key=lambda repo: (counts[repo] / population[repo], repo))
        selected.append(remaining[repo].pop())
        counts[repo] += 1

    return {"instanceIds": selected, "retainedIds": retained, "selectedAt": now(), "seed": seed,
            "byRepository": dict(sorted(counts.items())),
            "baselineResolved": {model: sum(reference[i][f"{model}_published"] == "1" for i in selected)
                                 for model in ("codex", "claude")},
            "previousRunnerSha256": suite["configuration"]["runnerSha256"]["run_suite.py"],
            "runnerSha256": sha256(HERE / "run_suite.py")}


def selected_cases(output, suite):
    all_cases = {row["instance_id"]: (number, row) for number, row in enumerate(suite["cases"], 1)}
    scope = read(output / "scope.json")
    if scope is None:
        return list(all_cases.values())
    ids = scope["instanceIds"]
    if not ids or len(set(ids)) != len(ids) or any(instance not in all_cases for instance in ids):
        raise ValueError("Scope must contain unique frozen case IDs")
    if any((output / "cases" / instance).is_dir() for instance in all_cases.keys() - set(ids)):
        raise ValueError("Scope cannot omit an already-started case")
    return [all_cases[instance] for instance in ids]


def prepare_suite(output, args, model):
    metadata_file = output / "suite.json"
    fingerprint = {"dataset": DATASET, "revision": REVISION, "parquetSha256": PARQUET_SHA256,
                   "runtimeSha256": sha256(args.runtime), "nodeSha256": sha256(args.node),
                   "model": model["MODEL"], "configPath": str(args.config),
                   "endpointSha256": hash_bytes(model["OPENAI_BASE_URL"].encode()).hexdigest(),
                   "runnerSha256": {name: sha256(HERE / name)
                                    for name in ("run_suite.py", "run_project.py", "calibrate.py", "pilot-v1.json")}}
    existing = read(metadata_file)
    if existing is not None:
        scope = read(output / "scope.json")
        if scope is not None and scope["runnerSha256"] == fingerprint["runnerSha256"]["run_suite.py"]:
            fingerprint["runnerSha256"]["run_suite.py"] = scope["previousRunnerSha256"]
        if existing["configuration"] != fingerprint or len(existing["cases"]) != 500:
            raise ValueError("Resume requires the original 500-case suite and frozen runtime")
        return existing
    rows = load_verified().select_columns(["instance_id", "image", "base_commit"])
    cases = sorted(rows, key=lambda row: (row["instance_id"] not in FIRST_CASES, row["instance_id"]))
    metadata = {"id": "toolbox-full-" + uuid4().hex, "startedAt": now(), "configuration": fingerprint, "cases": cases}
    save(metadata_file, metadata)
    return metadata


def manifest_digest(case, pilot):
    instance = case["instance_id"]
    if instance in pilot:
        return pilot[instance]
    raw = subprocess.check_output(
        ["docker", "buildx", "imagetools", "inspect", case["image"], "--format", "{{json .Manifest}}"],
        stderr=subprocess.DEVNULL, timeout=45,
    )
    manifest = json.loads(raw)
    if "manifests" not in manifest:
        digest = manifest["digest"]
    else:
        digest, = [item["digest"] for item in manifest["manifests"]
                   if item.get("platform", {}).get("os") == "linux"
                   and item["platform"].get("architecture") == "amd64"]
    if not re.fullmatch(r"sha256:[0-9a-f]{64}", digest):
        raise ValueError("Missing linux/amd64 image digest")
    return digest


def cleanup(client, lease, run_id):
    for suffix in CASE_SUFFIXES:
        containers = client.containers.list(all=True, filters={"label": f"{LABEL}={run_id}{suffix}"})
        for container in containers:
            container.remove(force=True)
    if not lease or lease["preexisting"]:
        return
    try:
        client.images.remove(lease["reference"], noprune=True)
    except docker.errors.ImageNotFound:
        pass
    except docker.errors.APIError as error:
        if error.status_code != 409:
            raise


def read_raw_result(path):
    try:
        return read(path / "result.json")
    except json.JSONDecodeError:
        return None


def finish_case(case, root, issue):
    result = read_raw_result(root / "raw")
    terminal = (result or {}).get("terminal", {})
    requests = (result or {}).get("modelRequests", 0)
    if issue and not requests:
        status = "blocked" if not (root / "raw" / "agent.jsonl").is_file() else "interrupted"
    elif not terminal:
        status = "interrupted" if requests else "blocked"
    else:
        status = "finished"
    return {"instanceId": case["instance_id"], "status": status, "finishedAt": now(), "issue": issue,
            "modelRequests": requests, "toolDispatches": (result or {}).get("toolDispatches", 0),
            "terminalCode": terminal.get("code"), "patchResolved": (result or {}).get("judge", {}) is not None
            and (result or {}).get("judge", {}).get("resolved") is True
            and not (result or {}).get("testInfrastructureChanges"),
            "projectResolved": (result or {}).get("resolved") is True}


def execute_case(args, client, case, root, run_id, pilot):
    root.mkdir(exist_ok=True)
    lease_file = root / "image.json"
    lease = read(lease_file)
    issue = None
    try:
        if (root / "raw").exists():
            # The paid model may already have received requests after this directory was made.
            # Reconcile its receipt and never replay an uncertain attempt automatically.
            issue = None if read_raw_result(root / "raw") else "interrupted_before_result"
        else:
            if lease is None:
                digest = manifest_digest(case, pilot)
                reference = case["image"].removesuffix(":latest") + "@" + digest
                try:
                    client.images.get(reference)
                    preexisting = True
                except docker.errors.ImageNotFound:
                    preexisting = False
                lease = {"digest": digest, "reference": reference, "preexisting": preexisting}
                save(lease_file, lease)
            with (root / "image.log").open("a", encoding="utf-8") as log:
                for attempt in range(2):
                    try:
                        client.images.get(lease["reference"])
                    except docker.errors.ImageNotFound:
                        pull = ["docker", "pull", "--platform", "linux/amd64", lease["reference"]]
                        code = run_child(pull, log, IMAGE_SECONDS)
                        if code and attempt == 0:
                            sleep(5)
                            continue
                        if code:
                            raise subprocess.CalledProcessError(code, pull)
                    break
            image = client.images.get(lease["reference"]).attrs
            if (image["Os"], image["Architecture"]) != ("linux", "amd64"):
                raise ValueError("Benchmark requires a linux/amd64 image")
            command = [sys.executable, str(HERE / "run_project.py"), "--case", case["instance_id"],
                       "--image-digest", lease["digest"], "--config", str(args.config), "--node", str(args.node),
                       "--runtime", str(args.runtime), "--output", str(root / "raw"), "--run-id", run_id]
            with (root / "runner.log").open("a", encoding="utf-8") as log:
                code = run_child(command, log, CASE_WALL_SECONDS)
            if code not in (0, 1) or not read_raw_result(root / "raw"):
                issue = "runner_failed"
    except (OSError, ValueError, subprocess.SubprocessError, docker.errors.DockerException) as error:
        issue = type(error).__name__
    finally:
        cleanup(client, lease, run_id)
    return finish_case(case, root, issue)


def run(args):
    output = args.output
    output.mkdir(parents=True, exist_ok=True)
    with (output / "worker.lock").open("a", encoding="utf-8") as lock:
        fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
        model = read_model_config(args.config)
        suite = prepare_suite(output, args, model)
        cases = selected_cases(output, suite)
        pilot = {row["instanceId"]: row["imageDigest"] for row in read(HERE / "pilot-v1.json")["cases"]}
        client = docker.from_env(timeout=20)
        completed = {}
        current = None
        status = "running"

        def progress():
            save(output / "progress.json", {"suiteId": suite["id"], "updatedAt": now(), "status": status,
                 "total": len(cases), "accounted": len(completed), "current": current,
                 "caseStates": Counter(row["status"] for row in completed.values()),
                 "modelRequests": sum(row["modelRequests"] for row in completed.values()),
                 "patchResolved": sum(row["patchResolved"] for row in completed.values()),
                 "projectResolved": sum(row["projectResolved"] for row in completed.values())})

        try:
            for _, case in cases:
                instance = case["instance_id"]
                old = read(output / "cases" / instance / "status.json")
                if old is not None:
                    completed[instance] = old
            consecutive_provider_failures = 0
            for number, case in cases:
                instance = case["instance_id"]
                if instance in completed:
                    continue
                if read_model_config(args.config) != model:
                    raise ValueError("Model configuration changed during the active suite")
                if disk_usage(output).free < MIN_FREE_BYTES:
                    status = "disk_blocked"
                    break
                current = instance
                progress()
                case_root = output / "cases" / instance
                case_root.parent.mkdir(exist_ok=True)
                result = execute_case(args, client, case, case_root, f"{suite['id']}-{number:03d}", pilot)
                save(case_root / "status.json", result)
                completed[instance] = result
                current = None
                progress()
                print(json.dumps(result), flush=True)
                code = result["terminalCode"]
                consecutive_provider_failures = consecutive_provider_failures + 1 if code in PROVIDER_FAILURES and not result["toolDispatches"] else 0
                if code in {"ai.authentication_failed", "ai.insufficient_quota"} or consecutive_provider_failures >= 2:
                    status = "provider_blocked"
                    break
            if len(completed) == len(cases):
                status = "complete"
        except KeyboardInterrupt:
            status = "stopped"
            raise
        except Exception:
            status = "worker_failed"
            raise
        finally:
            progress()
            client.close()
    return 0 if status == "complete" else 1


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ("output", "config", "node", "runtime"):
        parser.add_argument("--" + name, required=True, type=lambda path: Path(path).resolve())
    signal.signal(signal.SIGTERM, terminate)
    return run(parser.parse_args())


if __name__ == "__main__":
    raise SystemExit(main())
