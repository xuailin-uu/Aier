@echo off
setlocal EnableExtensions DisableDelayedExpansion
call "%~dp0build-environment.cmd"
if errorlevel 1 exit /b 1
pushd "%~dp0..\.."
if errorlevel 1 exit /b 1
if /I not "%CD:~0,3%"=="D:\" (
  echo Windows Agent builds require a checkout on D:.
  popd
  exit /b 1
)

rem Keep the Windows interpreter separate from an existing WSL virtual environment.
set "UV_PROJECT_ENVIRONMENT=%CD%\agent-runtime\.venv-windows"
uv sync --project agent-runtime --locked --group build
if errorlevel 1 goto failed
if /I "%~1"=="setup" goto done

rem onedir runs in one process; onefile's extraction child would violate the job budget.
uv run --project agent-runtime --locked --group build python -m PyInstaller --noconfirm --onedir --name tools-desktop-agent --distpath src-tauri\binaries --workpath "%CARGO_TARGET_DIR%\agent-runtime" --specpath "%CARGO_TARGET_DIR%\agent-runtime" --collect-all deepagents --collect-all tzdata --recursive-copy-metadata deepagents --recursive-copy-metadata langchain-openai --recursive-copy-metadata langchain-anthropic agent-runtime\runtime.py
if errorlevel 1 goto failed

:done
popd
exit /b 0

:failed
set "AGENT_BUILD_EXIT=%ERRORLEVEL%"
popd
exit /b %AGENT_BUILD_EXIT%
