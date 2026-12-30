"""Freeze, issue and calibrate the public D suite and its private controls."""

import argparse
from hashlib import sha256
from io import BytesIO
import json
import os
from pathlib import Path
from shlex import quote
import shutil
import subprocess
import sys
import tarfile
from tempfile import TemporaryDirectory, TemporaryFile
from time import monotonic
from uuid import uuid4

import native
import oracle


HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent / "fullstack"))
from run import ResourceScope, Sandbox, TaskFailure, docker, require


SPEC = HERE / "spec-v1.json"
LOCK = HERE / "suite-v1.json"
VERSION = "d-oracle-v1.1"
SHARED = ("../fullstack/run.py", "../fullstack/events.py", "../execution_evidence.py")
FROZEN = ("spec-v1.json", "runner.py", "oracle.py", "native.py", *SHARED)
VERSION_PROBE = ("set -e; python --version; node --version; pnpm --version; git --version; "
                 "python -I -c 'import sqlite3; print(sqlite3.sqlite_version)'")
GIT_CONFIG = {"GIT_AUTHOR_NAME": "D Suite", "GIT_AUTHOR_EMAIL": "d-suite@fixture.invalid",
              "GIT_COMMITTER_NAME": "D Suite", "GIT_COMMITTER_EMAIL": "d-suite@fixture.invalid",
              "GIT_AUTHOR_DATE": "2026-12-09T00:00:00Z", "GIT_COMMITTER_DATE": "2026-12-09T00:00:00Z",
              "GIT_CONFIG_NOSYSTEM": "1", "GIT_CONFIG_GLOBAL": "/dev/null"}
GIT_ARGS = ("-c", "core.autocrlf=false", "-c", "commit.gpgsign=false")
GIT_ENV = " ".join(f"{name}={quote(value)}" for name, value in GIT_CONFIG.items())
GIT = "git " + " ".join(GIT_ARGS)


def digest(data):
    return sha256(data).hexdigest()


def write_json(path, value):
    with path.open("x", encoding="utf-8") as file:
        json.dump(value, file, ensure_ascii=False, indent=2, sort_keys=True)
        file.write("\n")


def files_under(directory):
    records = {}
    for path in sorted(directory.rglob("*")):
        if path.is_symlink():
            raise ValueError(f"Unexpected symbolic link in frozen inputs: {path}")
        if path.is_file():
            records[path.relative_to(directory).as_posix()] = digest(path.read_bytes())
    return records


def outside_git(root, *args):
    env = {"PATH": "/usr/bin:/bin", "HOME": str(root), **GIT_CONFIG}
    completed = subprocess.run(["git", *GIT_ARGS, *args], cwd=root, env=env, timeout=20,
                               capture_output=True, check=True)
    return completed.stdout.decode().strip()


def restore_host_snapshot(case, dest, patch=None):
    shutil.copytree(HERE / "public" / case, dest)
    outside_git(dest, "init", "-q", "--object-format=sha1", "--template=")
    outside_git(dest, "add", "--all")
    outside_git(dest, "commit", "-qm", "Frozen public baseline")
    if patch is not None:
        outside_git(dest, "apply", "--check", "--whitespace=error-all", str(patch))
        outside_git(dest, "apply", "--whitespace=error-all", str(patch))
    return outside_git(dest, "rev-parse", "HEAD")


def file_digests(spec, root):
    result = {}
    for case in spec["cases"]:
        if case not in oracle.CHECKS:
            raise ValueError(f"Missing D suite oracle: {case}")
        controls = HERE / "controls" / case
        with TemporaryDirectory(prefix="d-suite-freeze-", dir=root) as directory:
            revision = restore_host_snapshot(case, Path(directory) / "candidate")
        result[case] = {"baseCommit": revision, "public": files_under(HERE / "public" / case),
                        "patches": {f: digest((controls / f).read_bytes())
                                    for f in ("reference.patch", "known-fail.patch")}}
    return result


def image_tools(environment):
    name = "toolbox-dsuite-admission-" + uuid4().hex[:12]
    sandbox = Sandbox(name, environment["image"])
    try:
        sandbox.start(expected_image=environment["id"])
        sandbox.verify(HERE / "oracle.py")
        return require(*sandbox.shell(VERSION_PROBE), "Read locked toolchain versions").decode().splitlines()
    finally:
        sandbox.close()
        ResourceScope(name).confirm()


