@echo off
set "TOOLBOX_BUILD_ROOT="
for /f "delims=" %%E in ('powershell.exe -NoProfile -ExecutionPolicy Bypass -File "%~dp0build-environment.ps1" -PrintCmd') do %%E
if not defined TOOLBOX_BUILD_ROOT exit /b 1
exit /b 0
