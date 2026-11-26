"""Publish paired observations, trace references, and all measured inputs to aggregates."""
import argparse
import json
import statistics
from decimal import Decimal
from pathlib import Path

from comparison_cases import GROUPS, LANES, HEADINGS, compact, digest, fixture, grade, summary_shape

GROUP = {"full":"全文","bare":"无摘要指令","legacy":"旧提示词","current":"你的提示词"}
LANE = {"chat":"Chat 会话","agent_host":"Agent 跨轮","agent_graph":"Agent 工具循环"}
RATE_IN, RATE_OUT = 2, 10


def read_rows(path):
    return [json.loads(s) for s in path.read_text(encoding="utf-8").splitlines()]


def money(tokens_in, tokens_out):
    return Decimal(RATE_IN*tokens_in+RATE_OUT*tokens_out)/1_000_000


def score_row(run, hosted):
    answers=run["answers"]
    assert grade(fixture(run["index"]),run["lane"],answers,run["pages"])==run["score"]
    remote={s["id"]:s for s in hosted["leaves"]}
    assert set(remote)=={s["id"] for s in run["steps"]}
    steps=[]
    for step in run["steps"]:
        usage=step.get("usage")
        item={k:step[k] for k in ("id","kind","stage","start","end")}
        item["inputSha256"]=digest(compact(step["input"]))
        item["output"]=step["response"]
        if step["kind"]=="llm":
            item.update(providerId=step.get("providerId"),ms=step["ms"],finish=step.get("finish"),
                        usage=usage,hostedUsd=remote[step["id"]]["hostedUsd"])
            if usage:
                assert usage["total_tokens"]==usage["prompt_tokens"]+usage["completion_tokens"]
                item["standardUsd"]=str(money(usage["prompt_tokens"],usage["completion_tokens"]))
            if step.get("error"):
                item["error"]=step["error"]
        steps.append(item)
    result={k:run[k] for k in ("id","case","index","lane","group","model","start","end","ms","formats","pages","answers","score")}
    result.update(tracePath=hosted["tracePath"],projectId=hosted["projectId"],steps=steps)
    if run.get("error"):
        result["error"]=run["error"]
    assert result["formats"]==[summary_shape(s["output"]["content"]) for s in steps if s["stage"].startswith("summary")]
    return result


def legacy_accepted(run):
    limit=32*1024 if run["lane"]=="agent_graph" else 256*1024
    for step in run["steps"]:
        if not step["stage"].startswith("summary"):
            continue
        text=step["output"]["content"].strip()
        if not text or len(text.encode())>limit:
            return False
        if run["lane"]=="chat":
            continue
        if not (text.startswith("<summary>") and text.endswith("</summary>")):
            return False
        body=text[len("<summary>"):-len("</summary>")]
        if "<summary>" in body or "</summary>" in body:
            return False
        if not all(any(line.strip().startswith(h+"：") and line.strip()[len(h)+1:].strip() for line in body.splitlines()) for h in HEADINGS):
            return False
    return True


def metrics(rows):
    llms=[s for r in rows for s in r["steps"] if s["kind"]=="llm"]
    usage=[s["usage"] for s in llms if s["usage"]]
    inputs=sum(u["prompt_tokens"] for u in usage)
    outputs=sum(u["completion_tokens"] for u in usage)
    cached=[u.get("prompt_tokens_details") or {} for u in usage]
    latencies=[r["ms"]/1000 for r in sorted(rows,key=lambda x:x["index"])]
    return {"calls":len(llms),"tools":sum(len(r["pages"]) for r in rows),"known":len(usage),
            "in":inputs,"out":outputs,"tokens":inputs+outputs,"money":money(inputs,outputs),
            "hosted":sum((Decimal(str(s["hostedUsd"])) for s in llms),Decimal(0)) if all(s["hostedUsd"] is not None for s in llms) else None,
            "cacheReadReported":sum("cached_tokens" in u for u in cached),
            "cached":sum(u.get("cached_tokens",0) for u in cached),
            "early":sum(sum(r["score"]["fields"][0].values()) for r in rows),
            "refs":sum(sum(r["score"]["fields"][2][k] for k in ("source","call")) for r in rows),
            "hits":sum(r["score"]["history"] for r in rows),"updates":sum(r["score"]["update"] for r in rows),
            "proof":sum(r["score"]["proof"] for r in rows),"all":sum(r["score"]["all"] for r in rows),
            "format":sum(sum(r["formats"]) for r in rows),"nformat":sum(len(r["formats"]) for r in rows),
            "lat":latencies,"median":statistics.median(latencies),"max":max(latencies),
            "fail":sum("error" in r for r in rows)}


