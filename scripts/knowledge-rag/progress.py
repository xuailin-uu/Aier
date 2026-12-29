"""Read-only, local monitor for the isolated campaign. Publish each complete view atomically."""
import argparse
from collections import Counter, defaultdict
from datetime import datetime, timedelta, timezone
from html import escape
from http.server import HTTPServer, BaseHTTPRequestHandler
import json
from pathlib import Path
import signal
from statistics import mean, median
import sys
from time import monotonic, time
import traceback

from measures import score
from report import GROUPS, HERE, guard_result, independent_reviews, rate_probes
from run import read_rows

ZONE = timezone(timedelta(hours=8))


def clock(stamp):
    return datetime.fromtimestamp(stamp, ZONE).strftime("%m-%d %H:%M:%S")


def pct(value):
    return "—" if value is None else f"{value:.2%}"


def duration(value):
    return "—" if value is None else f"{value:.0f} ms" if value < 1000 else f"{value/1000:.1f} s"


def aggregate(rows, key, function=mean):
    values = [r[key] for r in rows if r.get(key) is not None]
    return function(values) if values else None


def count(rows, key):
    return sum(r.get(key) is not None for r in rows)


def table(head, values):
    headers = "".join(f"<th>{escape(s)}</th>" for s in head.split())
    body = "".join("<tr>" + "".join(f"<td>{escape(str(x))}</td>" for x in row) + "</tr>" for row in values)
    return f'<div class="scroller"><table><thead><tr>{headers}</tr></thead><tbody>{body}</tbody></table></div>'


def card(label, number, note, cls=""):
    return f'<div class="stat"><div>{label}</div><strong class="{cls}">{number}</strong><small>{note}</small></div>'


def lane(text, n, total, detail):
    return (f'<div class="lane"><b>{text}</b><progress value="{n}" max="{total}">{n}/{total}</progress>'
            f'<strong>{n} / {total}</strong><span class="faint">{detail}</span></div>')


def recent_rate(events, active, now, seconds=900):
    """Use whole turns returned in a wall-clock window. Never add concurrent durations."""
    starts=[s["started"] for s in active] + [e[0] for e in events]
    start=max(now-seconds,min(starts,default=now))
    if start>=now:
        return None
    sample=[e for e in events if start<e[1]<=now]
    valid=sum(e[2] for e in sample)
    return dict(seconds=now-start,total=len(sample),valid=valid,perMinute=60*valid/(now-start),
                late=sum(int(e[2] and e[4]) for e in sample),failed=len(sample)-valid)


def metrics(records, keys):
    columns = "方案 记录数 有证据题 P@1 召回@3 精度@3 返回精度 MRR@10 nDCG@3 检索中位数"
    rows = []
    for g in keys:
        batch = records[g]
        rows.append([g + " · " + GROUPS[g], len(batch), count(batch, "recall@3"),
                     *(pct(aggregate(batch, name)) for name in ["precision@1", "recall@3", "precision@3",
                                                              "returnedPrecision@sent", "rr@10", "ndcg@3"]),
                     duration(aggregate(batch, "retrievalMs", median))])
    return table(columns, rows)


