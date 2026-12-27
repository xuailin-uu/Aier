$ErrorActionPreference = 'Stop'
$lab = $PSScriptRoot
if ($lab -notmatch '^D:\\DeveloperToolbox\\residency-[0-9]{8}-[0-9]{4}$') {throw 'Requires an exported fixture'}
$check = Join-Path $lab 'project'
. (Join-Path $check 'scripts\windows\build-environment.ps1')
Set-Location -LiteralPath $check
$d='D:\DeveloperToolbox\cargo-target\debug\deps'
$argsProbe = @('--edition=2024','-C','opt-level=0','-L',('dependency='+$d))
foreach ($dep in @('windows','tracing','serde','sysinfo','base64','specta')) {
 $lib=Get-ChildItem -LiteralPath $d -Filter "lib$dep-*.rlib"|Sort-Object Length -Descending|Select-Object -First 1
 if (-not $lib) {throw "Build the matching debug profile before the probe"}
 $argsProbe+=@('--extern',($dep+'='+$lib.FullName))
}
if (Test-Path -LiteralPath (Join-Path $lab 'ppports-both.exe')) {throw 'Use a new GPU fixture directory'}
$argsProbe+=@((Join-Path $lab 'port-stages.rs'),'-o',(Join-Path $lab 'ppports-both.exe'))
& rustc.exe @argsProbe *> (Join-Path $lab 'logs\ports-both-compile.log')
if ($LASTEXITCODE -ne 0){Get-Content -LiteralPath (Join-Path $lab 'logs\ports-both-compile.log') -TotalCount 19; exit $LASTEXITCODE}

$ErrorActionPreference='Stop'
$exe=Join-Path $lab 'ppports-both.exe'
if (-not (Test-Path -LiteralPath $exe)){throw 'Probe missing'}
foreach ($i in 1..3){
 $samples=if ($i%2 -eq 0) {@('deferred','serial')}else{@('serial','deferred')}
 foreach ($s in $samples) {
   $record=Join-Path $lab ('logs\gpu-'+$s+'-'+$i+'.log')
   if (Test-Path -LiteralPath $record){throw 'Duplicate record'}
   & $exe $s *> $record
   if ($LASTEXITCODE -ne 0){throw 'GPU baseline test failed'}
   Write-Output ($s+' '+$i)
   Get-Content -LiteralPath $record|ForEach-Object {$_}
 }
}
