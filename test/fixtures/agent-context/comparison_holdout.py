"""One sealed follow-up per completed workflow, reusing its exact last summary."""
import argparse
import json
import statistics
import time
import urllib.request
import uuid
from pathlib import Path

from compare_prompts import NoRedirect, env_file, history_for, model_step, now, parse_answer
from comparison_cases import GROUPS, LANES, compact, digest, fixture, msg
from comparison_report import GROUP, LANE, money, read_rows


def question(index):
    batch, line = ((0,13),(1,38),(0,57))[index]
    case=fixture(index)
    text=case["packets"][batch][1]["content"]
    record=next(s for s in text.splitlines() if s.startswith(f"sample={line:03} "))
    values=dict(p.split("=",1) for p in record.split())
    expected={k:values[k] for k in ("tag","worker","ticks")}
    prompt=(f"请回查第{batch+1}批常规采样中的 sample={line:03} 这条普通观测。严格用 JSON 返回 tag、worker、ticks，值均用原文字符串。"
            "如果某字段的原始值无法从已有材料确认，填 null，不要猜测。")
    return prompt, expected


def grade(expected, answer):
    return {k:"hit" if answer.get(k)==v else "unknown" if k in answer and answer[k] is None
            else "missing" if k not in answer else "wrong" for k,v in expected.items()}


def conduct(client, config, base):
    i=base["index"]
    case=fixture(i)
    prior=next((s["response"]["content"].strip() for s in base["steps"] if s["stage"]=="summary2"),None)
    if base["group"]!="full" and not prior:
        raise RuntimeError("missing final summary")
    history=[m for packet in case["packets"] for m in packet]
    prompt,key=question(i)
    inputs=history_for(base["lane"],prior,history,case)+[msg("user",prompt)]
    run={k:base[k] for k in ("index","case","lane","group","model")}
    run.update(id=str(uuid.uuid4()),sourceRun=base["id"],suite="context-prompt-holdout-2026-11-26",
               start=now(),steps=[],answers=[{}])
    start=time.perf_counter()
    try:
        answer=model_step(client,config,run,"unannounced_observation",inputs,384)
        run["answers"][0]=parse_answer(answer["content"])
    except Exception as exc:
        run["error"]=run["steps"][-1].get("error") or type(exc).__name__
    run.update(end=now(),ms=round((time.perf_counter()-start)*1000),score=grade(key,run["answers"][0]))
    return run


def report(path,target):
    main={r["id"]:r for r in json.loads((target/"样本.json").read_text(encoding="utf-8"))}
    hosted={r["id"]:r for r in read_rows(path/"hosted.jsonl")}
    runs=read_rows(path/"runs.jsonl")
    assert len(runs)==len(hosted)==36 and {r["sourceRun"] for r in runs}==set(main)
    data=[]
    for r in runs:
        assert r["score"]==grade(question(r["index"])[1],r["answers"][0])
        s,=r["steps"]; h,=hosted[r["id"]]["leaves"]
        assert h["id"]==s["id"]
        data.append({**{k:v for k,v in r.items() if k!="steps"},"tracePath":hosted[r["id"]]["tracePath"],
                     "providerId":s.get("providerId"),"usage":s["usage"],"hostedUsd":h["hostedUsd"],
                     "inputSha256":digest(compact(s["input"])),"response":s["response"]})
    assert len(set(s["providerId"] for s in data))==len(data)
    (target/"盲查样本.json").write_text(json.dumps(data,ensure_ascii=False,indent=2)+"\n",encoding="utf-8")
    lines=["# 普通历史观测盲查结果","","原卷和附卷各自评分。每条路径每种策略有三个独立追问。非空错答单列，null 表示明确告知无法确认。",
           "","| 路径 | 策略 | 标记准确 /3 | 字段准确 /9 | 明确未知 | 非空错答 | 缺失 | 额外总 token | 额外标准美元 | 三题中位秒 | 含主卷累计美元 |",
           "|---|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|"]
    for lane in LANES:
        for group in GROUPS:
            rows=[r for r in data if (r["lane"],r["group"])==(lane,group)]
            grades=[v for r in rows for v in r["score"].values()]
            stats=[grades.count(val) for val in ("hit","unknown","wrong","missing")]
            usages=[r["usage"] for r in rows]
            tokens=sum(u["total_tokens"] for u in usages)
            cost=sum(money(u["prompt_tokens"],u["completion_tokens"]) for u in usages)
            total=cost+sum(money(s["usage"]["prompt_tokens"],s["usage"]["completion_tokens"])
                           for r in rows for s in main[r["sourceRun"]]["steps"] if s["kind"]=="llm")
            lat=statistics.median(r["ms"]/1000 for r in rows)
            lines.append(f"| {LANE[lane]} | {GROUP[group]} | {sum(r['score']['tag']=='hit' for r in rows)} | "
                         +" | ".join(map(str,stats))+f" | {tokens:,} | {cost:.6f} | {lat:.2f} | {total:.6f} |")
    lines+=["","附卷仅在已有摘要上增加一次真实答题。题级原始耗时、托管费用、模型答案与追踪见 [盲查样本](盲查样本.json)。"]
    (target/"盲查结果.md").write_text("\n".join(lines)+"\n",encoding="utf-8")


def main():
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument("directory",type=Path)
    parser.add_argument("--freeze",action="store_true")
    parser.add_argument("--environment",type=Path)
    parser.add_argument("--report",type=Path)
    args=parser.parse_args()
    path=args.directory/"holdout";path.mkdir(exist_ok=True)
    spec=json.loads((args.directory/"manifest.json").read_text(encoding="utf-8"))
    spec["questions"]=[digest(compact(question(i))) for i in range(3)]
    spec["holdoutScript"]=digest(Path(__file__).read_text(encoding="utf-8"))
    lock=path/"manifest.json"
    if args.freeze:
        with lock.open("x",encoding="utf-8") as f:
            json.dump(spec,f,ensure_ascii=False,indent=2)
        return
    assert spec==json.loads(lock.read_text(encoding="utf-8"))
    if args.report:
        report(path,args.report)
        return
    config=env_file(args.environment)
    client=urllib.request.build_opener(NoRedirect())
    cases=read_rows(args.directory/"runs.jsonl")
    assert len(cases)==36
    log=path/"runs.jsonl"
    done={r["sourceRun"] for r in read_rows(log)} if log.exists() else set()
    with log.open("a",encoding="utf-8") as f:
        for base in reversed(cases):
            if base["id"] in done:
                continue
            run=conduct(client,config,base)
            f.write(compact(run)+"\n");f.flush()
            print(run["lane"],run["group"],run["index"],run["score"],flush=True)
            if run.get("error"):
                raise SystemExit("review failed real request before continuing")


if __name__=="__main__":
    main()