class Monitor:
    def __init__(self, root, out):
        self.root = root
        self.out = out
        self.cases = {r["questionId"]: r for r in read_rows(out/"dataset/cases.jsonl")}
        self.total = {"nonpdf": sum(not r["requiresPdf"] for r in self.cases.values()), "full": len(self.cases)}
        self.observations = {}
        self.offset = 0
        self.wire_offset = 0
        self.activity_offset = 0
        self.inflight = {}
        self.peak_calls = 0
        self.calls = []
        self.recent = []
        self.rates = defaultdict(list)
        self.official = {"nonpdf": defaultdict(list), "full": defaultdict(list)}
        self.dev = defaultdict(list)
        self.pilots = 0
        self.signature = None

    def update(self, final):
        root = self.root
        ids = json.loads((root/"ids.json").read_text())
        with (root/"observations.jsonl").open("rb") as stream:
            stream.seek(self.offset)
            while line := stream.readline():
                if not line.endswith(b"\n"):
                    break
                row = json.loads(line)
                job = row["job"]
                key, g = job["jobId"], job["group"]
                label = key.split(".")[0]
                if key not in self.observations:
                    case = self.cases[job["questionId"]]
                    if label in self.official and job["path"] == "agent":
                        m = score(case, row, ids)["metrics"]
                        self.official[label][g].append(m)
                        result = row["result"]
                        self.rates[label, row.get("concurrency",1)].append(
                            (row.get("dispatched",row["startedAtMs"]/1000),
                             row.get("workerReturned",row["finishedAtMs"]/1000),m["success"],
                             result.get("code")=="test.timeout",guard_result(row)))
                        self.recent.append((row["finishedAtMs"], label, g, job["questionId"], case["split"],
                                            result.get("status", "failed"), m.get("elapsedMs"), m.get("recall@sent"),
                                            m["success"]))
                    elif (label == "explore" and g in "BC") or (label == "floor0" and g == "D"):
                        self.dev[g].append(score(case, row, ids)["metrics"])
                    elif label == "lockedDev":
                        self.pilots += 1
                    self.observations[key] = row.get("finishedAtMs")
                self.offset = stream.tell()
        latest = {r["source"]: r["status"] for r in read_rows(root/"ingest.jsonl", growing=True)}
        checked = list(read_rows(root/"reconciliation.jsonl", growing=True))
        judged = {r["jobId"]: r for r in read_rows(root/"judge.jsonl", growing=True)
                  if r["jobId"].startswith(("nonpdf.agent.", "full.agent."))}
        verdicts = Counter(r.split(".")[0] for r, j in judged.items() if "metrics" in j)
        pending = next((j for j in read_rows(root/"jobs.jsonl", growing=True)
                        if j["jobId"] not in self.observations), None)
        manifest = list(read_rows(self.out/"dataset/manifest.jsonl"))
        pdf = {r["documentId"] for r in manifest if r["format"]=="pdf"}
        ready = sum(s == "completed" for s in latest.values())
        pdf_ok = sum(latest.get(d) == "completed" for d in pdf)
        p = "full" if (root/"full-inputs.json").exists() else "nonpdf"
        completed = {k: sum(map(len, v.values())) for k, v in self.official.items()}
        sizes = {k: n * len(GROUPS) for k, n in self.total.items()}
        expected, done = sum(sizes.values()), len(self.recent)
        success = sum(r[-1] for r in self.recent)
        plans = list(read_rows(root / "plans.jsonl", growing=True))
        markers = [k for k in ["nonpdf", "full"] if (root/(k+".complete")).is_file()]
        link = (self.out/"report.html").is_file()
        evidence = self.root/"evidence.json"
        diagnostics = json.loads(evidence.read_text()) if evidence.exists() else {}
        repairs = diagnostics.get("previousProtocol", {})
        accelerated = diagnostics.get("transport") == "vulkan"
        cpu = diagnostics.get("cpuDiagnostic", {}).get("records", [])
        records = repairs.get("records", [])
        stage = self.out/"status.txt"
        custom = stage.read_text(encoding="utf8").strip() if stage.is_file() else ""
        stage_events = list(read_rows(root / (p + "-steps.jsonl"), growing=True))
        work_start = max((v["at"] for v in stage_events if v["step"] == "group"), default=0)
        last_done = max((v for v in self.observations.values() if v), default=0) / 1000
        start = max(work_start, last_done)
        ongoing = pending and pending["jobId"].startswith(("nonpdf.", "full.")) and p not in markers
        status = root / "parallel-state.json"
        parallel = json.loads(status.read_text()) if status.is_file() else {}
        scoring = root/"judge-state.json"
        grading = json.loads(scoring.read_text()) if scoring.is_file() and not final else {}
        if parallel.get("phase")!=p or p in markers or final:
            parallel={}
        active = [v for v in parallel.get("active",[]) if v["jobId"] not in self.observations]
        if active:
            start = min(v["started"] for v in active)
        wire = (self.out / "accelerated" if accelerated else self.out) / "wire.jsonl"
        if wire.exists():
            with wire.open("rb") as stream:
                stream.seek(self.wire_offset)
                while line := stream.readline():
                    if not line.endswith(b"\n"):
                        break
                    call = json.loads(line)
                    reads = sum(c.get("name") in ("read", "read_file") for c in call.get("modelCalls", []))
                    self.calls.append((call["at"], call["sha256"], reads, call.get("jobId"), call.get("lane")))
                    self.wire_offset = stream.tell()
        self.calls = [t for t in self.calls if t[0] >= start]
        activity=root/"activity.jsonl"
        if activity.is_file():
            with activity.open("rb") as stream:
                stream.seek(self.activity_offset)
                while line:=stream.readline():
                    if not line.endswith(b"\n"):
                        break
                    item=json.loads(line)
                    key=item["lane"]
                    if item["event"]=="started":
                        self.inflight[key]=item
                        self.peak_calls=max(self.peak_calls,len(self.inflight))
                    elif self.inflight.get(key,{}).get("requestAt")==item["requestAt"]:
                        self.inflight.pop(key,None)
                    self.activity_offset=stream.tell()
        probes=rate_probes(self.out/"hardware")
        inputs = {name:json.loads((root/(name+"-inputs.json")).read_text()) for name in ("nonpdf","full")
                  if (root/(name+"-inputs.json")).is_file()}
        reviews=independent_reviews(self.out,inputs,inputs)
        checked_reviews=tuple((v["phase"],v["checks"]["same"],len(v["checks"]["different"]),
                               len(v["checks"]["unavailable"])) for v in reviews)
        sig = (self.activity_offset,checked_reviews,len(probes),self.offset, self.wire_offset, ready, pdf_ok, len(checked), len(judged), sum(verdicts.values()), p,
               len(plans), link, custom, tuple(markers), len(cpu), final, parallel.get("at"),
               int(time()/10) if active else None, grading.get("started"))
        if sig == self.signature and not final:
            return
        now = time()
        platform = "本机 Intel Iris Xe · Vulkan" if accelerated else "本机 CPU"
        body = f'<section id="overview"><div class="topline"><div><span class="eyebrow">{platform} · Agent · 5 组对照</span>'
        body += '<h1>知识库验收进度</h1></div>'
        if link:
            body += '<a class="open" href="report.html" target="_blank" rel="noopener">查看逐题报告 ↗</a>'
        body += '</div>'
        if final:
            title = "测评记录已封存，详见逐题验收结果。"
        elif active:
            name = "非 PDF 首轮" if p == "nonpdf" else "含 PDF 全量复测"
            title = f'{name} · {len(active)} / {parallel["slots"]} 路正在问答'
            if self.peak_calls:
                title+=f' · 推理请求在途 {len(self.inflight)} 路，峰值 {self.peak_calls} 路'
            if grading:
                title += f' · {grading["active"]} / {grading["slots"]} 路正在评审'
        elif parallel.get("draining"):
            title = "正在保存并发批次与检查运行环境。"
        elif stage_events and stage_events[-1]["step"]=="drained":
            title = "已保存本批结果，正在准备下一批。"
        elif any(ev.get("step") == "superseded" for ev in stage_events):
            title = "原始记录已保留，正在锁定修订后的运行版本。"
        elif pending and pending["jobId"].startswith(("nonpdf.", "full.", "lockedDev.")):
            label = pending["jobId"].split(".")[0]
            name = {"lockedDev": "开发集复核", "nonpdf":"非 PDF 首轮", "full":"含 PDF 全量复测"}[label]
            title = f'{name} · 当前队列首项 {pending["questionId"]} · {pending["group"]} {GROUPS[pending["group"]]}'
            if label == "lockedDev":
                title += f" · 已记录 {self.pilots}/4"
        elif "full" in markers:
            title = "全量问答已记录，正在核对评审与验收结果。"
        elif pdf.intersection(latest):
            title = "MinerU 专项与全量复测准备"
        elif "nonpdf" in markers:
            title = "非 PDF 问答已记录，正在核对评审与入库结果。"
        else:
            title = "正在整理测评队列"
        body += f'<p class="lead">{escape(title)}</p>'
        channel_panel=""
        if active:
            pace=recent_rate(self.rates.get((p,parallel["slots"]),[]),active,now)
            if pace:
                period="最近 15 分钟" if pace["seconds"]==900 else "本批前 "+duration(1000*pace["seconds"])
                body+=f'<p class="note">{period} · 已结束 {pace["total"]} 组，取得输出或追问 {pace["valid"]} 组，其中 {pace["late"]} 组超出原时限。有效吞吐 <b>{pace["perMinute"]:.2f} 组/分钟</b>，失败或空答 {pace["failed"]} 组。</p>'
            slots = []
            for v in active:
                tag = v["jobId"]
                q, g = tag.split(".")[2:4]
                trace = [t for t in self.calls if t[3] == tag and t[4] == v["lane"]]
                call=self.inflight.get(v["lane"])
                state="等待或接收响应" if call and call["jobId"]==tag else "宿主处理中"
                since=duration(1000*max(0,now-call["at"])) if call and call["jobId"]==tag else "—"
                slots.append([str(v["lane"]+1), q, g+" · "+GROUPS[g], clock(v["started"]),
                              duration(1000*max(0,now-v["started"])), state, since, len(trace),
                              len(trace)-len({t[1] for t in trace}), sum(t[2] for t in trace)])
            channel_panel = '<section><h2>在途问答</h2><article class="panel">' + table("通道 题号 方案 分派时间 本题耗时 当前步骤 本次请求耗时 已收到响应 同文重复 提议读文件",slots)
            channel_panel += '<p class="note">每路有独立的测试库副本和请求标识。在途数按送入本地推理服务与响应结束的时间记录，包含等待模型调度的时间。已收到响应只计算写入日志的请求。</p></article></section>'
        elif ongoing and start and not final and not parallel and not any(ev.get("step") in ("superseded","drained") for ev in stage_events):
            calls = [t[1] for t in self.calls]
            reads = sum(t[2] for t in self.calls)
            repeats = len(calls) - len(set(calls))
            at = clock(start)
            body += (f'<p class="note" id="pending" data-time="{int(1000*start)}">本题约从 {at} 开始，已等待 '
                     f'<b class="blue" id="wait">{round(now-start)} 秒</b>。模型 HTTP 响应已记录 {len(calls)} 次，'
                     f'其中同文重复 {repeats} 次，提议读取文件 {reads} 次。以本批开始或前一题结束为起点，最终用时与工具执行结果以宿主回执为准。</p>')
        if custom and not final:
            body += f'<p class="note">{escape(custom)}</p>'
        if cpu:
            body += (f'<p class="note">正式问答使用本机显卡从头复测。CPU 端已完成 {len(cpu)} 次计时诊断，'
                     f'另有修复前 {len(records)} 次记录。两组均保留原始数据，均不计入正式进度。</p>')
        elif records:
            body += f'<p class="note">本轮从第一题完整复测。修复前的 {len(records)} 次诊断记录单独保留，详见下方对照。</p>'
        body += '<div class="summary panel">\n'
        body += card("正式问答已记录", f"{done} / {expected}", f"两轮问答共 {pct(done/expected)}，含失败", "blue")
        body += card("有输出或交互追问", f"{success}", f"执行失败或空答 {done-success} 次", "ok")
        evaluation = f"有效输出待评分 {max(0,success-sum(verdicts.values()))} 条"
        if grading:
            evaluation += f' · 活跃 {grading["active"]}/{grading["slots"]} 路'
        if len(judged)>sum(verdicts.values()):
            evaluation += f" · 未得分 {len(judged)-sum(verdicts.values())} 条"
        body += card("独立评审已评分", sum(verdicts.values()), evaluation)
        body += card("原始文件入库", f"{ready} / {len(manifest)}",
                     f'已对账向量 {sum(d.get("points") or 0 for d in checked)} 条 · Markdown 60 份')
        body += '</div><article class="panel"><h2>各阶段进度</h2>'
        body += lane("非 PDF 问答", completed["nonpdf"], sizes["nonpdf"], f'112 题 × 5 组 · 已评分 {verdicts["nonpdf"]}')
        body += lane("MinerU 解析入库", pdf_ok, len(pdf), "文本 3 · 扫描 2 · 复杂 3" if pdf.intersection(latest) else "非 PDF 验收后再启动")
        body += lane("全量复测", completed["full"], sizes["full"], f'120 题 × 5 组 · 已评分 {verdicts["full"]}')
        body += '</article></section>'
        body += channel_panel
        for review in reversed(reviews):
            section="非 PDF" if review["phase"]=="nonpdf" else "含 PDF 全量"
            body += '<section><h2>独立检索复核 · '+section+'</h2><article class="panel">'
            body += '<p class="note">同一冻结参数，直接调用宿主检索。独立复核不计入正式问答进度。</p>'
            for split,title in [("all","全部"),("holdout","留出集"),("markdown","涉及 Markdown"),("pdf","涉及 PDF")]:
                if split not in review["cohorts"]:
                    continue
                sample=review["cohorts"][split]
                lines=[]
                for result in sample["groups"]:
                    v=result["fields"]
                    empty=v.get("falseRetrieval")
                    lines.append([GROUPS[result["group"]],str(result["successes"])+"/"+str(result["count"]),
                                  v.get("recall@3",{}).get("n",0),
                                  *[pct(v.get(code,{}).get("mean")) for code in
                                    ("precision@1","recall@3","precision@3","recall@sent","returnedPrecision@sent")],
                                  f'{round(empty["n"]*empty["mean"])}/{empty["n"]}' if empty else "—",
                                  duration(v.get("retrievalMs",{}).get("p50"))])
                caption=title+" · "+str(sample["questions"])+" 题"
                body += ("<h3>"+caption+"</h3>" if split=="all" else "<details><summary>"+caption+"</summary>")
                body += table("方案 成功/计划 有证据题 P@1 召回@3 精度@3 入模召回 返回精度 误召回 P50",lines)
                if split!="all":
                    body += "</details>"
            body += "</article></section>"
        if self.rates:
            pace=[]
            for (name,width),events in sorted(self.rates.items(),reverse=True):
                end=max(e[1] for e in events)
                if active and (name,width)==(p,parallel.get("slots")):
                    end=max(end,now)
                elapsed=end-min(e[0] for e in events)
                usable=sum(e[2] for e in events)
                pace.append(["首轮" if name=="nonpdf" else "全量",str(width)+" 路",len(events),usable,
                             sum(e[4] for e in events),sum(e[3] for e in events),duration(1000*elapsed),
                             f"{60*len(events)/elapsed:.2f}" if elapsed else "—",
                             f"{60*usable/elapsed:.2f}" if elapsed else "—"])
            body += '<section><h2>实际问答吞吐</h2><article class="panel">'
            body += table("阶段 并发 已运行 有输出或追问 超出原时限 终止超时 经过时间 每分钟完成 每分钟有效",pace)
            body += '<p class="note">每项是一道题在一个方案下的完整执行。从该档位首次分派计至最近一次完成，运行中的档位计至页面更新时间。原时限 360 秒，20 路压力测试另保留至 1,800 秒的最终输出，超时记录不覆盖。各档位题目、回答长度及工具次数有差异。</p></article></section>'
        if probes:
            body += '<section><h2>本机并发测速</h2><article class="panel">'
            body += table("负载 平均输入Token 并发 成功/计划 输出Token 用时 请求/分", [
                [r["scenario"], r["averageInput"] or "—", r["width"], str(r["valid"])+"/"+str(r["planned"]),
                 r["outputTokens"], duration(r["seconds"]*1000), r["requestsPerMinute"]] for r in probes])
            body += '<p class="note">合成请求按输入长度分组，预热不计。一次完整问答可含多次模型请求，实际速度以上方问答记录为准。</p></article></section>'
        for phase, text in [("full", "全量复测"), ("nonpdf", "非 PDF 首轮")]:
            if phase == "full" and p != phase:
                continue
            group = self.official[phase]
            body += f'<section><h2>{text} · 正式测评</h2><div class="panel">'
            body += table("方案 已记录/计划 有输出或追问 失败或空答 已评分 要点覆盖 端到端中位数", [
                [g+" · "+GROUPS[g], f"{len(v)} / {self.total[phase]}", sum(m["success"] for m in v),
                 sum(1-m["success"] for m in v),
                 sum(k.startswith(phase+".") and k.split(".")[3]==g and "metrics" in j for k, j in judged.items()),
                 pct(aggregate(v, "points")), duration(aggregate(v, "elapsedMs", median))]
                for g in "ABCDE" for v in [group[g]]])
            body += '<p class="note">先轮换 B、C、D，再执行 A、E。记录数包含失败，执行完成不等于答案正确。要点覆盖来自原文规则，独立模型的评分单列。</p>'
            body += '<h3>检索指标 · 开发与留出合计</h3>' + metrics(group, "BCD")
            body += '<p class="note">仅按已记录且可计分的题目计算。样本仍在增长时，各组题目可能不同。A 和 E 不执行检索，空白项以横线标出。</p></div></section>'
        body += '<section><h2>开发集 · 检索预试验</h2><article class="panel">' + metrics(self.dev, "BCD")
        body += '<p class="note">32 道有证据题共需 44 组证据，固定每题 3 个位置，精度上限为 44 ÷ 96 ≈ 45.83%。返回精度按实际入模条数逐题平均。另有 5 道无证据题，单独考察误召回。这里的 37 题不计入正式进度。</p></article></section>'
        if cpu:
            comparisons = {(q, g): ms for _, phase, g, q, _, _, ms, *_ in self.recent if phase=="nonpdf"}
            body += '<section><h2>本地推理 · 同题耗时</h2><article class="panel">'
            body += table("方案 CPU记录数 配对数 CPU中位数 显卡中位数", [
                [g+" · "+GROUPS[g], sum(o["g"]==g for o in cpu), len(pairs),
                 duration(median(v[0] for v in pairs) if pairs else None),
                 duration(median(v[1] for v in pairs) if pairs else None)]
                for g in "BCD" for pairs in [[(o["ms"], comparisons[o["q"], g]) for o in cpu if o["g"]==g
                    and o["ms"] is not None and comparisons.get((o["q"], g)) is not None]]])
            body += '<p class="note">按同题、同方案配对。首批存在并行负载和模型预热，工具调用和输出长度也可能不同。仅作运行诊断。</p></article></section>'
        if records:
            body += '<section><h2>重复请求诊断 · 修复前后</h2><article class="panel">'
            body += '<p class="note">' + escape(repairs["summary"]) + '</p>'
            fixed = {r["id"]: r for r in cpu}
            if fixed:
                read_rows_cpu = [r for r in cpu if r.get("modelReads", 0)]
                if read_rows_cpu:
                    body += table("题号 方案 提议读取 读取回执 完成 失败 同文重复", [
                        [o["q"], GROUPS[o["g"]], o["modelReads"], o["readReceipts"], o["completedReads"],
                         o["failedReads"], o["sameBody"]] for o in read_rows_cpu])
                    body += '<p class="note">模型提议读取不等于读取成功。只统计宿主实际保存的工具回执。</p>'
                body += table("题号 方案 原请求数 原重复数 修复后请求 修复后重复 原用时 修复后用时", [
                    [o["q"], GROUPS[o["g"]], o["requests"], o["same"], fixed[o["id"]]["requests"],
                     fixed[o["id"]]["same"], duration(o["ms"]), duration(fixed[o["id"]]["ms"])]
                    for o in records if o["id"] in fixed])
                body += '<p class="note">本表修复前后均使用 WSL CPU，统计同一问答中请求正文完全一致的次数。</p>'
            else:
                body += table("题号 方案 原请求数 其中重复 修复前用时 复测用时", [
                    [o["q"], GROUPS[o["g"]], o["requests"], o["same"], duration(o["ms"]),
                     duration(next((v[6] for v in self.recent if v[1]=="nonpdf" and v[3]==o["q"] and v[2]==o["g"]), None))]
                    for o in records])
            body += '</article></section>'
        if self.recent:
            body += '<section><h2>最近完成的问答</h2><article class="panel">'
            states = {"completed":"已回答", "clarification":"交互追问", "failed":"失败", "timeout":"超时", "cancelled":"取消"}
            body += table("时间（北京） 范围 题号 题集 方案 状态 入模召回 整轮耗时", [
                [clock(t/1000), "非 PDF" if k=="nonpdf" else "全量", q,
                 "开发" if s=="dev" else "留出", GROUPS[g], states.get(st, st), pct(rec), duration(ms)]
                for t,k,g,q,s,st,ms,rec,_ in self.recent[-8:][::-1]])
            body += '</article></section>'
        body += f'<p class="note">数据变化时间 {clock(now)}（北京时间） · 只读取已写完的记录。正式问答按题目、组别、轮次去重，重试不扩大分母。</p>'
        template = (HERE/"progress.html").read_text(encoding="utf8")
        page = template.replace("/*RAG_STYLE*/", (HERE/"report.css").read_text())
        page = page.replace("__FINAL__", "true" if final else "false").replace("__LIVE__", body)
        dest = self.out/"progress.html"
        tmp = self.out/".progress.html.tmp"
        tmp.write_text(page, encoding="utf8")
        tmp.replace(dest)
        self.signature = sig
        print(clock(now), "observed", done, "judged", sum(verdicts.values()), "ingested", ready, flush=True)

