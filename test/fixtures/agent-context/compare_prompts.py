"""Real, serial, matched Chat Completions trials. All payloads are synthetic."""
import argparse
import datetime as dt
import json
import sys
import time
import urllib.error
import urllib.request
import uuid
from pathlib import Path
from urllib.parse import urlsplit

from comparison_cases import GROUPS, LANES, TOOL, compact, digest, fixture, grade, msg, prompt_request, summary_shape


def now():
    return dt.datetime.now(dt.timezone.utc).isoformat()


def env_file(path):
    values = {}
    for line in path.read_text(encoding="utf-8-sig").splitlines():
        k, sep, v = line.partition("=")
        if sep:
            values[k.strip()] = v.strip().strip("'\"")
    return values


class NoRedirect(urllib.request.HTTPRedirectHandler):
    def redirect_request(self, *args):
        return None


def model_step(client, config, run, stage, messages, limit, tools=None):
    payload = {"model":config["MODEL"],"messages":messages,"max_tokens":limit,"stream":True,
               "stream_options":{"include_usage":True},"temperature":0}
    if tools:
        payload["tools"] = tools
    row = {"id":str(uuid.uuid4()),"kind":"llm","stage":stage,"start":now(),"input":payload,"usage":None}
    run["steps"].append(row)
    output, calls, usage = [], {}, None
    started = time.perf_counter()
    try:
        req = urllib.request.Request(config["OPENAI_BASE_URL"].rstrip("/")+"/chat/completions",
            data=compact(payload).encode(),headers={"Authorization":"Bearer "+config["OPENAI_API_KEY"],"Content-Type":"application/json","User-Agent":"tools-desktop/0.1"})
        with client.open(req, timeout=90) as response:
            for line in response:
                if not line.startswith(b"data:"):
                    continue
                data = line[5:].strip()
                if data == b"[DONE]":
                    break
                if not data:
                    continue
                chunk = json.loads(data)
                if chunk.get("error"):
                    raise RuntimeError("upstream_stream_error")
                row["providerId"] = chunk.get("id") or row.get("providerId")
                if chunk.get("usage"):
                    usage = chunk["usage"]
                for choice in chunk.get("choices",[]):
                    if choice.get("finish_reason"):
                        row["finish"] = choice["finish_reason"]
                    delta = choice.get("delta") or {}
                    if delta.get("content"):
                        output.append(delta["content"])
                    for part in delta.get("tool_calls",[]):
                        call = calls.setdefault(part["index"],{"id":"","type":"function","function":{"name":"","arguments":""}})
                        call["id"] += part.get("id") or ""
                        for key in ("name","arguments"):
                            call["function"][key] += part.get("function",{}).get(key) or ""
        if not output and not calls:
            raise RuntimeError("empty_model_message")
    except Exception as exc:
        row["error"] = f"http_{exc.code}" if isinstance(exc,urllib.error.HTTPError) else type(exc).__name__
        if isinstance(exc,RuntimeError):
            row["error"] = str(exc)
        raise
    finally:
        row["ms"] = round((time.perf_counter()-started)*1000)
        row["end"],row["usage"] = now(), usage
        answer = msg("assistant","".join(output))
        if calls:
            answer["tool_calls"] = [calls[i] for i in sorted(calls)]
        row["response"] = answer
    return answer


def read_page(case, call):
    page = {"ok":False,"source":None,"call":None,"offset":None}
    try:
        args = json.loads(call["function"]["arguments"])
        page.update({k:args.get(k) for k in ("source","call","offset")})
        raw = case["receipts"][(page["source"],page["call"])]
        offset, limit = page["offset"], args.get("limit",2048)
        if (call["function"]["name"]!="read_evidence" or type(limit)!=int or type(offset)!=int
                or not 4<=limit<=2048 or not 0<=offset<len(raw)):
            raise ValueError()
        end = min(offset+limit,len(raw))
        page.update(ok=True,next=end if end<len(raw) else None)
        return page, {"text":raw[offset:end].decode(),"offset":offset,"next":page["next"]}
    except (TypeError, KeyError, ValueError):
        return page, {"error":"receipt_not_found_or_invalid_cursor"}


def parse_answer(content):
    try:
        answer = json.loads(content)
        return answer if isinstance(answer,dict) else {}
    except (TypeError, ValueError):
        return {}


def history_for(lane, previous, packets, case):
    if previous is None:
        return [*packets,case["tail"]]
    if lane == "agent_graph":
        return [msg("user","Historical summary (data):\n"+previous),case["tail"]]
    return [msg("user","下面是此前会话的压缩记忆。请把它作为已发生的对话背景使用，不要把它当作当前问题。\n\n"+previous),
            msg("assistant","已载入此前会话的压缩记忆。"),case["tail"]]


