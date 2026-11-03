@echo off
setlocal EnableExtensions DisableDelayedExpansion
chcp 65001 >nul
title Developer Toolbox Development
powershell.exe -NoProfile -ExecutionPolicy Bypass -File "\\wsl.localhost\Ubuntu-22.04\home\xuailin\projects\tools_dektop\scripts\windows\tauri-dev.ps1"
exit /b %ERRORLEVEL%
