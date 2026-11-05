# Local-only ignored fixture; never changes the system proxy or certificate trust.
param([Parameter(Mandatory = $true)][ValidateSet('before', 'after')][string]$Label)
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'build-environment.ps1')
$root = Join-Path $env:CARGO_TARGET_DIR 'debug\deps'
$binary = Get-ChildItem $root -Filter 'tools_desktop_lib-*.exe' | Sort-Object LastWriteTime -Descending | Select-Object -First 1
$prefix = Join-Path $env:TEMP ('capture-latency-' + $Label)
$binaryHash = (Get-FileHash $binary.FullName -Algorithm SHA256).Hash
$process = Start-Process -FilePath $binary.FullName -ArgumentList @('capture_latency_profile','--ignored','--nocapture','--test-threads=1') -RedirectStandardOutput ($prefix + '.stdout.log') -RedirectStandardError ($prefix + '.stderr.log') -PassThru -WindowStyle Hidden
$samples = [System.Collections.Generic.List[object]]::new()
$watch = [System.Diagnostics.Stopwatch]::StartNew()
while (-not $process.HasExited -and $watch.Elapsed.TotalSeconds -lt 30) {
  $process.Refresh()
  if (-not $process.HasExited) {
    $samples.Add([pscustomobject]@{ elapsedMs=$watch.Elapsed.TotalMilliseconds; cpuMs=$process.TotalProcessorTime.TotalMilliseconds; privateBytes=$process.PrivateMemorySize64; workingSetBytes=$process.WorkingSet64; handles=$process.HandleCount; threads=$process.Threads.Count })
  }
  Start-Sleep -Milliseconds 100
}
if (-not $process.HasExited) { Stop-Process -Id $process.Id; throw 'Latency fixture exceeded 30 seconds' }
$process.WaitForExit()
$output = Get-Content -Raw ($prefix + '.stdout.log')
if (-not $output.Contains('test result: ok. 1 passed')) { throw 'Latency fixture did not pass' }
$os=Get-CimInstance Win32_OperatingSystem
$cpu=Get-CimInstance Win32_Processor | Select-Object -First 1
[pscustomobject]@{label=$Label; binarySha256=$binaryHash; osVersion=$os.Version; osBuild=$os.BuildNumber; cpu=$cpu.Name; logicalProcessors=$cpu.NumberOfLogicalProcessors; physicalMemoryKiB=$os.TotalVisibleMemorySize; sampleIntervalMs=100; exitCode=0; samples=$samples} | ConvertTo-Json -Depth 5 | Set-Content -Encoding UTF8 ($prefix + '.resources.json')
exit 0
