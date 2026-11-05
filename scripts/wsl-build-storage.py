"""Fixed-scope Cargo cleanup. Invoked by the Windows maintenance owner only."""
import argparse
import fcntl
import json
import os
from pathlib import Path
import shutil
import stat
import subprocess

PROJECT = Path('/home/xuailin/projects/tools_dektop')
TARGETS = (PROJECT / 'target', PROJECT / 'src-tauri/target')


def build_busy(proc=Path('/proc')):
    for entry in proc.iterdir():
        if not entry.name.isdecimal():
            continue
        try:
            name = (entry / 'comm').read_text().strip()
            if name in {'cargo', 'rustc', 'rustdoc', 'clippy-driver'}:
                return True
            exe = os.readlink(entry / 'exe')
            if any(exe.startswith(str(target) + '/') for target in TARGETS):
                return True
        except FileNotFoundError:
            continue  # A process exited while being inspected.
        except PermissionError:
            return True
    return False


def development_active(proc=Path('/proc')):
    for entry in proc.iterdir():
        if not entry.name.isdecimal():
            continue
        try:
            name = (entry / 'comm').read_text().strip().lower()
            args = (entry / 'cmdline').read_bytes().split(b'\0')
            if 'codex' in name or any(b'codex' in Path(os.fsdecode(a)).name.lower().encode() for a in args[:3]):
                return True
        except FileNotFoundError:
            continue
        except PermissionError:
            return True
    return False


def assert_plain(path):
    for parent in (path, *path.parents):
        if parent.is_symlink():
            raise ValueError('Symlink refused: ' + str(parent))
    if path.exists():
        for directory, dirs, files in os.walk(path, followlinks=False):
            for name in (*dirs, *files):
                if stat.S_ISLNK(os.lstat(Path(directory) / name).st_mode):
                    raise ValueError('Symlink inside target refused')


def maintain(apply=False):
    if build_busy():
        return {'status': 'busy', 'removedBytes': 0}
    removed = 0
    for target in TARGETS:
        assert_plain(target)
        if not target.exists():
            continue
        # Cargo uses flock on Linux. Keep the original lock inode in place.
        lock_path = target / 'debug/.cargo-lock'
        if not lock_path.parent.exists():
            continue
        with lock_path.open('a') as lock:
            try:
                fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
            except BlockingIOError:
                return {'status': 'busy', 'removedBytes': removed}
            if build_busy():
                return {'status': 'busy', 'removedBytes': removed}
            # Only development/test artifacts; release and business data survive.
            for child in (target / 'debug').iterdir():
                if child.name == '.cargo-lock':
                    continue
                if child.is_dir():
                    size = sum(p.stat().st_size for p in child.rglob('*') if p.is_file())
                else:
                    size = child.stat().st_size
                if apply:
                    if child.is_dir():
                        shutil.rmtree(child)
                    else:
                        child.unlink()
                removed += size
    if apply:
        subprocess.run(['sync'], check=True, timeout=30)
        subprocess.run(['fstrim', '/'], check=True, timeout=120)
    return {'status': 'cleaned' if apply else 'preview', 'removedBytes': removed}


if __name__ == '__main__':
    parser = argparse.ArgumentParser()
    parser.add_argument('--apply', action='store_true')
    parser.add_argument('--status', action='store_true')
    args = parser.parse_args()
    if args.status:
        print(json.dumps({'codexActive': development_active(), 'buildBusy': build_busy()}))
    else:
        print(json.dumps(maintain(args.apply)))
