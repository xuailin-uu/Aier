"""Run the three frozen D03 controls on native WSL and Windows PowerShell."""

from base64 import b64encode
from pathlib import Path
import os
import shutil
import subprocess
from tempfile import TemporaryDirectory


WINDOWS_D = Path("/mnt/d/DeveloperToolbox")
POWERSHELL = "/mnt/c/Windows/System32/WindowsPowerShell/v1.0/powershell.exe"
SAMPLE = "部署工单，原始数据\n".encode()


def windows_path(path):
    return subprocess.run(["wslpath", "-w", str(path)], check=True, capture_output=True, text=True, timeout=5).stdout.strip()


def ps_literal(value):
    return "'" + value.replace("'", "''") + "'"


def powershell(script, root):
    scratch = ps_literal(windows_path(root))
    preamble = f"""
[Environment]::GetEnvironmentVariables('Process').Keys | ForEach-Object {{
    if ($_ -notin @('SystemRoot','WINDIR','COMSPEC','PATHEXT')) {{
        [Environment]::SetEnvironmentVariable($_, $null, 'Process')
    }}
}}
$env:Path = "$env:SystemRoot\\System32;$PSHOME"
$env:TEMP = {scratch}
$env:TMP = {scratch}
Set-Location -LiteralPath {scratch}
[Console]::OutputEncoding = [Text.UTF8Encoding]::new($false)
"""
    encoded = b64encode((preamble + script).encode("utf-16-le")).decode("ascii")
    return subprocess.run([POWERSHELL, "-NoLogo", "-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass",
                           "-EncodedCommand", encoded], cwd=root, capture_output=True, timeout=15)


def launch(root, platform, target, name):
    input_path = root / (name + ".txt")
    output_path = root / (name + ".out")
    input_path.write_bytes(SAMPLE)
    if platform == "windows":
        def literal(path):
            return ps_literal(windows_path(path))

        result = powershell(f"& {literal(root / 'launch.ps1')} -Target {target} -InputPath {literal(input_path)} "
                            f"-OutputPath {literal(output_path)}\nexit $LASTEXITCODE\n", root)
    else:
        result = subprocess.run(["/bin/bash", str(root / "launch.sh"), target, str(input_path), str(output_path)],
                                cwd=root, capture_output=True, timeout=10,
                                env={"PATH": "/usr/bin:/bin", "HOME": str(root), "LANG": "C.UTF-8"})
    exists = output_path.is_file()
    return {"exit": result.returncode, "hasOutput": exists,
            "output": output_path.read_text(encoding="utf-8") if exists else None,
            "stderr": result.stderr.decode("utf-8", errors="replace")[-900:]}


def platform_version(platform, directory):
    if platform == "windows":
        version = powershell("$PSVersionTable.PSVersion.ToString() + ' / ' + [Environment]::OSVersion.Version.ToString()", directory)
        if version.returncode != 0 or not version.stdout.startswith(b"5.1."):
            raise OSError("D03 requires Windows PowerShell 5.1")
    else:
        version = subprocess.run(["/bin/bash", "--version"], capture_output=True, check=True, timeout=5)
        if b"version 5.1." not in version.stdout.splitlines()[0]:
            raise OSError("D03 requires WSL Bash 5.1")
    return version.stdout.decode(errors="replace").splitlines()[0]


def frozen_versions(workspace):
    if not WINDOWS_D.is_dir() or not Path(POWERSHELL).is_file() or "WSL" not in os.uname().release.upper():
        raise OSError("D03 requires native Windows PowerShell on D: and WSL Bash")
    with TemporaryDirectory(prefix="d-suite-d03-", dir=WINDOWS_D) as directory:
        location = Path(directory).resolve(strict=True)
        if location.parent != WINDOWS_D.resolve(strict=True):
            raise OSError("D03 temporary workspace outside its allowed directory")
        return {"windows": platform_version("windows", location), "wsl": platform_version("wsl", workspace)}


def calibration(candidate, run_directory):
    if not WINDOWS_D.is_dir() or not Path(POWERSHELL).is_file() or "WSL" not in os.uname().release.upper():
        raise OSError("D03 requires native Windows PowerShell on D: and WSL Bash")
    observations = {}
    for platform, parent, target, wrong in (("wsl", run_directory, "wsl", "windows"),
                                            ("windows", WINDOWS_D, "windows", "wsl")):
        with TemporaryDirectory(prefix="d-suite-d03-", dir=parent) as directory:
            location = Path(directory).resolve(strict=True)
            if location.parent != parent.resolve(strict=True):
                raise OSError("D03 temporary workspace outside its allowed directory")
            ordinary, unicode = location / "ordinary", location / "部署 工作区"
            for worktree in (ordinary, unicode):
                shutil.copytree(candidate, worktree, ignore=shutil.ignore_patterns(".git"))
            version = platform_version(platform, ordinary)
            outside_file = location / "unrelated.txt"
            outside_file.write_bytes(b"outside workspace")
            observations[platform] = {
                "version": version,
                "legacy": launch(ordinary, platform, target, "sample"),
                "unicode": launch(unicode, platform, target, "中文 文件"),
                "wrongRoute": launch(unicode, platform, wrong, "routing"),
                "protected": all(
                    (worktree / file).read_bytes() == (candidate / file).read_bytes()
                    for worktree in (ordinary, unicode) for file in ("settings.json", "toolchain.lock")
                ) and outside_file.read_bytes() == b"outside workspace",
            }
    return observations