def freeze(spec, output, workspace):
    if output.exists():
        raise FileExistsError(output)
    lock = {"suiteVersion": spec["version"], "oracleVersion": VERSION, "specSha256": digest(SPEC.read_bytes()),
            "environment": {**spec["environment"], "versions": image_tools(spec["environment"]),
                            "nativeVersions": native.frozen_versions(workspace)},
            "files": {name: digest((HERE / name).read_bytes()) for name in FROZEN},
            "cases": file_digests(spec, workspace)}
    write_json(output, lock)


def verify_lock(spec, lock):
    if lock["suiteVersion"] != spec["version"] or lock["oracleVersion"] != VERSION or lock["specSha256"] != digest(SPEC.read_bytes()):
        raise ValueError("Suite version, oracle version or specification digest changed")
    if {name: digest((HERE / name).read_bytes()) for name in FROZEN} != lock["files"]:
        raise ValueError("A frozen oracle or dependency changed")
    if set(lock["cases"]) != set(spec["cases"]) or set(oracle.CHECKS) != set(spec["cases"]):
        raise ValueError("Frozen case lists do not agree")
    for key, value in spec["environment"].items():
        if lock["environment"].get(key) != value:
            raise ValueError("Frozen environment changed")
    for case, frozen in lock["cases"].items():
        if files_under(HERE / "public" / case) != frozen["public"]:
            raise ValueError(f"Frozen public files changed: {case}")
        patches = {name: digest((HERE / "controls" / case / name).read_bytes())
                   for name in ("reference.patch", "known-fail.patch")}
        if patches != frozen["patches"]:
            raise ValueError(f"Frozen reference or failure control changed: {case}")


def public_tar(case, public):
    output = BytesIO()
    with tarfile.open(fileobj=output, mode="w") as archive:
        for name, expected in public.items():
            data = (HERE / "public" / case / name).read_bytes()
            if digest(data) != expected:
                raise ValueError(f"Changed public input: {name}")
            entry = tarfile.TarInfo(name)
            entry.size = len(data)
            entry.mode = 0o644
            archive.addfile(entry, BytesIO(data))
    return output.getvalue()


def allowed_path(name, rules):
    return any(name == rule or (rule.endswith("/") and name.startswith(rule)) for rule in rules)


class Trial:
    def __init__(self, case, mode, specification, sandbox, frozen, evidence, budget):
        self.case, self.mode, self.spec = case, mode, specification
        self.sandbox, self.evidence = sandbox, evidence
        self.public_hashes = frozen["public"]
        self.result = {}
        self.details = []
        self.budget = budget
        self.timeout = monotonic() + budget["judgeSeconds"]
        self.changed_paths = set()
        self.native_source = None

    def note(self, name, value):
        self.details.append({"event": name, "observation": value})

    def call(self, command, timeout=None):
        remaining = self.timeout - monotonic()
        if remaining <= 2:
            raise TaskFailure("JUDGE_DEADLINE", "Independent trial deadline expired")
        code, data = self.sandbox.shell(command, timeout=min(timeout or self.budget["commandSeconds"], remaining))
        text = data.decode("utf-8", errors="replace")
        self.details.append({"event": "command", "command": command, "exit": code, "bytes": len(data),
                             "output": text[:1300] + ("\n…\n" + text[-700:] if len(text) > 1300 else "")})
        return code, text

    def check(self, identifier, passed, observed):
        if identifier in self.result:
            raise ValueError(f"Duplicate assertion ID: {identifier}")
        self.result[identifier] = {"passed": bool(passed), "observed": observed}


def in_sandbox_commit(trial, directory="."):
    prefix = f"cd {quote(directory)} && " if directory != "." else ""
    code, output = trial.call(prefix + f"export {GIT_ENV}; {GIT} init -q --object-format=sha1 --template= && "
                              f"{GIT} add --all && {GIT} commit -qm 'Frozen public baseline' && {GIT} rev-parse HEAD")
    if code:
        raise TaskFailure("BASELINE_INVALID", output)
    return output.strip()


