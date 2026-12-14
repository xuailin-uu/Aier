"""Opt-in independent judge and repair flow for a sealed full-stack project."""

from hashlib import sha256
import json
from uuid import uuid4

from candidate_loop import Candidate, run_candidate_loop
from context_recovery import context_recovery, snapshot_workspace
from run import ARTIFACT_LIMIT, ResourceScope, Sandbox, TaskFailure, run_agent
from events import Journal
from recovery import Recovery, fingerprint
from development_admission import prompt_for, verify_workspace
from observed_shell import ObservedShell
from preflight import admit

PUBLIC = {
    "交付结构": "补齐根 README、启动、文档和测试目录。",
    "前端生产构建": "修复离线依赖、TypeScript 类型检查和生产构建。",
    "后端测试": "补齐真正发现并执行的后端回归。",
    "HTTP 独立验证": "核对生产前端、同源 API 健康和匿名后台拒绝。",
    "关系数据库": "使用迁移补齐真实业务关系数据和约束。",
}


def auto_repair(args, case, image, config, secrets):
    from develop import database_network, export_candidate, issued_prompt, judge

    source = args.judge_from
    with source.open("rb") as stream:
        data = stream.read(ARTIFACT_LIMIT + 1)
    if len(data) > ARTIFACT_LIMIT:
        raise TaskFailure("CANDIDATE_TOO_LARGE", "候选超过封存限制")
    initial = Candidate(source, sha256(data).hexdigest())
    attempt = uuid4().hex[:12]
    scope = args.run / "auto-repair"
    scope.mkdir(exist_ok=True)
    inputs = fingerprint({"case": case, "source": initial.digest, "image": image["id"],
                          "model": config["MODEL"], "seconds": args.case_seconds,
                          "context": args.context_window, "kind": "repair-v1"})
    with Recovery.open(args.run, case, inputs) as ledger:
        journal = Journal(args.run, secrets, attempt, ledger.state["task"])
        ledger.start_runtime(args.case_seconds)
        marker = scope / (attempt + ".marker")
        marker.touch(exist_ok=False)

        def isolated(kind, action):
            name = f"toolbox-fullstack-{case.lower()}-{kind}-{uuid4().hex[:12]}"
            ledger.owner(name)
            ledger.owner(name + "-app")
            try:
                with database_network(name, case, journal) as (network, env):
                    workspace = Sandbox(name + "-app", image["image"], network, env)
                    try:
                        return action(workspace)
                    finally:
                        workspace.close()
            finally:
                ResourceScope(name).confirm()
                ResourceScope(name + "-app").confirm()
                ledger.owners_released()

        def grade(candidate, number):
            def inside(workspace):
                workspace.start(expected_image=image["id"])
                workspace.verify(marker)
                result = judge(workspace, case, candidate.archive, journal, candidate.digest, structured=True)
                (scope / f"{attempt}-judge-{number}.json").write_text(json.dumps(result, ensure_ascii=False))
                return result
            return isolated("repair-judge", inside)

        def improve(candidate, feedback, number):
            def inside(workspace):
                admit(workspace, marker, case, image)
                workspace.load_archive(candidate.archive, candidate.digest)
                evidence = verify_workspace(workspace, case)
                observer = ObservedShell(workspace, journal, scope / f"{attempt}-output-{number}", contain_output=True)
                prompt = prompt_for(evidence) + issued_prompt(case, True, "\n".join(feedback))
                try:
                    def invoke(text, window, available):
                        return run_agent(args.runtime, config, text, observer, journal, case, timeout=available,
                                         recovery=ledger, development=True, context_window=window)
                    def preserve(payload, digest):
                        filename = f"{attempt}-context-{number}-{digest[:12]}"
                        artifact = export_candidate(args.run, case, filename, payload)
                        ledger.seal(artifact, digest, "lost")
                    result = context_recovery(
                        invoke, lambda: snapshot_workspace(workspace, preserve), ledger, prompt, args.context_window,
                        lambda: ledger.start_runtime(args.case_seconds),
                        lambda level, code, message: journal.emit(case, "上下文恢复", level, message, code=code),
                        enabled=True,
                    )
                except TaskFailure as error:
                    result = None
                    journal.emit(case, "自动返修", "warning", "Agent 中断，正在保全候选", code=error.code)
                payload = workspace.archive()
                digest = sha256(payload).hexdigest()
                artifact = export_candidate(args.run, case, f"{attempt}-repair-{number}", payload)
                unknown = ledger.pending_tools()
                ledger.seal(artifact, digest, "done" if result else "failed", forensic=unknown)
                return None if unknown else Candidate(artifact, digest)
            return isolated("repair", inside)

        try:
            result = run_candidate_loop(initial, grade, improve, PUBLIC, ledger.state.setdefault("repair", {}),
                                        ledger.save, enabled=True,
                                        remaining=lambda: ledger.start_runtime(args.case_seconds))
            result["budget"] = ledger.budget()
            (scope / f"{attempt}-result.json").write_text(json.dumps(result, ensure_ascii=False, indent=2) + "\n")
            ledger.finish(result["passed"])
            return result["passed"]
        finally:
            marker.unlink(missing_ok=True)
