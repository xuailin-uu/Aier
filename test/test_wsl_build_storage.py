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

    def test_cross_target_lock_blocks_both_profiles_and_trim(self):
        with tempfile.TemporaryDirectory() as directory:
            target = Path(directory)
            native = target / 'debug'
            cross = target / 'x86_64-pc-windows-gnu/debug'
            for profile in (native, cross):
                profile.mkdir(parents=True)
                (profile / 'cache').write_bytes(b'x')
            lock_path = cross / '.cargo-build-lock'
            with patch.object(storage, 'TARGETS', (target,)), patch.object(storage, 'build_busy', return_value=False), patch.object(storage.subprocess, 'run') as run:
                with lock_path.open('a') as lock:
                    storage.fcntl.flock(lock, storage.fcntl.LOCK_EX)
                    self.assertEqual(storage.maintain(True)['status'], 'busy')
                    run.assert_not_called()
                self.assertEqual(storage.maintain(True)['removedBytes'], 2)
                self.assertTrue(lock_path.exists())
                self.assertEqual([c.args[0] for c in run.call_args_list], [['sync'], ['fstrim', '/']])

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
