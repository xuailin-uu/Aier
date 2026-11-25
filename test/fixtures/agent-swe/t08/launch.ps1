param(
    [Parameter(Mandatory)][string]$Build,
    [Parameter(Mandatory)][string]$CaseDir,
    [Parameter(Mandatory)][string]$Binary,
    [Parameter(Mandatory)][string]$IsolatedEnvironment,
    [Parameter(Mandatory)][string]$PythonDeps,
    [switch]$Resume
)
$ErrorActionPreference = 'Stop'
. (Join-Path $Build 'scripts/windows/build-environment.ps1')
Set-Location $Build
foreach ($line in [IO.File]::ReadLines($IsolatedEnvironment)) {
    if ($line -match '^\s*(OPENAI_BASE_URL|OPENAI_API_KEY|MODEL|TRACE_TO_LANGSMITH|LANGSMITH_CODEX_API_KEY|LANGSMITH_CODEX_PROJECT|LANGSMITH_CODEX_ENDPOINT|LANGSMITH_CODEX_WORKSPACE_ID)\s*=\s*(.*)$') {
        [Environment]::SetEnvironmentVariable($Matches[1], $Matches[2].Trim().Trim('"').Trim("'"), 'Process')
    }
}
$env:TOOLBOX_SWE_TEST_KIND = 'isolated-live'
$env:TOOLS_DESKTOP_LANGSMITH_TEST_KIND = 'live-test'
$env:TOOLBOX_T08_CASE_DIR = $CaseDir
$env:TOOLBOX_T08_PYTHON_DEPS = $PythonDeps
$env:TEMP = Join-Path $CaseDir 'scratch'
$env:TMP = $env:TEMP
[void][IO.Directory]::CreateDirectory($env:TEMP)
if ($Resume) { $env:TOOLBOX_T08_RESUME = '1' }
& $Binary --exact modules::ai::chat::agent_tests::swe::real_project::live_t08_project_case --ignored --test-threads=1
exit $LASTEXITCODE
