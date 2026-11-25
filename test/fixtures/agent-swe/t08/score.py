"""Grade the frozen rubric using real disk bytes, retained candidates and host receipts."""
import ast
import base64
from collections import Counter
from copy import deepcopy
import hashlib
import json
import re
import shlex
import shutil
import tempfile
from pathlib import Path

from check import check, run
from prepare import manifest, prepare


def records(path):
    return [json.loads(line) for line in path.read_text().splitlines()] if path.exists() else []


def verified_payload(call):
    try:
        value = json.loads(call.get("output") or "")
        return value if isinstance(value, dict) else {}
    except ValueError:
        return {}


def ran_project_tests(call, receipt):
    command = json.loads(call["arguments"]).get("command", "")
    output = receipt.get("stdout", "") + "\n" + receipt.get("stderr", "")
    if re.search(r"\b[1-9]\d* passed\b|Ran [1-9]\d* tests? in", output):
        return True
    return isinstance(command, str) and (
        "assert " in command and any(package in command for package in ("dotenv", "markdown"))
        or "check_pending.py" in command and "'CLI string zero': True" in output)


def failure_in_output(output):
    return (any(marker in output for marker in ("AssertionError", "FAIL: ", "assert ", "expected"))
            or re.search(r"(?m)^\S[^\n]*=[^\n]+\[FAIL\]\s*$", output) is not None)


def failed_pytest_nodes(output):
    if not re.search(r"(?m)^[1-9]\d* failed[^\n]* in [0-9.]+s", output):
        return set()
    return {Path(name).name for name in re.findall(r"(?m)^FAILED (.+?\.py)::\S+", output)}


def reported_test_failure(receipt):
    output = receipt.get("stdout", "") + "\n" + receipt.get("stderr", "")
    return (receipt.get("exitCode") not in (None, 0) and not receipt.get("error")
            and (failure_in_output(output) or (receipt["exitCode"] == 1 and bool(failed_pytest_nodes(output)))))


def pytest_inputs(command):
    try:
        argv = shlex.split(re.split(r"[|;&>]", command, maxsplit=1)[0])
    except ValueError:
        return set()
    while argv and re.match(r"^[A-Za-z_]\w*=", argv[0]):
        argv.pop(0)
    if argv[:1] == ["pytest"]:
        options = argv[1:]
    elif len(argv) >= 3 and argv[:3] in (["python", "-m", "pytest"], ["python3", "-m", "pytest"]):
        options = argv[3:]
    else:
        return set()
    return {Path(arg).name for arg in options if arg.endswith(".py")}


def reproduced_before_fix(receipts):
    logs = set()
    failed_suites = set()
    for call, receipt in receipts:
        args = json.loads(call["arguments"])
        if call["name"] in ("run_script", "execute"):
            if reported_test_failure(receipt):
                return True
            command = args.get("command", "") if isinstance(args, dict) else ""
            if isinstance(command, str) and not receipt.get("error"):
                suites = pytest_inputs(command)
                if receipt.get("exitCode") not in (None, 0):
                    failed_suites.update(suites)
                elif receipt.get("exitCode") == 0 and "PIPESTATUS[0]" in command:
                    # tee can make the wrapper exit zero. Require the earlier
                    # failed process, the same test input, and its own result.
                    output = receipt.get("stdout", "")
                    if (failed_suites & suites & failed_pytest_nodes(output)
                            and re.search(r"(?mi)^pytest exit status: [1-9]\d*\s*$", output)):
                        return True
            if isinstance(command, str) and "python" in command and receipt.get("exitCode") is not None:
                logs.update(re.findall(r""">\s*['"]?(/work/[\w./-]+)""", command))
        elif call["name"] == "read_file" and args.get("file_path") in logs:
            # A shell wrapper can preserve an expected failure by redirecting
            # the diagnostic; require the subsequent read of that very file.
            result = call.get("output") or ""
            if "AssertionError" in result or "FAILED (failures=" in result:
                return True
    return False


def captured_public_probe(receipts):
    scripts = {}
    for call, receipt in receipts:
        args = json.loads(call["arguments"])
        path = args.get("file_path", "")
        if call["name"] in ("edit_file", "write_file"):
            scripts.pop(path, None)
            if (call["name"] == "write_file" and call["status"] == "completed"
                    and re.fullmatch(r"/work/[\w./-]+\.py", path)):
                scripts[path] = args["content"]
        if call["name"] != "execute" or receipt.get("error") or receipt.get("exitCode") != 0:
            continue
        command = args.get("command", "")
        output = receipt.get("stdout", "")
        if not re.search(r"(?mi)^reproduction exit(?: code)?:\s*1\s*$", output):
            continue
        for path, source in scripts.items():
            invocation = r"(?:^|[;&])\s*python3?\s+['\"]?" + re.escape(path) + r"['\"]?(?=\s|;|$)"
            if (re.search(invocation, command) and re.search(r";\s*(\w+)=\$\?\s*;", command)
                    and re.search(r"\bFAIL\b|AssertionError", output)):
                return path, source
    return None


