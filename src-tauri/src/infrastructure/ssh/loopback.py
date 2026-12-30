"""Loopback-only SSH peer for Rust integration tests. Requires AsyncSSH."""

import asyncio
import os
import sys

import asyncssh


class Fixture(asyncssh.SSHServer):
    def begin_auth(self, user):
        return False


class Files(asyncssh.SFTPServer):
    async def open(self, path, pflags, attrs):
        # Delay the SCP header acknowledgement past the first progress interval.
        if path.startswith((b"/no-list/", b"/no-cleanup/")):
            await asyncio.sleep(0.15)
        return super().open(path, pflags, attrs)

    async def scandir(self, path):
        if path.startswith(b"/no-list/"):
            raise asyncssh.SFTPPermissionDenied("Listing disabled")
        async for entry in super().scandir(path):
            yield entry

    def rmdir(self, path):
        if path.startswith(b"/no-cleanup/"):
            raise asyncssh.SFTPPermissionDenied("Removal disabled")
        return super().rmdir(path)


async def main():
    key = asyncssh.generate_private_key("ssh-ed25519")
    root = os.fsencode(sys.argv[1])
    server = await asyncssh.listen(
        "127.0.0.1",
        0,
        server_factory=Fixture,
        server_host_keys=[key],
        process_factory=lambda process: process.stdin.read(),
        sftp_factory=lambda channel: Files(channel, chroot=root),
        allow_scp=True,
    )
    print(server.get_port(), key.get_fingerprint(), flush=True)
    await server.wait_closed()


asyncio.run(main())
