@echo off
setlocal EnableExtensions DisableDelayedExpansion

chcp 65001 >nul
title Developer Toolbox Development

set "PROJECT_ROOT=\\wsl.localhost\Ubuntu-22.04\home\xuailin\projects\tools_dektop"
set "LINUX_PROJECT_ROOT=/home/xuailin/projects/tools_dektop"
set "TAURI_COMMAND=%LOCALAPPDATA%\pnpm\bin\tauri.CMD"
set "TAURI_OVERRIDE_CONFIG=%PROJECT_ROOT%\scripts\windows\tauri-dev.override.json"
set "CARGO_TARGET_DIR=%LOCALAPPDATA%\DeveloperToolbox\cargo-target"
set "TAURI_FRONTEND_PATH=%PROJECT_ROOT%"
set "TAURI_APP_PATH=%PROJECT_ROOT%\src-tauri"
set "PATH=%USERPROFILE%\.cargo\bin;%LOCALAPPDATA%\pnpm\bin;%PATH%"

if not defined RUST_LOG set "RUST_LOG=info"

echo Preparing Developer Toolbox development environment...
fltmc >nul 2>&1
if errorlevel 1 (
  echo ERROR: Administrator permission is required.
  echo Start this file from an Administrator Command Prompt.
  exit /b 5
)
echo Administrator permission confirmed.

if not exist "%PROJECT_ROOT%\package.json" (
  echo ERROR: Project root was not found: %PROJECT_ROOT%
  exit /b 2
)

if not exist "%TAURI_COMMAND%" (
  echo ERROR: Tauri CLI was not found: %TAURI_COMMAND%
  echo Run the Windows environment setup before starting development.
  exit /b 2
)

if not exist "%TAURI_OVERRIDE_CONFIG%" (
  echo ERROR: Tauri development override was not found: %TAURI_OVERRIDE_CONFIG%
  exit /b 2
)

set "USING_EXISTING_VITE=0"
echo Preparing locked Agent dependencies with WSL uv...
wsl.exe -d Ubuntu-22.04 --cd "%LINUX_PROJECT_ROOT%" --exec /bin/bash -lc "uv sync --project agent-runtime --locked"
if errorlevel 1 (
  echo ERROR: WSL Agent dependency setup failed. Check uv in Ubuntu-22.04.
  exit /b 2
)

where curl.exe >nul 2>&1
if not errorlevel 1 (
  curl.exe --silent --fail --max-time 1 http://127.0.0.1:1420/ >nul 2>&1
  if not errorlevel 1 set "USING_EXISTING_VITE=1"
)

if "%USING_EXISTING_VITE%"=="1" (
  echo Using the existing Vite development server at http://127.0.0.1:1420.
  echo Rust logs will be shown in this window; Vite logs remain in its original terminal.
) else (
  echo Starting the Vite development server in WSL and the Windows Tauri application...
  echo Vite and Rust logs will be shown in this window.
)
echo Press Ctrl+C to stop the processes owned by this window.
echo Backend auto-rebuild is disabled (--no-watch). After Rust changes, close the app,
echo stop this development session, and run DeveloperToolbox-Dev.cmd again.

if "%USING_EXISTING_VITE%"=="1" (
  call "%TAURI_COMMAND%" dev --no-watch
) else (
  call "%TAURI_COMMAND%" dev --no-watch --config "%TAURI_OVERRIDE_CONFIG%"
)
set "DEV_EXIT_CODE=%ERRORLEVEL%"

if not "%DEV_EXIT_CODE%"=="0" (
  echo Development environment exited with code %DEV_EXIT_CODE%.
)

exit /b %DEV_EXIT_CODE%
