# One independent Windows test process per cell. This does not start the desktop.
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$TestBinary,
    [string]$BaselineBinary,
    [Parameter(Mandatory)][string]$Output,
    [ValidateSet('matrix','smoke','confirm','production')][string]$Mode = 'matrix',
    [ValidateRange(1,32)][int]$Selected = 8
)
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'build-environment.ps1')
$TestBinary = (Resolve-Path -LiteralPath $TestBinary).Path
if ($BaselineBinary) { $BaselineBinary = (Resolve-Path -LiteralPath $BaselineBinary).Path }
$Output = [IO.Path]::GetFullPath($Output)
if (-not $Output.StartsWith('D:\DeveloperToolbox\', [StringComparison]::OrdinalIgnoreCase)) {
    throw "Store benchmark results under D:\DeveloperToolbox"
}
if (Test-Path -LiteralPath $Output) { throw "Choose a new sample file to retain previous runs." }
$utf8 = [Text.UTF8Encoding]::new($false)
function Invoke-ReadMeasurement([string]$Binary, [int]$Round, [string]$Kind, [string]$Series, [int]$Width, [int]$Workers) {
    $env:TOOLBOX_READ_PROFILE = $Series
    $env:TOOLBOX_READ_WIDTH = [string]$Width
    $env:TOOLBOX_READ_WORKERS = [string]$Workers
    $env:TOOLBOX_READ_WORKLOAD = $Kind
    $lines = @(& $Binary --ignored native_read_concurrency_probe --nocapture --test-threads=1 2>&1)
    $code = $LASTEXITCODE
    $record = @($lines | Where-Object { $_ -match 'TOOLBOX_READ_RESULT ' })
    if ($code -ne 0 -or $record.Count -ne 1) {
        $failure = @{round=$Round; kind=$Kind; series=$Series; width=$Width; workers=$Workers; failure=$true; exit=$code}
        [IO.File]::AppendAllText($Output, ($failure | ConvertTo-Json -Compress) + [Environment]::NewLine, $utf8)
        throw ($lines -join [Environment]::NewLine)
    }
    $sample = ($record[0] -replace '^.*TOOLBOX_READ_RESULT ','') | ConvertFrom-Json
    $sample | Add-Member -NotePropertyName round -NotePropertyValue $Round
    $sample | Add-Member -NotePropertyName series -NotePropertyValue $Series
    [IO.File]::AppendAllText($Output, ($sample | ConvertTo-Json -Depth 5 -Compress) + [Environment]::NewLine, $utf8)
    if ($sample.width -ne $Width -or $sample.workers -ne $Workers -or $sample.kind -ne $Kind -or
        $sample.working -gt $Workers -or $sample.inflight -gt $Width -or $sample.outstanding -ne 0) {
        throw 'Unexpected admission, worker count or cleanup'
    }
}
$prior = @($env:TOOLBOX_READ_WIDTH,$env:TOOLBOX_READ_WORKERS,$env:TOOLBOX_READ_WORKLOAD,$env:TOOLBOX_READ_PROFILE)
try {
    $widths = @(2,4,8,16,32)
    $rounds = 5
    if ($Mode -eq 'smoke') { $widths=@(2); $rounds=1 }
    if ($Mode -eq 'confirm') { $widths=@($Selected); $rounds=3 }
    for ($r=0; $r -lt $rounds; $r++) {
        $kinds = @('read','search')
        if ($r % 2) { [array]::Reverse($kinds) }
        foreach ($kind in $kinds) {
            if ($BaselineBinary -and $r % 2 -eq 0) {
                Invoke-ReadMeasurement $BaselineBinary ($r+1) $kind 'previous' 2 4
            }
            for ($k=0; $k -lt $widths.Count; $k++) {
                $w = $widths[($r+$k) % $widths.Count]
                # Experimental worker counts exist only inside the independent test process.
                if ($Mode -eq 'matrix' -and $w -gt 4 -and $r % 2 -eq 1) {
                    Invoke-ReadMeasurement $TestBinary ($r+1) $kind 'isolated' $w $w
                }
                if ($Mode -in @('production','confirm')) {
                    Invoke-ReadMeasurement $TestBinary ($r+1) $kind 'production' $w 8
                } else {
                    Invoke-ReadMeasurement $TestBinary ($r+1) $kind 'shared' $w 4
                }
                if ($Mode -eq 'matrix' -and $w -gt 4 -and $r % 2 -eq 0) {
                    Invoke-ReadMeasurement $TestBinary ($r+1) $kind 'isolated' $w $w
                }
            }
            if ($BaselineBinary -and $r % 2 -eq 1) {
                Invoke-ReadMeasurement $BaselineBinary ($r+1) $kind 'previous' 2 4
            }
        }
        Write-Output "Finished round $($r+1)/$rounds"
    }
} finally {
    $env:TOOLBOX_READ_WIDTH,$env:TOOLBOX_READ_WORKERS,$env:TOOLBOX_READ_WORKLOAD,$env:TOOLBOX_READ_PROFILE = $prior
}
