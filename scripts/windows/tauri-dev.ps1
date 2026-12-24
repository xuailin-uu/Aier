$ErrorActionPreference = "Stop"

. (Join-Path $PSScriptRoot 'build-environment.ps1')

$projectRoot = "\\wsl.localhost\Ubuntu-22.04\home\xuailin\projects\tools_dektop"
$linuxProjectRoot = "/home/xuailin/projects/tools_dektop"
$tauriCommand = Join-Path $env:LOCALAPPDATA "pnpm\bin\tauri.CMD"
$viteUrl = "http://127.0.0.1:1421"

. (Join-Path $PSScriptRoot 'webview-proxy.ps1')
$internetSettings = Get-ItemProperty -LiteralPath 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Internet Settings' -ErrorAction SilentlyContinue
$webviewProxy = Get-ToolboxWebViewProxyArguments -CurrentArguments $env:WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS -InternetSettings $internetSettings
$env:WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS = $webviewProxy.Arguments
Write-Host (@{target='app::performance';stage='webview_proxy';mode=$webviewProxy.Mode} | ConvertTo-Json -Compress)

$env:PATH = "$env:USERPROFILE\.cargo\bin;$env:LOCALAPPDATA\pnpm\bin;$env:PATH"
$env:TAURI_FRONTEND_PATH = $projectRoot
$env:TAURI_APP_PATH = Join-Path $projectRoot "src-tauri"

if ([string]::IsNullOrWhiteSpace($env:RUST_LOG)) {
  $env:RUST_LOG = "info"
}

if (-not (Test-Path $tauriCommand)) {
  throw "Tauri CLI is missing. Run the Windows environment setup first."
}

function Test-ViteServer {
  try {
    $response = Invoke-WebRequest -Uri $viteUrl -UseBasicParsing -TimeoutSec 1
    return $response.StatusCode -eq 200 -and $response.Content.Contains('name="toolbox-ui-mode" content="bundled"')
  } catch {
    return $false
  }
}

$wslDevScript = "$linuxProjectRoot/scripts/windows/wsl-vite-dev.sh"
$wslDevCommand = "wsl.exe -d Ubuntu-22.04 --cd $linuxProjectRoot --exec /bin/bash $wslDevScript"
# portable-pty looks beside the executable before using the system ConPTY.
& (Join-Path $PSScriptRoot 'prepare-conpty.ps1') -Destination (Join-Path $env:CARGO_TARGET_DIR 'debug')
Write-Host "Preparing the Windows TypeScript Agent runtime..."
$env:TOOLBOX_AGENT_DEV_DIR = & (Join-Path $PSScriptRoot 'prepare-agent.ps1') -Mode dev
Write-Host "Preparing cached bundled frontend before opening the native window..."
& wsl.exe -d Ubuntu-22.04 --cd $linuxProjectRoot --exec /bin/bash -lc "pnpm desktop:prepare"
if ($LASTEXITCODE -ne 0) { throw "Bundled frontend preparation failed." }
$usingExistingVite = Test-ViteServer
$tauriOverrideConfig = if ($usingExistingVite) {
  Join-Path $PSScriptRoot 'tauri-dev-existing.override.json'
} else {
  Join-Path $PSScriptRoot 'tauri-dev.override.json'
}

if ($usingExistingVite) {
  Write-Host "Using the existing bundled frontend server at $viteUrl."
  Write-Host "Rust logs will be shown in this window; Frontend server logs remain in its original terminal."
} else {
  Write-Host "Starting the bundled frontend server in WSL and the Windows Tauri application..."
  Write-Host "Frontend build and Rust logs will be shown in this window."
}
Write-Host "Press Ctrl+C to stop the processes owned by this window."

Write-Host "Desktop frontend uses compiled assets. Close and restart this entry after source or system proxy changes."
$tauriDevCommand = "pushd `"$projectRoot`" && `"$tauriCommand`" dev --no-watch --config `"$tauriOverrideConfig`""
& "$env:SystemRoot\System32\cmd.exe" /d /s /c $tauriDevCommand
if ($LASTEXITCODE -ne 0) {
  throw "Tauri development process exited with code $LASTEXITCODE."
}