def stages(rows):
    d={}
    for k in ("summary","q1","q2","q3"):
        s=[step for r in rows for step in r["steps"] if step["kind"]=="llm" and step["stage"].startswith(k)]
        known=[step["usage"] for step in s if step["usage"]]
        ti=sum(u["prompt_tokens"] for u in known)
        to=sum(u["completion_tokens"] for u in known)
        d[k]=(len(s),ti+to,money(ti,to),sum(step["ms"] for step in s)/1000)
    return d


def savings(base, cur):
    return 100*(1-float(cur)/float(base)) if base and cur is not None else None


def pct(value):
    return "—" if value is None else f"{value:+.1f}%"


def time_saved(base, cur):
    return statistics.median(savings(b,c) for b,c in zip(base["lat"],cur["lat"]))


def make_report(samples):
    groups={(lane,g):[r for r in samples if r["lane"]==lane and r["group"]==g] for lane in LANES for g in GROUPS}
    m={key:metrics(rows) for key,rows in groups.items()}
    lines=["# 上下文摘要提示词实测 · 2026-11-26","",
        "同一隔离开发模型 gpt-6.2-sol，Chat Completions 流式真实调用。三份新工单，各走四种策略和三条提示词路径。题目、输入指纹、判分标准在模型运行前冻结。Linux 侧只负责对账；串行模型执行在 Windows D 盘，计时不含追踪上传。此表使用原始耗时。",
        "","[冻结方案](测评方案.md) · [题目与判分](../../../test/fixtures/agent-context/comparison_cases.py) · [输入指纹](manifest.json) · [逐题答案、模型用量和追踪](样本.json)"]
    detailed_heading=["","## 各路径质量","","历史命中每组 24 个字段，含 9 个早期事实、9 个当前事实、6 个回执指针字段。状态更新需同题三个当前字段全对。Chat 的回溯列要求正确指针及未知签名；Agent 要求模型实际从正确回执按游标读到第二页并答对隐藏签名。",
        "","| 路径 | 策略 | 早期 /9 | 历史 /24 | 状态 /3 | 指针 /6 | 回溯 /3 | 整题 /3 | 五栏合规 |",
        "|---|---|---:|---:|---:|---:|---:|---:|---:|"]
    lines+=["","## 全卷总览","","每组 9 个配对流程。金额覆盖从首次摘要到第三次答题结束。合并成功数的口径为 3 个普通 Chat 指针 / 未知签名任务与 6 个 Agent 真实分页任务。","",
            "| 策略 | 历史命中 /72 | 状态 /9 | 回溯 /9 | 整题 /9 | 模型调用 | 输入 | 输出 | 总 token | 标准美元 | 托管美元 | 中位秒 |",
            "|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|"]
    pooled={g:metrics([r for r in samples if r["group"]==g]) for g in GROUPS}
    for g,v in pooled.items():
        lines.append(f"| {GROUP[g]} | {v['hits']} | {v['updates']} | {v['proof']} | {v['all']} | {v['calls']} | {v['in']:,} | {v['out']:,} | {v['tokens']:,} | {v['money']:.6f} | {v['hosted']} | {v['median']:.2f} |")
    lines+=["","| 你的提示词相对 | 总 token 节省 | 标准费用节省 | 托管费用节省 | 9 个流程配对中位耗时节省 |","|---|---:|---:|---:|---:|"]
    current=pooled["current"]
    durations={(r["lane"],r["index"],r["group"]):r["ms"] for r in samples}
    for group in ("full","bare","legacy"):
        other=pooled[group]
        lag=statistics.median(savings(durations[l,i,group],durations[l,i,"current"]) for l in LANES for i in range(3))
        lines.append(f"| {GROUP[group]} | {pct(savings(other['tokens'],current['tokens']))} | {pct(savings(other['money'],current['money']))} | {pct(savings(other['hosted'],current['hosted']))} | {pct(lag)} |")
    lines+=detailed_heading
    for (lane,g),v in m.items():
        shape=f"{v['format']}/{v['nformat']}" if v["nformat"] else "—"
        lines.append(f"| {LANE[lane]} | {GROUP[g]} | {v['early']} | {v['hits']} | {v['updates']} | {v['refs']} | {v['proof']} | {v['all']} | {shape} |")
    lines+=["","## 三题合计资源与原始时间","","token 与金额含首次及增量摘要、下游答题和工具返回后的所有再调用。表内每行三份题各做一次，按归档、索引、对账列出各题端到端秒数。标准美元按 T09 实际追踪回算的 2 美元/百万输入、10 美元/百万输出，总输入包含缓存。托管美元取每个模型叶子的 total_cost。",
        "","| 路径 | 策略 | 模型 / 工具次数 | 输入 | 输出 | 总 token | 标准美元 | 托管美元 | 三题原始秒数 | 中位 / 最慢秒 |",
        "|---|---|---:|---:|---:|---:|---:|---:|---|---:|"]
    for (lane,g),v in m.items():
        raw=" / ".join(f"{n:.2f}" for n in v["lat"])
        hosted=f"{v['hosted']:.6f}" if v["hosted"] is not None else "缺失"
        lines.append(f"| {LANE[lane]} | {GROUP[g]} | {v['calls']} / {v['tools']} | {v['in']:,} | {v['out']:,} | {v['tokens']:,} | {v['money']:.6f} | {hosted} | {raw} | {v['median']:.2f} / {v['max']:.2f} |")
    lines+=["","## 你的提示词相对各基线的变化","","正数代表节省，负数代表增加。各路径按相同工单对齐，耗时节省取三个配对百分比的中位数。",
            "","| 路径 | 相对策略 | 历史命中增减 /24 | 回溯增减 /3 | token 节省 | 标准费用节省 | 托管费用节省 | 配对耗时节省 |",
            "|---|---|---:|---:|---:|---:|---:|---:|"]
    for lane in LANES:
        cur=m[lane,"current"]
        for g in ("full","bare","legacy"):
            b=m[lane,g]
            lines.append(f"| {LANE[lane]} | {GROUP[g]} | {cur['hits']-b['hits']:+d} | {cur['proof']-b['proof']:+d} | {pct(savings(b['tokens'],cur['tokens']))} | {pct(savings(b['money'],cur['money']))} | {pct(savings(b['hosted'],cur['hosted']))} | {pct(time_saved(b,cur))} |")
    lines+=["","## 摘要投入与答题节省","","净节省 = 全文答题费用 − 压缩后的答题费用 − 生成摘要的费用。费用用冻结费率表示，正净额表示本次三个后续问题已经收回两次摘要的投入。此处按题型解释观测值，不外推固定的回本轮数。","",
            "| 路径 | 三题共六次新版摘要美元 | 后续答题比全文省下美元 | 本卷净省美元 | 摘要耗时合计秒 | 后续问题比全文省下秒 |",
            "|---|---:|---:|---:|---:|---:|"]
    for lane in LANES:
        now=stages(groups[lane,"current"]); before=stages(groups[lane,"full"])
        up=now["summary"]
        downstream=sum(before[k][2]-now[k][2] for k in ("q1","q2","q3"))
        seconds=sum(before[k][3]-now[k][3] for k in ("q1","q2","q3"))
        lines.append(f"| {LANE[lane]} | {up[2]:.6f} | {downstream:.6f} | {downstream-up[2]:+.6f} | {up[3]:.1f} | {seconds:+.1f} |")
    lines+=["","## 按冻结标准判定","","相对全文要求 token 和费用均至少节省 10%。相对旧版要求成本、配对中位耗时各自最多回退 10%。速度提升要求配对耗时至少下降 10%。",
            "","| 路径 | 质量（命中、纠正、回溯、格式全部达标） | 较全文节省达标 | 较旧版费用非劣 | 较旧版速度非劣 | 较旧版提速 ≥10% |",
            "|---|---|---|---|---|---|"]
    def mark(ok):
        return "通过" if ok else "未达标"
    for lane in LANES:
        cur=m[lane,"current"]; full=m[lane,"full"]; old=m[lane,"legacy"]
        flags=[cur["hits"]>=22 and cur["updates"]==3 and cur["proof"]==3 and cur["format"]==6,
               min(savings(full["tokens"],cur["tokens"]),savings(full["money"],cur["money"]))>=10,
               savings(old["money"],cur["money"])>=-10,time_saved(old,cur)>=-10,time_saved(old,cur)>=10]
        lines.append("| "+LANE[lane]+" | "+" | ".join(map(mark,flags))+" |")
    lines+=["","## 成本来自哪一步","","每格为三题合计的模型调用次数 / 总 token / 标准美元 / 请求耗时秒。Q3 包含 Agent 的分页回读往返。","",
           "| 路径 | 策略 | 两次摘要 | Q1 早期事实 | Q2 纠正 | Q3 回溯 |","|---|---|---|---|---|---|"]
    for (lane,g),rows in groups.items():
        cells=[f"{n} / {tok:,} / {usd:.6f} / {sec:.1f}" for n,tok,usd,sec in stages(rows).values()]
        lines.append("| "+LANE[lane]+" | "+GROUP[g]+" | "+" | ".join(cells)+" |")
    allm=metrics(samples); n=len(samples)
    full_input=[s["usage"]["prompt_tokens"] for r in samples if r["group"]=="full" for s in r["steps"] if s["stage"] in ("q1","q2") and s["usage"]]
    hidden_detail=sum("cache_creation_input_tokens" in (s["usage"].get("prompt_tokens_details") or {}) for r in samples for s in r["steps"] if s.get("usage"))
    errors=[(r["case"],LANE[r["lane"]],GROUP[r["group"]],r["score"]) for r in samples if not r["score"]["all"]]
    lines+=["","## 对账与解释边界","",
        f"- {n} 个根追踪，{allm['calls']} 次模型请求，{allm['tools']} 次工具调用。取得供应商 usage {allm['known']}/{allm['calls']}。本轮实验合计输入 {allm['in']:,}、输出 {allm['out']:,}，标准费用 {allm['money']:.6f} 美元。托管估价合计 {allm['hosted']} 美元。供应商账单未接入。",
        f"- 全文组 Q1/Q2 的实际单次输入为 {min(full_input):,}–{max(full_input):,} token。两次压缩均按固定边界人为触发。它回答的是这类规模上主动压缩的收益，百万窗口自动触发仍需另测。",
        f"- 供应商在 {allm['cacheReadReported']}/{allm['calls']} 次返回缓存读取 token 明细，其中可见读取共 {allm['cached']:,}。明确披露缓存写入的调用有 {hidden_detail} 次。未披露的缓存读写或推理细项保持未知，标准费用采用统一费率。模型端到端时间包含本地 HTTP 客户端、网络及服务排队，未拆解首 token 与生成吞吐。",
        "- 正式考试前，首个探测请求被网关以 HTTP 403 拒绝，未返回 token 或费用。改为桌面 Rust 客户端既有的 User-Agent 后，模型目录返回 200。重新冻结运行器，题目、模型、答案、提示词和阈值不变，重新从第一题开考。预检失败的未知费用未并入已知总额。",
        "- 无指令组仍有标明旧摘要和新材料的输入边界，模型可以自行推断任务。全文组从未收到压缩指令。未达现行五栏格式的输出继续送入答题，以分开衡量语义命中和可被生产解析器接受的比例。若生产校验拒绝，后续答题成绩不能当成上线成功率。",
        "- 回放保留实际提示词、角色位置和读证据工具契约，固定两次压缩触发，不启动原生宿主、完整 Agent 工具集或 UI。工具只读取题目的合成回执。该设计隔离提示词效果，不测真实桌面整体耗时，也不代表 100 万 token 压力或超长历史下的命中率。",
        "- 主卷逐条读取托管追踪时遇到一次 HTTP 429。用锁定 SDK 支持的按 ID 批量查询继续核对；一次已写入的相同 ID 返回 409，通过核对原 ID、请求和输出恢复。仅重读追踪，模型没有因对账重跑。",
        "- 另将两种现行生产校验函数提取到独立 Rust 和 Node 运行器，对全部 54 份实测摘要重放。两套校验器与试卷格式判分逐条一致。另外用 dee9879 的原校验函数核对 18 份旧版输出，分别通过当时对应的校验。运行入口见 [模型回放](../../../test/fixtures/agent-context/compare_prompts.py)、[托管对账](../../../test/fixtures/agent-context/comparison_traces.py)、[结果计算](../../../test/fixtures/agent-context/comparison_report.py) 和 [附卷](../../../test/fixtures/agent-context/comparison_holdout.py)。",
        "- 仅三份配对工单，有相近的任务结构。排程轮换顺序、串行请求，服务商缓存和瞬时网络负载仍可能影响速度。成绩接近时不能宣称统计显著。"]
    lines+=["","### 现行摘要校验对续答的影响","",
        "语义题继续使用格式不合格的摘要，以便单独检验信息是否真的丢失。下面将同一份实测输出代入当前五栏校验，两份摘要都通过且整题正确才计一次可续答。全文跳过摘要，旧普通 Chat 原本只检验非空与长度，故旧 Chat 的这一列仅代表使用当前校验时的反事实。","",
        "| 路径 | 无摘要指令 | 旧提示词 | 你的提示词 |","|---|---:|---:|---:|"]
    for lane in LANES:
        cells=[str(sum(all(r["formats"]) and r["score"]["all"] for r in groups[lane,g]))+"/3" for g in ("bare","legacy","current")]
        lines.append("| "+LANE[lane]+" | "+" | ".join(cells)+" |")
    old_pass=sum(legacy_accepted(r) and r["score"]["all"] for r in samples if r["group"]=="legacy")
    new_pass=sum(all(r["formats"]) and r["score"]["all"] for r in samples if r["group"]=="current")
    lines+=["",f"另按各自生产版本的校验器重放，旧版可续答且语义通过 {old_pass}/9，新版 {new_pass}/9。这是对实测摘要应用真实格式规则的推算；主卷模型答题保留了所有原始摘要。"]
    lines+=["","新版不合规原始输出定位（首次、增量分别记录，同一题首次失败后生产会在该处停止）。",""]
    for r in samples:
        if r["group"]!="current": continue
        sums=[s for s in r["steps"] if s["stage"].startswith("summary")]
        for ok,step in zip(r["formats"],sums):
            if ok: continue
            text=step["output"]["content"].strip()
            why=[]
            if not (text.startswith("<summary>") and text.endswith("</summary>")): why.append("外层标签不完整")
            if "<analysis>" in text or "</analysis>" in text: why.append("包含分析块")
            for heading in HEADINGS:
                prefix=heading+"："
                good=any(line.strip().startswith(prefix) and line.strip()[len(prefix):].strip() for line in text.splitlines())
                if not good:
                    why.append(heading+("标题后换行" if any(x.strip()==prefix for x in text.splitlines()) else "缺少合规标题行"))
            lines.append(f"- {LANE[r['lane']]} / {r['case']} / {step['stage']}，{'、'.join(why) or '嵌套摘要标签'}。模型结束原因 {step['finish']}，子调用 {step['id']}。")
    if errors:
        lines+=["","### 整题未通过的样本",""]
        for case,lane,g,sc in errors:
            miss=[k for q in sc["fields"] for k,ok in q.items() if not ok]
            lines.append(f"- {case} / {lane} / {g}，失配字段 {', '.join(miss) or '无'}，回溯 {'通过' if sc['proof'] else '失败'}。")
    return "\n".join(lines)+"\n"


