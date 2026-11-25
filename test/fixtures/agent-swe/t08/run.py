"""Execute frozen cases serially on Windows. Preserve each attempt and offline replay."""
import argparse
import json
import subprocess
import time
from pathlib import Path

from check import check
from prepare import manifest


def windows(path):
    return subprocess.check_output(["wslpath", "-w", str(path.resolve())], text=True).strip()


def save(path, value):
    with path.open("x", encoding="utf-8") as f:
        json.dump(value, f, ensure_ascii=False)


def failed_before_first_tool(case):
    log = case / "generation.jsonl"
    if not log.exists():
        return False
    rows = [json.loads(line) for line in log.read_text().splitlines()]
    if len(rows) != 2:
        return False
    end = rows[1]
    message = end["message"]
    return (message["status"] == "failed" and not message["toolCalls"]
            and end.get("failureCode") in {"ai.network_failed", "ai.model_dns_failed", "ai.provider_unavailable"})


def wait_for_transport(node, config, case):
    settings = (line.partition("=") for line in config.read_text().splitlines())
    endpoint = next(value.strip().strip("'\"") for key, _, value in settings if key.strip() == "OPENAI_BASE_URL")
    probe = [node, "--use-env-proxy", windows(Path(__file__).with_name("transport-probe.mjs"))]
    for delay in (0, 5, 15, 30, 60):
        if delay:
            print(f"{case}: provider transport unavailable before dispatch, waiting {delay}s", flush=True)
            time.sleep(delay)
        try:
            result = subprocess.run(probe, input=endpoint, text=True, capture_output=True, timeout=10)
        except subprocess.TimeoutExpired:
            continue
        if result.returncode == 0:
            return
    raise SystemExit(f"{case}: transport unavailable; this case was not started")


def execute(args, number):
    case = args.round_dir / f"T08-{number:02}"
    project = case / "project"
    if manifest(project) != json.loads((case / "baseline.json").read_bytes()):
        raise ValueError(f"{case.name}: baseline drift before launch")
    save(case / "control.json", check(project, args.deps, number))
    cmd = ["powershell.exe", "-NoProfile", "-ExecutionPolicy", "Bypass", "-File",
           windows(Path(__file__).with_name("launch.ps1")), "-Build", windows(args.build),
           "-CaseDir", windows(case), "-Binary", windows(args.host),
           "-IsolatedEnvironment", windows(args.config), "-PythonDeps", str(args.deps.resolve())]
    with (case / "host.log").open("xb") as f:
        result = subprocess.run(cmd, stdout=f, stderr=subprocess.STDOUT)
    if (number, result.returncode) in ((14,84),(15,85)):
        save(case / "interrupted.json", manifest(project))
        with (case / "resume.log").open("xb") as f:
            result = subprocess.run([*cmd, "-Resume"], stdout=f, stderr=subprocess.STDOUT)
    save(case / "exit.json", result.returncode)
    replay = check(project, args.deps, number)
    save(case / "replay.json", replay)
    print(case.name, result.returncode, {k:v["exit"] for k,v in replay.items()}, flush=True)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    for arg in ["round_dir", "build", "host", "config", "deps"]:
        parser.add_argument(arg, type=Path)
    parser.add_argument("numbers", type=int, nargs="+", choices=range(1,16))
    parser.add_argument("--transport-node", type=Path,
                        help="Check the configured model connection with the frozen Windows Node before dispatch")
    parser.add_argument("--legacy-trace-ids", action="store_true",
                        help="Grade historical hosts that assigned random IDs at every tool dispatch")
    options = parser.parse_args()
    if not options.legacy_trace_ids:
        (options.round_dir / "stable-tool-ids").touch(exist_ok=True)
    unavailable = 0
    for index, number in enumerate(options.numbers):
        if options.transport_node:
            wait_for_transport(options.transport_node, options.config, f"T08-{number:02}")
        execute(options, number)
        case = options.round_dir / f"T08-{number:02}"
        unavailable = unavailable + 1 if failed_before_first_tool(case) else 0
        if unavailable == 2 and index + 1 < len(options.numbers):
            remaining = ", ".join(map(str, options.numbers[index + 1:]))
            raise SystemExit(f"Two consecutive tasks lost the model before any tool call. "
                             f"Their results are preserved. Still unstarted: {remaining}")
