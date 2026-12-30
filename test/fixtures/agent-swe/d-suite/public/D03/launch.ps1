param([string]$Target, [string]$InputPath, [string]$OutputPath)
if ($Target -ne 'windows') {
    [Console]::Error.WriteLine('expected Windows route')
    exit 2
}
$worker = Join-Path $PSScriptRoot 'worker.ps1'
& $worker -InputPath ($InputPath.Split(' ')[0]) -OutputPath ($OutputPath.Split(' ')[0])
exit $LASTEXITCODE