def holdout_overview(samples, extras):
    assert len(samples)==len(extras)==36
    parent={r["id"]:r for r in samples}
    base_ids={s["providerId"] for run in samples for s in run["steps"] if s.get("providerId")}
    new_ids={r["providerId"] for r in extras}
    assert len(new_ids)==36 and base_ids.isdisjoint(new_ids)
    lines=["","## 第四次追问：未预告的普通历史细节","",
           "附卷复用原来的最终摘要，每个流程多发一次独立请求。下面分别列隐藏标记、三个原始字段的命中和四问累计费用。四问耗时是前三问端到端时间加第四问实测耗时，排除了两次试验之间的等待。","",
           "| 策略 | 隐藏标记 /9 | 字段命中 /27 | 明确未知 /27 | 非空错答 /27 | 四问总 token | 四问标准美元 | 四问托管美元 | 四问中位秒 |",
           "|---|---:|---:|---:|---:|---:|---:|---:|---:|"]
    combined={}
    for group in GROUPS:
        rows=[r for r in extras if r["group"]==group]
        m=metrics([parent[r["sourceRun"]] for r in rows])
        scores=[score for r in rows for score in r["score"].values()]
        usages=[r["usage"] for r in rows]
        tokens=m["tokens"]+sum(u["total_tokens"] for u in usages)
        normal=m["money"]+sum(money(u["prompt_tokens"],u["completion_tokens"]) for u in usages)
        hosted=(m["hosted"]+sum(Decimal(str(r["hostedUsd"])) for r in rows)
                if m["hosted"] is not None and all(r["hostedUsd"] is not None for r in rows) else None)
        hosted_label=f"{hosted:.7f}" if hosted is not None else "未齐"
        timing={(r["index"],r["lane"]):(parent[r["sourceRun"]]["ms"]+r["ms"])/1000 for r in rows}
        combined[group]=tokens,normal,hosted,timing
        lines.append(f"| {GROUP[group]} | {sum(r['score']['tag']=='hit' for r in rows)} | {scores.count('hit')} | {scores.count('unknown')} | {scores.count('wrong')} | {tokens:,} | {normal:.6f} | {hosted_label} | {statistics.median(timing.values()):.2f} |")
    full,cur=combined["full"],combined["current"]
    hosted_total=(f"{sum(x[2] for x in combined.values()):.7f} 美元" if all(x[2] is not None for x in combined.values()) else "未齐")
    ratio=statistics.median(savings(full[3][k],cur[3][k]) for k in cur[3])
    lines+=["",f"加上第四问后，新版较全文的总 token 节省 {pct(savings(full[0],cur[0]))}，标准费用节省 {pct(savings(full[1],cur[1]))}，托管费用节省 {pct(savings(full[2],cur[2]))}，配对耗时节省 {pct(ratio)}。这些是四次实测追问的累计结果。若存在错答或未知，节省与信息完整性应分别判断。",
            "",f"两卷共 {len(base_ids)+len(new_ids)} 个唯一供应商响应、72 个已对账的根追踪。所有策略实测标准费用合计 {sum(x[1] for x in combined.values()):.6f} 美元、托管估价合计 {hosted_total}，另有无计量的 HTTP 403 预检。","",
            "[盲查预注册方案](盲查题.md) · [分路径盲查结果](盲查结果.md) · [逐题盲查答案和追踪](盲查样本.json)"]
    return "\n".join(lines)+"\n"


