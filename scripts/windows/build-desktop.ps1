$ErrorActionPreference = "Stop"

. (Join-Path $PSScriptRoot 'build-environment.ps1')

$projectRoot = (Resolve-Path (Join-Path $PSScriptRoot "..\..")).Path
if ($projectRoot.StartsWith("\\")) {
  throw "Release builds require a checkout on the Windows filesystem and Windows pnpm dependencies."
}
if ([IO.Path]::GetPathRoot($projectRoot) -ine 'D:\') {
  throw 'Windows release builds require a checkout on D:; C: build outputs are prohibited.'
}
$cargoCommand = Join-Path $env:USERPROFILE ".cargo\bin\cargo.exe"
. (Join-Path $PSScriptRoot 'agent-toolchain.ps1')
$toolchain = Get-AgentToolchain ((Get-Content (Join-Path $projectRoot '.node-version') -Raw).Trim())
$pnpmCommand = Join-Path $toolchain 'pnpm.cmd'
$cargoTarget = $env:CARGO_TARGET_DIR
$releasePath = Join-Path $env:TOOLBOX_BUILD_ROOT 'release'
$desktopExecutable = Join-Path $releasePath 'DeveloperToolbox.exe'

$env:PATH = "$toolchain;$env:USERPROFILE\.cargo\bin;$env:LOCALAPPDATA\pnpm\bin;$env:PATH"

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

New-Item -ItemType Directory -Path $releasePath -Force | Out-Null
Copy-Item -Path $builtExecutable -Destination $desktopExecutable -Force
$agentRuntime = Join-Path $projectRoot "src-tauri\binaries\tools-desktop-agent-ts"
if (-not (Test-Path (Join-Path $agentRuntime "runtime.mjs"))) {
  throw "The bundled Agent runtime was not produced."
}
$desktopAgentRuntime = Join-Path $releasePath "tools-desktop-agent-ts"
New-Item -ItemType Directory -Path $desktopAgentRuntime -Force | Out-Null
Copy-Item -Path (Join-Path $agentRuntime "*") -Destination $desktopAgentRuntime -Recurse -Force
Write-Host "Updated release executable: $desktopExecutable"
