"""Publish reproducible performance samples, never user content or browser profiles."""
from __future__ import annotations

import argparse
from collections import defaultdict
import datetime as dt
import gzip
import json
from pathlib import Path
import re
from statistics import median
from typing import Any

MIB = 1024 * 1024
SCHEMA = ("pid", "parentPid", "role", "privateBytes", "privateWorkingSet",
          "workingSet", "threads", "handles", "cpu100ns", "gdi", "user",
          "creationFileTimeMs", "popupCount")
METRICS = ("tree", "privateWs", "host", "webview", "processes", "views", "threads",
           "handles", "gdi", "user", "cpu", "hostCpu")


def compact(value: Any) -> str:
    return json.dumps(value, ensure_ascii=False, separators=(",", ":"), allow_nan=False)


def values(rows, index):
    return sum(row[index] for row in rows)


def aggregate(points):
    previous = {}
    cpu = host_cpu = 0
    for item in points:
        rows = item["raw"]
        host = [p for p in rows if p[2] == "host"]
        views = [p for p in rows if p[2] == "webview"]
        by_pid = {}
        for p in rows:
            key = (p[0], p[11])
            delta = max(0, p[8] - previous.get(key, p[8]))
            cpu += delta
            if p[2] == "host":
                host_cpu += delta
            by_pid[key] = p[8]
        previous = by_pid
        yield [
            item["ms"], item["stage"], round(values(rows, 3) / MIB, 3),
            round(values(rows, 4) / MIB, 3), round(values(host, 3) / MIB, 3),
            round(values(views, 3) / MIB, 3), len(rows), len(views),
            values(rows, 6), values(rows, 7), values(host, 9), values(host, 10),
            round(cpu / 10000, 3), round(host_cpu / 10000, 3),
        ]


def span_stats(series):
    return {key: {
        "median": round(median(p[i] for p in series), 3),
        "peak": max(p[i] for p in series),
        "last": series[-1][i],
    } for i, key in enumerate(METRICS, 2)}


def snapshot(points):
    return {name: points[-1][i] for i, name in enumerate(METRICS, 2)}


def task_timeline(rows):
    timeline = []
    for event in rows:
        match = re.fullmatch(
            r"MEASURE status (true|false) (true|false) (true|false) (\d+) (\{.*\})",
            event["line"],
        )
        if not match:
            continue
        counts = json.loads(match[5])
        if not all(re.fullmatch(r"[a-zA-Z0-9_.-]+", key) and type(n) is int and n >= 0
                   for key, n in counts.items()):
            raise ValueError("Unexpected workload counts")
        timeline.append({"at":event["at"], "main":match[1] == "true",
                         "visible":match[2] == "true", "sleeping":match[3] == "true",
                         "windows":int(match[4]), "tasks":counts})
    return timeline


def workload_assertions(checks):
    fields = set((
        "ms repeats includingSettleMs saves reads starts sideStarts detaches sideDetaches "
        "handoffs count activeJob requests probes unexpected matches finished progress "
        "restoredMain handoff safe success saved writes inputCalls enterCalls closes started "
        "sequence gaps prompts exits units acked resizes firstPromptMs same hidden "
        "handoff cloudWrites localWrites explicitDiscard remoteRevisionChanged "
        "httpRuns websocketRuns dropped revision active completed failed cancelled "
        "subscribe resume disconnect detach approvals rejected executions duplicate "
        "index bytes length encoded received complete passed pulses inputMatch pathMatch code exact"
    ).split())
    results = []
    for check in checks:
        tag = check.get("tag", "")
        if "readyViews" in check or "sample" in check or not re.fullmatch(r"[\w. -]+", tag):
            continue
        metrics = {k:v for k,v in check.items() if k in fields and type(v) in (bool, int, float)}
        if metrics:
            results.append({"tag":tag, **metrics})
    return results


