@echo off
setlocal EnableExtensions DisableDelayedExpansion
chcp 65001 >nul
call "%~dp0build-environment.cmd"
if errorlevel 1 exit /b 1
set "PROJECT_ROOT=\\wsl.localhost\Ubuntu-22.04\home\xuailin\projects\tools_dektop"
set "PATH=%USERPROFILE%\.cargo\bin;%PATH%"
echo Testing the production Windows MCP market service and DPAPI.
echo This does not restart or stop an existing desktop application.
cargo test --locked --no-default-features --features binding-export --manifest-path "%PROJECT_ROOT%\src-tauri\Cargo.toml" live_market_interface_matrix --lib -- --ignored --nocapture
exit /b %ERRORLEVEL%
