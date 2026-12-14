from pathlib import Path
import subprocess
from tempfile import TemporaryDirectory
from unittest import TestCase
from unittest.mock import Mock
from shlex import quote

from events import Journal
from observed_shell import INLINE, ObservedShell


class ObservedShellTests(TestCase):
    def test_same_checkout_reads_compile_logs_json_and_failure_tails_by_receipt(self):
        samples = [(0, "源码" * 1600), (1, "start\n" * 1500 + "required error"),
                   (0, '{"item":"' + "x" * 4000 + '"}'), (124, "timeout\n" * 500)]
        with TemporaryDirectory() as tmp:
            root = Path(tmp)
            sandbox = Mock()
            sandbox.shell.side_effect = [(code, text.encode()) for code, text in samples]
            adapter = ObservedShell(sandbox, Journal(root), root / "observations")
            for number, (expected, content) in enumerate(samples, 1):
                code, output = adapter.shell("a normal command")
                self.assertEqual(code, expected)
                self.assertLess(len(output), INLINE)
                self.assertIn(f"bench-read-output {number} 0 1000".encode(), output)
                position = len(content) - 30
                code, page = adapter.shell(f"bench-read-output {number} {position} 1000")
                self.assertEqual(code, 0)
                self.assertTrue(page.startswith(content[position:].encode()))
                self.assertEqual((root / "observations" / f"result-{number:03}.txt").read_text(), content)
            self.assertEqual(sandbox.shell.call_count, 4)

    def test_receipt_has_same_attempt_scope_and_redaction(self):
        with TemporaryDirectory() as tmp:
            root = Path(tmp)
            secret = "fixture-secret-marker"
            sandbox = Mock()
            sandbox.shell.return_value = (0, (secret + " x" * 2500).encode())
            first = ObservedShell(sandbox, Journal(root, secrets=(secret,)), root / "trial-a")
            second = ObservedShell(sandbox, Journal(root), root / "trial-b")
            _, preview = first.shell("a normal command")
            self.assertNotIn(secret.encode(), preview)
            self.assertNotIn(secret.encode(), first.shell("bench-read-output 1 0 1000")[1])
            self.assertEqual(second.shell("bench-read-output 1 0 1000")[0], 2)
            self.assertEqual(sandbox.shell.call_count, 1)


    def test_overflow_preserves_exit_status_and_never_replays_a_write(self):
        with TemporaryDirectory() as tmp:
            root = Path(tmp)
            marker = root / "side-effect"
            sandbox = Mock()

            def command_once(command, timeout):
                child = subprocess.run(["bash", "-c", command], cwd=root,
                                       stdout=subprocess.PIPE, stderr=subprocess.STDOUT, timeout=timeout)
                return child.returncode, child.stdout

            sandbox.shell.side_effect = command_once
            host = ObservedShell(sandbox, Journal(root), root / "attempt", contain_output=True)
            status, result = host.shell(
                f"printf 'once\n' >> {quote(str(marker))}; head -c 70000 /dev/zero | tr '\\000' x; exit 17"
            )
            self.assertEqual(status, 17)
            self.assertIn(b"Result capped at 49152 bytes", result)
            self.assertEqual(marker.read_text(), "once\n")
            self.assertEqual(sandbox.shell.call_count, 1)
