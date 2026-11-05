import importlib.util
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

SPEC = importlib.util.spec_from_file_location('storage', Path(__file__).parents[1] / 'scripts/wsl-build-storage.py')
storage = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(storage)


class WslStorageTests(unittest.TestCase):
    def test_codex_detection(self):
        with tempfile.TemporaryDirectory() as directory:
            proc = Path(directory)
            entry = proc / '1'
            entry.mkdir()
            (entry / 'comm').write_text('codex\n')
            (entry / 'cmdline').write_bytes(b'/usr/bin/codex\0')
            self.assertTrue(storage.development_active(proc))

    def test_no_developer_process(self):
        with tempfile.TemporaryDirectory() as directory:
            proc = Path(directory)
            entry = proc / '1'
            entry.mkdir()
            (entry / 'comm').write_text('systemd\n')
            (entry / 'cmdline').write_bytes(b'/sbin/init\0')
            self.assertFalse(storage.development_active(proc))

    def test_build_in_progress_prevents_deletion(self):
        with patch.object(storage, 'build_busy', return_value=True):
            self.assertEqual(storage.maintain(True), {'status': 'busy', 'removedBytes': 0})

    def test_symlink_rejected(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            (root / 'target').mkdir()
            (root / 'target/linked').symlink_to(root / 'outside')
            with self.assertRaises(ValueError):
                storage.assert_plain(root / 'target')

    def test_preview_and_scoped_cleanup_preserve_source_and_release(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            target = root / 'target'
            (target / 'debug/deps').mkdir(parents=True)
            (target / 'release').mkdir()
            (target / 'debug/deps/cache').write_bytes(b'cache')
            (target / 'release/app').write_bytes(b'app')
            (root / 'source.rs').write_text('source')
            with patch.object(storage, 'TARGETS', (target,)), patch.object(storage, 'build_busy', return_value=False), patch.object(storage.subprocess, 'run'):
                self.assertEqual(storage.maintain(False)['removedBytes'], 5)
                self.assertTrue((target / 'debug/deps/cache').exists())
                self.assertEqual(storage.maintain(True)['removedBytes'], 5)
                self.assertFalse((target / 'debug/deps').exists())
                self.assertTrue((target / 'debug/.cargo-lock').exists())
                self.assertTrue((target / 'release/app').exists())
                self.assertTrue((root / 'source.rs').exists())

    def test_cargo_lock_prevents_cleanup(self):
        with tempfile.TemporaryDirectory() as directory:
            target = Path(directory) / 'target'
            (target / 'debug').mkdir(parents=True)
            with (target / 'debug/.cargo-lock').open('a') as lock:
                storage.fcntl.flock(lock, storage.fcntl.LOCK_EX | storage.fcntl.LOCK_NB)
                with patch.object(storage, 'TARGETS', (target,)), patch.object(storage, 'build_busy', return_value=False):
                    self.assertEqual(storage.maintain(True)['status'], 'busy')


if __name__ == '__main__':
    unittest.main()
