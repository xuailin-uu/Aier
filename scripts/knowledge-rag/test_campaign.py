"""Isolation, concurrency and metric provenance checks. No model needed."""
from copy import deepcopy
import json
from pathlib import Path
import sqlite3
from tempfile import TemporaryDirectory
import unittest

from parallel import make_jobs, snapshot
from repeat_failures import jobs as retry_jobs
from publish import checkpoint, copy_complete, mirror
from progress import recent_rate
from prepare_parallel import ONNX, SERIAL, PARALLEL, prepare
from report import elapsed_wall, checked_repeats, independent_reviews, rate_probes, throughput
from retrieval_review import compare, signature
from wire_audit import inspect
from request_roles import reconcile
from spot_checks import apply_audit, binding, digest


def receipt():
    return dict(query="版本？", effective={"topK": 3,"rerank":False},
                libraries=[{"id":"test"}], elapsedMs=10,
                hits=[dict(knowledgeBaseId="test",documentId="d1",version="v1",
                           chunkIndex=2,text="甲",rank=1,citation=1)])


def row():
    return dict(job=dict(jobId="nonpdf.agent.Q000.B.1",path="agent",group="B",
                         questionId="Q000",knowledgeBaseIds=["test-key"],options={"topK":3,"rerank":False}),
                lane=1,concurrency=4,startedAtMs=1000,finishedAtMs=2000,
                metrics={"success":1}, result=dict(receipts=[receipt()]))


def payload():
    return dict(jobId="nonpdf.agent.Q000.B.1",lane=1,at=1.5,http=200,knowledgeTool=True,
                knowledgePrompt=True,evidence=["1"],sha256="body",bytes=512,elapsedMs=250)


