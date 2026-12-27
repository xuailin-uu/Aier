import unittest
from pathlib import Path
from tempfile import TemporaryDirectory

from collect import (gpu_benchmark, native_stages, port_benchmark, aggregate, compare, evaluate, stage_metric, summarize, task_timeline,
                     workload_assertions, MIB)


def proc(pid, lifetime, cpu, role="host"):
    return [pid, 0, role, 4 * MIB, MIB, 2 * MIB, 3, 4, cpu, 0, 0, lifetime, 0]


def frame(ms, *rows):
    return {"ms":ms, "stage":"hidden", "raw":rows}


def timing(ms):
    return {"ms":ms, "kind":"route", "path":"/api", "visible":True, "succeeded":True}


def run(label, problems=None):
    return {"label":label, "problems":problems or [], "timings":[timing(120)]}


class PerformanceGate(unittest.TestCase):
    def test_gpu_snapshot_time_and_icon_count_are_independent(self):
        with TemporaryDirectory() as folder:
            logs = Path(folder) / "logs"
            logs.mkdir()
            for i, (time_key, count_key) in enumerate([("icons", "icons"), ("snapshot_us", "app_icons")], 1):
                lines = [f"round=1 index={j} sysinfo=1 base=2 gpu_init=3 gpu=4 tcp=5 metrics=6 udp=7 "
                         f"{time_key}={1000*j} gpu_rows=0 processes=443 {count_key}=42 listeners=225"
                         for j in (1, 2)]
                (logs / f"gpu-serial-{i}.log").write_text("\n".join(lines), encoding="utf-8")
            records = gpu_benchmark(Path(folder))
            self.assertEqual(len(records), 2)
            for sample in records:
                self.assertEqual((sample["firstUs"], sample["secondUs"]), (1000, 2000))
                self.assertEqual(sample["data"][0]["app_icons"], 42)

    def test_native_stages_only_emit_performance_numbers(self):
        lines = [
            '2026-12-26T01:02:03.000Z  INFO app::performance: native startup stage stage="native_ready" duration_ms=52 process_elapsed_ms=77',
            '2026-12-26T01:02:03.000Z  INFO app::performance: initial port/process snapshot stage="port_process_startup_snapshot" task_id=internal duration_ms=200 succeeded=false',
            '2026-12-26T01:02:03.000Z  INFO app::performance: stage="other" duration_ms=123',
            'untrusted text stage="bindings" duration_ms=345',
        ]
        self.assertEqual(native_stages(lines), [
            {"stage":"native_ready", "duration_ms":52, "process_elapsed_ms":77},
            {"stage":"port_process_startup_snapshot", "duration_ms":200, "succeeded":False},
        ])

    def test_port_samples_require_matching_workload(self):
        from pathlib import Path
        from tempfile import TemporaryDirectory
        import json
        with TemporaryDirectory() as tmp:
            root = Path(tmp)
            (root/"logs").mkdir()
            f = root/"logs"/"port-process-synthetic10.json"
            old = dict(version="old", round=1, elapsed=35, cpu=4, bytes=793)
            new = dict(old, version="new", elapsed=10, extra="unpublished")
            for rows in [[old], [old, new, new], [old, dict(new, bytes=900)]]:
                f.write_text(json.dumps(rows))
                with self.assertRaises(ValueError):
                    port_benchmark(root)
            f.write_text(json.dumps([old,new]))
            self.assertEqual(port_benchmark(root), [old, dict(old, version="new", elapsed=10)])

    def test_cpu_matches_lifetimes_and_does_not_add_a_new_process_total(self):
        points = list(aggregate([
            frame(1, proc(2, 1, 5000), proc(3, 1, 60000, "webview")),
            frame(2, proc(2, 1, 25000), proc(3, 1, 80000, "webview")),
            frame(3, proc(2, 1, 35000), proc(3, 2, 110000, "webview")),
        ]))
        self.assertEqual(points[-1][-2:], [5, 3])
        self.assertEqual(points[-1][2:8], [8, 2, 4, 4, 2, 1])

    def test_short_first_hide_cannot_borrow_another_intervals_quiet_window(self):
        result = summarize({
            "checks":[], "errors":[], "exit":{"code":0},
            "actions":[{"stage":stage,"ms":at} for stage, at in
                       (("hide", 0), ("restore", 1000), ("hide", 2000), ("restore", 129000))],
            "rows":[frame(t, proc(1, 1, t)) for t in (30, 900, 2500, 125001, 126001, 127001)],
        })
        self.assertEqual(len(result["intervals"]), 2)
        self.assertIsNone(stage_metric(result, "quiet"))
        self.assertEqual(result["intervals"][1]["stableN"], 3)
        self.assertNotIn("quiet", result["edges"])

    def test_gate_keeps_failed_and_tolerance_samples(self):
        old = [timing(ms) for ms in (420, 430, 510)]
        for last, expected in ((500, "达到目标"), (1000, "容差内通过"), (1001, "超限")):
            actual = evaluate(old, [timing(ms) for ms in (420, 430, last)], 500)
            self.assertEqual(actual["status"], expected)
            self.assertEqual(actual["after"]["worst"], last)
        self.assertEqual(evaluate(old, [timing(120)] * 2, 500)["status"], "样本不足")
        self.assertEqual(evaluate(old, [timing(990)] * 3, 500)["status"], "回退超限")
        self.assertEqual(evaluate(old, [{**timing(10), "visible":False}] * 3, 500)["status"], "就绪失败")

    def test_failures_and_missing_routes_are_not_a_pass(self):
        runs = [run(f"old-{i}") for i in range(3)] + [run(f"new-{i}") for i in range(3)]
        runs[-1]["problems"] = [["exit", "unknown"]]
        config = {"resources":[], "timings":[{
            "title":"workspace", "before":["old-."], "after":["new-."],
            "kind":"route", "paths":["/api", "/overview"],
        }]}
        results, _ = compare(runs, config)
        self.assertEqual([v["status"] for v in results], ["同轮有异常", "样本不足"])

    def test_private_desktop_cannot_be_passed_off_as_foreground(self):
        runs = [dict(run(label + str(i)), desktop="private") for label in ("old", "new") for i in range(3)]
        config = {"resources":[], "timings":[{"title":"test", "before":["old."], "after":["new."], "kind":"route"}]}
        results, _ = compare(runs, config)
        self.assertEqual(results[0]["status"], "隔离参考 · 达到目标")
        runs[0]["desktop"] = "foreground"
        with self.assertRaises(ValueError):
            compare(runs, config)

    def test_no_message_or_payload_in_archived_test_receipts(self):
        info = workload_assertions([
            {"tag":"b5-completed", "localWrites":0, "title":"private", "reads":["private"]},
            {"tag":"file /source", "writes":4},
        ])
        self.assertEqual(info, [{"tag":"b5-completed", "localWrites":0}])
        status = task_timeline([
            {"at":1, "line":"MEASURE other private"},
            {"at":2, "line":'MEASURE status false false true 0 {"ai-chat":2}'},
        ])
        self.assertEqual(status, [{"at":2, "main":False, "visible":False, "sleeping":True,
                                   "windows":0, "tasks":{"ai-chat":2}}])
        with self.assertRaises(ValueError):
            task_timeline([{"at":1, "line":'MEASURE status true true false 1 {"x":"private"}'}])


if __name__ == "__main__":
    unittest.main()
