param([ValidateSet('Inspect', 'Maintain', 'Clean', 'RequestCompact')][string]$Mode = 'Inspect')
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
. (Join-Path $PSScriptRoot 'build-storage-policy.ps1')
$p = Get-BuildStoragePolicy

function Invoke-StorageProcess {
  param([string]$File, [string]$Arguments, [bool]$Unicode = $false, [int]$TimeoutSeconds = 180, [int[]]$SuccessCodes = @(0))
  $info = New-Object Diagnostics.ProcessStartInfo
  $info.FileName = $File
  $info.Arguments = $Arguments
  $info.UseShellExecute = $false
  $info.CreateNoWindow = $true
  $info.RedirectStandardOutput = $true
  $info.RedirectStandardError = $true
  $info.StandardOutputEncoding = if ($Unicode) { [Text.Encoding]::Unicode } else { [Text.Encoding]::UTF8 }
  $process = New-Object Diagnostics.Process
  $process.StartInfo = $info
  try {
    if (-not $process.Start()) { throw 'Maintenance subprocess could not start.' }
    $output = $process.StandardOutput.ReadToEndAsync()
    $errors = $process.StandardError.ReadToEndAsync()
    if (-not $process.WaitForExit($TimeoutSeconds * 1000)) {
      $process.Kill()
      $process.WaitForExit()
      throw 'Maintenance subprocess timed out.'
    }
    $result = $output.GetAwaiter().GetResult()
    $errorText = $errors.GetAwaiter().GetResult()
    if ($SuccessCodes -notcontains $process.ExitCode) { throw "Maintenance subprocess failed ($($process.ExitCode)): $errorText" }
    return $result.Trim([char]0).Trim()
  } finally { $process.Dispose() }
}

function Test-StorageWslRunning {
  $running = Invoke-StorageProcess "$env:SystemRoot\System32\wsl.exe" '--list --running --quiet' $true 30
  return @($running -split '\r?\n' | ForEach-Object { $_.Trim([char]0).Trim() }) -contains $p.Distro
}

function Get-StorageWorkload {
  $busy = Test-StorageBuildBusy $p.Target
  $codex = $false
  foreach ($process in @(Get-CimInstance Win32_Process -ErrorAction Stop)) {
    if ($process.Name -match 'codex' -or ($process.CommandLine -and $process.CommandLine -match '(?i)[\\/ ]codex(?:[.\\/ ]|$)')) { $codex = $true }
  }
  $running = Test-StorageWslRunning
  if ($running) {
    $helper = if (Test-Path -LiteralPath (Join-Path $p.Root 'wsl-build-storage.py')) { '/mnt/d/DeveloperToolbox/storage-guard/wsl-build-storage.py' } else { '/home/xuailin/projects/tools_dektop/scripts/wsl-build-storage.py' }
    $status = Invoke-StorageProcess "$env:SystemRoot\System32\wsl.exe" ('-d Ubuntu-22.04 -u root --exec /usr/bin/python3 ' + $helper + ' --status') $false 30 | ConvertFrom-Json
    $codex = $codex -or [bool]$status.codexActive
    $busy = $busy -or [bool]$status.buildBusy
  }
  return [pscustomobject]@{ CodexActive = $codex; BuildBusy = $busy; WslRunning = $running }
}