def native_stages(lines):
    """Only typed, numeric performance fields. Never publish free-form log text."""
    names = {
        "bindings", "before_persistence", "persistence", "storage_wait", "services",
        "proxy_recovery", "chat_recovery", "native_ready", "setup_complete",
        "port_process_collection", "port_process_startup_snapshot", "port_gpu_baseline",
    }
    results = []
    for line in lines:
        if not re.match(r"^\S+ +INFO app::performance: ", line):
            continue
        stage = re.search(r'\bstage="([a-z_]+)"(?:\s|$)', line)
        if not stage or stage[1] not in names:
            continue
        item = {"stage":stage[1]}
        for k, v in re.findall(r"\b(duration_ms|process_elapsed_ms)=(\d{1,12})(?=\s|$)", line):
            item[k] = int(v)
        for k, v in re.findall(r"\b(succeeded|refresh_windows|refresh_wsl|refresh_docker)=(true|false)(?=\s|$)", line):
            item[k] = v == "true"
        if "duration_ms" in item:
            results.append(item)
    return results


def port_benchmark(folder: Path):
    path = folder / "logs" / "port-process-synthetic10.json"
    if not path.exists():
        return []
    data = json.loads(path.read_bytes())
    fields = {"round", "elapsed", "cpu", "bytes"}
    if not data or any(row.get("version") not in {"old", "new"} or
                       any(type(row.get(k)) not in (int, float) or not 0 <= row[k] < 1e12 for k in fields)
                       for row in data):
        raise ValueError("Invalid port sample")
    pairs = {(r["round"], r["version"]) for r in data}
    if len(pairs) != len(data) or any((r["round"], v) not in pairs for r in data for v in ("old", "new")):
        raise ValueError("Missing paired port sample")
    if len({r["bytes"] for r in data}) > 1:
        raise ValueError("Mismatched port data")
    return [{k:r[k] for k in ("round", "version", "elapsed", "cpu", "bytes")} for r in data]


def gpu_benchmark(folder: Path):
    result = []
    names = {
        "sysinfo", "base", "gpu_init", "gpu", "tcp", "metrics", "udp", "snapshot_us",
        "gpu_rows", "processes", "app_icons", "listeners", "index",
    }
    for path in sorted((folder / "logs").glob("gpu-*.log")):
        key = re.fullmatch(r"gpu-(serial|deferred)-([1-9]\d*)\.log", path.name)
        if not key:
            continue
        rows = []
        prime = None
        for line in path.read_text(encoding="utf-8-sig").splitlines():
            if re.fullmatch(r"prime=[0-9]+", line):
                prime = int(line[6:])
            if line.startswith("round="):
                fields = line
                if " snapshot_us=" not in line:
                    fields = line.replace(" icons=", " snapshot_us=", 1).replace(" icons=", " app_icons=", 1)
                row = {k:int(v) for k,v in re.findall(r"\b([a-z_]+)=([0-9]+)",fields) if k in names}
                if set(row) != names:
                    raise ValueError("Missing GPU benchmark fields")
                rows.append(row)
        if [row["index"] for row in rows] != [1, 2] or (key[1] == "deferred") != (prime is not None):
            raise ValueError(f"Missing GPU benchmark sample in {path.name}")
        result.append({"variant":key[1], "round":int(key[2]), "firstUs":rows[0]["snapshot_us"],
                       "secondUs":rows[1]["snapshot_us"], "primeUs":prime, "data":rows})
    return result