class Audit(unittest.TestCase):
    def inspect(self, item, calls):
        return inspect(item, calls, dict(libraries={"test-key":"test","other-key":"other"}))

    def test_jobs_with_equal_timestamps_do_not_borrow_receipts(self):
        call=payload()
        other=dict(call,jobId="other",http=500)
        wrong_lane=dict(call,lane=0,knowledgeTool=False)
        wrong_time=dict(call,at=2.001)
        audit=self.inspect(row(),[call,other,wrong_lane,wrong_time])
        self.assertEqual((audit["requests"],audit["anomaly"],audit["httpBytes"]),(1,[],512))
        self.assertIn("noHttpRequest",self.inspect(row(),[other,wrong_lane,wrong_time])["anomaly"])

    def test_untagged_requests_cannot_fill_parallel_slots(self):
        call=payload()
        del call["lane"],call["jobId"]
        self.assertIn("noHttpRequest",self.inspect(row(),[call])["anomaly"])
        serial=row()
        del serial["lane"],serial["concurrency"]
        self.assertEqual(self.inspect(serial,[call,payload()])["requests"],1)

    def test_only_verified_auxiliary_requests_are_exempt(self):
        call=payload()
        call["usage"]=dict(prompt_tokens=11,completion_tokens=3)
        summary=dict(call,knowledgeTool=False,modelCalls=[],usage=dict(prompt_tokens=18,completion_tokens=7))
        raw=self.inspect(row(),[call,summary])
        usage=[dict(kind="agent",step=1,input=11,output=3,outcome="completed"),
               dict(kind="summary",step=2,input=18,output=7,outcome="completed")]
        result=reconcile(raw,usage)
        self.assertEqual((result["rawAnomaly"],result["anomaly"],result["summarySteps"]),(["toolRegistration"],[],[2]))
        self.assertEqual(raw["anomaly"],["toolRegistration"])
        for override in (dict(kind="agent"),dict(outcome="failed"),dict(step=3),dict(output=9),dict(input=21)):
            self.assertIn("toolRegistration",reconcile(raw,[usage[0],dict(usage[1],**override)])["anomaly"])
        self.assertIn("toolRegistration",reconcile(raw,None)["anomaly"])
        self.assertIn("toolRegistration",reconcile(self.inspect(row(),[summary,call]),usage)["anomaly"])
        leak=self.inspect(row(),[call,dict(summary,modelCalls=[{"name":"read"}])])
        self.assertIn("toolRegistration",reconcile(leak,usage)["anomaly"])

    def test_unselected_scope_must_not_leak_tools_or_evidence(self):
        item=row()
        item["job"]["group"]="A"
        issues=self.inspect(item,[payload()])["anomaly"]
        self.assertEqual(set(issues),{"unrequestedRetrieval","toolExposure","promptScope","unrequestedEvidence"})

    def test_cross_library_and_changed_options_are_both_errors(self):
        item=row()
        result=item["result"]["receipts"][0]
        result["hits"][0]["knowledgeBaseId"]="other"
        result["effective"]["rerank"]=True
        self.assertEqual(set(self.inspect(item,[payload()])["anomaly"]),{"configuration:rerank","crossLibrary"})

    def test_wall_clock_includes_failed_turn_without_double_counting_overlap(self):
        first=row()
        second=deepcopy(first)
        second.update(startedAtMs=1100,finishedAtMs=3000,metrics={"success":0},result={"code":"test.timeout"})
        group,=throughput([first,second],["nonpdf"],"agent")
        self.assertEqual((group["wallMs"],group["timeouts"],group["perMinute"],group["validPerMinute"]),
                         (2000,1,60,30))

    def test_utc_span_preserves_its_own_endpoints(self):
        self.assertEqual(elapsed_wall(dict(startedAtMs=1,finishedAtMs=360002,
                        result=dict(elapsedMs=345678))),360001)
        self.assertIsNone(elapsed_wall(dict(startedAtMs=10)))
        self.assertIsNone(elapsed_wall(dict(startedAtMs=10,finishedAtMs=9)))

    def test_active_throughput_uses_wall_time_and_only_finished_answers(self):
        active=[dict(started=200),dict(started=600)]
        events=[(50,100,1,False,False),(55,101,1,False,True),(201,900,0,True,True),
                (910,1000,1,False,False),(950,1001,1,False,False)]
        rate=recent_rate(events,active,1000)
        self.assertEqual((rate["total"],rate["valid"],rate["failed"],rate["late"]),(3,2,1,1))
        self.assertAlmostEqual(rate["perMinute"],2/15)
        self.assertEqual(recent_rate([],active,610)["seconds"],410)
        self.assertIsNone(recent_rate([],[],610))

    def test_delayed_answers_are_distinct_from_timeouts_and_keep_reference(self):
        fast=row()
        fast.update(referenceSeconds=360,observationSeconds=1800,concurrency=20)
        fast["result"]["elapsedMs"]=360_000
        slow=deepcopy(fast)
        slow["result"]["elapsedMs"]+=1
        failed=deepcopy(slow)
        failed["result"]["code"]="test.timeout"
        failed["metrics"]["success"]=0
        s,=throughput([fast,slow,failed],["nonpdf"],"agent",("nonpdf",20,3.5))
        self.assertEqual((s["overReference"],s["timeouts"],s["onTime"],s["valid"],s["wallMs"]),(2,1,1,2,2500))

    def test_retrieval_signature_ignores_cost_but_checks_versions_refs_and_order(self):
        ref=signature(receipt())
        self.assertEqual(ref,signature(dict(receipt(),elapsedMs=1200)))
        for key,value in (("citation",2),("version","v2"),("rank",2),("text","乙"),("rerankRank",3)):
            changed=receipt()
            changed["hits"][0][key]=value
            self.assertNotEqual(ref,signature(changed))
        actual=row()
        actual["result"]["receipts"].append(changed)
        samples=[dict(job=actual["job"],result=dict(receipt=receipt()))]
        self.assertEqual(compare(samples,[actual],"nonpdf")["same"],1)
        actual["result"]["receipts"].reverse()
        self.assertEqual(compare(samples,[actual],"nonpdf")["different"],[actual["job"]["jobId"]])