def run_server(monitor, port):
    class Handler(BaseHTTPRequestHandler):
        def do_GET(self):
            host = self.headers.get("Host", "")
            allowed = {f"127.0.0.1:{port}", f"localhost:{port}"}
            name = {"/": "progress.html", "/progress.html": "progress.html",
                    "/report.html": "report.html"}.get(self.path.split("?")[0])
            if host not in allowed or not name or not (monitor.out / name).is_file():
                self.send_error(404)
                return
            data = (monitor.out/name).read_bytes()
            self.send_response(200)
            self.send_header("Content-Type", "text/html; charset=utf-8")
            self.send_header("Content-Length", str(len(data)))
            self.send_header("X-Content-Type-Options", "nosniff")
            self.send_header("X-Frame-Options", "DENY")
            self.send_header("Cross-Origin-Resource-Policy", "same-origin")
            self.send_header("Cache-Control", "no-store")
            self.end_headers()
            self.wfile.write(data)

        def log_message(self, *args):
            pass

        def setup(self):
            super().setup()
            self.connection.settimeout(5)

    closing = False

    def finish(*args):
        nonlocal closing
        closing = True

    signal.signal(signal.SIGTERM, finish)
    signal.signal(signal.SIGINT, finish)
    with HTTPServer(("127.0.0.1", port), Handler) as server:
        server.timeout = 1
        deadline = monotonic()
        while not closing:
            if monotonic() >= deadline:
                try:
                    monitor.update(False)
                except (OSError, ValueError, KeyError):
                    traceback.print_exc()
                deadline = monotonic() + 5
            server.handle_request()


if __name__ == "__main__":
    p = argparse.ArgumentParser()
    p.add_argument("root", type=Path)
    p.add_argument("out", type=Path)
    modes = p.add_mutually_exclusive_group()
    modes.add_argument("--serve", type=int)
    modes.add_argument("--final", action="store_true")
    args = p.parse_args()
    if not (args.root/".isolated-rag").is_file():
        sys.exit("Expected an isolated result directory")
    view = Monitor(args.root, args.out)
    view.update(args.final)
    if args.serve:
        run_server(view, args.serve)
