param([Parameter(Mandatory)][ValidateSet('before','after','after2')][string]$Variant,[string]$Label='pilot',[int]$Rounds=3)
$ErrorActionPreference='Stop'
$lab=$PSScriptRoot
if(-not $lab.StartsWith('D:\DeveloperToolbox\', [System.StringComparison]::OrdinalIgnoreCase) -or $Label -notmatch '^[a-zA-Z0-9-]+$'){throw "Unsafe benchmark path"}
. "$lab\project\scripts\windows\build-environment.ps1"
$bin="$lab\index-$Variant\corpus-check.exe"
if(-not (Test-Path -LiteralPath $bin)){
 $cmd=Get-Content -LiteralPath "$lab\logs\index-$Variant-build.log" | Where-Object { $_ -like '{"reason":"compiler-artifact",*' -and $_ -like '*"name":"toolbox_file_index"*' } | Select-Object -Last 1 | ConvertFrom-Json
 $exe=(Resolve-Path -LiteralPath $cmd.executable).Path
 if($exe -notmatch '^D:\\DeveloperToolbox\\cargo-target\\debug\\deps\\toolbox_file_index-[a-f0-9]+\.exe$'){throw 'Unexpected isolated file-index fixture'}
 Copy-Item -LiteralPath $exe -Destination $bin
}
$hash=(Get-FileHash -LiteralPath $bin).Hash
for($n=1;$n -le $Rounds;$n++){
 $prefix="$lab\logs\index-$Variant-$Label-$n"
 if(Test-Path -LiteralPath "$prefix.json"){throw "Duplicate sample"}
 $samples=[Collections.Generic.List[object]]::new()
 $timer=[Diagnostics.Stopwatch]::StartNew()
 $process=Start-Process -FilePath $bin -ArgumentList @('--ignored','--exact','residency_index_corpus','--nocapture','--test-threads=1') -WorkingDirectory "$lab\index-$Variant" -RedirectStandardOutput "$prefix.log" -RedirectStandardError "$prefix.err" -WindowStyle Hidden -PassThru
 while(-not $process.HasExited){
  $process.Refresh()
  if(-not $process.HasExited){
   $samples.Add(@($timer.ElapsedMilliseconds,$process.PrivateMemorySize64,$process.WorkingSet64,$process.TotalProcessorTime.TotalMilliseconds))
  }
  Start-Sleep -Milliseconds 25
 }
 $process.WaitForExit()
 $output=Get-Content -LiteralPath "$prefix.log" | Where-Object {$_ -match 'PROBE '} | ForEach-Object {$_ -replace '^.*PROBE ',''}
 [ordered]@{variant=$Variant;sha256=$hash;round=$n;exitCode=$process.ExitCode;output=$output;rows=$samples}|ConvertTo-Json -Depth 5 -Compress|Set-Content -LiteralPath "$prefix.json" -Encoding utf8
 if($process.ExitCode -ne 0 -or $output.Count -ne 4){Get-Content -LiteralPath "$prefix.err" -Tail 6; throw "Index check failed"}
 $peak=($samples | ForEach-Object {$_[1]} | Measure-Object -Maximum).Maximum
 "$Variant $n $($output[1]) peak=$([math]::Round(($peak-$samples[4][1])/1MB,2)) MiB"
}