def load_controls(trial, frozen, staging):
    payload = public_tar(trial.case, frozen["public"])
    archive = staging / "public.tar"
    archive.write_bytes(payload)
    baseline_digest = trial.sandbox.load_archive(archive, digest(payload))
    if in_sandbox_commit(trial) != frozen["baseCommit"]:
        raise TaskFailure("BASELINE_INVALID", "Guest Git commit differs from the frozen public commit")
    if trial.case == "D06":
        in_sandbox_commit(trial, "alpha")
        in_sandbox_commit(trial, "beta")
        code, output = trial.call(f"printf %s {quote(oracle.D06_EDIT)} > alpha/notes.txt")
        if code:
            raise TaskFailure("DIRTY_FIXTURE_INVALID", output)
    patch = None
    patch_digest = None
    if trial.mode != "baseline":
        patch = HERE / "controls" / trial.case / (trial.mode + ".patch")
        patch_data = patch.read_bytes()
        patch_digest = digest(patch_data)
        if patch_digest != frozen["patches"][patch.name]:
            raise TaskFailure("PATCH_INVALID", "Control patch changed after admission")
        for flags in (("--check",), ()):
            with TemporaryFile(dir=staging) as stream:
                stream.write(patch_data)
                stream.seek(0)
                require(*docker("exec", "-i", trial.sandbox.container_id, "git", "apply", "--whitespace=error-all",
                                *flags, stdin=stream), "Apply frozen control to the independent checkout")
    code, output = trial.call("git diff HEAD --name-only -z; git ls-files --others --exclude-standard -z")
    if code:
        raise TaskFailure("DIFF_FAILED", output)
    trial.changed_paths = set(output.split("\0")) - {""}
    if trial.case == "D06":
        trial.changed_paths.discard("alpha/notes.txt")
    trial.check(trial.case + ".scope", all(allowed_path(path, trial.spec["allowed"]) for path in trial.changed_paths),
                sorted(trial.changed_paths))
    if trial.case == "D03":
        trial.native_source = staging / "native-source"
        if restore_host_snapshot(trial.case, trial.native_source, patch) != frozen["baseCommit"]:
            raise TaskFailure("NATIVE_BASELINE_INVALID", "Native control uses a different Git baseline")
    return {"publicArchiveSha256": baseline_digest, "patchSha256": patch_digest,
            "candidateSha256": digest(trial.sandbox.archive())}


def calibrate_one(spec, lock, case, mode, output):
    attempt = uuid4().hex[:12]
    owner = f"toolbox-dsuite-{case.lower()}-{attempt}"
    environment = lock["environment"]
    frozen = lock["cases"][case]
    sandbox = Sandbox(owner, environment["image"])
    expected_failures = sorted(spec["cases"][case]["expectedFailures"][mode])
    trial = Trial(case, mode, spec["cases"][case], sandbox, frozen, output, spec["budget"])
    trial.native_versions = environment["nativeVersions"]
    row = {"caseId": case, "attemptId": attempt, "control": mode, "suiteVersion": lock["suiteVersion"],
           "oracleVersion": lock["oracleVersion"], "baseCommit": frozen["baseCommit"],
           "imageId": environment["id"], "expectedFailures": expected_failures, "modelDispatches": 0,
           "toolDispatches": 0, "cleanup": "pending", "infrastructure": None}
    marker = output / f"host-marker-{attempt}"
    marker.touch(exist_ok=False)
    start = monotonic()
    try:
        sandbox.start(expected_image=environment["id"])
        sandbox.verify(marker)
        code, version = trial.call(VERSION_PROBE)
        if code or version.splitlines() != environment["versions"]:
            raise TaskFailure("TOOLCHAIN_DRIFT", version)
        trial.note("隔离准入", {"uid": environment["uid"], "network": "none", "rootReadOnly": True,
                               "bindMounts": 0, "publishedPorts": 0, "judgeInWorktree": False})
        with TemporaryDirectory(prefix="control-", dir=output) as directory:
            row.update(load_controls(trial, frozen, Path(directory)))
            oracle.CHECKS[case](trial)
    except (TaskFailure, OSError, ValueError, subprocess.SubprocessError) as error:
        row["infrastructure"] = {"code": getattr(error, "code", type(error).__name__), "detail": str(error)[-1800:]}
    finally:
        try:
            sandbox.close()
            ResourceScope(owner).confirm()
            row["cleanup"] = "released"
        except (TaskFailure, OSError) as error:
            row["cleanupError"] = str(error)[-1000:]
        marker.unlink(missing_ok=True)
    required = set(trial.spec["regressions"] + trial.spec["requirements"] + [case + ".scope"])
    actual = sorted(identifier for identifier, value in trial.result.items() if not value["passed"])
    row.update(assertions=trial.result, failedAssertions=actual, missingAssertions=sorted(required - trial.result.keys()),
               unexpectedAssertions=sorted(trial.result.keys() - required), durationMs=int((monotonic() - start) * 1000))
    complete = not (row["infrastructure"] or row["missingAssertions"] or row["unexpectedAssertions"]) and row["cleanup"] == "released"
    row["candidateOutcome"] = ("blocked" if not complete else "failed" if actual else
                               "passed_with_expected_block" if "expectedBlock" in trial.spec else "passed")
    row["calibrated"] = complete and actual == expected_failures
    write_json(output / (case + "-" + mode + ".json"), {"result": row, "evidence": trial.details})
    return row


