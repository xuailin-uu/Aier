"""Run the real worker with one isolated GitHub transport mapped to a bare Git repository."""

import importlib.util
import json
from pathlib import Path
import subprocess
import sys


WORKER = Path(__file__).resolve().parents[3] / "src-tauri/src/modules/ai/project_git.py"
URL = "https://github.com/fixture/student-manager.git"


def main():
    remote = Path(sys.argv[1]).resolve(strict=True)
    if not remote.is_dir() or remote.name != "origin.git":
        raise ValueError("invalid bare fixture")

    sys.dont_write_bytecode = True
    spec = importlib.util.spec_from_file_location("project_git_worker", WORKER)
    worker = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(worker)
    run = worker.run
    worker.GH = "/usr/bin/false"

    def transport(argv, root, deadline, env=worker.ENV, page_offset=None):
        if Path(root).resolve().parent != remote.parent:
            raise worker.Rejected("path_unavailable")
        if argv[0] == worker.GH:
            if argv[1:] != ["api", "--hostname", "github.com", "user", "--jq", ".login"]:
                raise ValueError("unexpected GitHub CLI request")
            return 0, b"fixture\n", False
        if "protocol.https.allow=always" in argv:
            if "protocol.allow=never" not in argv or argv.count(URL) != 1:
                raise ValueError("unexpected GitHub target")
            argv = [str(remote) if part == URL else
                    "protocol.file.allow=always" if part == "protocol.https.allow=always" else part
                    for part in argv]
        return run(argv, root, deadline, env, page_offset)

    worker.run = transport
    try:
        reply = {"result": worker.main()}
    except worker.Rejected as error:
        reply = {"error": str(error)}
    except (OSError, ValueError, KeyError, subprocess.SubprocessError):
        reply = {"error": "git_failed"}
    print(json.dumps(reply, ensure_ascii=True))


if __name__ == "__main__":
    main()
