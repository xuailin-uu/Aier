$ErrorActionPreference = "Stop"

$projectRoot = "\\wsl.localhost\Ubuntu-22.04\home\xuailin\projects\tools_dektop"
$linuxProjectRoot = "/home/xuailin/projects/tools_dektop"
$tauriCommand = Join-Path $env:LOCALAPPDATA "pnpm\bin\tauri.CMD"
$cargoTarget = Join-Path $env:LOCALAPPDATA "DeveloperToolbox\cargo-target"
$tauriOverrideConfig = Join-Path $env:TEMP "developer-toolbox-tauri-dev-$PID.json"
$viteUrl = "http://127.0.0.1:1420"

$env:PATH = "$env:USERPROFILE\.cargo\bin;$env:LOCALAPPDATA\pnpm\bin;$env:PATH"
$env:CARGO_TARGET_DIR = $cargoTarget

if ([string]::IsNullOrWhiteSpace($env:RUST_LOG)) {
  $env:RUST_LOG = "info"
}

if (-not (Test-Path $tauriCommand)) {
  throw "Tauri CLI is missing. Run the Windows environment setup first."
}

function Test-ViteServer {
  try {
    $response = Invoke-WebRequest -Uri $viteUrl -UseBasicParsing -TimeoutSec 1
    return $response.StatusCode -eq 200
  } catch {
    return $false
  }
}

$wslDevScript = "$linuxProjectRoot/scripts/windows/wsl-vite-dev.sh"
$wslDevCommand = "wsl.exe -d Ubuntu-22.04 --cd $linuxProjectRoot --exec /bin/bash $wslDevScript"
Write-Host "Preparing locked Agent dependencies with WSL uv..."
& wsl.exe -d Ubuntu-22.04 --cd $linuxProjectRoot --exec /bin/bash -lc "uv sync --project agent-runtime --locked"
if ($LASTEXITCODE -ne 0) { throw "WSL Agent dependency setup failed." }
$usingExistingVite = Test-ViteServer
if ($usingExistingVite) {
  $beforeDevCommand = @{
    script = "cmd.exe /d /c exit 0"
    wait = $true
  }
} else {
  $beforeDevCommand = @{
    script = $wslDevCommand
    wait = $false
  }
}

$tauriOverride = @{
  build = @{
    beforeDevCommand = $beforeDevCommand
  }
}

try {
  $tauriOverrideJson = $tauriOverride | ConvertTo-Json -Depth 4
  $utf8WithoutBom = New-Object System.Text.UTF8Encoding($false)
  [System.IO.File]::WriteAllText($tauriOverrideConfig, $tauriOverrideJson, $utf8WithoutBom)

  if ($usingExistingVite) {
    Write-Host "Using the existing Vite development server at $viteUrl."
    Write-Host "Rust logs will be shown in this window; Vite logs remain in its original terminal."
  } else {
    Write-Host "Starting the Vite development server in WSL and the Windows Tauri application..."
    Write-Host "Vite and Rust logs will be shown in this window."
  }
  Write-Host "Press Ctrl+C to stop the processes owned by this window."

  $tauriDevCommand = "pushd `"$projectRoot`" && `"$tauriCommand`" dev --config `"$tauriOverrideConfig`""
  & "$env:SystemRoot\System32\cmd.exe" /d /s /c $tauriDevCommand
  if ($LASTEXITCODE -ne 0) {
    throw "Tauri development process exited with code $LASTEXITCODE."
  }
}
finally {
  Remove-Item -LiteralPath $tauriOverrideConfig -Force -ErrorAction SilentlyContinue
}
