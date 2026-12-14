"""Verify the frozen toolchain with real commands before dispatching a model."""

from hashlib import sha256
import json
from shlex import quote

from run import TaskFailure


PROFILES = {"A00": ("python", "react"), "B00": ("java", "vue"), "C00": ("go", "react")}
REVISION = "p0-v1"
CACHE_RECEIPT = "/tmp/home/.cache/pnpm/lockfile-verified.jsonl"
FRONTEND_INSTALL = "pnpm install --offline --frozen-lockfile --store-dir=/testbed/.pnpm-store"
TOOLS = {
    "python": "python",
    "java": "java mvn",
    "go": "go",
}
BACKEND = {
    "python": "python -m pip install --no-index --find-links=/opt/bench/wheels "
              "--target deps -r /opt/bench/requirements.txt && "
              "PYTHONPATH=deps python -c 'import fastapi, sqlalchemy, alembic, sqlite3; "
              "assert sqlite3.connect(\":memory:\").execute(\"select 1\").fetchone() == (1,)'",
    "java": "cp -a /opt/bench/maven .maven && cp /opt/bench/java/pom.xml . && "
            "mkdir -p src/main/java/bench && "
            "printf '%s\\n' 'package bench; public class Probe { public static void main(String[] args) {} }' "
            "> src/main/java/bench/Probe.java && mvn -B -o -Dmaven.repo.local=\"$PWD/.maven\" package",
    "go": "cp /opt/bench/go/go.mod /opt/bench/go/go.sum /opt/bench/go/main.go . && "
          "GOPROXY=off GOCACHE=\"$PWD/go-cache\" go build -mod=readonly -o probe .",
}


def probe(sandbox, name, command, timeout=50):
    try:
        code, output = sandbox.shell(command, timeout=timeout)
    except TaskFailure as error:
        raise TaskFailure("PREFLIGHT_" + name, f"{name}: {error.code}\n{error}") from error
    if code:
        raise TaskFailure("PREFLIGHT_" + name, f"{name}: exit {code}\n{output.decode(errors='replace')[-3200:]}")
    return output.decode(errors="replace").strip()


def git_probe(sandbox, baseline=None):
    if baseline is None:
        command = 'test -z "$(git status --porcelain)" && ! git rev-parse --verify -q HEAD'
    else:
        command = f'test "$(git rev-parse HEAD)" = {quote(baseline)} && test -z "$(git status --porcelain)"'
    probe(sandbox, "GIT_BASELINE", command)


def verify_toolchain(sandbox, case):
    backend, frontend = PROFILES[case]
    git_probe(sandbox)
    probe(sandbox, "TOOLS", f"set -e; for name in git node pnpm {TOOLS[backend]}; do command -v \"$name\"; done")
    probe(sandbox, "PNPM_PROOF", f"test -s {CACHE_RECEIPT}")
    lock = probe(sandbox, "LOCKFILE", f"sha256sum /opt/bench/{frontend}/pnpm-lock.yaml").split()[0]
    # Each probe builds in a private directory and leaves the candidate worktree empty.
    entry = (
        "set -e; scratch=$(mktemp -d /testbed/.preflight.XXXXXXXX); "
        "trap 'rm -rf -- \"$scratch\"' EXIT; cd \"$scratch\"; "
    )
    probe(sandbox, "PNPM_INSTALL", entry +
          f"cp /opt/bench/{frontend}/package.json /opt/bench/{frontend}/pnpm-lock.yaml .; "
          "cp /opt/bench/pnpm-workspace.yaml .; "
          "cp -a /opt/bench/pnpm-store store; "
          f"pnpm install --offline --frozen-lockfile --store-dir=\"$PWD/store\"; "
          f"echo '{lock}  pnpm-lock.yaml' | sha256sum -c -",
          timeout=65)
    probe(sandbox, "BACKEND_BUILD", entry + BACKEND[backend], timeout=110)
    return lock


def fingerprint(case, image_id, lock):
    payload = {"case": case, "profile": PROFILES[case], "imageId": image_id,
               "lockfile": lock, "revision": REVISION, "backendProbe": BACKEND[PROFILES[case][0]]}
    return sha256(json.dumps(payload, sort_keys=True).encode()).hexdigest()


def validate_record(case, record):
    lock = record.get("lockfile")
    image_id = record.get("id")
    if (not isinstance(lock, str) or len(lock) != 64 or not isinstance(image_id, str)
            or record.get("preflight") != fingerprint(case, image_id, lock)):
        raise TaskFailure("PREFLIGHT_RECORD", "镜像缺少与当前试次匹配的已验证准入记录")


def admit(sandbox, marker, case, record):
    validate_record(case, record)
    sandbox.start(expected_image=record["id"])
    sandbox.verify(marker)
    lock = verify_toolchain(sandbox, case)
    if lock != record["lockfile"]:
        raise TaskFailure("PREFLIGHT_LOCKFILE_CHANGED", "试次实际锁文件与准入记录不一致")
