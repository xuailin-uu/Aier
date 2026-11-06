"""Stop only the inspected Codex executables; never stop WSL or generic shells."""
import argparse
import json
import os
from pathlib import Path
import select
import signal
import time


def allowed_executable(path):
    path = path.removesuffix(' (deleted)')
    return (Path(path).name in {'codex', 'codex-code-mode-host'}
            and any(part in path for part in (
                '/.codex/', '/.vscode-server/extensions/openai.chatgpt-',
                '/.vscode-server-insiders/extensions/openai.chatgpt-',
                '/@openai/codex/')))


def identity(pid):
    root = Path('/proc') / str(pid)
    # comm can contain spaces and parentheses; fields after its final ')' are stable.
    fields = (root / 'stat').read_text().rsplit(')', 1)[1].split()
    return {'pid': pid, 'start': fields[19], 'exe': os.readlink(root / 'exe')}


def inspect():
    targets = []
    for root in Path('/proc').iterdir():
        if not root.name.isdecimal():
            continue
        try:
            item = identity(int(root.name))
            if allowed_executable(item['exe']):
                targets.append(item)
        except (FileNotFoundError, ProcessLookupError):
            continue
        # Permission errors must reach the caller, rather than claiming nothing runs.
    return targets


def stop(targets, grace=8.0):
    handles, errors = [], []
    try:
        for item in targets:
            fd = None
            try:
                if not allowed_executable(item['exe']):
                    raise ValueError('Executable is outside the Codex allowlist')
                fd = os.pidfd_open(item['pid'])
                if select.select([fd], [], [], 0)[0]:
                    continue
                if identity(item['pid']) != item:
                    raise ValueError('Process identity changed; skipped')
                # pidfd pins the process: PID reuse can never redirect the signal.
                signal.pidfd_send_signal(fd, signal.SIGTERM)
                handles.append((item['pid'], fd))
                fd = None
            except (FileNotFoundError, ProcessLookupError):
                pass
            except (OSError, ValueError, KeyError) as ex:
                errors.append('PID %s: %s' % (item.get('pid', '?'), ex))
            finally:
                if fd is not None:
                    os.close(fd)
        deadline = time.monotonic() + grace
        while time.monotonic() < deadline:
            pending = [fd for _, fd in handles if not select.select([fd], [], [], 0)[0]]
            if not pending:
                break
            time.sleep(min(.1, max(0, deadline - time.monotonic())))
        forced = 0
        for pid, fd in handles:
            if not select.select([fd], [], [], 0)[0]:
                try:
                    signal.pidfd_send_signal(fd, signal.SIGKILL)
                    forced += 1
                except ProcessLookupError:
                    pass
                except OSError as ex:
                    errors.append('PID %s: %s' % (pid, ex))
        deadline = time.monotonic() + 3
        for pid, fd in handles:
            if not select.select([fd], [], [], max(0, deadline - time.monotonic()))[0]:
                errors.append('PID %s did not exit' % pid)
        return {'forced': forced, 'errors': errors, 'remaining': inspect()}
    finally:
        for _, fd in handles:
            os.close(fd)


if __name__ == '__main__':
    parser = argparse.ArgumentParser()
    parser.add_argument('--stop', action='store_true')
    args = parser.parse_args()
    try:
        result = stop(json.load(__import__('sys').stdin)) if args.stop else inspect()
        print(json.dumps(result))
    except Exception as ex:
        print(str(ex), file=__import__('sys').stderr)
        raise SystemExit(1)
