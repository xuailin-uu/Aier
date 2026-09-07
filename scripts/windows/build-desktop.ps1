$ErrorActionPreference = "Stop"

$projectRoot = (Resolve-Path (Join-Path $PSScriptRoot "..\..")).Path
if ($projectRoot.StartsWith("\\")) {
  throw "Release builds require a checkout on the Windows filesystem and Windows pnpm dependencies."
}
$cargoCommand = Join-Path $env:USERPROFILE ".cargo\bin\cargo.exe"
$pnpmCommand = (Get-Command pnpm.cmd -ErrorAction Stop).Source
$cargoTarget = Join-Path $env:LOCALAPPDATA "DeveloperToolbox\cargo-target"
$desktopPath = [Environment]::GetFolderPath("Desktop")
$desktopExecutable = Join-Path $desktopPath "DeveloperToolbox.exe"

$env:PATH = "$env:USERPROFILE\.cargo\bin;$env:LOCALAPPDATA\pnpm\bin;$env:PATH"
$env:CARGO_TARGET_DIR = $cargoTarget

if (-not (Test-Path $cargoCommand)) {
  throw "Windows Cargo is missing. Run the Windows environment setup first."
}

Push-Location $projectRoot
try {
  Write-Host "Installing locked frontend dependencies with Windows pnpm..."
  & "$env:SystemRoot\System32\cmd.exe" /d /s /c "call `"$pnpmCommand`" install --frozen-lockfile"
  if ($LASTEXITCODE -ne 0) { throw "Dependency installation failed with code $LASTEXITCODE." }
  Write-Host "Building the frontend, Agent runtime, and Windows Tauri executable..."
  & "$env:SystemRoot\System32\cmd.exe" /d /s /c "call `"$pnpmCommand`" tauri:build"
  if ($LASTEXITCODE -ne 0) { throw "Tauri build failed with code $LASTEXITCODE." }
} finally {
  Pop-Location
}

$builtExecutable = Join-Path $cargoTarget "release\tools-desktop.exe"
if (-not (Test-Path $builtExecutable)) {
  throw "Expected executable was not found at $builtExecutable."
}

Copy-Item -Path $builtExecutable -Destination $desktopExecutable -Force
$agentRuntime = Join-Path $projectRoot "src-tauri\binaries\tools-desktop-agent"
if (-not (Test-Path (Join-Path $agentRuntime "tools-desktop-agent.exe"))) {
  throw "The bundled Agent runtime was not produced."
}
$desktopAgentRuntime = Join-Path $desktopPath "tools-desktop-agent"
New-Item -ItemType Directory -Path $desktopAgentRuntime -Force | Out-Null
Copy-Item -Path (Join-Path $agentRuntime "*") -Destination $desktopAgentRuntime -Recurse -Force
Write-Host "Updated desktop executable: $desktopExecutable"