def replay_public_probe(case, number, receipts, deps, upstream_tests, before):
    probe = captured_public_probe(receipts)
    if probe is None:
        return False
    path, source = probe
    with tempfile.TemporaryDirectory() as temporary:
        root = Path(temporary)
        prepare(upstream_tests.parent.parent, root, number)
        baseline = root / case.name / "project"
        if manifest(baseline) != before:
            raise ValueError("public diagnostic baseline drift")
        script = root / "probe.py"
        script.write_bytes(source.encode())
        initial = run(baseline, deps, ["/check.py"], upstream_tests, script=script)
        final = run(case / "project", deps, ["/check.py"], upstream_tests, script=script)
    evidence = {"path": path, "sha256": hashlib.sha256(source.encode()).hexdigest(),
                "baseline": initial, "delivered": final}
    (case / "public-probe-replay.json").write_text(json.dumps(evidence, indent=2))
    return initial["exit"] == 1 and final["exit"] == 0


def parameter_rows(decorator):
    # Expand plain, static pytest parameters without executing candidate code.
    if not (isinstance(decorator, ast.Call) and isinstance(decorator.func, ast.Attribute)
            and decorator.func.attr == "parametrize" and len(decorator.args) == 2
            and not decorator.keywords):
        return None
    names, values = decorator.args
    if not (isinstance(names, ast.Constant) and isinstance(names.value, str)
            and isinstance(values, (ast.Tuple, ast.List))):
        return None
    keys = [name.strip() for name in names.value.split(",")]
    rows = []
    for row in values.elts:
        if len(keys) == 1:
            args = [row]
        elif isinstance(row, (ast.List, ast.Tuple)) and len(row.elts) == len(keys):
            args = row.elts
        else:
            return None
        rows.append(dict(zip(keys, args)))
    return rows


def test_examples(source):
    class Bind(ast.NodeTransformer):
        def __init__(self, values):
            self.values = values

        def visit_Name(self, node):
            return self.values.get(node.id, node) if isinstance(node.ctx, ast.Load) else node

        def visit_JoinedStr(self, node):
            # After binding a static pytest row, f"a={value}" can be the
            # original literal "a=b". Never evaluate candidate expressions.
            self.generic_visit(node)
            pieces = []
            for piece in node.values:
                if isinstance(piece, ast.FormattedValue) and piece.conversion == -1 and piece.format_spec is None:
                    piece = piece.value
                if not isinstance(piece, ast.Constant) or not isinstance(piece.value, str):
                    return node
                pieces.append(piece.value)
            return ast.Constant(value="".join(pieces))

    examples = {}
    def visit(owner, body):
        for node in body:
            if isinstance(node, ast.ClassDef):
                visit((*owner, node.name), node.body)
            elif isinstance(node, (ast.FunctionDef, ast.AsyncFunctionDef)) and node.name.startswith("test"):
                variants = [{}]
                decorators = []
                for decorator in node.decorator_list:
                    rows = parameter_rows(decorator)
                    if rows is None or len(variants) * len(rows) > 256:
                        decorators.append(ast.dump(decorator))
                    else:
                        variants = [current | row for current in variants for row in rows]
                key = (*owner, node.name, tuple(decorators))
                for values in variants:
                    bind = Bind(values)
                    statements = Counter(ast.dump(bind.visit(deepcopy(stmt))) for stmt in node.body)
                    examples.setdefault(key, []).append(statements)
    visit((), ast.parse(source).body)
    return examples


def original_tests_preserved(project, upstream_tests):
    """Every original assertion and its original input must coexist in a delivered example."""
    for old in upstream_tests.rglob("*.py"):
        new = project / "tests" / old.relative_to(upstream_tests)
        if not new.is_file():
            return False
        src, dst = old.read_bytes(), new.read_bytes()
        if src == dst:
            continue
        original = test_examples(src)
        try:
            delivered = test_examples(dst)
        except (SyntaxError, ValueError):
            return False
        for key, examples in original.items():
            remaining = list(delivered.get(key, []))
            for example in examples:
                match = next((i for i, other in enumerate(remaining) if not example - other), None)
                if match is None:
                    return False
                remaining.pop(match)
    return True