class Storage(unittest.TestCase):
    def setUp(self):
        temp=TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.base=Path(temp.name)

    def failed_runs(self):
        question=dict(questionId="Q000",requiresPdf=False,question="版本？",
                      evidence=[],knowledgeBaseIds=["test-key"])
        (self.base/"cases.jsonl").write_text(json.dumps(question)+"\n")
        return [dict(job=job,result=dict(status="completed",answer="答复"))
                for parts in ("BCD","AE") for job in make_jobs(self.base,"nonpdf",parts)]

    def test_diagnostic_uses_exact_full_jobs_with_distinct_identities(self):
        from association_check import selected_jobs
        records=self.failed_runs()
        for row in records:
            row["job"]["jobId"]=row["job"]["jobId"].replace("nonpdf","full")
        original=deepcopy(records)
        picks={"known":["Q000.B"],"control":["Q000.D"]}
        cases=selected_jobs(records,self.base,picks,4)
        self.assertEqual(records,original)
        self.assertEqual(list(cases),["check.agent.Q000.B.4","check.agent.Q000.D.4"])
        for key,(tag,job,label) in cases.items():
            self.assertEqual(dict(job,jobId=tag),next(r["job"] for r in records if r["job"]["jobId"]==tag))
            self.assertEqual(label,"known" if job["group"]=="B" else "control")
        for bad in (dict(picks,known=["Q000.D"]),dict(picks,control=["Q000.A"]),
                    dict(picks,known=["Q999.C"]),dict(picks,control=[])):
            with self.assertRaises(ValueError):
                selected_jobs(records,self.base,bad,4)
        with self.assertRaises(ValueError):
            selected_jobs(records,self.base,picks,3)
        with self.assertRaises(ValueError):
            selected_jobs(records[1:],self.base,picks,4)
        records[0]["job"]["options"]["topK"]=5
        with self.assertRaises(ValueError):
            selected_jobs(records,self.base,picks,4)

    def test_diagnostic_accepts_only_the_predeclared_runtime_difference(self):
        from association_check import validate_change
        expected=dict(dataset="set",host="host",runtime="original",profile={"topK":3})
        candidate=dict(expected,runtime="candidate")
        validate_change(expected,candidate,"candidate")
        for value in (expected,dict(candidate,runtime="other"),dict(candidate,host="changed"),
                      dict(candidate,profile={"topK":4})):
            with self.assertRaises(ValueError):
                validate_change(expected,value,"candidate")

    def test_repeat_only_technical_failures_without_rewriting_judgments(self):
        runs=self.failed_runs()
        runs[0]["result"]=dict(status="failed",code="test.timeout")
        runs[1]["result"]=dict(status="completed",answer="  ")
        runs[2]["result"]=dict(status="clarification",answer="请问哪个版本？")
        runs.append(dict(job=dict(runs[0]["job"],jobId="full.agent.Q000.B.1"),result={}))
        saved=deepcopy(runs)
        picked=retry_jobs(runs,self.base,"nonpdf",2)
        self.assertEqual(runs,saved)
        self.assertEqual(set(picked),{"check.agent.Q000.B.2","check.agent.Q000.C.2"})
        self.assertEqual(picked["check.agent.Q000.B.2"][2],"test.timeout")
        self.assertEqual(picked["check.agent.Q000.C.2"][2],"emptyAnswer")
        for key,(source,cfg,_) in picked.items():
            self.assertEqual(cfg,dict(next(r["job"] for r in saved if r["job"]["jobId"]==source),jobId=key))

    def test_retry_rejects_incomplete_duplicate_and_changed_cohorts(self):
        runs=self.failed_runs()
        changed=deepcopy(runs)
        changed[0]["job"]["options"]["topK"]=1
        for records in (runs[:-1],runs+[runs[1]],changed):
            with self.assertRaises(ValueError):
                retry_jobs(records,self.base,"nonpdf",2)
        with self.assertRaises(ValueError):
            retry_jobs(runs,self.base,"nonpdf",1)

    def test_exported_recovery_is_checked_against_its_raw_ledger(self):
        primary=self.failed_runs()[0]
        primary.update(metrics=dict(success=0),result=dict(code="test.timeout"))
        tag=primary["job"]["jobId"]
        key="check.agent.Q000.B.2"
        retry=dict(primary["job"],jobId=key)
        dst=self.base/"evidence/repeat-nonpdf-2"
        dst.mkdir(parents=True)
        meta=dict(phase="nonpdf",attempt=2)
        args=(self.base,["nonpdf"],{tag:primary},{"nonpdf":dict(model="frozen")})
        record=dict(id=tag,check=key,status="completed",output="v2",success=1,code=None,
                    reason="test.timeout",elapsedMs=400000,overReference=True)
        spec=dict(meta,settings=args[-1]["nonpdf"],targets={key:[tag,retry,"test.timeout"]})
        (dst/"retry-inputs.json").write_text(json.dumps(spec))
        result=dict(status="completed",answer="v2",elapsedMs=400000)
        (dst/"observations.jsonl").write_text(json.dumps(dict(job=retry,referenceSeconds=360,result=result)))
        out=dst/"outcomes.json"
        out.write_text(json.dumps(dict(meta,records=[record])))
        self.assertEqual(checked_repeats(*args),[dict(meta,records=[record])])
        for invalid in ([record,record],[dict(record,output="changed")],[dict(record,overReference=False)],[]):
            out.write_text(json.dumps(dict(meta,records=invalid)))
            with self.assertRaises(ValueError):
                checked_repeats(*args)

    def test_prepare_only_rebinds_the_isolated_fixture_and_locks_on_measurement(self):
        root=self.base
        with self.assertRaises(ValueError):
            prepare(root)
        (root/".isolated-rag").touch()
        (root/"ids.json").write_text(json.dumps(dict(embedding="v",rerank="r",chat="g")))
        db=root/"isolated-rag.sqlite"
        conn=sqlite3.connect(db)
        self.addCleanup(conn.close)
        with conn:
            conn.executescript("""
                CREATE TABLE ai_providers(id INTEGER,name TEXT,base_url TEXT);
                CREATE TABLE ai_models(id TEXT,provider_id INTEGER,model_id TEXT);
                INSERT INTO ai_models VALUES ('v',1,'bge-small-zh-v1.5'),('r',1,'bge-reranker-base'),('g',2,'qwen3-1.7b');
            """)
            conn.executemany("INSERT INTO ai_providers VALUES (?,?,?)",[
                (1,"隔离本地 ONNX",ONNX),(2,"隔离本地文本",SERIAL),(3,"unknown","test")])
        with self.assertRaises(ValueError):
            prepare(root)
        self.assertEqual(conn.execute("SELECT base_url FROM ai_providers WHERE id=2").fetchone()[0],SERIAL)
        with conn:
            conn.execute("DELETE FROM ai_providers WHERE id=3")
            conn.execute("UPDATE ai_models SET model_id='other' WHERE id='g'")
        with self.assertRaises(ValueError):
            prepare(root)
        with conn:
            conn.execute("UPDATE ai_models SET model_id='qwen3-1.7b' WHERE id='g'")
        prepare(root)
        prepare(root)
        self.assertEqual(conn.execute("SELECT base_url FROM ai_providers ORDER BY id").fetchall(),[(ONNX,),(PARALLEL,)])
        (root/"nonpdf-inputs.json").write_text("{}")
        prepare(root,verify=True)
        with self.assertRaises(ValueError):
            prepare(root)
        (root/"judge-protocol.json").write_text("{}")
        with self.assertRaises(ValueError):
            prepare(root,verify=True)

    def test_audit_binds_answer_and_source_and_cannot_flip_a_failure(self):
        entry=dict(id="nonpdf.agent.Q001.D.1",answerSHA=digest("文字"),answer="文字",status="completed",
                   refs={"1":dict(text="证据",doc="A")},m={"strictPass":1},flags=[])
        check=dict(id=entry["id"],finding="错引已核实",reason="编号来源不符",binding=binding(entry))
        data=self.base/"source-audit.jsonl"
        data.write_text(json.dumps(check)+"\n")
        entry["refs"]["1"]["text"]=0
        apply_audit(data,[entry],["证据"],["nonpdf"])
        self.assertEqual((entry["m"]["strictPass"],entry["m"]["afterAudit"]),(1,0))
        with self.assertRaises(ValueError):
            apply_audit(data,[entry],["更换证据"],["nonpdf"])
        with self.assertRaises(ValueError):
            apply_audit(data,[dict(entry,answerSHA=digest("另一条回答"))],["证据"],["nonpdf"])
        data.write_text(json.dumps(dict(check,finding="规则误扣"))+"\n")
        entry.update(flags=[],m={"strictPass":0})
        apply_audit(data,[entry],["证据"],["nonpdf"])
        self.assertEqual(entry["m"]["afterAudit"],0)

    def test_durable_checkpoint_contains_summaries_not_the_lane_database(self):
        snap=self.base/"snap"
        snap.mkdir()
        (snap/"request-roles.jsonl").write_text('{"usage":[]}\n')
        (snap/"isolated-rag.sqlite").write_text("private")
        (snap/"observations.jsonl").write_text('{"result":1}\n')
        checkpoint(snap,self.base,self.base)
        (snap/"request-roles.jsonl").write_text('{"usage":[1]}\n')
        checkpoint(snap,self.base,self.base)
        dest=self.base/"evidence/live"
        self.assertEqual((dest/"request-roles.jsonl").read_text(),'{"usage":[1]}\n')
        self.assertEqual((dest/"observations.jsonl").read_text(),'{"result":1}\n')
        self.assertFalse((dest/"isolated-rag.sqlite").exists())

    def test_only_complete_rows_mirrored_and_idempotent(self):
        src,stage,target=(self.base/name for name in ("input","partial","durable"))
        src.write_bytes(b'{"id":1}\n{"id":')
        copy_complete(src,stage)
        mirror(stage,target)
        mirror(stage,target)
        self.assertEqual(target.read_bytes(),b'{"id":1}\n')
        src.write_bytes(src.read_bytes()+b'2}\n')
        copy_complete(src,stage)
        mirror(stage,target)
        self.assertEqual(target.read_bytes(),src.read_bytes())
        src.write_bytes(b'{"id":0}\n')
        with self.assertRaises(ValueError):
            mirror(src,target)

    def test_refuse_foreign_snapshot_and_prevent_side_effects_on_source(self):
        lane=self.base/"worker"
        with self.assertRaises(ValueError):
            snapshot(self.base,lane)
        (self.base/".isolated-rag").touch()
        (self.base/"ids.json").write_text("{}")
        source=self.base/"isolated-rag.sqlite"
        with sqlite3.connect(source) as session:
            session.execute("CREATE TABLE ai_providers(base_url TEXT)")
            session.executemany("INSERT INTO ai_providers VALUES (?)",[
                ("http://127.0.0.1:18082/v1",),("http://127.0.0.1:18086/v1",)])
        session.close()
        snapshot(self.base,lane)
        with sqlite3.connect(lane/source.name) as client:
            client.execute("UPDATE ai_providers SET base_url='isolated'")
        client.close()
        with sqlite3.connect(source) as parent:
            self.assertEqual(parent.execute("SELECT COUNT(*) FROM ai_providers WHERE base_url='isolated'").fetchone()[0],0)
        parent.close()
        (lane/"ids.json").write_text('{"other":true}')
        with self.assertRaises(ValueError):
            snapshot(self.base,lane)

    def test_probe_warmups_and_partial_rows_are_excluded(self):
        record={"warm":False,"samples":[dict(full=1024,generated=32),dict(error="failure")]}
        (self.base/"rate-gen-shared.jsonl").write_text(
            json.dumps(dict(record,warm=True))+"\n"+json.dumps(record)+'\n{"incomplete":')
        probe,=rate_probes(self.base)
        self.assertEqual((probe["averageInput"],probe["outputTokens"]),(1024,32))

    def test_foreign_corpus_cannot_appear_as_complete(self):
        folder=self.base/"evidence/retrieval-nonpdf"
        folder.mkdir(parents=True)
        inputs=dict(profile={"k":3},dataset="source",host="same",questions=["Q001"])
        target=folder/"review.json"
        record=dict(inputs,phase="nonpdf",executed=3,planned=3)
        for mismatch in (dict(dataset="other"),dict(executed=2),dict(planned=6,executed=6)):
            target.write_text(json.dumps(dict(record,**mismatch)))
            with self.assertRaises(ValueError):
                independent_reviews(self.base,["nonpdf"],{"nonpdf":inputs})
        target.write_text(json.dumps(record))
        self.assertEqual(independent_reviews(self.base,["nonpdf"],{"nonpdf":inputs}),[record])


if __name__=="__main__":
    unittest.main()
