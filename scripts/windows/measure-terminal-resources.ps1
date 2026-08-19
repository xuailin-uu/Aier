[CmdletBinding()]
param(
    [Parameter(Mandatory = $true)]
    [ValidateRange(1, 2147483647)]
    [int]$RootProcessId,

    [ValidateRange(5, 3600)]
    [int]$DurationSeconds = 60,

    [ValidateRange(100, 10000)]
    [int]$IntervalMilliseconds = 500,

    [ValidateRange(1, 8)]
    [int]$ExpectedSessionUpperBound = 8,

    [string]$OutputDirectory = ".\artifacts\terminal-resources"
)

$ErrorActionPreference = "Stop"
$terminalProcessNames = @(
    "conhost",
    "OpenConsole",
    "pwsh",
    "powershell",
    "cmd",
    "wsl",
    "wslhost"
)
$logicalProcessorCount = [Math]::Max(1, [Environment]::ProcessorCount)
$sampleCount = [Math]::Ceiling(($DurationSeconds * 1000) / $IntervalMilliseconds)
$previousCpuByProcess = @{}
$knownTerminalProcesses = @{}
$samples = [System.Collections.Generic.List[object]]::new()

function Get-ProcessTreeIds {
    param(
        [object[]]$ProcessRows,
        [int]$RootId
    )

    $ids = [System.Collections.Generic.HashSet[int]]::new()
    $pending = [System.Collections.Generic.Queue[int]]::new()
    $null = $ids.Add($RootId)
    $pending.Enqueue($RootId)
    while ($pending.Count -gt 0) {
        $parentId = $pending.Dequeue()
        foreach ($row in $ProcessRows) {
            if ([int]$row.ParentProcessId -eq $parentId -and $ids.Add([int]$row.ProcessId)) {
                $pending.Enqueue([int]$row.ProcessId)
            }
        }
    }
    return $ids
}

for ($index = 0; $index -lt $sampleCount; $index++) {
    $sampleStartedAt = Get-Date
    $processRows = @(Get-CimInstance Win32_Process | Select-Object ProcessId, ParentProcessId, Name)
    $treeIds = Get-ProcessTreeIds -ProcessRows $processRows -RootId $RootProcessId
    $treeProcesses = @(
        foreach ($processId in $treeIds) {
            Get-Process -Id $processId -ErrorAction SilentlyContinue
        }
    )

    $cpuDeltaSeconds = 0.0
    foreach ($process in $treeProcesses) {
        $currentCpu = if ($null -eq $process.CPU) { 0.0 } else { [double]$process.CPU }
        if ($previousCpuByProcess.ContainsKey($process.Id)) {
            $cpuDeltaSeconds += [Math]::Max(0.0, $currentCpu - [double]$previousCpuByProcess[$process.Id])
        }
        $previousCpuByProcess[$process.Id] = $currentCpu
        if ($terminalProcessNames -contains $process.ProcessName) {
            $knownTerminalProcesses[$process.Id] = $process.ProcessName
        }
    }

    $terminalProcesses = @($treeProcesses | Where-Object { $terminalProcessNames -contains $_.ProcessName })
    $consoleHostCount = @(
        $terminalProcesses | Where-Object { $_.ProcessName -in @("conhost", "OpenConsole") }
    ).Count
    $elapsedSeconds = [Math]::Max(0.001, $IntervalMilliseconds / 1000.0)
    $cpuPercent = ($cpuDeltaSeconds / $elapsedSeconds / $logicalProcessorCount) * 100.0
    $samples.Add([pscustomobject]@{
        TimestampUtc = $sampleStartedAt.ToUniversalTime().ToString("o")
        RootAlive = [bool]($treeProcesses | Where-Object { $_.Id -eq $RootProcessId })
        ProcessCount = $treeProcesses.Count
        TerminalProcessCount = $terminalProcesses.Count
        ConsoleHostCount = $consoleHostCount
        ThreadCount = (@($treeProcesses | ForEach-Object { $_.Threads.Count }) | Measure-Object -Sum).Sum
        HandleCount = ($treeProcesses | Measure-Object -Property HandleCount -Sum).Sum
        WorkingSetBytes = ($treeProcesses | Measure-Object -Property WorkingSet64 -Sum).Sum
        PrivateBytes = ($treeProcesses | Measure-Object -Property PrivateMemorySize64 -Sum).Sum
        CpuPercentOfMachine = [Math]::Round($cpuPercent, 3)
        SessionBudgetExceeded = $consoleHostCount -gt $ExpectedSessionUpperBound
        TerminalProcesses = ($terminalProcesses | ForEach-Object { "$($_.ProcessName):$($_.Id)" }) -join ";"
    })

    $remainingMilliseconds = $IntervalMilliseconds - [int]((Get-Date) - $sampleStartedAt).TotalMilliseconds
    if ($remainingMilliseconds -gt 0 -and $index -lt ($sampleCount - 1)) {
        Start-Sleep -Milliseconds $remainingMilliseconds
    }
}

$null = New-Item -ItemType Directory -Force -Path $OutputDirectory
$stamp = Get-Date -Format "yyyyMMdd-HHmmss"
$csvPath = Join-Path $OutputDirectory "terminal-resources-$stamp.csv"
$jsonPath = Join-Path $OutputDirectory "terminal-resources-$stamp.summary.json"
$samples | Export-Csv -NoTypeInformation -Encoding UTF8 -Path $csvPath

$survivors = @(
    foreach ($entry in $knownTerminalProcesses.GetEnumerator()) {
        $process = Get-Process -Id $entry.Key -ErrorAction SilentlyContinue
        if ($null -ne $process -and $process.ProcessName -eq $entry.Value) {
            "$($process.ProcessName):$($process.Id)"
        }
    }
)
$orderedCpu = @($samples.CpuPercentOfMachine | Sort-Object)
$medianCpu = if ($orderedCpu.Count -eq 0) {
    0
} else {
    $orderedCpu[[Math]::Floor(($orderedCpu.Count - 1) / 2)]
}
$summary = [ordered]@{
    RootProcessId = $RootProcessId
    DurationSeconds = $DurationSeconds
    IntervalMilliseconds = $IntervalMilliseconds
    LogicalProcessorCount = $logicalProcessorCount
    SampleCount = $samples.Count
    MedianCpuPercentOfMachine = $medianCpu
    MaxCpuPercentOfMachine = ($samples.CpuPercentOfMachine | Measure-Object -Maximum).Maximum
    MaxProcessCount = ($samples.ProcessCount | Measure-Object -Maximum).Maximum
    MaxTerminalProcessCount = ($samples.TerminalProcessCount | Measure-Object -Maximum).Maximum
    MaxConsoleHostCount = ($samples.ConsoleHostCount | Measure-Object -Maximum).Maximum
    MaxThreadCount = ($samples.ThreadCount | Measure-Object -Maximum).Maximum
    MaxHandleCount = ($samples.HandleCount | Measure-Object -Maximum).Maximum
    MaxWorkingSetBytes = ($samples.WorkingSetBytes | Measure-Object -Maximum).Maximum
    MaxPrivateBytes = ($samples.PrivateBytes | Measure-Object -Maximum).Maximum
    SessionBudgetViolationSamples = @($samples | Where-Object SessionBudgetExceeded).Count
    KnownTerminalProcessSurvivorsAtEnd = $survivors
    CsvPath = (Resolve-Path $csvPath).Path
}
$summary | ConvertTo-Json -Depth 4 | Set-Content -Encoding UTF8 -Path $jsonPath
$summary | ConvertTo-Json -Depth 4
