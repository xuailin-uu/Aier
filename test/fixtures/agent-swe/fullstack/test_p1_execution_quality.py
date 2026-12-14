import json
import os
from hashlib import sha256
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from tempfile import TemporaryDirectory
from threading import Thread
from unittest import TestCase, skipUnless
from unittest.mock import Mock

from evidence_gate import CheckFailed, EvidenceGate
from events import Journal
from invariant_cases import InvariantCase, check_family
from observed_shell import ObservedShell
from recovery import Recovery
from run import TaskFailure, run_agent
from source_reads import source_requests

class SourceProjectionTests(TestCase):
    def test_overlapping_segments_are_retained_and_modified_source_refreshes(self):
        with TemporaryDirectory() as tmp:
            path=Path(tmp)
            native=Mock()
            initial=[f"source line {i} with test data and no side effect" for i in range(1,81)]
            newer=initial.copy()
            newer[12]='modified source'
            def result(rows, first,last):
                digest=sha256("\n".join(rows).encode()).hexdigest()
                return 0,json.dumps([digest,len(rows),rows[first-1:last]]).encode()
            native.shell.side_effect=[result(initial,1,36),result(initial,12,46),result(newer,12,36)]
            adapter=ObservedShell(native,Journal(path),path/'results')
            _, first=adapter.shell("sed -n '1,36p' backend/app.go")
            _, repeated=adapter.shell("sed -n '12,46p' backend/app.go")
            _, changed=adapter.shell("bench-read-file backend/app.go 12 36")
            self.assertIn(b"Previously shown: bench-read-output 1",repeated)
            self.assertNotIn(b"source line 12",repeated)
            self.assertIn(b"source line 45",repeated)
            self.assertIn(b"modified source",changed)
            self.assertNotIn(b"Previously shown",changed)
            self.assertLess(len(repeated),len(first))
            self.assertIn(b"source line 12",adapter.shell("bench-read-output 1 0 1000")[1])
            self.assertEqual(native.shell.call_count,3)

    def test_native_mixed_shell_commands_do_not_acquire_read_only_authority(self):
        self.assertEqual(source_requests("sed -n '2,3p;6p' backend/a.go; sed -n '1,2p' backend/b.go"),
                         [('backend/a.go','2','3'),('backend/a.go','6','6'),('backend/b.go','1','2')])
        for text in ("sed -n '1p' x | tee y","sed -n '1p' $(echo x)","sed -n '1p' x; touch y",
                     "sed -n '1p;w captured' x","sed -n '1p' ../outside","sed -n '1p' /etc/passwd"):
            self.assertIsNone(source_requests(text),text)

class InvariantTests(TestCase):
    def test_family_keeps_each_neighbor_and_dependencies_detectable(self):
        gate=EvidenceGate()
        def violation():
            raise CheckFailed('duplicate write')
        check_family(gate,'replay',(
            InvariantCase('success',lambda:True),
            InvariantCase('duplicate',violation),
            InvariantCase('notify',lambda:True,('replay/duplicate',)),
            InvariantCase('retry-other',lambda:True),
        ))
        self.assertEqual(gate.summary()['counts'],{'passed':2,'failed':1,'blocked':1,'error':0})

    def test_duplicate_name_does_not_start_any_scenario(self):
        judge=Mock()
        with self.assertRaises(ValueError):
            check_family(EvidenceGate(),'family',(InvariantCase('same',judge),InvariantCase('same',judge)))
        judge.assert_not_called()

@skipUnless(os.environ.get("FULLSTACK_P1_RUNTIME"), "requires built WSL runtime")
class ToolOutcomeTests(TestCase):
    def run_fixture(self, trusted, native_status=False):
        runtime=Path(os.environ["FULLSTACK_P1_RUNTIME"])
        command="bench-read-file backend/app.go 1 20" if trusted else "append one record"
        with TemporaryDirectory() as tmp, Recovery.open(Path(tmp),"C00","typed-result") as ledger:
            root=Path(tmp)
            requests=[]
            class Provider(BaseHTTPRequestHandler):
                def do_POST(self):
                    requests.append(json.loads(self.rfile.read(int(self.headers["Content-Length"]))))
                    tool={"index":0,"id":"one","type":"function","function":{"name":"execute",
                          "arguments":json.dumps({"command":command})}}
                    delta={"role":"assistant","tool_calls":[tool]} if len(requests)==1 else {"role":"assistant","content":"handled"}
                    reason="tool_calls" if len(requests)==1 else "stop"
                    parts=[(delta,None,None),({},reason,{"prompt_tokens":12,"completion_tokens":3,"total_tokens":15})]
                    frames=[{"id":"fake","object":"chat.completion.chunk","model":"test","created":1,"choices":[
                              {"index":0,"delta":chunk,"finish_reason":end}],"usage":usage} for chunk,end,usage in parts]
                    self.send_response(200)
                    self.send_header("Content-Type","text/event-stream")
                    self.end_headers()
                    self.wfile.write(("".join("data: "+json.dumps(x)+"\n\n" for x in frames)+"data: [DONE]\n\n").encode())
                def log_message(self, format, *args): pass
            read=Mock()
            read.is_read_only.return_value=trusted
            if native_status:
                read.shell.return_value=(124,b"partial")
            else:
                read.shell.side_effect=TaskFailure("COMMAND_TIMEOUT","timeout")
            with ThreadingHTTPServer(("127.0.0.1",0),Provider) as server:
                thread=Thread(target=server.serve_forever)
                thread.start()
                config={"MODEL":"test","OPENAI_API_KEY":"fixture","OPENAI_BASE_URL":f"http://127.0.0.1:{server.server_port}/v1"}
                try:
                    if trusted:
                        run_agent(runtime,config,"test typed results",read,Journal(root),"C00",timeout=20,recovery=ledger,development=True)
                    else:
                        with self.assertRaises(TaskFailure):
                            run_agent(runtime,config,"test typed results",read,Journal(root),"C00",timeout=20,recovery=ledger,development=True)
                finally:
                    server.shutdown()
                    thread.join(5)
            read.shell.assert_called_once()
            tool=next(iter(ledger.state["tools"].values()))
            if trusted:
                self.assertFalse(ledger.pending_tools())
                self.assertEqual(len(requests),2)
                self.assertIn('"outcome": "deadline"',str(requests[-1]["messages"][-1]))
            else:
                self.assertTrue(ledger.pending_tools())
                self.assertEqual(len(requests),1)
                self.assertEqual(tool["uncertainty"]["effect"],"unknown")
                self.assertEqual(tool["uncertainty"]["outcome"],"timeout_or_signal_exit" if native_status else "deadline")
    def test_read_timeout_reaches_model_with_typed_receipt(self):
        self.run_fixture(True)

    def test_write_timeout_remains_in_flight_and_cannot_replay(self):
        self.run_fixture(False)

    def test_ambiguous_native_timeout_retains_partial_write_uncertainty(self):
        self.run_fixture(False,native_status=True)
