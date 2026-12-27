[CmdletBinding()]
param(
  [Parameter(Mandatory)][ValidatePattern('^[a-zA-Z0-9-]+$')][string]$Variant,
  [Parameter(Mandatory)][ValidateSet('routes','settings','smoke','tray','sleep','terminal','schedule','operation','ai','api','database','transaction','split','burst','idle','mixed','headless','retry','fallback','engine','documents','immediate','oldmenu','popup')][string]$Scenario,
  [Parameter(Mandatory)][ValidatePattern('^[a-zA-Z0-9-]+$')][string]$Series,
  [ValidateRange(1,100)][int]$Rounds = 1,
  [ValidatePattern('^[/a-zA-Z0-9-]+$')][string]$Target
)
$ErrorActionPreference = 'Stop'
$lab = $PSScriptRoot
if ($lab -notmatch '^D:\\DeveloperToolbox\\residency-[0-9]{8}-[0-9]{4}$' -or
    (Test-Path -LiteralPath (Join-Path $lab 'project\.git'))) {
  throw 'Use an isolated source export on D'
}
foreach ($dir in @($lab,(Join-Path $lab 'project'),(Join-Path $lab $Variant))) {
  $current = Get-Item -LiteralPath $dir
  if (-not $current.PSIsContainer -or ($current.Attributes -band [IO.FileAttributes]::ReparsePoint)) {
    throw 'Requires a real fixture directory'
  }
}
. (Join-Path $lab 'project\scripts\windows\build-environment.ps1')
Set-Location -LiteralPath $lab
foreach ($name in @('logs','evidence','isolated')) {
  $dir = [IO.Directory]::CreateDirectory((Join-Path $lab $name))
  if ($dir.Attributes -band [IO.FileAttributes]::ReparsePoint) {throw 'Unexpected redirected output'}
}
$launcher = Join-Path $lab 'isolated-desktop.exe'
$src = Join-Path $lab 'isolated-desktop.cs'
if (-not (Test-Path -LiteralPath $launcher)) {
  & "$env:WINDIR\Microsoft.NET\Framework64\v4.0.30319\csc.exe" /nologo /platform:x64 /out:isolated-desktop.exe isolated-desktop.cs
  if ($LASTEXITCODE -ne 0) {throw 'Unable to prepare the test desktop'}
}
if ((Get-Item -LiteralPath $launcher).LastWriteTimeUtc -lt (Get-Item -LiteralPath $src).LastWriteTimeUtc) {
  throw 'The isolated desktop launcher does not match this fixture'
}
$env:RESIDENCY_METER = (Get-Command pwsh.exe -CommandType Application | Select-Object -First 1).Source
$log = Join-Path $lab "logs\$Variant-$Scenario-$Series.log"
if (Test-Path -LiteralPath $log) {throw 'Refusing to overwrite a prior sample'}
foreach ($value in @($Variant,$Scenario,$Series,$Target)) {
  if ($value -and $value -notmatch '\A[/a-zA-Z0-9-]+\z') {throw 'Unexpected argument'}
}
& cmd.exe /d /c "call project\scripts\windows\build-environment.cmd && node.exe run.mjs --private-desktop $Variant $Scenario $Rounds $Series $Target" *> $log
$result=$LASTEXITCODE
Get-Content -LiteralPath $log -Tail 5
if ($result -ne 0) {throw "Test failure $result. Review the isolated record"}