def summarize(item):
    points = list(aggregate(item["rows"]))
    stages = defaultdict(list)
    for p in points:
        stages[p[1]].append(p)
    intervals = []
    start = None
    for action in item["actions"]:
        if action["stage"] == "hide":
            start = action["ms"]
        if start is None or action["stage"] != "restore":
            continue
        end = action["ms"]
        active = [p for p in points if start <= p[0] < end]
        quiet = [p for p in active if start+123000 <= p[0] <= start+126000]
        if active:
            if quiet and not intervals:
                stages["quiet"] = quiet
            active_ms = active[-1][0] - active[0][0]
            intervals.append({
                "measuredMs": active_ms,
                "start": start, "end": end, "n": len(active), "stableN": len(quiet),
                "last": snapshot(active), "stable": span_stats(quiet) if quiet else None,
                "treeCpu": round(active[-1][-2] - active[0][-2], 3),
                "hostCpu": round(active[-1][-1] - active[0][-1], 3),
            })
        start = None
    timings = []
    counters = []
    for check in item["checks"]:
        tag = check.get("tag")
        if tag in ("home", "reopened") and check.get("sample"):
            sample = check["sample"]
            timings.append({
                "kind": tag, "path": sample["route"], "ms": check["ms"],
                "ui": sample["durationMs"], "visible": check["visibility"] == "visible",
                "succeeded": sample["succeeded"], "resources": sample.get("resourceCount"),
                "bytes": sample.get("transferBytes"), "longTaskMs": sample.get("longTaskMs"),
            })
        elif check.get("path") and ("ready" in check or "error" in check):
            info = check.get("ready") or {}
            timings.append({
                "kind": "route", "path": check["path"], "ms": check.get("ms"),
                "ui": info.get("durationMs"), "visible": check.get("visible", False),
                "succeeded": info.get("succeeded", False) and not check.get("error"),
            })
        if tag and "readyViews" in check:
            counters.append({k: check[k] for k in (
                "tag", "at", "resources", "route", "elements", "canvases", "readyViews",
                "editors", "animations", "dialogs", "heap", "documents", "nodes",
                "jsEventListeners", "visibility", "settings",
            ) if k in check})
    problems = []
    for entry in item["errors"]:
        msg = str(entry.get("error", entry.get("type", "uncaught"))).splitlines()[0]
        if not re.fullmatch(r"[\w.\- ():]{1,145}", msg):
            msg = "测试断言失败，原始记录保留在隔离实验目录"
        problems.append([entry.get("stage", entry.get("path", entry.get("tag"))), msg])
    if item.get("exit", {}).get("code") != 0:
        problems.append(["exit", "未取得正常退出回执"])
    base = {k:item[k] for k in ("label", "variant", "mode", "profile", "start",
              "enabled", "binary", "html", "exit", "reclamation") if k in item}
    base["desktop"] = "private" if item.get("desktop") == "private" else "foreground"
    base["taskTimeline"] = task_timeline(item.get("status", []))
    base["assertions"] = workload_assertions(item["checks"])
    base.update({"timings":timings, "problems":problems, "intervals":intervals,
                 "actionCount": len(item["actions"]), "checks":len(item["checks"]),
                 "counters":counters, "samples":len(points),
                 "peak": {k:v["peak"] for k,v in span_stats(points).items()} if points else None,
                 "edges": {k:snapshot(v) for k,v in stages.items()}})
    return base


def run_checks(timings):
    count = len(timings)
    values = [c["ms"] for c in timings if c["ms"] is not None and c["ms"] >= 0 and c["visible"] and c["succeeded"]]
    return {"n": count, "valid":len(values), "samples":[x["ms"] for x in timings],
            "median":median(values) if values else None, "worst":max(values, default=None)}


def evaluate(before, after, target, expected=3):
    a = run_checks(before)
    b = run_checks(after)
    if a["valid"] != a["n"] or b["valid"] != b["n"]:
        status = "就绪失败"
    elif b["valid"] and b["worst"] > target+500:
        status = "超限"
    elif a["valid"] < max(3, expected) or a["valid"] != b["valid"]:
        status = "样本不足"
    elif b["median"] - a["median"] > 500 or b["worst"] - a["worst"] > 500:
        status = "回退超限"
    elif b["worst"] > target:
        status = "容差内通过"
    else:
        status = "达到目标"
    return {"before":a, "after":b, "status":status, "target":target}

def read_plan(plan: Path):
    headings = {}
    for line in plan.read_text(encoding="utf-8").splitlines():
        match = re.match(r"^### ([AB][0-7])\s+(.+)$", line)
        if match:
            active = match[1]
            headings[active] = {"name":match[2], "steps":[]}
        elif line.startswith("## "):
            active = None
        elif headings and active and re.match(r"^- \[[x ]\]", line):
            headings[active]["steps"].append(line[3] == "x")
    if len(headings) != 16 or any(len(x["steps"]) != 6 for x in headings.values()):
        raise ValueError("unexpected checklist shape")
    return headings


