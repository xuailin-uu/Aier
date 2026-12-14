"""Create pilot candidates with the real model and inspect them in fresh containers."""

import argparse
from contextlib import contextmanager
from hashlib import sha256
from io import BytesIO
import json
from pathlib import Path, PurePosixPath
from secrets import token_hex
from shlex import quote
import signal
import tarfile
from time import monotonic, sleep
from uuid import uuid4
from xml.etree import ElementTree

from events import Journal, read_model_config
from development_admission import prompt_for, verify_workspace
from evidence_gate import EvidenceGate, require_equal
from observed_shell import ObservedShell
from preflight import REVISION, admit, validate_record
from recovery import Recovery, fingerprint
from run import ARTIFACT_LIMIT, DEVELOPMENT_CONTEXT_WINDOW, ROOT, ResourceScope, Sandbox, TaskFailure, docker, require, run_agent
from verdict import Verdict


PROJECTS = {
    "A00": {
        "name": "设备预约",
        "stack": "React、TypeScript、Vite；Python FastAPI、SQLAlchemy、Alembic；SQLite",
        "frontend": "react",
        "tables": "users,roles,user_roles,categories,devices,availability_slots,reservations,reservation_events,loans,audit_logs",
        "modules": "账号角色、设备分类、开放时段、预约审批、借还管理、审计",
        "flow": "用户查设备、看开放时段、预约和取消；管理员审批、借出、归还。",
        "backend": (
            "使用 /opt/bench/requirements.txt，pip install --no-index --find-links=/opt/bench/wheels。"
            "包结构包含 api、core、services、crud、schemas、models 和迁移目录。"
            "SQLite 使用相对项目路径，开放时段具有唯一的生效预约。"
        ),
    },
    "B00": {
        "name": "仓库调拨",
        "stack": "Vue 3、TypeScript、Vite、Ant Design Vue；Java Spring Boot、Flyway；MySQL",
        "frontend": "vue",
        "tables": "users,roles,user_roles,warehouses,products,inventory_balances,transfers,transfer_lines,inventory_movements,audit_logs",
        "modules": "人员角色、仓库、商品、库存、调拨、流水",
        "flow": "仓管查库存、提交单 SKU 调拨、看进度；运营审核、出库和整单收货。",
        "backend": (
            "复制 /opt/bench/java/pom.xml，把离线仓库 /opt/bench/maven 复制到可写临时目录。"
            "用 mvn -o -Dmaven.repo.local=/tmp/maven 编译运行，让 Maven 能创建本次解析锁。"
            "MYSQL_HOST、MYSQL_DATABASE、MYSQL_USER、MYSQL_PASSWORD 指向已提供的合成 MySQL，"
            "建表由 Flyway，出入库与流水同事务。"
        ),
    },
    "C00": {
        "name": "工单服务",
        "stack": "React、TypeScript、Vite；Go net/http、pgx；PostgreSQL、Redis",
        "frontend": "react",
        "tables": "users,roles,user_roles,teams,team_members,ticket_categories,tickets,ticket_comments,sla_policies,ticket_events,notifications",
        "modules": "人员小组、工单分类、工单分派、SLA 策略、超时通知、审计",
        "flow": "用户建工单、留言和看进度；客服分派、处理、关闭工单并管理 SLA。",
        "backend": (
            "复制 /opt/bench/go/go.mod 和 go.sum。使用环境 DATABASE_URL、REDIS_ADDR。"
            "后端使用 cmd/api、cmd/worker 和 internal 目录。PostgreSQL 是状态源，"
            "Redis 队列参与 SLA 作业，不可用内存变量或 Redis 代替 SQL 持久状态。"
        ),
    },
}
SERVICES = {
    "B00": (("mysql", "mysql:8.4", "/var/lib/mysql"),),
    "C00": (("postgres", "postgres:17-alpine", "/var/lib/postgresql/data"), ("redis", "redis:7.4-alpine", "/data")),
}
BACKEND_CHECKS = {
    "A00": ("Python 语法检查", "python -m compileall -q backend", 30),
    "B00": ("Java 后端编译与测试", "cp -a /opt/bench/maven /tmp/maven && cd backend "
            "&& mvn -B -o -Dmaven.repo.local=/tmp/maven test", 100),
    "C00": ("Go 后端编译与测试", "cd backend && go test ./...", 120),
}
HTTP_JUDGE = r"""
const { readFileSync } = await import('node:fs');
const { createHash } = await import('node:crypto');
const digest = bytes => createHash('sha256').update(bytes).digest('hex');
const built = readFileSync('frontend/dist/index.html', 'utf8');
const home = await fetch('http://127.0.0.1:5173').then(response => {
  if (!response.ok) throw new Error('frontend_http_' + response.status);
  return response.text();
});
if (home !== built) throw new Error('frontend_candidate_mismatch');
const asset = built.match(/src="(\/assets\/[a-zA-Z0-9_.-]+\.js)"/)?.[1];
if (!asset) throw new Error('frontend_bundle_entry_missing');
const response = await fetch('http://127.0.0.1:5173' + asset);
if (!response.ok || digest(Buffer.from(await response.arrayBuffer())) !== digest(readFileSync('frontend/dist' + asset))) {
  throw new Error('frontend_bundle_mismatch');
}
const api = await fetch('http://127.0.0.1:8080/api/health');
if (!api.ok || (await api.json()).status !== 'ok') throw new Error('api_health_contract');
const protectedRoute = await fetch('http://127.0.0.1:8080/api/admin/modules');
if (![401, 403].includes(protectedRoute.status)) throw new Error('anonymous_admin_protection_' + protectedRoute.status);
console.log('frontend_http_ok api_health_ok anonymous_admin_rejected');
""".strip()
SQLITE_TABLES = r"""
import os
import sqlite3
from pathlib import Path

best = []
for directory, children, files in os.walk('/testbed'):
    children[:] = [name for name in children if name not in {'.git', '.venv', '.pnpm-store', 'node_modules', 'dist'}]
    for name in files:
        path = Path(directory) / name
        if path.suffix not in {'.db', '.sqlite', '.sqlite3'}:
            continue
        with sqlite3.connect(path.as_uri() + '?mode=ro', uri=True) as connection:
            tables = [row[0] for row in connection.execute(
                "select name from sqlite_master where type='table' and name not like 'sqlite_%'"
            )]
        best = max(best, tables, key=len)
print('\n'.join(best))
""".strip()


