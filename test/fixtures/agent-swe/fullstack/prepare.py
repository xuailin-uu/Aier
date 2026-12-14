"""Build pinned, offline tool images and surface provisioning failures on the dashboard."""

import argparse
import json
from pathlib import Path
import subprocess
from uuid import uuid4

from events import Journal
from preflight import PROFILES, REVISION, fingerprint, verify_toolchain
from run import Sandbox, docker, require, TaskFailure


SOURCES = {
    "NODE_IMAGE": "node:24-bookworm",
    "PYTHON_IMAGE": "python:3.12-bookworm",
    "JAVA_IMAGE": "maven:3-eclipse-temurin-21",
    "GO_IMAGE": "golang:1.25-bookworm",
}
CONTEXT = Path(__file__).resolve().parent / "images"


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--run", required=True, type=lambda path: Path(path).resolve())
    args = parser.parse_args()
    args.run.mkdir(parents=True, exist_ok=True)
    journal = Journal(args.run, attempt=uuid4().hex[:12])
    frozen = {}
    try:
        for key, name in SOURCES.items():
            manifest = require(*docker("image", "inspect", "--format", "{{index .RepoDigests 0}}", name), name)
            frozen[key] = manifest.decode().strip()
            journal.emit("准备", "工具链镜像", "passed", f"已锁定 {name}", detail=frozen[key])
    except TaskFailure as error:
        journal.emit("准备", "工具链镜像", "error", "基础镜像无法冻结", code=error.code, detail=error)
        raise SystemExit(1) from None
    journal.emit("准备", "工具链", "running", "正在构建三个离线开发镜像", kind="suite")
    prepared = {}
    manifest = args.run / f"images-{REVISION}.json"
    temporary = manifest.with_suffix(f".{uuid4().hex}.next")

    def publish():
        temporary.write_text(json.dumps(prepared, indent=2) + "\n", encoding="utf-8")
        temporary.replace(manifest)

    publish()
    for case, (target, _) in PROFILES.items():
        image = f"toolbox-fullstack-{target}:{REVISION}"
        log = args.run / f"build-{target}-{REVISION}.log"
        journal.emit(case, "工具链", "running", f"构建 {target} 镜像")
        try:
            command = ["docker", "build", "--progress=plain", "--target", target, "--tag", image]
            for key, digest in frozen.items():
                command.extend(("--build-arg", f"{key}={digest}"))
            with log.open("wb") as output:
                result = subprocess.run([*command, str(CONTEXT)], stdout=output, stderr=subprocess.STDOUT,
                                        timeout=540, check=False)
            if result.returncode:
                with log.open("rb") as output:
                    output.seek(max(0, log.stat().st_size - 2400))
                    detail = output.read().decode(errors="replace")
                journal.emit(case, "工具链", "error", "离线依赖镜像构建失败",
                             code=f"BUILD_EXIT_{result.returncode}", detail=detail)
                continue
            identifier = require(*docker("image", "inspect", "--format", "{{.Id}}", image), image).decode().strip()
            sandbox = Sandbox("toolbox-fullstack-preflight-" + uuid4().hex[:12], image)
            try:
                sandbox.start(expected_image=identifier)
                sandbox.verify(args.run / "events.jsonl")
                lock = verify_toolchain(sandbox, case)
            finally:
                sandbox.close()
            proof = fingerprint(case, identifier, lock)
            prepared[case] = {"image": image, "id": identifier, "bases": frozen, "lockfile": lock, "preflight": proof}
            publish()
            journal.emit(case, "工具链", "passed", f"{target} 禁网安装与构建通过", detail=f"{identifier} · {proof}")
        except (TaskFailure, OSError, subprocess.SubprocessError) as error:
            journal.emit(case, "工具链", "error", "离线镜像准备中断",
                         code=getattr(error, "code", type(error).__name__), detail=error)
    state = "离线工具链已就绪" if len(prepared) == len(PROFILES) else f"离线工具链就绪 {len(prepared)}/{len(PROFILES)}"
    journal.emit("准备", "工具链", "passed" if prepared else "error", state, kind="suite")
    raise SystemExit(0 if len(prepared) == len(PROFILES) else 1)


if __name__ == "__main__":
    main()