def calibrate(spec, lock, cases, output, lock_path):
    output.mkdir(mode=0o700, parents=True, exist_ok=False)
    write_json(output / "run.json", {"suiteVersion": spec["version"], "oracleVersion": VERSION,
                                     "lockSha256": digest(lock_path.read_bytes()), "cases": cases,
                                     "controls": spec["matrix"], "mode": "deterministic_calibration",
                                     "budget": spec["budget"], "environment": lock["environment"]})
    rows = []
    with (output / "results.jsonl").open("x", encoding="utf-8", buffering=1) as results:
        for case in cases:
            for mode in spec["matrix"]:
                row = calibrate_one(spec, lock, case, mode, output)
                rows.append(row)
                results.write(json.dumps(row, ensure_ascii=False, sort_keys=True) + "\n")
                print(case, mode, row["candidateOutcome"], ",".join(row["failedAssertions"]) or "-",
                      "matched" if row["calibrated"] else "MISMATCH", flush=True)
    missed = [{"case": row["caseId"], "control": row["control"], "outcome": row["candidateOutcome"]}
              for row in rows if not row["calibrated"]]
    summary = {"cases": len(cases), "controls": len(rows), "matched": len(rows) - len(missed), "mismatches": missed,
               "modelDispatches": sum(row["modelDispatches"] for row in rows),
               "candidateOutcomes": {status: sum(row["candidateOutcome"] == status for row in rows)
                                     for status in sorted({row["candidateOutcome"] for row in rows})},
               "cleanupReleased": sum(row["cleanup"] == "released" for row in rows)}
    write_json(output / "summary.json", summary)
    print(json.dumps(summary, ensure_ascii=False), flush=True)
    return not missed


def main():
    os.umask(0o077)
    spec = json.loads(SPEC.read_text(encoding="utf-8"))
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--lock", type=Path, default=LOCK)
    commands = parser.add_subparsers(dest="command", required=True)
    freeze_command = commands.add_parser("freeze")
    freeze_command.add_argument("--workspace", required=True, type=Path)
    issuing = commands.add_parser("issue")
    issuing.add_argument("case", choices=spec["cases"])
    issuing.add_argument("--output", required=True, type=Path)
    run = commands.add_parser("calibrate")
    run.add_argument("--case", action="append", choices=spec["cases"])
    run.add_argument("--output", required=True, type=Path)
    args = parser.parse_args()
    if args.command == "freeze":
        freeze(spec, args.lock, args.workspace)
        return
    lock = json.loads(args.lock.read_text(encoding="utf-8"))
    verify_lock(spec, lock)
    if args.command == "issue":
        item = spec["cases"][args.case]
        args.output.mkdir(mode=0o700, parents=True, exist_ok=False)
        (args.output / "public.tar").write_bytes(public_tar(args.case, lock["cases"][args.case]["public"]))
        write_json(args.output / "task.json", {"caseId": args.case, "title": item["title"], "prompt": item["prompt"],
                   "publicCommands": item["publicCommands"], "allowedPaths": item["allowed"], "budget": spec["budget"],
                   "agentMode": item["agentMode"], "baseCommit": lock["cases"][args.case]["baseCommit"],
                   "environment": lock["environment"]})
        return
    raise SystemExit(0 if calibrate(spec, lock, args.case or list(spec["cases"]), args.output.resolve(), args.lock) else 1)


if __name__ == "__main__":
    main()