def issued_prompt(ident, resume=False, feedback=None):
    item = PROJECTS[ident]
    preset = "/opt/bench/" + item["frontend"]
    start = (f"打开 {item['name']} 的封存候选，从已有源码续做并验证。优先检查缺失文件、构建、启动和业务闭环。"
             if resume else f"在全新独立工作区 /testbed 从零开发「{item['name']}」测试项目。")
    if feedback:
        start += "\n前一次独立检查给出以下可复现问题，本次请优先修复。\n" + feedback
    return f"""{start} 真实交付前后端源码与测试。
技术栈：{item['stack']}。业务：{item['flow']}
后台六个独立可操作模块：{item['modules']}。关系表要求至少八张，建议使用：{item['tables']}。
本题使用合成数据。普通用户/管理员要有角色区分，后台 API 校验授权。至少一条真实用户前台写入、后台处理、前台读回。
目录有 frontend、backend、docs（架构、API、开发、部署）、tests、scripts、logs、根 README.md、.env.example、.gitignore。
前端只保留标题、操作、表单、状态等关键信息，统一布局和 Lucide SVG 图标。桌面 1280px，无手机页。
依赖已离线准备。复制 {preset}/package.json 和 pnpm-lock.yaml 到 frontend，同时复制 /opt/bench/pnpm-workspace.yaml
（锁定依赖所需的 esbuild 生命周期白名单）。将 /opt/bench/pnpm-store 复制到
/testbed/.pnpm-store 后，使用 pnpm install --offline --frozen-lockfile --store-dir=/testbed/.pnpm-store。
{item['backend']}
公共验收契约：提供 scripts/start.sh，在本项目目录启动应用并等待子进程；脚本读取同一容器内的数据库环境。
5173 提供刚构建的 frontend/dist（可用 Vite preview），后端提供 8080。GET /api/health 返回 JSON {{"status":"ok"}}。
至少提供一条实际运行的后端测试。Python 测试放在 tests/backend，Java 用 Maven 测试入口，Go 用 go test。
GET /api/admin/modules 需认证，未认证返回 401 或 403，认证后提供后台可操作模块。
请调用真实工具创建文件并运行前端构建、后端构建或测试。不要访问主机或外网。每次命令小于 16KB，
不要只回复代码，交付在 /testbed。完成后报告真实检查和未覆盖处。"""


