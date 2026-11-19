@echo off
setlocal EnableExtensions DisableDelayedExpansion
powershell.exe -NoProfile -ExecutionPolicy Bypass -File "%~dp0prepare-agent.ps1" -Mode "%~1"
exit /b %errorlevel%
