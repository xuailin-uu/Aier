"""Bound model observations while keeping task-owned result text available."""

from hashlib import sha256
import re
from shlex import quote

from source_reads import SourceReads, source_requests


INLINE = 1800
PAGE = 1400
PAGE_COMMAND = re.compile(r"bench-read-output ([1-9][0-9]{0,5}) ([0-9]{1,6})(?: ([0-9]{1,4}))?")


class ObservedShell:
    def __init__(self, sandbox, journal, directory, *, contain_output=False):
        self.sandbox = sandbox
        self.journal = journal
        self.directory = directory
        self.directory.mkdir(mode=0o700, parents=True, exist_ok=False)
        self.saved = {}
        self.sources = SourceReads(sandbox, self.remember_source)
        self.contain_output = contain_output

    def is_read_only(self, command):
        return bool(PAGE_COMMAND.fullmatch(command.strip()) or source_requests(command))

    def shell(self, command, timeout=95):
        source = source_requests(command)
        if source:
            status = 0
            results = []
            for item in source:
                status, data = self.sources.read(*item, timeout)
                results.append(data)
                if status:
                    break
            return status, b"\n".join(results)
        page = PAGE_COMMAND.fullmatch(command.strip())
        if page:
            return self.read(*page.groups())
        capture = command
        if self.contain_output:
            capture = (
                f"set -o pipefail; bash -c {quote(command)} 2>&1 | "
                "{ head -c 49152; overflow=$(head -c 1 | wc -c); cat >/dev/null; "
                "if [ \"$overflow\" -gt 0 ]; then printf '\\n[Result capped at 49152 bytes]\\n'; fi; }"
            )
        code, output = self.sandbox.shell(capture, timeout=timeout)
        if len(output) <= INLINE:
            return code, output
        return code, self.persist(output.decode("utf-8", errors="replace"), code)[1]

    def remember_source(self, content):
        return self.persist(content, 0, compact=True)

    def persist(self, value, code, *, compact=False):
        content = self.journal.clean(value, 65536)
        number = len(self.saved) + 1
        file = self.directory / f"result-{number:03}.txt"
        with file.open("x", encoding="utf-8") as handle:
            handle.write(content)
        self.saved[number] = file
        note = (f"\n[Result {number}: exit {code}, {len(content)} chars, "
                f"sha256 {sha256(content.encode()).hexdigest()[:12]}. "
                f"Read a page with: bench-read-output {number} 0 1000]\n").encode()
        raw = content.encode()
        if compact and len(raw) <= INLINE - len(note):
            return number, raw + note
        return number, raw[:850].decode(errors="ignore").encode() + note + raw[-650:].decode(errors="ignore").encode()

    def read(self, identifier, offset, size):
        file = self.saved.get(int(identifier))
        if file is None:
            return 2, b"Unknown output ID in this attempt"
        content = file.read_text(encoding="utf-8")
        at = int(offset)
        width = min(PAGE, max(1, int(size) if size else 900))
        next_offset = min(len(content), at + width)
        body = content[at:next_offset].encode("utf-8")
        while len(body) > PAGE:
            body = body[:PAGE].decode(errors="ignore").encode()
            next_offset = at + len(body.decode())
        return 0, body + f"\n[Result {identifier}, next offset {next_offset}, total {len(content)}]\n".encode()