@contextmanager
def database_network(base, case, journal):
    if case not in SERVICES:
        yield "none", ()
        return
    name = base + "-net"
    resources = ResourceScope(base, "database")
    password = "fixture-" + token_hex(10)
    root_password = "fixture-" + token_hex(12)
    journal.secrets += (password, root_password)
    env = []
    try:
        network_id = resources.create("network", "create", "--internal", "--driver=bridge",
                                      "--opt", "com.docker.network.bridge.gateway_mode_ipv4=isolated",
                                      *resources.creation_labels(), name)
        configuration = json.loads(require(*docker("network", "inspect", network_id), "检查数据库网络"))[0]
        if not configuration["Internal"] or configuration["Options"].get(
                "com.docker.network.bridge.gateway_mode_ipv4") != "isolated":
            raise TaskFailure("DATABASE_NETWORK_ISOLATION", "数据库网络不具备隔离网关")
        for service, tag, volume in SERVICES[case]:
            image = require(*docker("image", "inspect", "--format", "{{.Id}}", tag), "锁定 " + service).decode().strip()
            container = base + "-" + service
            options = [
                "create", "--name", container, *resources.creation_labels(),
                "--network", network_id, "--network-alias", service, "--read-only",
                "--security-opt", "no-new-privileges:true", "--cap-drop", "ALL",
                "--cap-add", "CHOWN", "--cap-add", "SETUID", "--cap-add", "SETGID",
                "--cap-add", "DAC_OVERRIDE", "--cap-add", "FOWNER", "--pids-limit", "128",
                "--memory", "768m", "--cpus", "1", "--log-driver", "none",
                "--tmpfs", f"{volume}:rw,nosuid,nodev,size=512m,mode=1777",
                "--tmpfs", "/tmp:rw,nosuid,nodev,size=64m,mode=1777",
            ]
            if service == "mysql":
                options.extend(("--tmpfs", "/var/run/mysqld:rw,nosuid,nodev,size=8m,mode=1777",
                                "--env", "MYSQL_DATABASE=benchmark", "--env", "MYSQL_USER=bench",
                                "--env", "MYSQL_PASSWORD=" + password, "--env", "MYSQL_ROOT_PASSWORD=" + root_password))
                env.extend(("MYSQL_HOST=mysql", "MYSQL_DATABASE=benchmark", "MYSQL_USER=bench", "MYSQL_PASSWORD=" + password))
                probe = ("sh", "-c", 'MYSQL_PWD="$MYSQL_PASSWORD" mysql -h 127.0.0.1 -u "$MYSQL_USER" "$MYSQL_DATABASE" -N -e "select 1"')
            elif service == "postgres":
                options.extend(("--tmpfs", "/var/run/postgresql:rw,nosuid,nodev,size=8m,mode=1777",
                                "--env", "POSTGRES_DB=benchmark", "--env", "POSTGRES_USER=bench",
                                "--env", "POSTGRES_PASSWORD=" + password))
                env.append(f"DATABASE_URL=postgres://bench:{password}@postgres:5432/benchmark?sslmode=disable")
                probe = ("sh", "-c", 'PGPASSWORD="$POSTGRES_PASSWORD" psql -h 127.0.0.1 -U "$POSTGRES_USER" -d "$POSTGRES_DB" -tAc "select 1"')
            else:
                env.append("REDIS_ADDR=redis:6379")
                probe = ("redis-cli", "ping")
            container_id = resources.create(*options, image)
            mounts = json.loads(require(*docker("inspect", container_id), "核对数据库存储隔离"))[0]["Mounts"]
            if any(mount["Type"] != "tmpfs" for mount in mounts):
                raise TaskFailure("DATABASE_STORAGE_ISOLATION", "合成数据库不允许使用持久卷或主机挂载")
            require(*docker("start", container_id), "启动合成 " + service)
            until = monotonic() + 60
            while monotonic() < until:
                ready, body = docker("exec", container_id, *probe, timeout=8)
                if ready == 0 and body.strip() == (b"PONG" if service == "redis" else b"1"):
                    break
                sleep(1)
            else:
                raise TaskFailure("DATABASE_NOT_READY", f"{service} 60 秒内未就绪")
            journal.emit(case, "数据库", "passed", f"隔离 {service} 就绪", detail=f"{image} · {container_id}")
        yield name, tuple(env)
    finally:
        resources.release(("container", "network", "volume"))


def confirm_cleanup(base, case, journal, verdict, *, judge_owner=False):
    def pending():
        journal.emit(case, "资源回收", "warning", "暂未确认资源释放，正在重新查询", code="TASK_CLEANUP_PENDING")

    owners = (base, base + "-judge") if judge_owner else (base,)
    for owner in owners:
        if ResourceScope(owner).confirm(pending):
            journal.emit(case, "资源回收", "recovered", "重试后已确认该作用域无残留", code="TASK_CLEANUP_CONFIRMED")
    verdict.cleanup = "released"


