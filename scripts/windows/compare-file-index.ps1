param(
  [Parameter(Mandatory)][string]$BenchmarkRoot,
  [Parameter(Mandatory)][string]$TestBinary,
  [int]$Rounds=3,
  [switch]$CompressDatabase
)
. "$PSScriptRoot\build-environment.ps1"
$BenchmarkRoot = (Resolve-Path -LiteralPath $BenchmarkRoot).Path
if (-not $BenchmarkRoot.StartsWith('D:\DeveloperToolbox\', [StringComparison]::OrdinalIgnoreCase) -or
    -not (Test-Path -LiteralPath "$BenchmarkRoot\corpus\project-0499\package.json")) { throw 'Missing isolated benchmark corpus' }
$exe = "$env:ProgramFiles\Everything\Everything.exe"
$signature = Get-AuthenticodeSignature -LiteralPath $exe
if ($signature.Status -ne 'Valid' -or $signature.SignerCertificate.Subject -notmatch 'voidtools') { throw 'Everything publisher verification failed' }
$name = 'ToolboxSearchBench'
if (Get-CimInstance Win32_Process -Filter "Name='Everything.exe'" | Where-Object { $_.CommandLine -match $name }) { throw 'Dedicated instance is busy' }
$bin = "$BenchmarkRoot\Everything.exe"
if (-not (Test-Path -LiteralPath $bin)) { Copy-Item -LiteralPath $exe -Destination $bin }
if ((Get-FileHash -LiteralPath $bin).Hash -ne (Get-FileHash -LiteralPath $exe).Hash) {
  throw 'The isolated copy differs from the signed Everything installation'
}
$ini = "$BenchmarkRoot\Everything-$name.ini"
$folder = "$BenchmarkRoot\corpus".Replace('\','\\')
$suffix = if ($CompressDatabase) { '-compressed' } else { '' }
$db = "$BenchmarkRoot\Everything-$name$suffix.db"
@"
[Everything]
app_data=0
run_as_admin=0
index_as_admin=0
show_tray_icon=0
check_for_updates_on_startup=0
auto_include_fixed_volumes=0
auto_include_removable_volumes=0
auto_include_fixed_refs_volumes=0
auto_include_removable_refs_volumes=0
index_size=1
index_date_modified=1
index_attributes=0
index_recent_changes=0
folders="$folder"
folder_monitor_changes=1
folder_buffer_size_list=65536
folder_rescan_if_full_list=1
folder_update_types=0
db_location=$db
db_compress=$([int]$CompressDatabase.IsPresent)
"@ | Set-Content -LiteralPath $ini -Encoding ascii
$instance = @('-instance',$name,'-config',('"{0}"' -f $ini),'-db',('"{0}"' -f $db))
$env:TOOLBOX_INDEX_BENCH=$BenchmarkRoot
$proc = Start-Process -FilePath $bin -ArgumentList ($instance + '-startup') -WorkingDirectory $BenchmarkRoot -WindowStyle Hidden -PassThru
try {
  Start-Sleep -Seconds 5
  if ($proc.HasExited) { throw 'Isolated Everything exited early' }
  for ($round=1;$round -le $Rounds;$round++) {
    & $TestBinary 'modules::file_search::tests::compare_native_everything' --exact --ignored --nocapture
    if ($LASTEXITCODE -ne 0) { throw 'Benchmark validation failed' }
    Copy-Item -LiteralPath "$BenchmarkRoot\run.json" -Destination "$BenchmarkRoot\run$suffix-$round.json"
  }
} finally {
  if (-not $proc.HasExited) {
    $null = Start-Process -FilePath $bin -ArgumentList @('-instance',$name,'-exit') -WorkingDirectory $BenchmarkRoot -WindowStyle Hidden -Wait
    if (-not $proc.WaitForExit(10000)) {throw 'Failed to release isolated instance'}
  }
  Remove-Item Env:\TOOLBOX_INDEX_BENCH -ErrorAction SilentlyContinue
}
if ($Rounds -eq 0) {return}
Get-Item -LiteralPath $db,"$BenchmarkRoot\native.idx" | Select-Object Name,Length
