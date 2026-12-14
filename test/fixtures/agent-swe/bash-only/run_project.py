# /// script
# requires-python = ">=3.12,<3.13"
# dependencies = ["datasets==5.2.0", "docker==7.1.0", "huggingface-hub==2.5.0", "swebench==5.0.2"]
# ///
"""Run the project's actual Node agent for one frozen Verified task."""

import argparse
from contextlib import closing
from dataclasses import replace
from hashlib import sha256
import json
import os
from pathlib import Path
import re
import signal
import subprocess
import sys
from time import monotonic
from uuid import uuid4

import docker
from swebench.harness import run_evaluation

from calibrate import LABEL, REVISION, TEST_TIMEOUT_SECONDS, isolated_client, load_verified, terminate

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from execution_evidence import Deadline, validated_budget


WORKTREE_BYTES = 128 * 1024 * 1024
COMMAND_OUTPUT = 512 * 1024
MODEL_OBSERVATION_BYTES = 6 * 1024
PATCH_BYTES = 2 * 1024 * 1024
CASE_SECONDS = 720


def read_model_config(path):
    needed = {"MODEL", "OPENAI_BASE_URL", "OPENAI_API_KEY"}
    values = {}
    for line in path.read_text(encoding="utf-8-sig").splitlines():
        key, _, value = line.partition("=")
        if key.strip() in needed:
            values[key.strip()] = value.strip().strip("\"'")
    if set(values) != needed or not all(values.values()):
        raise ValueError("The isolated model config must provide MODEL, OPENAI_BASE_URL and OPENAI_API_KEY")
    return values


def exec_bounded(container, command, limit, workdir="/testbed"):
    api = container.client.api
    execution = api.exec_create(container.id, command, workdir=workdir)
    output = bytearray()
    with closing(api.exec_start(execution["Id"], stream=True)) as messages:
        for chunk in messages:
            if len(output) + len(chunk) > limit:
                raise ValueError("Sandbox command output exceeds its byte budget")
            output.extend(chunk)
    return api.exec_inspect(execution["Id"])["ExitCode"], bytes(output)


def checked(container, command, limit=COMMAND_OUTPUT, workdir="/testbed"):
    code, data = exec_bounded(container, command, limit, workdir)
    if code != 0:
        raise RuntimeError(f"Sandbox preparation or collection failed: {command[0]} exit {code}")
    return data


def start_container(client, image, label, **options):
    container = client.containers.create(
        image=image, name=label, labels={LABEL: label}, user="0:0", detach=True,
        entrypoint=["/usr/bin/tail"], command=["-f", "/dev/null"], network_mode="none",
        cap_drop=["ALL"], security_opt=["no-new-privileges:true"], read_only=True,
        pids_limit=128, mem_limit="2g", nano_cpus=2_000_000_000, init=True,
        log_config={"type": "none"}, **options,
    )
    container.start()
    return container


def prepare_worktree(client, spec, base_commit, run_id):
    source = start_container(client, spec.image, run_id + "-source")
    try:
        archive = checked(source, ["git", "-c", "safe.directory=/testbed", "archive", base_commit], WORKTREE_BYTES)
    finally:
        source.remove(force=True)
    worktree = start_container(client, spec.image, run_id + "-work", tmpfs={
        "/testbed": "rw,exec,size=512m,nr_inodes=65536",
        "/tmp": "rw,exec,size=64m,nr_inodes=8192,mode=1777",
    })
    # Docker's archive API rejects a read-only root even for a writable tmpfs.
    # Feed the trusted Git archive to tar inside that mount instead.
    subprocess.run(["docker", "exec", "-i", worktree.id, "tar", "-xf", "-", "-C", "/testbed"],
                   input=archive, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, timeout=30, check=True)
    checked(worktree, ["git", "init", "-q"])
    checked(worktree, ["git", "add", "--all"])
    checked(worktree, ["git", "-c", "user.name=Benchmark", "-c", "user.email=bench@localhost", "commit", "-qm", "Baseline"])
    baseline = checked(worktree, ["git", "rev-parse", "HEAD"]).decode().strip()
    return worktree, baseline


def verified_isolation(container):
    container.reload()
    host = container.attrs["HostConfig"]
    observation = {"network": host["NetworkMode"], "readOnlyRoot": host["ReadonlyRootfs"],
                   "hostBinds": host["Binds"] or [], "droppedCapabilities": host["CapDrop"],
                   "pidLimit": host["PidsLimit"], "tmpfs": sorted(host["Tmpfs"])}
    if observation != {"network": "none", "readOnlyRoot": True, "hostBinds": [],
                       "droppedCapabilities": ["ALL"], "pidLimit": 128, "tmpfs": ["/testbed", "/tmp"]}:
        raise RuntimeError("Created worktree does not match the benchmark isolation policy")
    return observation