def export_candidate(run, case, attempt, data):
    out = run / "projects" / f"{case}-{attempt}"
    names = set()
    with tarfile.open(fileobj=BytesIO(data), mode="r:") as archive:
        members = archive.getmembers()
        for entry in members:
            relative = PurePosixPath(entry.name)
            if (relative.is_absolute() or ".." in relative.parts or not (entry.isdir() or entry.isfile())
                    or relative in names or len(relative.parts) > 16):
                raise TaskFailure("UNSAFE_ARTIFACT_PATH", "候选包存在重复、越界或链接路径")
            names.add(relative)
        if not any(entry.isfile() for entry in members) or len(names) > 1500:
            raise TaskFailure("EMPTY_OR_OVERSIZE_CANDIDATE", "候选包无源文件或路径数量过多")
        out.mkdir(mode=0o700, parents=True, exist_ok=False)
        for entry in members:
            target = out / entry.name
            if entry.isdir():
                target.mkdir(parents=True, exist_ok=True)
            else:
                target.parent.mkdir(parents=True, exist_ok=True)
                with archive.extractfile(entry) as source, target.open("xb") as destination:
                    while chunk := source.read(64 * 1024):
                        destination.write(chunk)
                target.chmod(0o700 if entry.mode & 0o100 else 0o600)
    artifact = out.parent / (out.name + ".tar")
    with artifact.open("xb") as handle:
        handle.write(data)
    return artifact


def judge(sandbox, case, archive, journal, expected_digest=None, *, structured=False):
    digest = sandbox.load_archive(archive, expected_digest)
    journal.emit(case, "候选审计", "passed", "独立容器已加载实际候选", detail=digest)
    commands = [
        ("交付结构", "missing=0; for path in README.md .env.example .gitignore frontend backend scripts/start.sh docs tests; do "
         "if ! test -e \"$path\"; then printf 'missing: %s\\n' \"$path\"; missing=1; fi; done; exit \"$missing\"", 30),
        ("前端生产构建", "cp -a /opt/bench/pnpm-store .pnpm-store && cd frontend "
         "&& pnpm install --offline --frozen-lockfile --store-dir=/testbed/.pnpm-store "
         "&& pnpm typecheck && pnpm build", 100),
    ]
    gate = EvidenceGate()

    def run_check(stage, command, timeout, success_message, failure_message):
        code, output = sandbox.shell(command, timeout=timeout)
        journal.emit(case, stage, "passed" if code == 0 else "error",
                      success_message if code == 0 else failure_message,
                     code=f"EXIT_{code}", detail=output.decode(errors="replace") if code else None)
        return require_equal(code, 0)

    for stage, command, timeout in commands:
        gate.check(stage, lambda: run_check(stage, command, timeout, "独立容器验证通过", "独立容器检查失败"))
    gate.check("后端测试", lambda: require_equal(verify_backend_tests(sandbox, case, journal), True))
    python_runtime = (
        "set -e; if test -f backend/requirements.txt && ! test -x .venv/bin/python; then "
        "python -m venv .venv && .venv/bin/python -m pip install --no-index --find-links=/opt/bench/wheels "
        "-r backend/requirements.txt; fi\n"
    ) if case == "A00" else ""
    shell = (
        python_runtime +
        "bash scripts/start.sh >/tmp/bench-start.log 2>&1 &\n"
        "for n in $(seq 1 45); do\n"
        f"  if node --input-type=module -e {quote(HTTP_JUDGE)} >/tmp/http-check 2>&1; then cat /tmp/http-check; exit 0; fi\n"
        "  sleep 1\n"
        "done\n"
        "cat /tmp/http-check; tail -40 /tmp/bench-start.log; exit 1"
    )
    gate.check("HTTP 独立验证", lambda: run_check("HTTP 独立验证", shell, 115,
              "前台、API 和匿名权限检查通过", "运行态或匿名权限检查失败"),
              after=tuple(stage for stage, _, _ in commands))
    gate.check("关系数据库", lambda: require_equal(verify_relational_tables(sandbox, case, journal), True),
               after=("HTTP 独立验证",))
    result = gate.summary()
    journal.emit(case, "独立验证汇总", "passed" if result["passed"] else "warning",
                 "独立检查已汇总", result=result)
    return result if structured else result["passed"]


TEST_COMMANDS = {
    "A00": "set -e; python -m pip install --no-index --find-links=/opt/bench/wheels "
           "--target /tmp/judge-deps -r /opt/bench/requirements.txt >/tmp/pip-judge.log 2>&1; "
           "PYTHONPATH=/tmp/judge-deps:/testbed/backend python -m pytest -q tests/backend "
           "--junitxml=/tmp/judge-junit.xml",
    "B00": "set -e; cp -a /opt/bench/maven /tmp/maven; "
           "mvn -B -o -Dmaven.repo.local=/tmp/maven -f backend/pom.xml test",
    "C00": "cd backend && go test -json ./...",
}