def select(all_runs, patterns):
    selected = []
    for pattern in patterns:
        rows = [r for r in all_runs if re.fullmatch(pattern, r["label"])]
        if not rows:
            raise ValueError("no samples for " + pattern)
        if set(r["label"] for r in selected).intersection(r["label"] for r in rows):
            raise ValueError("overlapping sample selection " + pattern)
        selected.extend(rows)
    return selected


def stage_metric(run, stage):
    if stage == "quiet":
        interval = run["intervals"][0] if run["intervals"] else None
        if interval and interval["stable"]:
            values = {key:val["median"] for key,val in interval["stable"].items()}
            for field, key in (("treeCpu", "cpuRate"), ("hostCpu", "hostRate")):
                values[key] = round(interval[field] * 1000 / interval["measuredMs"], 2)
            return values
        return None
    if stage == "beforeRestore":
        return run["intervals"][0]["last"] if run["intervals"] else None
    return run["edges"].get(stage)


def compare(runs, config):
    start = []
    resources = []
    for spec in config["timings"]:
        before = select(runs, spec["before"])
        after = select(runs, spec["after"])

        def route(group):
            samples = defaultdict(list)
            for run in group:
                seen = set()
                for event in run["timings"]:
                    if event["kind"] != spec["kind"]:
                        continue
                    path = event["path"]
                    if spec.get("direct") and not run["label"].endswith(
                            "-"+path.replace("/", "-")+"-"+run["label"].rsplit("-", 1)[1]):
                        continue
                    if path in seen:
                        continue
                    seen.add(path)
                    samples[path].append(event)
            return samples
        a, b = route(before), route(after)
        expected = set(spec.get("paths", ())) or (a.keys() | b.keys())
        if not expected:
            raise ValueError("No comparable entry in " + spec["title"])
        for path in sorted(expected):
            count = spec.get("rounds", 3) if spec.get("direct") else max(len(before), len(after))
            result = evaluate(a[path], b[path], 500 if spec["kind"] == "route" else 1000, count)
            problems = [r["label"] for r in before + after if r["problems"] and (
                not spec.get("direct") or r["label"].rsplit("-", 1)[0].endswith("-"+path.replace("/", "-"))
            )]
            if problems and result["status"] in ("达到目标", "容差内通过"):
                result["status"] = "同轮有异常"
            desktops = {r.get("desktop", "foreground") for r in before + after}
            if "private" in desktops:
                if len(desktops) > 1:
                    raise ValueError("Different desktop modes cannot be paired for latency")
                result["status"] = "隔离参考 · " + result["status"]
            start.append({**result, "group":spec["title"], "path":path,
                          "kind":spec["kind"], "problems":problems})
    for spec in config["resources"]:
        stage = spec["stage"]
        groups = []
        for tag in ("before", "after"):
            sample_set = select(runs, spec[tag])
            rows = [stage_metric(row, stage) for row in sample_set]
            groups.append({
                "ids": [r["label"] for r in sample_set],
                "problems": [r["label"] for r,s in zip(sample_set, rows) if r["problems"] or s is None],
                "data": [x for x in rows if x is not None],
            })
        resources.append({k:spec[k] for k in ("title", "description", "stage")} |
                         {"before":groups[0], "after":groups[1]})
    return start, resources


def reduce_run(raw):
    item = summarize(raw)
    lite = {field:item[field] for field in (
        "label", "variant", "profile", "mode", "desktop", "samples", "checks", "problems",
        "timings", "peak", "intervals", "exit", "enabled", "reclamation",
    ) if field in item}
    lite["views"] = [max((row["resources"][key] for row in item["counters"]
                         if row.get("resources") and key in row["resources"]), default=None)
                     for key in ["activeViews", "retainedViews"]]
    return item, lite


