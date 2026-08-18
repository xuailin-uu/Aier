$ErrorActionPreference = "Stop"

$projectRoot = "\\wsl.localhost\Ubuntu-22.04\home\xuailin\projects\tools_dektop"
$linuxProjectRoot = "/home/xuailin/projects/tools_dektop"
$tauriCommand = Join-Path $env:LOCALAPPDATA "pnpm\bin\tauri.CMD"
$cargoTarget = Join-Path $env:LOCALAPPDATA "DeveloperToolbox\cargo-target"
$viteUrl = "http://127.0.0.1:1420"

$env:PATH = "$env:USERPROFILE\.cargo\bin;$env:LOCALAPPDATA\pnpm\bin;$env:PATH"
$env:CARGO_TARGET_DIR = $cargoTarget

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

if (-not (Test-ViteServer)) {
  Write-Host "Starting the Vite development server in WSL..."
  Start-Process -FilePath "$env:SystemRoot\System32\wsl.exe" -ArgumentList @(
    "-d",
    "Ubuntu-22.04",
    "--cd",
    $linuxProjectRoot,
    "bash",
    "-lc",
    "pnpm dev"
  ) -WindowStyle Hidden | Out-Null

  $viteReady = $false
  for ($attempt = 0; $attempt -lt 80; $attempt++) {
    Start-Sleep -Milliseconds 250
    if (Test-ViteServer) {
      $viteReady = $true
      break
    }
  }

  if (-not $viteReady) {
    throw "Vite did not become available at $viteUrl."
  }
}

Write-Host "Starting the Windows Tauri development window..."
$tauriDevCommand = "pushd `"$projectRoot`" && `"$tauriCommand`" dev"
& "$env:SystemRoot\System32\cmd.exe" /d /s /c $tauriDevCommand
if ($LASTEXITCODE -ne 0) {
  throw "Tauri development process exited with code $LASTEXITCODE."
}
