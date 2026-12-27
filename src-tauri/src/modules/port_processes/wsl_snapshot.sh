if [ -x /usr/bin/python3 ]; then
  /usr/bin/python3 -I -S -B - <<'PY_PROCESSES' || exit $?
import os
import sys

sanitize = bytes.maketrans(b'\0\036\037\r\n', b'     ')

def read(filename):
    try:
        with open(filename, 'rb') as file:
            return file.read()
    except OSError:
        return b''

for pid in sorted(os.listdir(b'/proc/')):
    if not pid.isdigit():
        continue
    path = b'/proc/' + pid + b'/'
    status = read(path + b'status')
    if not status:
        continue
    parent = next((s[5:].strip() for s in status.splitlines() if s.startswith(b'PPid:')), b'')
    fields = read(path + b'stat').rsplit(b') ', 1)[-1].split()
    start = fields[19] if len(fields) > 19 else b'0'
    try:
        cwd = os.readlink(path + b'cwd') + b'\n'
    except OSError:
        cwd = b''
    output = (b'P', pid, parent, start, read(path + b'comm'), read(path + b'cmdline'), cwd)
    sys.stdout.buffer.write(b'\037'.join(v.translate(sanitize) for v in output) + b'\036')
PY_PROCESSES
else
  for p in /proc/[0-9]*; do
    [ -r "$p/status" ] || continue
    pid=${p##*/}
    name=$(cat "$p/comm" 2>/dev/null | tr '\036\037\r\n' '    ')
    ppid=$(sed -n 's/^PPid:[[:space:]]*//p' "$p/status" 2>/dev/null)
    statline=$(cat "$p/stat" 2>/dev/null)
    rest=${statline##*) }
    start='0'; i=1
    for field in $rest; do
      if [ "$i" -eq 20 ]; then start=$field; break; fi
      i=$((i + 1))
    done
    cmd=$(tr '\000\036\037\r\n' '     ' < "$p/cmdline" 2>/dev/null)
    cwd=$(readlink "$p/cwd" 2>/dev/null | tr '\036\037\r\n' '    ')
    printf 'P\037%s\037%s\037%s\037%s\037%s\037%s\036' "$pid" "$ppid" "$start" "$name" "$cmd" "$cwd"
  done
fi
printf 'SOCKETS\036'
ss -H -lntup 2>/dev/null || true