def perform_call(worktree, event, seen, remaining=65):
    args = event.get("arguments", {})
    command = args.get("command")
    call_id = event.get("callId")
    if event.get("name") != "execute" or set(args) != {"operation", "command"} or args["operation"] != "run":
        raise ValueError("Run attempted a host tool outside the Bash Only contract")
    if not isinstance(call_id, str) or not call_id or call_id in seen or len(seen) >= 20:
        raise ValueError("Invalid, duplicate or over-budget shell dispatch")
    if not isinstance(command, str) or not command.strip() or len(command.encode()) > 16384:
        raise ValueError("Invalid shell command")
    seen.add(call_id)
    grace = min(2, remaining / 4)
    duration = max(0.001, min(60, remaining - grace))
    activate = ('source /opt/miniconda3/etc/profile.d/conda.sh && conda activate testbed '
                '&& exec timeout -k "$2" "$3" bash --noprofile --norc -c "$1"')
    code, data = exec_bounded(worktree, ["bash", "--noprofile", "--norc", "-c", activate, "bash", command,
                                         f"{grace:.3f}s", f"{duration:.3f}s"], COMMAND_OUTPUT)
    excerpt = data
    truncated = len(data) > MODEL_OBSERVATION_BYTES
    if truncated:
        half = MODEL_OBSERVATION_BYTES // 2
        excerpt = data[:half] + b"\n[... output shortened ...]\n" + data[-half:]
    result = {"output": excerpt.decode("utf-8", errors="replace"), "exitCode": code, "truncated": truncated}
    return {"sandboxResult": {"id": event["id"], "output": json.dumps(result), "isError": False}}, result


def run_agent(command, config, task, worktree, evidence, state):
    payload = {
        "model": config["MODEL"], "baseUrl": config["OPENAI_BASE_URL"], "apiKey": config["OPENAI_API_KEY"],
        "format": "chatCompletions", "parameters": {"max_tokens": 4096}, "contextLimit": 65536,
        "messages": [{"role": "user", "content": task}], "traceContents": True,
    }
    env = {key: os.environ[key] for key in ("PATH", "SystemRoot", "WINDIR", "WSLENV", "SSL_CERT_FILE") if key in os.environ}
    env.update({"NODE_OPTIONS": "", "NODE_DISABLE_COMPILE_CACHE": "1", "UV_THREADPOOL_SIZE": "2",
                "LANGSMITH_TRACING": "false", "LANGCHAIN_TRACING_V2": "false"})
    seen, requests = set(), set()
    with subprocess.Popen(command + ["--swe-bench-bash-only"], stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                          stderr=subprocess.DEVNULL, text=True, encoding="utf-8", env=env) as child, Deadline(child, CASE_SECONDS) as deadline:
        try:
            def send(value):
                try:
                    child.stdin.write(json.dumps(value) + "\n")
                    child.stdin.flush()
                except BrokenPipeError:
                    if not deadline.budget:
                        raise

            send(payload)
            for line in child.stdout:
                if deadline.budget:
                    break
                event = json.loads(line)
                kind = event.get("type")
                if kind == "sandboxRequest":
                    remaining = deadline.remaining()
                    if not remaining:
                        break
                    reply, result = perform_call(worktree, event, seen, remaining)
                    state["toolDispatches"] = len(seen)
                    evidence.write(json.dumps({**event, "result": result}) + "\n")
                    if not deadline.budget:
                        send(reply)
                elif kind == "modelTrace" and event["field"] == "inputs":
                    tools = [tool["function"]["name"] for tool in event["content"].get("tools", [])]
                    if tools != ["execute"]:
                        raise ValueError("Provider tool list differs from Bash Only")
                    if event["step"] not in requests:
                        requests.add(event["step"])
                        state["modelRequests"] = len(requests)
                        evidence.write(json.dumps({"type": "modelTools", "step": event["step"], "tools": tools}) + "\n")
                elif kind in ("diagnostic", "done", "error"):
                    evidence.write(json.dumps(event) + "\n")
                    if kind in ("done", "error"):
                        state["terminal"] = event
                    if kind == "error":
                        state["budget"] = validated_budget(event.get("budget"))
                elif kind in ("mcpRequest", "storage", "modelTracePart"):
                    raise ValueError(f"Unexpected benchmark sidecar frame: {kind}")
                evidence.flush()
            child.wait(timeout=5)
            if deadline.budget:
                state["terminal"] = {"type": "error", "code": "AGENT_DEADLINE", "budget": deadline.budget}
                state["budget"] = deadline.budget
                evidence.write(json.dumps(state["terminal"]) + "\n")
                evidence.flush()
            elif child.returncode != 0 or "terminal" not in state:
                raise RuntimeError("Agent sidecar ended without a clean terminal frame")
        finally:
            if child.poll() is None:
                child.kill()
                child.wait(timeout=5)


def collect_patch(worktree, baseline):
    checked(worktree, ["git", "-c", "core.fsmonitor=false", "add", "--intent-to-add", "--all"])
    git_diff = ["git", "-c", "core.fsmonitor=false", "diff", "--no-ext-diff", "--no-renames"]
    paths = checked(worktree, git_diff + ["--name-only", "-z", baseline, "--"]).decode().strip("\x00").split("\x00")
    patch = checked(worktree, git_diff + ["--binary", baseline, "--"], PATCH_BYTES)
    return patch, [path for path in paths if path]


