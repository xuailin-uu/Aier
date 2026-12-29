"""Use isolated host usage rows to tell tool-enabled Agent calls from summaries."""
from collections import defaultdict
from contextlib import closing
import sqlite3


def usage_index(storage, observations, phases):
    # One read-only query per isolated lane, joining the persisted assistant
    # message to its own task. Never infer a summary from the missing tools.
    owners=defaultdict(dict)
    for obs in observations:
        job=obs["job"]
        phase=job["jobId"].split(".")[0]
        mid=obs["result"].get("messageId")
        if phase not in phases or job["path"]!="agent" or not mid:
            continue
        folder=storage
        if "lane" in obs:
            if phase not in ("nonpdf","full","check") or type(obs["lane"]) is not int or obs["lane"]<0:
                raise ValueError("Unknown message owner")
            folder=storage/("parallel-"+phase)/("lane-"+str(obs["lane"]))
        if mid in owners[folder]:
            raise ValueError("One reply cannot be counted as multiple questions")
        owners[folder][mid]=job["jobId"]
    roles=defaultdict(list)
    if not (storage/".isolated-rag").is_file():
        return {}
    for folder,messages in owners.items():
        if not (folder/".isolated-rag").is_file():
            continue
        db=folder/"isolated-rag.sqlite"
        if not db.is_file():
            continue
        if not db.resolve().is_relative_to(storage.resolve()):
            raise ValueError("Database is outside isolated benchmark storage")
        with closing(sqlite3.connect(db.resolve().as_uri()+"?mode=ro",uri=True)) as conn:
            rows=conn.execute("""
                SELECT r.assistant_id, u.step, u.is_summary, u.outcome, u.input_tokens, u.output_tokens
                FROM ai_agent_runs r JOIN ai_agent_model_usage u ON r.task_id=u.task_id
                JOIN ai_chat_messages m ON m.id=r.assistant_id AND m.agent_task_id=r.task_id
                ORDER BY r.assistant_id,u.step""")
            for mid,step,summary,outcome,input_size,output_size in rows:
                if mid in messages:
                    roles[messages[mid]].append(dict(step=step,kind="summary" if summary else "agent",
                                                     outcome=outcome,input=input_size,output=output_size))
    return dict(roles)


def reconcile(raw, usage):
    """Reclassify only corroborated summary calls, retaining the original flag."""
    calls=raw["requestsDetail"]
    if not usage or len(calls)!=len(usage):
        return raw
    summaries=[]
    for index,(step,request) in enumerate(zip(usage,calls),1):
        tokens=request.get("usage") or {}
        if (step["step"]!=index or step["outcome"] not in ("completed","failed") or step["kind"] not in ("summary","agent")
                or step["input"] is None or step["output"] is None
                or tokens.get("prompt_tokens")!=step["input"]
                or tokens.get("completion_tokens")!=step["output"]):
            return raw
        if step["kind"]=="summary":
            summaries.append(index)
    record=dict(raw,hostSteps=usage,summarySteps=summaries)
    missing=[i for i,c in enumerate(calls,1) if not c["knowledgeTool"]]
    if ("toolRegistration" in raw["anomaly"] and summaries and missing==summaries and 1 not in missing
            and all(usage[i-1]["outcome"]=="completed" and not calls[i-1].get("modelCalls") and calls[i-1]["http"]==200 for i in missing)):
        record.update(rawAnomaly=raw["anomaly"],anomaly=[a for a in raw["anomaly"] if a!="toolRegistration"])
    return record