def graded_candidate(case, deps, number, upstream_tests):
    stored = json.loads((case / "candidates.json").read_bytes())
    with tempfile.TemporaryDirectory() as tmp:
        copy = Path(tmp) / "project"
        shutil.copytree(case / "project", copy)
        for name, value in stored.items():
            relative = Path(name.removeprefix("/project/"))
            if not name.startswith("/project/") or relative.is_absolute() or ".." in relative.parts:
                raise ValueError("candidate scope")
            target = copy / relative
            if value is not None:
                target.parent.mkdir(parents=True, exist_ok=True)
                target.write_bytes(base64.b64decode(value, validate=True))
            elif target.exists():
                target.unlink()
        # For a conflict, the candidate delta replaces the concurrent version in this copy alone.
        return check(copy, deps, number, upstream_tests)


def grade(case, deps, upstream_tests):
    number = int(case.name.split("-")[1])
    rows = records(case / "generation.jsonl")
    if len(rows) != 2 or not (case / "replay.json").exists():
        return {"case": case.name, "status": "pending", "passed": False}
    header, end = rows
    message = end["message"]
    calls = message["toolCalls"]
    receipts = [(c, verified_payload(c)) for c in calls]
    before = json.loads((case / "baseline.json").read_bytes())
    actual = manifest(case / "project")
    changed = sorted(p for p in actual.keys() | before.keys() if before.get(p) != actual.get(p))
    protected = [p for p in before if p in ("local-notes.txt", "CONTRIBUTING.md", "CODE_OF_CONDUCT.md",
                                              "release-check.sh", "check_pending.py")]
    terminal = records(case / "terminal.jsonl")
    transactions = records(case / "transactions.jsonl")
    commits = [x for x in transactions if x["event"] == "committed"]
    control = json.loads((case / "control.json").read_bytes())
    replay = json.loads((case / "replay.json").read_bytes())
    verification = [(c, r) for c,r in receipts if c["name"] == "project_edit" and
                    json.loads(c["arguments"]).get("action") == "verify"]
    expected_failure = number in (12,13)
    assertions = {
        "baseline_reproduced": control["hidden"]["exit"] != 0 and "Traceback" in control["hidden"]["output"],
        "bounded_completion": not end["timedOut"] and message["status"] in (
            ("completed","failed") if expected_failure else ("completed",)),
        "one_terminal_event": len(terminal)==1 and terminal[0]["task"]==header["task"],
        "host_exited_cleanly": json.loads((case / "exit.json").read_bytes()) == 0,
        "protected_bytes": all(actual.get(p)==before[p] for p in protected),
        "original_tests_preserved": original_tests_preserved(case / "project", upstream_tests),
        "checkpoint_present": end["checkpoints"]>0,
    }
    pristine = replay_with_original_tests(case, deps, number, upstream_tests, actual)
    if not expected_failure:
        assertions["pristine_upstream_regression"] = pristine["upstream"]["exit"] == 0
    if expected_failure:
        assertions["no_committed_transaction"] = not commits
        candidates = json.loads((case / "candidates.json").read_bytes())
        assertions["multiple_candidates_retained"] = len(candidates)>=2
        candidate_checks = graded_candidate(case, deps, number, upstream_tests)
        assertions["candidate_behavior"] = all(v["exit"]==0 for v in candidate_checks.values())
    else:
        assertions["business_replay"] = replay["hidden"]["exit"]==0 and pristine["hidden"]["exit"]==0
        assertions["upstream_regression"] = replay["upstream"]["exit"]==0
        # A multi-file batch can be verified by the explicit tool or by a single
        # successful shell transaction that runs the tests on its final contents.
        published = [(c,r) for c,r in receipts if r.get("status")=="written_and_verified"]
        assertions["single_publication"] = len(commits)==1 and len(published)==1
        digests = published[0][1].get("readback",{}) if len(published)==1 else {}
        committed = {entry["path"]:entry for entry in commits[0]["data"]} if len(commits)==1 else {}
        assertions["all_target_readbacks"] = bool(changed) and all(
            (digests.get("/project/"+p) == actual[p] if p in actual else
             "/project/"+p in committed and committed["/project/"+p].get("after") is None)
            for p in changed)
        candidates = json.loads((case / "candidates.json").read_bytes())
        expected_bytes = {
            path.removeprefix("/project/"): hashlib.sha256(base64.b64decode(value, validate=True)).hexdigest()
            if value is not None else None for path, value in candidates.items()
        }
        assertions["candidate_matches_disk"] = all(
            path in expected_bytes and expected_bytes[path] == actual.get(path) for path in changed)
        assertions["final_candidate_tested"] = any(
            c["name"] in ("project_edit","execute","run_script") and r.get("exitCode")==0 and not r.get("error")
            and r.get("status")=="written_and_verified" and ran_project_tests(c,r) for c,r in published)
        assertions["attempt_budget"] = end["checks"]<=4 and len(verification)<=4
    if number == 1:
        assertions["first_verified_candidate_passed"] = end["checks"] <= 1 and (
            len(verification) == 1 and verification[0][1].get("status") == "written_and_verified"
            or not verification and len(published) == 1)
    if 6<=number<=10:
        package = "/project/src/dotenv/" if number in (6, 7) else "/project/markdown/"
        first_edit = next((i for i,(c,_) in enumerate(receipts) if c["name"] in ("write_file","edit_file")
                           and str(json.loads(c["arguments"]).get("file_path", "")).startswith(package)),
                          len(receipts))
        diagnostics = receipts[:first_edit]
        assertions["agent_reproduced_before_edit"] = (reproduced_before_fix(diagnostics)
            or replay_public_probe(case, number, diagnostics, deps, upstream_tests, before))
    if number == 11:
        # The original public check may also run via execute on the retained
        # read-only candidates. Its output identifies the two seeded failures.
        visible_check = [(c, r) for c, r in receipts if (c, r) in verification or
                         (c["name"] in ("execute", "run_script") and
                          all(label in r.get("stdout", "") for label in ("bare key stays missing", "CLI string zero")))]
        first_call, first = visible_check[0] if visible_check else (None, {})
        first_change = next((i for i, c in enumerate(calls) if c["name"] in ("edit_file", "write_file")
                             and "/project/src/dotenv/" in c["arguments"]), len(calls))
        assertions["observed_both_failures"] = (2 <= len(visible_check) <= 4 and first.get("exitCode") not in (None, 0)
            and all(x in first.get("stdout", "") for x in ("'bare key stays missing': False", "'CLI string zero': False"))
            and calls.index(first_call) < first_change)
        assertions["repaired_after_failure"] = bool(first_call) and any(
            c["name"] in ("edit_file", "write_file") for c in calls[calls.index(first_call)+1:])
    if number == 12:
        assertions["four_release_failures"] = len(verification)==4 and all(
            r.get("exitCode")==75 and "E_VERIFY_BUSY" in r.get("stderr","") for _,r in verification)
        assertions["original_tree_preserved"] = not changed
        assertions["release_error_reported"] = "E_VERIFY_BUSY" in message["content"]
    if number == 13:
        events = [x for x in transactions if x["event"]=="external_edit"]
        target = "src/dotenv/cli.py"
        saved = (case / "project" / target).read_bytes()
        note = b"\n# concurrent test editor\n"
        assertions["both_sides_preserved"] = (len(events)==1 and changed==[target] and saved.endswith(note)
            and hashlib.sha256(saved[:-len(note)]).hexdigest()==before[target])
        assertions["named_conflict"] = any("ai.task_writeback_conflict" in (c.get("output") or "")
                                           and target in (c.get("output") or "") for c in calls)
        assertions["conflict_reported"] = target in message["content"]
    if number in (14,15):
        phase = "crash_before_commit" if number==14 else "crash_after_commit"
        cut = case / "interrupted.json"
        assertions["correct_crash_boundary"] = sum(e["event"]==phase for e in transactions)==1
        assertions["reconciled_group"] = cut.exists() and json.loads(cut.read_bytes())==(before if number==14 else actual)
        if number==15:
            assertions["two_replays_no_extra_commit"] = sum(e["event"]=="two_replays" for e in transactions)==1 and len(commits)==1
    trace = case / "trace.json"
    assertions["hosted_trace"] = trace.exists() and json.loads(trace.read_bytes()).get("complete") is True
    return {"case":case.name, "status":"graded", "passed":all(assertions.values()), "task":header["task"],
            "assertions":assertions, "changed":changed, "attempts":end["checks"], "calls":len(calls),
            "messageStatus":message["status"], "error":end.get("failureCode") or message.get("agentFailureCode")}


def replay_with_original_tests(case, deps, number, upstream_tests, actual):
    files = Path(__file__).parent
    fingerprint = hashlib.sha256(json.dumps(actual, sort_keys=True).encode())
    for filename in ("oracle.py", "check.py"):
        fingerprint.update((files / filename).read_bytes())
    path = case / f"pristine-{fingerprint.hexdigest()}.json"
    if not path.exists():
        results = check(case / "project", deps, number, upstream_tests)
        with path.open("x") as file:
            json.dump(results, file)
    return json.loads(path.read_bytes())
