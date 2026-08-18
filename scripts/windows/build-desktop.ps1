$ErrorActionPreference = "Stop"

$projectRoot = "\\wsl.localhost\Ubuntu-22.04\home\xuailin\projects\tools_dektop"
$linuxProjectRoot = "/home/xuailin/projects/tools_dektop"
$cargoCommand = Join-Path $env:USERPROFILE ".cargo\bin\cargo.exe"
$cargoTarget = Join-Path $env:LOCALAPPDATA "DeveloperToolbox\cargo-target"
$desktopPath = [Environment]::GetFolderPath("Desktop")
$desktopExecutable = Join-Path $desktopPath "DeveloperToolbox.exe"

$env:PATH = "$env:USERPROFILE\.cargo\bin;$env:LOCALAPPDATA\pnpm\bin;$env:PATH"
$env:CARGO_TARGET_DIR = $cargoTarget

if (-not (Test-Path $cargoCommand)) {
  throw "Windows Cargo is missing. Run the Windows environment setup first."
}

Write-Host "Building the frontend in WSL..."
& "$env:SystemRoot\System32\wsl.exe" -d Ubuntu-22.04 --cd $linuxProjectRoot bash -lc "pnpm build"
if ($LASTEXITCODE -ne 0) {
  throw "Frontend build failed with code $LASTEXITCODE."
}

Write-Host "Building the Windows Tauri executable..."
$cargoBuildCommand = "pushd `"$projectRoot`" && `"$cargoCommand`" build --release --manifest-path src-tauri\Cargo.toml --locked"
& "$env:SystemRoot\System32\cmd.exe" /d /s /c $cargoBuildCommand
if ($LASTEXITCODE -ne 0) {
  throw "Tauri build failed with code $LASTEXITCODE."
}

$builtExecutable = Join-Path $cargoTarget "release\tools-desktop.exe"
if (-not (Test-Path $builtExecutable)) {
  throw "Expected executable was not found at $builtExecutable."
}

Copy-Item -Path $builtExecutable -Destination $desktopExecutable -Force
Write-Host "Updated desktop executable: $desktopExecutable"
