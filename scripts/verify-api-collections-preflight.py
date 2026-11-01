"""Offline Windows interpreter/uv preflight; writes no acceptance report files."""
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile


def main():
    if sys.platform != "win32":
        raise SystemExit("This check requires the Windows Python executable.")
    uv = shutil.which("uv.exe")
    if not uv:
        raise SystemExit("uv.exe was not found in the Windows PATH.")
    version = subprocess.run([uv, "--version"], capture_output=True, text=True,
                             timeout=3, check=True).stdout.strip()
    with tempfile.TemporaryDirectory(prefix="toolbox-collections-preflight-") as temporary:
        environment = Path(temporary) / "venv"
        result = subprocess.run(
            [uv, "--no-config", "--offline", "--no-python-downloads", "venv",
             "--python", sys.executable, str(environment)],
            capture_output=True, text=True, timeout=60, check=True,
            env={**os.environ, "UV_PYTHON_DOWNLOADS": "never"})
        assert result.returncode == 0
        probe = subprocess.run(
            [str(environment / "Scripts" / "python.exe"), "-I", "-c",
             "import json, ssl, sys; print(json.dumps({'isolated': sys.prefix != sys.base_prefix, 'version': sys.version.split()[0]}))"],
            capture_output=True, text=True, timeout=3, check=True)
        details = json.loads(probe.stdout)
        assert details["isolated"]
    assert not environment.exists()
    print(json.dumps({"passed": 3, "failed": 0, "python": sys.version.split()[0],
                      "uv": version, "venv": details, "temporaryDirectoryReleased": True}))


if __name__ == "__main__":
    main()