def index_benchmark(folder: Path):
    records = []
    for path in sorted((folder / "logs").glob("index-*-*.json")):
        if not re.fullmatch(r"index-(before|after2?)-(pilot|paired\d+)-[1-9]\d*\.json", path.name):
            continue
        raw = json.loads(path.read_text(encoding="utf-8-sig"))
        samples = raw["rows"]
        if raw["exitCode"] or len(samples) < 5 or len(raw["output"]) != 4:
            raise ValueError(f"Incomplete index run {path.name}")
        _, build, size, budget = raw["output"][1].split()
        timings = json.loads(raw["output"][2].split(" ", 1)[1])
        if len(timings) != 9 or int(size) != 500_000:
            raise ValueError(f"Mismatched index workload {path.name}")
        records.append({
            "name": path.stem, "variant":raw["variant"], "sha256":raw["sha256"],
            "count":int(size), "charged":int(budget), "queryUs":timings,
            "buildMs":int(build)/1000, "totalMs":sum(timings)/1000,
            "peak":(max(row[1] for row in samples) - samples[4][1])/MIB,
            "released":(samples[-1][1] - samples[4][1])/MIB, "points":samples,
        })
    return records


def publish(folder: Path, config: dict, destination: Path, template: Path, plan: Path):
    folder = folder.resolve()
    destination.mkdir(exist_ok=True, parents=True)
    items = []
    slim = []
    incomplete = []
    with gzip.open(destination / "events.jsonl.gz", "wt", encoding="utf-8", compresslevel=6) as archive:
        archive.write(compact({"schema":SCHEMA, "version":2}) + "\n")
        for path in sorted((folder / "evidence").glob("*/result.json")):
            try:
                raw = json.loads(path.read_bytes())
            except json.JSONDecodeError:
                incomplete.append(path.parent.name)
                continue
            if not raw.get("exit"):
                incomplete.append(path.parent.name)
                continue
            if not re.fullmatch(r"[a-zA-Z0-9-]+", raw["label"]):
                raise ValueError(path)
            item, grid = reduce_run(raw)
            native = path.parent / "native.log"
            if native.exists():
                with native.open(encoding="utf-8-sig", errors="replace") as lines:
                    item["nativeStages"] = native_stages(lines)
            items.append(item)
            slim.append(grid)
            trace = {k:raw[k] for k in ("label", "rows", "actions")}
            trace["taskTimeline"] = item["taskTimeline"]
            archive.write(compact(trace) + "\n")
    items.sort(key=lambda i:i["start"])
    order = {r["label"]: k for k,r in enumerate(items)}
    slim.sort(key=lambda x:order[x["label"]])
    timings, comparisons = compare(items, config)
    output = {"date":dt.datetime.now(dt.timezone.utc).strftime("%Y-%m-%d %H:%M UTC"),
              "plan":read_plan(plan), "comparisons":comparisons, "timings":timings,
              "indexSamples":index_benchmark(folder), "portSamples":port_benchmark(folder),
              "gpuSamples":gpu_benchmark(folder),
              "notes":config["notes"], "status":config["status"],
              "incomplete":incomplete, "meta":config["meta"]}
    (destination / "samples.json").write_text(compact({**output, "runs":items})+"\n", encoding="utf-8")
    html = template.read_text(encoding="utf-8")
    assert html.count("{{DATA}}") == 1
    html = html.replace("{{DATA}}", compact({**output, "runs":slim}).replace("<", r"\u003c"))
    (destination / "index.html").write_text(html, encoding="utf-8")
    print(len(items), "finished;", len(incomplete), "incomplete;",
          sum(bool(r["problems"]) for r in items), "historical errors")
    for e in timings:
        if e["kind"] != "route" or e["status"] in ("超限", "回退超限", "就绪失败"):
            print(e["group"], e["path"], e["before"]["median"], e["after"]["median"], e["status"])


if __name__ == "__main__":
    cli = argparse.ArgumentParser()
    cli.add_argument("--lab", type=Path, required=True)
    cli.add_argument("--config", type=Path, required=True)
    cli.add_argument("--out", type=Path, required=True)
    cli.add_argument("--template", type=Path, default=Path(__file__).with_name("report.html"))
    cli.add_argument("--plan", type=Path, default=Path("docs/WebView2资源释放与后台任务优化实施计划表.md"))
    args = cli.parse_args()
    publish(args.lab, json.loads(args.config.read_bytes()), args.out, args.template, args.plan)