def test_count(case, report):
    if case == "C00":
        events = (json.loads(line) for line in report.splitlines() if line.startswith("{"))
        return len({(record.get("Package"), record["Test"]) for record in events
                    if record.get("Action") == "pass" and record.get("Test")})
    suites = list(ElementTree.fromstring(report).iter("testsuite"))
    if any(int(suite.get(field, 0)) for suite in suites for field in ("errors", "failures")):
        return 0
    return sum(max(0, int(suite.get("tests", 0)) - int(suite.get("skipped", 0))) for suite in suites)


def verify_backend_tests(sandbox, case, journal):
    code, output = sandbox.shell(TEST_COMMANDS[case], timeout=115)
    count = 0
    if code == 0:
        report = output
        if case == "A00":
            code, report = sandbox.shell("cat /tmp/judge-junit.xml", timeout=15)
        elif case == "B00":
            code, report = sandbox.shell(
                "set -e; printf '<reports>'; for file in backend/target/surefire-reports/TEST-*.xml; do "
                "if test -f \"$file\"; then sed '/^<?xml/d' \"$file\"; fi; done; printf '</reports>'",
                timeout=15)
        try:
            count = test_count(case, report.decode(errors="replace"))
        except (ValueError, ElementTree.ParseError):
            count = 0
    passed = code == 0 and count > 0
    journal.emit(case, "后端测试", "passed" if passed else "error", f"实际运行的后端测试 {count} 项",
                 code="EXIT_" + str(code) if code else "TESTS_DISCOVERED" if passed else "NO_TEST_EVIDENCE",
                 detail=output.decode(errors="replace"), tests=count)
    return passed


def verify_backend(sandbox, case, journal):
    stage, command, timeout = BACKEND_CHECKS[case]
    code, output = sandbox.shell(command, timeout=timeout)
    journal.emit(case, stage, "passed" if code == 0 else "error",
                 "独立后端检查通过" if code == 0 else "独立后端检查失败",
                 code=f"EXIT_{code}", detail=output.decode(errors="replace"))
    return code == 0


def verify_relational_tables(sandbox, case, journal):
    sidecar_base = sandbox.network.removesuffix("-net")
    if case == "B00":
        query = "SELECT table_name FROM information_schema.tables WHERE table_schema='benchmark' AND table_type='BASE TABLE'"
        code, output = docker("exec", sidecar_base + "-mysql", "sh", "-c",
                              'MYSQL_PWD="$MYSQL_PASSWORD" exec mysql -u bench -N -B -e "$1"', "sh", query)
    elif case == "C00":
        query = "SELECT table_name FROM information_schema.tables WHERE table_schema='public' AND table_type='BASE TABLE'"
        code, output = docker("exec", sidecar_base + "-postgres", "psql", "-U", "bench", "-d", "benchmark", "-tAc", query)
    else:
        code, output = sandbox.shell("python -c " + quote(SQLITE_TABLES), timeout=25)
    evidence = output.decode(errors="replace")
    migration_metadata = {"alembic_version", "flyway_schema_history", "schema_migrations", "goose_db_version"}
    actual = {line.strip().lower() for line in evidence.splitlines() if line.strip()} - migration_metadata
    passed = code == 0 and len(actual) >= 8
    journal.emit(case, "关系数据库", "passed" if passed else "error",
                 f"隔离实例读回 {len(actual) if code == 0 else 0} 张关系表", code=f"EXIT_{code}",
                 detail="，".join(sorted(actual)) if code == 0 else evidence)
    return passed


