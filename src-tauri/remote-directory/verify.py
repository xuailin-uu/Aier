"""Black-box test of the exact bundled directory reader on Linux x86-64."""

import gzip
import os
import stat
import struct
import subprocess
import tempfile
from pathlib import Path


def request(path, file=False):
    raw = str(path).encode()
    return struct.pack(">I", len(raw) | (int(file) << 31)) + raw


def verify():
    bundle = Path(__file__).with_name("reader-linux-x86_64.gz")
    with tempfile.TemporaryDirectory() as temp:
        reader = Path(temp) / "reader"
        reader.write_bytes(gzip.decompress(bundle.read_bytes()))
        reader.chmod(0o700)
        root = Path(temp) / "sample"
        root.mkdir()
        (root / "empty").mkdir()
        (root / "中文 ' $HOME").write_bytes(b"abc")
        (root / ".link").symlink_to("empty")
        cases = [root, root / "empty", root / "missing", str(root) + "/..", root]
        limit = 4 << 20
        large, pipe, empty = (Path(temp) / name for name in ("large", "pipe", "empty"))
        full = Path(temp) / "limit"
        full.write_bytes(b"x" * limit)
        large.write_bytes(b"x" * (limit + 1))
        os.mkfifo(pipe)
        empty.touch()
        reads = [
            (root / "中文 ' $HOME", b"\0abc"),
            (root / ".link", b"\x06"),
            (root, b"\x07"),
            (root / "missing", b"\x01"),
            (str(root) + "/..", b"\x04"),
            (full, b"\0" + b"x" * limit),
            (large, b"\x03"),
            (pipe, b"\x08"),
            (empty, b"\0"),
        ]
        requests = b"".join(map(request, cases))
        requests += b"".join(request(path, file=True) for path, _ in reads)
        result = subprocess.run(
            [reader],
            input=requests + request(root / "empty"),
            stdout=subprocess.PIPE,
            check=True,
            timeout=10,
        )
        assert result.stdout.startswith(b"AIDIR02\n")
        data = result.stdout[8:]
        frames = []
        while data:
            length = int.from_bytes(data[:4], "big")
            assert 0 < length <= len(data) - 4
            frames.append(data[4 : 4 + length])
            data = data[4 + length :]
        assert frames[len(cases):] == [data for _, data in reads] + [b"\0"]
        frames = frames[:len(cases)]
        assert frames[1:4] == [b"\0", b"\1", b"\4"]
        for frame in [frames[0], frames[-1]]:
            assert frame[0] == 0
            records = frame[1:]
            seen = set()
            while records:
                length = int.from_bytes(records[:4], "big")
                name = records[4 : 4 + length].decode()
                assert name not in seen and name in {"empty", "中文 ' $HOME", ".link"}
                seen.add(name)
                metadata = (root / name).lstat()
                actual = struct.unpack_from(">IIIQq", records, 4 + length)
                assert actual == (
                    metadata.st_mode, metadata.st_uid, metadata.st_gid,
                    metadata.st_size, int(metadata.st_mtime),
                )
                assert stat.S_ISLNK(actual[0]) == (name == ".link")
                records = records[32 + length :]
            assert len(seen) == 3
        print("PASS: bundled reader, UTF-8, symlink, metadata, empty, missing, traversal, file reads, 4MiB boundary, FIFO, reuse")


if __name__ == "__main__":
    verify()