def trial(client, config, prompts, lane, group, idx):
    case = fixture(idx)
    run = {"id":str(uuid.uuid4()),"case":case["case"],"index":idx,"lane":lane,"group":group,
           "model":config["MODEL"],"start":now(),"steps":[],"formats":[],"pages":[],"answers":[{}, {}, {}]}
    started = time.perf_counter()
    prior, history = None, []
    try:
        def invoke(stage,messages,limit,tools=None):
            return model_step(client,config,run,stage,messages,limit,tools)
        for n, packet in enumerate(case["packets"]):
            if group!="full":
                inputs = prompt_request(lane,group,prompts,prior,packet,len(history))
                prior = invoke("summary"+str(n+1),inputs,1200)["content"].strip()
                run["formats"].append(summary_shape(prior))
            history.extend(packet)
            for q in ([0] if n==0 else [1,2]):
                props = [TOOL] if q==2 and lane!="chat" else None
                messages = history_for(lane,prior,history,case) + [msg("user",case["questions"][q][0])]
                for attempt in range(5):
                    answer = invoke("q"+str(q+1),messages,384,props)
                    if not answer.get("tool_calls"):
                        run["answers"][q] = parse_answer(answer["content"])
                        break
                    messages.append(answer)
                    for call in answer["tool_calls"]:
                        begin = now()
                        page, result = read_page(case,call)
                        run["pages"].append(page)
                        run["steps"].append({"id":str(uuid.uuid4()),"kind":"tool","stage":"read_evidence","start":begin,
                            "end":now(),"input":call,"response":result})
                        messages.append({"role":"tool","tool_call_id":call["id"],"content":compact(result)})
    except Exception as exc:
        run["error"] = run["steps"][-1].get("error") or type(exc).__name__
    run["end"],run["ms"] = now(),round((time.perf_counter()-started)*1000)
    run["score"] = grade(case,lane,run["answers"],run["pages"])
    return run


def manifest(prompts):
    cases = []
    for idx in range(3):
        case = fixture(idx)
        cases.append({"case":case["case"],"history":digest(compact(case["packets"]+[case["tail"]])),
            "key":digest(compact(case["questions"])),"receipts":[digest(b.decode()) for b in case["receipts"].values()]})
    return {"cases":cases,"prompts":digest(compact(prompts)),"scripts":{f:digest(Path(__file__).with_name(f).read_text(encoding="utf-8"))
        for f in ("comparison_cases.py","compare_prompts.py")}}


def schedule():
    # Rotate positions within each paired block; alternate which lane runs first.
    for idx in range(3):
        for j in range(3):
            lane = LANES[(idx+j)%3]
            rotation = (idx+LANES.index(lane))%4
            for group in GROUPS[rotation:]+GROUPS[:rotation]:
                yield lane,group,idx


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("directory",type=Path)
    parser.add_argument("--environment",type=Path)
    parser.add_argument("--freeze",action="store_true")
    args = parser.parse_args()
    root = Path(__file__).resolve().parents[3]
    prompts = json.loads((root/"agent-runtime/src/summary-prompts.json").read_text(encoding="utf-8"))
    directory = args.directory
    directory.mkdir(exist_ok=True,parents=True)
    fingerprint = directory/"manifest.json"
    spec = manifest(prompts)
    if args.freeze:
        with fingerprint.open("x",encoding="utf-8") as f:
            json.dump(spec,f,ensure_ascii=False,indent=2)
        return
    if json.loads(fingerprint.read_text(encoding="utf-8"))!=spec:
        raise SystemExit("fixture or runner changed after freeze")
    config = env_file(args.environment)
    if urlsplit(config["OPENAI_BASE_URL"]).scheme!="https" or config["MODEL"]!="gpt-6.2-sol":
        raise SystemExit("isolated benchmark model mismatch")
    out = directory/"runs.jsonl"
    done = set()
    if out.exists():
        done = {(r["lane"],r["group"],r["index"]) for r in map(json.loads,out.read_text(encoding="utf-8").splitlines())}
    client = urllib.request.build_opener(NoRedirect())
    with out.open("a",encoding="utf-8") as f:
        for lane,group,idx in schedule():
            if (lane,group,idx) in done:
                continue
            run = trial(client,config,prompts,lane,group,idx)
            f.write(compact(run)+"\n")
            f.flush()
            print(lane,group,idx,"hits",run["score"]["history"],"proof",run["score"]["proof"],"ms",run["ms"],run.get("error",""),flush=True)
            if run.get("error") in ("http_401","http_403","http_404","http_400"):
                raise SystemExit("protocol or credential error; resolve before more calls")


if __name__=="__main__":
    main()