function Get-StorageVolume {
  $volume = Get-Volume -FilePath ($p.Target + '\') -ErrorAction Stop
  if ($volume.FileSystemLabel -ne 'ToolboxBuildCache') { throw 'Cargo cache is not on the managed capped volume.' }
  if ($volume.Size -gt $p.HardLimit -or $volume.Size -lt ($p.HardLimit - 1GB)) { throw 'Unexpected Cargo cache volume size.' }
  return $volume
}

function Mount-StorageCache {
  Assert-StoragePlainPath $p.Root
  $vhd = Get-VHD -Path $p.Vhd
  if ($vhd.Size -ne $p.HardLimit -or $vhd.VhdType -ne 'Dynamic') { throw 'Unexpected cache VHD identity or capacity.' }
  if (-not $vhd.Attached) { Mount-VHD -Path $p.Vhd -NoDriveLetter }
  $vhd = Get-VHD -Path $p.Vhd
  $partition = @(Get-Partition -DiskNumber $vhd.DiskNumber | Where-Object { $_.Type -eq 'Basic' })
  if ($partition.Count -ne 1) { throw 'Expected exactly one cache data partition.' }
  if ($partition[0].AccessPaths -notcontains ($p.Target + '\')) {
    # Never mount over a directory containing files.
    Assert-StoragePlainPath $p.Target
    if (@(Get-ChildItem -LiteralPath $p.Target -Force).Count) { throw 'Cargo mount directory is not empty.' }
    Add-PartitionAccessPath -DiskNumber $vhd.DiskNumber -PartitionNumber $partition[0].PartitionNumber -AccessPath ($p.Target + '\')
  }
  $null = Get-StorageVolume
}

function Initialize-StorageCache {
  if (Test-Path -LiteralPath (Join-Path $p.Root 'active.json')) { Mount-StorageCache; return }
  if (Test-StorageBuildBusy $p.Target) { return }
  Assert-StoragePlainPath $p.Target
  $sourceBytes = Get-StorageTreeBytes $p.Target
  if ($sourceBytes -gt ($p.HardLimit - 2GB)) { throw 'Existing Cargo cache exceeds the capped volume; clean it while idle first.' }
  # Preserve the original cache until a complete verified copy exists.
  $legacy = Join-Path $p.Root 'legacy-cargo-target'
  $staging = Join-Path $p.Root 'staging-mount'
  if (Test-Path -LiteralPath $legacy) { throw 'An interrupted migration requires review; original cache retained.' }
  if (Test-Path -LiteralPath $p.Vhd) { throw 'Unregistered cache VHD exists; refusing to reformat it.' }
  New-Item -ItemType Directory -Path $staging -Force | Out-Null
  $null = New-VHD -Path $p.Vhd -SizeBytes $p.HardLimit -Dynamic
  $disk = Mount-VHD -Path $p.Vhd -NoDriveLetter -PassThru | Get-Disk
  if ($disk.PartitionStyle -ne 'RAW') { throw 'Refusing to initialize a non-empty disk.' }
  $null = $disk | Initialize-Disk -PartitionStyle GPT
  $partition = New-Partition -DiskNumber $disk.Number -UseMaximumSize
  $null = $partition | Format-Volume -FileSystem NTFS -NewFileSystemLabel 'ToolboxBuildCache' -Confirm:$false
  $partition | Add-PartitionAccessPath -AccessPath ($staging + '\')
  $cacheAcl = Get-Acl -LiteralPath $staging
  $cacheAcl.AddAccessRule((New-Object Security.AccessControl.FileSystemAccessRule([Security.Principal.WindowsIdentity]::GetCurrent().User, 'Modify', 'ContainerInherit,ObjectInherit', 'None', 'Allow')))
  Set-Acl -LiteralPath $staging -AclObject $cacheAcl
  try {
    $null = Invoke-StorageProcess "$env:SystemRoot\System32\robocopy.exe" ('"{0}" "{1}" /E /COPY:DAT /DCOPY:DAT /R:0 /W:0 /XJ /NFL /NDL /NJH /NJS /NP' -f $p.Target, $staging) $false 1800 @(0,1,2,3,4,5,6,7)
    if ((Get-StorageTreeBytes $p.Target) -ne (Get-StorageTreeBytes $staging -AllowRootMount)) { throw 'Cache copy verification failed; original cache retained.' }
    if (Test-StorageBuildBusy $p.Target) { throw 'A build started during migration; original cache retained.' }
    Move-Item -LiteralPath $p.Target -Destination $legacy
    New-Item -ItemType Directory -Path $p.Target | Out-Null
    $partition | Remove-PartitionAccessPath -AccessPath ($staging + '\')
    $partition | Add-PartitionAccessPath -AccessPath ($p.Target + '\')
    $null = Get-StorageVolume
    Write-StorageJson (Join-Path $p.Root 'active.json') @{ Version=1; LimitBytes=$p.HardLimit; VolumeLabel='ToolboxBuildCache' }
  } catch {
    # Never discard the source cache if mounting or validation fails.
    if (Test-Path -LiteralPath $legacy) {
      $paths = (Get-Partition -DiskNumber $disk.Number -PartitionNumber $partition.PartitionNumber).AccessPaths
      if ($paths -contains ($p.Target + '\')) { $partition | Remove-PartitionAccessPath -AccessPath ($p.Target + '\') }
      if ((Test-Path -LiteralPath $p.Target) -and @(Get-ChildItem -LiteralPath $p.Target -Force).Count -eq 0) { Remove-Item -LiteralPath $p.Target }
      Move-Item -LiteralPath $legacy -Destination $p.Target
    }
    throw
  }
  foreach ($item in Get-ChildItem -LiteralPath $legacy -Force) { Remove-StorageTree $item.FullName $legacy }
  Remove-Item -LiteralPath $legacy
}

function Get-StorageSnapshot {
  $active = Test-Path -LiteralPath (Join-Path $p.Root 'active.json')
  $buildBytes = [long]0
  if ($active) {
    $volume = Get-StorageVolume
    $buildBytes = [long]($volume.Size - $volume.SizeRemaining)
  } else { $buildBytes = Get-StorageTreeBytes $p.Target }
  $wslBytes = Get-StorageTreeBytes $p.WslRoot
  $free = [long](Get-Volume -DriveLetter D).SizeRemaining
  $statePath = Join-Path $p.Root 'state.json'
  $state = if (Test-Path -LiteralPath $statePath) { Get-Content -LiteralPath $statePath -Raw | ConvertFrom-Json } else { $null }
  $pending = $null -ne $state -and [bool]$state.PendingCompact
  try { $workload = Get-StorageWorkload } catch { $workload = [pscustomobject]@{ CodexActive=$true; BuildBusy=$true; WslRunning=$true } }
  [pscustomobject]@{
    Timestamp = [DateTime]::UtcNow.ToString('o')
    Active = $active
    BuildBytes = $buildBytes
    LimitBytes = $p.HardLimit
    ReclaimAtBytes = $p.ReclaimAt
    RemainingBytes = [Math]::Max([long]0, [long]($p.HardLimit - $buildBytes))
    DFreeBytes = $free
    WslBytes = $wslBytes
    PendingCompact = $pending
    Workload = $workload
    Installed = Test-Path -LiteralPath (Join-Path $p.Root 'installed.json')
    LastResult = if ($state) { $state.LastResult } else { 'NotInstalled' }
    LastCompactReleasedBytes = if ($state) { $state.LastCompactReleasedBytes } else { 0 }
    Decision = Get-BuildStorageDecision $buildBytes $free $wslBytes $pending
  }
}

function Clear-StorageCache {
  param([bool]$Force)
  $volume = Get-StorageVolume
  if (Test-StorageBuildBusy $p.Target) { return 'BuildBusy' }
  foreach ($name in @('debug','release')) {
    $profile = Join-Path $p.Target $name
    if (-not (Test-Path -LiteralPath $profile)) { continue }
    $lockPath = Join-Path $profile '.cargo-lock'
    $lock = [IO.File]::Open($lockPath, 'OpenOrCreate', 'ReadWrite', ([IO.FileShare]::ReadWrite -bor [IO.FileShare]::Delete))
    try {
      $lock.Lock(0, [long]::MaxValue)
      if (Test-StorageBuildBusy $p.Target) { return 'BuildBusy' }
      $candidates = @(Get-ChildItem -LiteralPath $profile -Force | Where-Object Name -ne '.cargo-lock' | Sort-Object @{Expression={ if ($_.Name -eq 'incremental') { 0 } else { 1 } }}, LastWriteTimeUtc)
      foreach ($item in $candidates) {
        $current = Get-StorageVolume
        if (-not $Force -and ($current.Size - $current.SizeRemaining) -le $p.ReclaimTo) { break }
        Remove-StorageTree $item.FullName $p.Target
      }
    } finally { $lock.Dispose() }
  }
  # Reclaim the outer dynamic VHD as well as space inside its NTFS filesystem.
  $volume | Optimize-Volume -ReTrim
  Dismount-VHD -Path $p.Vhd
  try { Optimize-VHD -Path $p.Vhd -Mode Quick } finally { Mount-StorageCache }
  return 'Cleaned'
}

function Request-StorageWslCompact {
  param([bool]$Manual, $State)
  $workload = Get-StorageWorkload
  if ($workload.CodexActive) { return 'DeferredCodexActive' }
  if ($workload.BuildBusy) { return 'DeferredBuildBusy' }
  if (-not $Manual -and [DateTime]::UtcNow -lt [DateTime]::Parse($State.NextPromptUtc).ToUniversalTime()) { return 'AwaitingPermission' }
  # Per-operation permission expires with this dialog; no saved blanket consent.
  if (-not (Confirm-StorageWslCompact)) {
    $State.NextPromptUtc = [DateTime]::UtcNow.AddHours(24).ToString('o')
    return 'PermissionDeclined'
  }
  # The user may have started Codex or a build while the dialog was open.
  $workload = Get-StorageWorkload
  if ($workload.CodexActive) { return 'DeferredCodexActive' }
  if ($workload.BuildBusy) { return 'DeferredBuildBusy' }
  $registrations = @(Get-ChildItem HKCU:\Software\Microsoft\Windows\CurrentVersion\Lxss | ForEach-Object { Get-ItemProperty $_.PSPath } | Where-Object DistributionName -eq $p.Distro)
  if ($registrations.Count -ne 1 -or $registrations[0].BasePath.TrimEnd('\') -ine $p.WslRoot) { throw 'WSL registration path does not match the fixed allowlist.' }
  $vhdPath = Join-Path $p.WslRoot 'ext4.vhdx'
  Assert-StoragePlainPath $vhdPath
  if ((Get-Item -LiteralPath $vhdPath).Attributes -band ([IO.FileAttributes]::SparseFile -bor [IO.FileAttributes]::Compressed -bor [IO.FileAttributes]::Encrypted)) { throw 'Unsupported WSL disk attributes; no unsafe conversion will be attempted.' }
  if ($workload.WslRunning) {
    $result = Invoke-StorageProcess "$env:SystemRoot\System32\wsl.exe" '-d Ubuntu-22.04 -u root --exec /usr/bin/python3 /mnt/d/DeveloperToolbox/storage-guard/wsl-build-storage.py --apply' $false 180 | ConvertFrom-Json
    if ($result.status -eq 'busy') { return 'DeferredBuildBusy' }
    $workload = Get-StorageWorkload
    if ($workload.CodexActive -or $workload.BuildBusy) { return 'DeferredDevelopmentActive' }
    $null = Invoke-StorageProcess "$env:SystemRoot\System32\wsl.exe" '--terminate Ubuntu-22.04' $true 30
  }
  if (Test-StorageWslRunning) { throw 'WSL did not stop; compaction refused.' }
  $before = (Get-Item -LiteralPath $vhdPath).Length
  # Read-only attachment is an OS-level barrier against a simultaneous WSL start.
  Mount-VHD -Path $vhdPath -ReadOnly -NoDriveLetter
  try { Optimize-VHD -Path $vhdPath -Mode Full } finally { Dismount-VHD -Path $vhdPath }
  $State.PendingCompact = $false
  $State.LastCompactReleasedBytes = $before - (Get-Item -LiteralPath $vhdPath).Length
  return 'WslCompacted'
}

function Confirm-StorageWslCompact {
  $shell = New-Object -ComObject WScript.Shell
  try {
    return 1 -eq $shell.Popup("是否现在停止 Ubuntu-22.04 并压缩磁盘？`nWSL 中的终端、服务和开发会话都会断开。`n仅本次授权；取消或 60 秒未响应会保留 WSL 运行。", 60, '构建存储管理 — WSL 停止与压缩授权', 0x131)
  } finally { [Runtime.InteropServices.Marshal]::FinalReleaseComObject($shell) | Out-Null }
}

if ($MyInvocation.InvocationName -eq '.') { return }
if ($Mode -eq 'Inspect') { Get-StorageSnapshot | ConvertTo-Json -Depth 6; exit 0 }
$identity = [Security.Principal.WindowsIdentity]::GetCurrent()
if (-not ([Security.Principal.WindowsPrincipal]$identity).IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)) { throw 'Maintenance requires Windows administrator approval.' }
$mutex = New-Object Threading.Mutex($false, 'Local\DeveloperToolbox-BuildStorage')
$owned = $false
try {
  try { $owned = $mutex.WaitOne(0) } catch [Threading.AbandonedMutexException] { $owned = $true }
  if (-not $owned) { exit 0 }
  $statePath = Join-Path $p.Root 'state.json'
  $state = if (Test-Path -LiteralPath $statePath) { Get-Content -LiteralPath $statePath -Raw | ConvertFrom-Json } else {
    [pscustomobject]@{ PendingCompact=$false; NextPromptUtc=[DateTime]::MinValue.ToString('o'); LastResult='Ready'; LastCompactReleasedBytes=0; LastRunUtc='' }
  }
  $maintenancePath = Join-Path $p.Root 'maintenance.json'
  Write-StorageJson $maintenancePath @{ Pid=$PID; StartedUtc=[DateTime]::UtcNow.ToString('o') }
  try {
    Initialize-StorageCache
    if (-not (Test-Path -LiteralPath (Join-Path $p.Root 'active.json'))) { $state.LastResult='DeferredBuildBusy'; return }
    $snapshot = Get-StorageSnapshot
    if ($snapshot.Decision.CompactWsl -or $Mode -eq 'RequestCompact') { $state.PendingCompact = $true }
    if ($snapshot.Decision.Reclaim -or $Mode -eq 'Clean') {
      $state.LastResult = Clear-StorageCache ($Mode -eq 'Clean' -or $snapshot.DFreeBytes -lt $p.MinimumFree -or $snapshot.WslBytes -gt $p.WslLimit)
    }
    if ($snapshot.Decision.CompactWsl) {
      $workload = Get-StorageWorkload
      if ($workload.WslRunning -and -not $workload.BuildBusy) {
        # Free compile caches and trim without stopping a developer's WSL session.
        $null = Invoke-StorageProcess "$env:SystemRoot\System32\wsl.exe" '-d Ubuntu-22.04 -u root --exec /usr/bin/python3 /mnt/d/DeveloperToolbox/storage-guard/wsl-build-storage.py --apply' $false 180
      }
    }
    if ($state.PendingCompact) { $state.LastResult = Request-StorageWslCompact ($Mode -eq 'RequestCompact') $state }
  } catch { $state.LastResult = 'Failed: ' + $_.Exception.Message; throw }
  finally {
    $state.LastRunUtc = [DateTime]::UtcNow.ToString('o')
    Write-StorageJson $statePath $state
    if (Test-Path -LiteralPath $maintenancePath) { Remove-Item -LiteralPath $maintenancePath -Force }
  }
} finally {
  if ($owned) { $mutex.ReleaseMutex() }
  $mutex.Dispose()
}