def score(client, spec, patch, run_id):
    result = run_evaluation.run_instance(
        spec, {"instance_id": spec.instance_id, "model_name_or_path": "tools-desktop", "model_patch": patch.decode("utf-8")},
        isolated_client(client, run_id), run_id, timeout=TEST_TIMEOUT_SECONDS,
    )
    return result[1][spec.instance_id] if result else None


def run(args):
    cases = json.loads(Path(__file__).with_name("pilot-v1.json").read_text(encoding="utf-8"))["cases"]
    row, = [entry for entry in load_verified() if entry["instance_id"] == args.case]
    pilot = next((case for case in cases if case["instanceId"] == args.case), None)
    digest = args.image_digest or ""
    if pilot:
        if (row["base_commit"], row["image"], sha256(row["problem_statement"].encode()).hexdigest()) != (
            pilot["baseCommit"], pilot["image"], pilot["problemStatementSha256"],
        ) or digest not in ("", pilot["imageDigest"]):
            raise ValueError("Pilot manifest does not match the frozen task")
        digest = pilot["imageDigest"]
    if not re.fullmatch(r"sha256:[0-9a-f]{64}", digest):
        raise ValueError("A frozen image digest is required")
    image = row["image"].removesuffix(":latest") + "@" + digest
    spec = replace(run_evaluation.make_test_spec(row), image=image)
    model = read_model_config(args.config)
    runtime = args.runtime.resolve()
    windows = args.node.lower().endswith(".exe")
    runtime_arg = subprocess.check_output(["wslpath", "-w", str(runtime)], text=True).strip() if windows else str(runtime)
    args.output.mkdir(parents=True, exist_ok=False)
    os.chdir(args.output)
    run_id = args.run_id or "toolbox-live-" + uuid4().hex
    if not re.fullmatch(r"toolbox-[a-z0-9-]{8,75}", run_id):
        raise ValueError("Invalid benchmark run ID")
    state = {"instanceId": spec.instance_id, "baseCommit": row["base_commit"], "revision": REVISION,
             "runId": run_id, "image": image, "model": model["MODEL"], "modelRequests": 0, "toolDispatches": 0,
             "runtimePlatform": "windows" if windows else "linux", "runtimeSha256": sha256(runtime.read_bytes()).hexdigest(),
             "resolved": None}
    started = monotonic()
    client = docker.from_env(timeout=75)
    labels = [run_id + suffix for suffix in ("-source", "-work", "-score")]

    def owned_containers():
        return [container for label in labels
                for container in client.containers.list(all=True, filters={"label": f"{LABEL}={label}"})]

    try:
        inspected = client.images.get(image)
        if inspected.attrs.get("Config", {}).get("Volumes"):
            raise ValueError("Pilot images must have no declared volumes")
        worktree, baseline = prepare_worktree(client, spec, row["base_commit"], run_id)
        state["worktreeIsolation"] = verified_isolation(worktree)
        with Path("agent.jsonl").open("x", encoding="utf-8") as evidence:
            command = [args.node, "--max-old-space-size=224", "--v8-pool-size=2", runtime_arg]
            run_agent(command, model, row["problem_statement"], worktree, evidence, state)
        patch, paths = collect_patch(worktree, baseline)
        worktree.remove(force=True)
        if patch:
            Path("candidate.diff").write_bytes(patch)
            state["patchSha256"] = sha256(patch).hexdigest()
            state["changedPaths"] = paths
            protected = {"conftest.py", "pytest.ini", "tox.ini", "setup.cfg", "pyproject.toml", "setup.py"}
            test_changes = [path for path in paths if "tests" in Path(path).parts or Path(path).name in protected]
            state["testInfrastructureChanges"] = test_changes
            result = None if test_changes else score(client, spec, patch, run_id + "-score")
            state["resolved"] = bool(result and result["resolved"] and state["terminal"]["type"] == "done" and not test_changes)
            state["judge"] = result
        else:
            state["resolved"] = False
            state["emptyPatch"] = True
    finally:
        try:
            for container in owned_containers():
                container.remove(force=True)
            state["remainingContainers"] = [container.name for container in owned_containers()]
        finally:
            client.close()
            state["seconds"] = round(monotonic() - started, 2)
            Path("result.json").write_text(json.dumps(state, indent=2) + "\n", encoding="utf-8")
    return 0 if state["resolved"] and state["remainingContainers"] == [] else 1


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--case", required=True)
    parser.add_argument("--image-digest", help="Frozen linux/amd64 digest for a non-pilot case")
    parser.add_argument("--config", type=Path, required=True)
    parser.add_argument("--node", required=True)
    parser.add_argument("--runtime", type=Path, required=True)
    parser.add_argument("--output", type=Path, required=True)
    parser.add_argument("--run-id", help="Stable container ownership ID allocated by the suite runner")
    signal.signal(signal.SIGTERM, terminate)
    return run(parser.parse_args())


if __name__ == "__main__":
    raise SystemExit(main())
