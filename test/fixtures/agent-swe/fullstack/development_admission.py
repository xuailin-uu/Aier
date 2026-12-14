"""Verify the capabilities presented to a coding task after loading its candidate."""

from preflight import PROFILES, TOOLS
from run import TaskFailure, require


REQUIRED = ("bash", "git", "node", "pnpm", "grep", "find", "sed")
OPTIONAL = ("rg", "apply_patch", "curl", "python3")


def verify_workspace(sandbox, case="A00"):
    profile, _ = PROFILES[case]
    required = (*REQUIRED, *TOOLS[profile].split())
    suite = " ".join((*required, *OPTIONAL))
    _, observation = sandbox.shell(f"for name in {suite}; do "
                                   "if command -v \"$name\" >/dev/null; then printf '%s\\n' \"$name\"; fi; done")
    tools = set(observation.decode(errors="replace").splitlines())
    missing = set(required) - tools
    if missing:
        raise TaskFailure("DEVELOPMENT_TOOL_MISSING", "Missing required sandbox tools: " + ", ".join(sorted(missing)))
    # Every loaded archive has its own Git state. The user checkout stays outside the sandbox.
    commit = require(*sandbox.shell("set -e; git add --all; "
                     "git -c user.name='Fixture Baseline' -c user.email=baseline@fixture.invalid "
                     "-c commit.gpgsign=false commit -qm 'Verified candidate input'; "
                     "git rev-parse --verify HEAD; test -z \"$(git status --porcelain)\""),
                     "Record candidate Git baseline").decode().strip()
    if not commit or len(commit) != 40 or any(letter not in "0123456789abcdef" for letter in commit):
        raise TaskFailure("DEVELOPMENT_BASELINE_INVALID", "Git did not return a verified candidate revision")
    return {"baseline": commit, "available": sorted(tools), "unavailable": sorted(set(OPTIONAL) - tools)}


def prompt_for(evidence):
    missing = ", ".join(evidence["unavailable"]) or "无"
    return (f"本试次的候选 Git 起点已核对，HEAD 为 {evidence['baseline']}。"
            f"已确认工具为 {', '.join(evidence['available'])}，缺少的可选工具为 {missing}。"
            "用 grep/find 查看源码，用已确认的 Node、sed 或 git apply 编辑。"
            "读源码优先使用 bench-read-file 相对路径 起始行 结束行（最多 80 行）；重叠片段只发送新行。已有或长结果可用 bench-read-output 回读。\n\n")