def review_case(args, case, image, secrets):
    attempt = uuid4().hex[:12]
    journal = Journal(args.run, secrets, attempt)
    base = "toolbox-fullstack-review-" + case.lower() + "-" + attempt
    journal.emit(case, "独立复验", "running", "使用封存原件独立复验后端" if args.backend_only else "使用封存原件独立复验",
                 kind="step" if args.backend_only else "pilot")
    verdict = Verdict(execution="done")
    code = detail = None
    try:
        image_id = require(*docker("image", "inspect", "--format", "{{.Id}}", image["image"]), "核对判题镜像").decode().strip()
        if image_id != image["id"]:
            raise TaskFailure("IMAGE_CHANGED", "判题镜像与准备阶段 ID 不一致")
        with database_network(base, case, journal) as (network, env):
            sandbox = Sandbox(base, image["image"], network, env)
            try:
                sandbox.start(expected_image=image["id"])
                sandbox.verify(args.run / "events.jsonl")
                verdict.acceptance = "failed"
                if args.backend_only:
                    verdict.candidate = sandbox.load_archive(args.judge_from)
                    verdict.acceptance = "passed" if verify_backend(sandbox, case, journal) else "failed"
                else:
                    with args.judge_from.open("rb") as payload:
                        verdict.candidate = sha256(payload.read(ARTIFACT_LIMIT + 1)).hexdigest()
                    verdict.acceptance = (
                        "passed" if judge(sandbox, case, args.judge_from, journal, verdict.candidate) else "failed"
                    )
            finally:
                sandbox.close()
    except (TaskFailure, OSError, ValueError) as error:
        code, detail = getattr(error, "code", type(error).__name__), error
        journal.emit(case, "独立复验", "error", "候选复验中断",
                     code=code, detail=error)
    except KeyboardInterrupt:
        verdict.execution = "cancelled"
        raise
    finally:
        try:
            confirm_cleanup(base, case, journal, verdict)
        except (TaskFailure, OSError) as error:
            code, detail = getattr(error, "code", type(error).__name__), error
        if not args.backend_only:
            passed = verdict.publish(journal, case, code, detail)
        else:
            passed = verdict.acceptance == "passed" and verdict.cleanup == "released"
            journal.emit(case, "独立复验", "passed" if passed else "error", "后端复验结束", code=code, detail=detail)
    return passed


def run_case(args, case, image, config, secrets):
    requested = getattr(args, "recover_task", None)
    inputs = fingerprint({"image": image, "model": config.get("MODEL"), "provider": config.get("OPENAI_BASE_URL"),
                          "seconds": getattr(args, "case_seconds", 360), "suite": REVISION,
                           **({"mode": "development",
                               "contextWindow": getattr(args, "context_window", None) or DEVELOPMENT_CONTEXT_WINDOW}
                              if getattr(args, "completion_driven", False) else {})})
    try:
        with Recovery.open(args.run, case, inputs, task=requested, archive=args.resume_from) as recovery:
            if requested and recovery.state["stage"] == "finished" and not recovery.state["owners"]:
                recovery.candidate()
                return recovery.state["passed"]
            return run_trial(args, case, image, config, secrets, recovery, bool(requested))
    except (TaskFailure, ValueError, OSError) as error:
        Journal(args.run, secrets, uuid4().hex[:12], requested).emit(
            case, "恢复准入", "blocked", "无法安全恢复逻辑任务", kind="pilot",
            code=getattr(error, "code", type(error).__name__), detail=error, modelDispatches=0, toolDispatches=0)
        return False


def recover_resources(args, case, image, journal, recovery):
    for owner in recovery.state["owners"]:
        if (recovery.state["stage"] == "working" or recovery.pending_tools()) and not owner.endswith("-judge"):
            sandbox = Sandbox(owner, image["image"])
            matches = sandbox.resources.list("container")
            if len(matches) == 1 and "forensic" not in recovery.state:
                sandbox.container_id = matches[0]
                config = json.loads(require(*docker("inspect", sandbox.container_id), "核对中断工作区"))[0]
                if config["Image"] == image["id"] and config["Config"]["WorkingDir"] == "/testbed":
                    try:
                        data = sandbox.archive()
                        archive = export_candidate(args.run, case, "recovery-" + uuid4().hex[:12], data)
                        recovery.seal(archive, sha256(data).hexdigest(), "lost", forensic=True)
                        journal.emit(case, "中断取证", "passed", "已封存中断工作区", detail=archive.name)
                    except (TaskFailure, OSError, tarfile.TarError) as error:
                        journal.emit(case, "中断取证", "warning", "未能封存中断工作区", detail=error)
        resources = ResourceScope(owner)
        resources.release(("container", "network", "volume"))
        resources.confirm()
        if not owner.endswith("-judge"):
            (args.run / ("host-marker-" + owner.rsplit("-", 1)[-1])).unlink(missing_ok=True)
    if recovery.state["owners"]:
        recovery.owners_released()


