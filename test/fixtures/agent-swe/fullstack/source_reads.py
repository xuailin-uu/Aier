"""Compact repeat reads using an independently hashed snapshot of a source file."""

import json
import re
from shlex import quote, shlex

COMMAND = re.compile(r"bench-read-file ([A-Za-z0-9._/-]{1,180}) ([1-9][0-9]{0,5}) ([1-9][0-9]{0,5})")
SNAPSHOT = """
const fs = require('node:fs'), path = require('node:path'), crypto = require('node:crypto');
const [input, startText, endText] = process.argv.slice(1);
const start = Number(startText), end = Number(endText);
try {
  const root = fs.realpathSync('/testbed');
  const real = fs.realpathSync(path.resolve(root, input));
  if (!real.startsWith(root + path.sep) || !fs.statSync(real).isFile() || fs.statSync(real).size > 262144)
    throw new Error();
  const bytes = fs.readFileSync(real);
  if (bytes.includes(0)) throw new Error();
  const lines = bytes.toString('utf8').split('\\n');
  console.log(JSON.stringify([crypto.createHash('sha256').update(bytes).digest('hex'),
                             lines.length, lines.slice(start-1, end)]));
} catch { console.log('Cannot read project source at that path'); process.exit(2); }
"""


def relative_source_path(file):
    return not file.startswith(("/", "-")) and all(
        part not in {"", ".", "..", ".git", ".env", "node_modules", ".venv"} for part in file.split("/")
    )


def source_requests(command):
    explicit = COMMAND.fullmatch(command.strip())
    if explicit:
        return [explicit.groups()]
    # Only intercept complete, side-effect-free commands. Mixed shell scripts and pipelines
    # retain native semantics, even when they contain a recognizable source read.
    if not command.lstrip().startswith("sed ") or any(char in command for char in ("$", "`", "\r", "\n")):
        return None
    try:
        lexer = shlex(command, posix=True, punctuation_chars=";&|<>()")
        lexer.whitespace_split = True
        lexer.commenters = ""
        tokens = list(lexer)
    except ValueError:
        return None
    if not tokens or len(tokens) > 18:
        return None
    requests = []
    while tokens:
        if len(tokens) < 4 or tokens[:2] != ["sed", "-n"]:
            return None
        _, _, expression, path, *remaining = tokens
        for part in expression.split(";"):
            match = re.fullmatch(r"([1-9][0-9]{0,5})(?:,([1-9][0-9]{0,5}))?p", part)
            if not match:
                return None
            start, end = match.groups()
            end = end or start
            if (not COMMAND.fullmatch(f"bench-read-file {path} {start} {end}") or not relative_source_path(path)
                    or not int(start) <= int(end) <= int(start)+79):
                return None
            requests.append((path, start, end))
        if remaining and remaining[0] != ";":
            return None
        tokens = remaining[1:]
    return requests


class SourceReads:
    def __init__(self, sandbox, store):
        self.sandbox = sandbox
        self.store = store
        self.records = {}

    def read(self, file, first, last, timeout):
        start, end = int(first), int(last)
        if not relative_source_path(file) or not start <= end <= start + 79:
            return 2, b"Use a project-relative source path and at most 80 lines."
        command = "node -e " + quote(SNAPSHOT) + " -- " + " ".join(map(quote, (file, first, last)))
        status, data = self.sandbox.shell(command, timeout=timeout)
        if status:
            return status, data
        digest, total, lines = json.loads(data)
        key = (file, digest)
        if key not in self.records and len(self.records) >= 128:
            self.records.pop(next(iter(self.records)))
        index = self.records.setdefault(key, {})
        previous = {index[i] for i, line in enumerate(lines, start) if i in index}
        new = [(i, line) for i, line in enumerate(lines, start) if i not in index]
        heading = f"{file} v{digest[:12]} lines {start}–{end} of {total}"
        links = " ".join(f"bench-read-output {i} 0 1000" for i in sorted(previous))
        if not new:
            return 0, (heading + "\nPreviously shown: " + links).encode()
        formatted = "\n".join(f"{i}: {line}" for i, line in new)
        marker, visible = self.store(formatted)
        index.update({i: marker for i, _ in new})
        return 0, (heading + "\n" + (f"Previously shown: {links}\n" if links else "")).encode() + visible