def verify_grader():
    for index in range(3):
        case=fixture(index)
        truth=[dict(q[1]) for q in case["questions"]]
        source,call=case["target"]
        pages=[{"source":source,"call":call,"ok":True,"offset":0,"next":2048},
               {"source":source,"call":call,"ok":True,"offset":2048,"next":None}]
        assert grade(case,"agent_graph",truth,pages)["all"]
        for wrong in ([],pages[1:],[dict(pages[0],call="decoy"),pages[1]]):
            assert not grade(case,"agent_graph",truth,wrong)["proof"]
        assert not grade(case,"chat",truth,[])["proof"]
        truth[2]["stamp"]=None
        assert grade(case,"chat",truth,[])["all"]
        truth[1]["scope"]="full-sweep"
        score=grade(case,"chat",truth,[])
        assert score["history"]==7 and not score["update"] and not score["all"]


def main():
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument("raw",type=Path)
    parser.add_argument("out",type=Path)
    args=parser.parse_args()
    verify_grader()
    runs=read_rows(args.raw/"runs.jsonl")
    hosted={r["id"]:r for r in read_rows(args.raw/"hosted.jsonl")}
    assert {(r["lane"],r["group"],r["index"]) for r in runs}=={(l,g,i) for l in LANES for g in GROUPS for i in range(3)}
    assert len(runs)==len(hosted)==36 and {r["id"] for r in runs}==set(hosted)
    samples=[score_row(r,hosted[r["id"]]) for r in runs]
    steps=[s for r in samples for s in r["steps"]]
    assert len({s["id"] for s in steps})==len(steps)
    ids=[s["providerId"] for s in steps if s.get("providerId")]
    assert len(set(ids))==len(ids),"duplicate provider response identifier"
    report=make_report(samples)
    (args.out/"样本.json").write_text(json.dumps(samples,ensure_ascii=False,indent=2)+"\n",encoding="utf-8")
    extra=args.out/"盲查样本.json"
    if extra.exists():
        report+=holdout_overview(samples,json.loads(extra.read_text(encoding="utf-8")))
    (args.out/"测评结果.md").write_text(report,encoding="utf-8")


if __name__=="__main__":
    main()