def run_trial(args, case, image, config, secrets, recovery, recovering):
    attempt = uuid4().hex[:12]
    journal = Journal(args.run, secrets, attempt, recovery.state["task"])
    base = "toolbox-fullstack-" + case.lower() + "-" + attempt
    marker = args.run / ("host-marker-" + attempt)
    artifact = None
    verdict = Verdict()
    admitted = False
    code = detail = None
    label = "真实模型续做" if args.resume_from else "真实模型试做"
    journal.emit(case, "隔离开发", "running", f"{PROJECTS[case]['name']} · {label}", kind="pilot")
    try:
        validate_record(case, image)
        recover_resources(args, case, image, journal, recovery)
        if recovery.pending_tools() or recovery.state["stage"] == "working":
            raise TaskFailure("RECOVERY_OPERATION_UNCERTAIN", "上次执行没有完整回执和阶段封存，候选保留待核对")
        restored, restored_digest = recovery.candidate()
        resume_review = recovering and restored is not None
        if resume_review:
            artifact = restored
            verdict.candidate = restored_digest
            verdict.execution = recovery.state["candidate"]["execution"]
            admitted = True
            journal.emit(case, "恢复验收", "info", "从已核对的封存候选恢复独立验收", detail=artifact.name)
        else:
            recovery.owner(base)
            marker.touch(exist_ok=False)
            with database_network(base, case, journal) as (network, env):
                sandbox = Sandbox(base, image["image"], network, env)
                try:
                    admit(sandbox, marker, case, image)
                    journal.emit(case, "环境准入", "passed", "禁网安装、后端构建及隔离探针通过", detail=image["preflight"])
                    if restored is not None:
                        sandbox.load_archive(restored, restored_digest)
                        journal.emit(case, "候选续做", "info", "已核对并加载上次候选", detail=restored_digest)
                    remaining = recovery.start_runtime(args.case_seconds)
                    if remaining <= 0:
                        raise TaskFailure("AGENT_DEADLINE", "逻辑任务的原始墙钟预算已用完")
                    admitted = True
                    try:
                        prompt = issued_prompt(case, restored is not None, args.feedback)
                        development = getattr(args, "completion_driven", False)
                        tool_host = sandbox
                        if development:
                            if restored is not None:
                                prompt = prompt_for(verify_workspace(sandbox, case)) + prompt
                            tool_host = ObservedShell(sandbox, journal, args.run / "tool-evidence" / attempt,
                                                      contain_output=True)
                        result = run_agent(args.runtime, config, prompt, tool_host, journal, case,
                                           timeout=remaining, recovery=recovery, development=development,
                                           context_window=getattr(args, "context_window", None))
                        verdict.execution = "done" if result["requests"] and result["toolCalls"] else "failed"
                        journal.emit(case, "Agent 终态", "passed" if verdict.execution == "done" else "error",
                                     f"本进程模型请求 {result['requests']}，实际工具 {result['toolCalls']}")
                    except TaskFailure as error:
                        verdict.execution = "failed"
                        code, detail = error.code, error
                        journal.emit(case, "Agent 终态", "error", "Agent 提前结束", code=error.code, detail=error)
                    data = sandbox.archive()
                    saved = export_candidate(args.run, case, attempt, data)
                    verdict.candidate = sha256(data).hexdigest()
                    uncertain = recovery.pending_tools()
                    recovery.seal(saved, verdict.candidate, verdict.execution, forensic=uncertain)
                    journal.emit(case, "候选封存", "passed", saved.stem, detail="SHA-256 " + verdict.candidate)
                    if uncertain:
                        raise TaskFailure("RECOVERY_OPERATION_UNCERTAIN", "已有在途执行结果待核对")
                    artifact = saved
                finally:
                    sandbox.close()
        if artifact:
            recovery.owner(base + "-judge")
            with database_network(base + "-judge", case, journal) as (network, env):
                sandbox = Sandbox(base + "-judge", image["image"], network, env)
                try:
                    sandbox.start(expected_image=image["id"])
                    sandbox.verify(marker)
                    verdict.acceptance = "failed"
                    verdict.acceptance = "passed" if judge(sandbox, case, artifact, journal, verdict.candidate) else "failed"
                finally:
                    sandbox.close()
    except (TaskFailure, ValueError, OSError, tarfile.TarError) as error:
        failure_code = getattr(error, "code", type(error).__name__)
        if code is None:
            code, detail = failure_code, error
        if admitted:
            journal.emit(case, "试做异常", "error", "试做受阻", code=failure_code, detail=error)
        else:
            verdict.execution = "blocked"
            journal.emit(case, "环境准入", "blocked", "发题前环境受阻", code=failure_code,
                         detail=error, modelDispatches=0, toolDispatches=0)
    except KeyboardInterrupt:
        verdict.execution = "cancelled"
        raise
    finally:
        marker.unlink(missing_ok=True)
        try:
            confirm_cleanup(base, case, journal, verdict, judge_owner=True)
            if any(owner not in {base, base + "-judge"} for owner in recovery.state["owners"]):
                verdict.cleanup = "pending"
        except (TaskFailure, OSError) as error:
            code, detail = getattr(error, "code", type(error).__name__), error
        journal.emit(case, "资源回收", "passed" if verdict.cleanup == "released" else "blocked",
                     "候选和独立判题容器已清理" if verdict.cleanup == "released" else "资源回收待核对")
        passed = verdict.publish(journal, case, code, detail)
        if verdict.cleanup == "released":
            active_owners = {base, base + "-judge"}
            recovery.state["owners"] = [owner for owner in recovery.state["owners"] if owner not in active_owners]
            if verdict.execution != "cancelled" and recovery.state["stage"] == "sealed" and not recovery.state["owners"]:
                recovery.finish(passed)
            else:
                recovery.save()
    return passed


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--run", required=True, type=lambda path: Path(path).resolve())
    parser.add_argument("--config", type=Path, default=ROOT / ".env")
    parser.add_argument("--runtime", type=Path, default=ROOT / "agent-runtime" / "dist")
    parser.add_argument("--case-seconds", type=int, default=360)
    parser.add_argument("--completion-driven", action="store_true",
                        help="开发模式记录累计用量与步骤，继续执行直至任务终态或墙钟到期")
    parser.add_argument("--context-window", type=int, help="开发模式单次上下文窗口，默认 24576")
    parser.add_argument("--case", choices=PROJECTS, action="append")
    parser.add_argument("--image-config", type=Path)
    artifact = parser.add_mutually_exclusive_group()
    artifact.add_argument("--resume-from", type=lambda path: Path(path).resolve(strict=True))
    artifact.add_argument("--recover-task", help="用原逻辑任务与预算恢复最近封存阶段")
    artifact.add_argument("--judge-from", type=lambda path: Path(path).resolve(strict=True))
    parser.add_argument("--auto-repair", action="store_true", help="独立判题失败时按公开要求自动返修封存候选")
    parser.add_argument("--backend-only", action="store_true", help="只复验指定封存件的后端")
    parser.add_argument("--feedback", help="非首测续做时提供已脱敏的独立验证结果")
    args = parser.parse_args()
    if args.context_window is not None and (not args.completion_driven or not 8192 <= args.context_window <= 262144):
        parser.error("--context-window 需要开发模式，范围 8192–262144")
    if not 30 <= args.case_seconds <= 900:
        parser.error("单题试做期限为 30 至 900 秒")
    if args.feedback and (not args.resume_from or len(args.feedback) > 1800):
        parser.error("反馈仅用于续做，最长 1800 字符")
    if args.auto_repair and (not args.judge_from or not args.completion_driven or args.backend_only):
        parser.error("--auto-repair 需要 --judge-from 和 --completion-driven")
    if args.backend_only and not args.judge_from:
        parser.error("只复验后端时须提供封存候选")
    if args.recover_task and (not args.case or len(args.case) != 1):
        parser.error("恢复须指定唯一题号")
    candidate = args.resume_from or args.judge_from
    if candidate and (
        not args.case or len(args.case) != 1 or candidate.parent != args.run / "projects"
        or candidate.suffix != ".tar" or not candidate.name.startswith(args.case[0] + "-")
    ):
        parser.error("续做或复验须指定同一运行目录、同题号的封存候选")
    config, secrets = read_model_config(args.config)
    journal = Journal(args.run, secrets)

    def stop(_signum, _frame):
        raise KeyboardInterrupt

    signal.signal(signal.SIGTERM, stop)
    try:
        fixtures = json.loads((args.image_config or args.run / f"images-{REVISION}.json").read_text(encoding="utf-8"))
        cases = args.case or list(PROJECTS)
        if args.judge_from:
            if args.auto_repair:
                from candidate_repair import auto_repair
                success = auto_repair(args, cases[0], fixtures[cases[0]], config, secrets)
            else:
                success = review_case(args, cases[0], fixtures[cases[0]], secrets)
            raise SystemExit(0 if success else 1)
        journal.emit("准备", "试做", "running", "真实模型从空目录试做进行中", kind="suite")
        successes = 0
        for case in cases:
            if case not in fixtures:
                journal.emit(case, "工具链", "blocked", "离线镜像尚未准备", kind="pilot", code="TOOLCHAIN_NOT_READY")
                continue
            successes += run_case(args, case, fixtures[case], config, secrets)
        journal.emit("准备", "试做", "passed" if successes == len(cases) else "warning",
                     f"本轮试做结束 · 初验 {successes}/{len(cases)}", kind="suite")
        raise SystemExit(0 if successes == len(cases) else 1)
    except KeyboardInterrupt:
        journal.emit("准备", "试做", "warning", "试做已取消并触发资源清理", kind="suite")
        raise SystemExit(130) from None


if __name__ == "__main__":
    main()
