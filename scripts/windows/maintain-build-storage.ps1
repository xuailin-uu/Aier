param([ValidateSet('Inspect', 'Maintain', 'Clean', 'RequestCompact', 'ForceStopAndClean')][string]$Mode = 'Inspect', [switch]$Confirmed, [switch]$WslOnly)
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
  $running = Test-StorageWslRunning
  # Inspect never launches a distribution, and does not inspect Codex processes.
  return [pscustomobject]@{ BuildBusy = $busy; WslRunning = $running }
}

function Test-AnyStorageWslRunning {
  $running = Invoke-StorageProcess "$env:SystemRoot\System32\wsl.exe" '--list --running --quiet' $true 30
  return -not [string]::IsNullOrWhiteSpace($running.Replace([string][char]0, '').Trim())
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
  $manualPath = Join-Path $p.Root 'last-manual-operation.json'
  $manual = if (Test-Path -LiteralPath $manualPath) { Get-Content -LiteralPath $manualPath -Raw | ConvertFrom-Json } else { $null }
  if ($manual -and $manual.Status -eq 'Running') {
    $owner = Get-Process -Id $manual.Pid -ErrorAction SilentlyContinue
    if (-not $owner -or $owner.StartTime.ToUniversalTime() -gt [DateTime]::Parse($manual.UpdatedUtc).ToUniversalTime()) {
      $manual.Status = 'Failed'; $manual.Stage = 'Failed'
      $manual.Result = 'ManualOperationInterrupted'
    }
  }
  $pending = $null -ne $state -and [bool]$state.PendingCompact
  try { $workload = Get-StorageWorkload } catch { $workload = [pscustomobject]@{ BuildBusy=$true; WslRunning=$true } }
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
    ManualOperation = $manual
    Decision = Get-BuildStorageDecision $buildBytes $free $wslBytes $pending
  }
}

function Clear-StorageCache {
  param([bool]$Force)
  $active = Test-Path -LiteralPath (Join-Path $p.Root 'active.json')
  if ($active) { $volume = Get-StorageVolume }
  else { Assert-StoragePlainPath $p.Target }
  if (Test-StorageBuildBusy $p.Target) { return 'BuildBusy' }
  foreach ($name in @('debug','release')) {
    $profile = Join-Path $p.Target $name
    if (-not (Test-Path -LiteralPath $profile)) { continue }
    if ((Get-Item -LiteralPath $profile -Force).Attributes -band [IO.FileAttributes]::ReparsePoint) { throw 'Cleanup profile is a reparse point.' }
    $lockPath = Join-Path $profile '.cargo-lock'
    if ((Test-Path -LiteralPath $lockPath) -and ((Get-Item -LiteralPath $lockPath -Force).Attributes -band [IO.FileAttributes]::ReparsePoint)) { throw 'Cargo lock is a reparse point.' }
    $lock = [IO.File]::Open($lockPath, 'OpenOrCreate', 'ReadWrite', ([IO.FileShare]::ReadWrite -bor [IO.FileShare]::Delete))
    try {
      $lock.Lock(0, [long]::MaxValue)
      if (Test-StorageBuildBusy $p.Target) { return 'BuildBusy' }
      $candidates = @(Get-ChildItem -LiteralPath $profile -Force | Where-Object Name -ne '.cargo-lock' | Sort-Object @{Expression={ if ($_.Name -eq 'incremental') { 0 } else { 1 } }}, LastWriteTimeUtc)
      foreach ($item in $candidates) {
        if (-not $Force) {
          $used = if ($active) { $current = Get-StorageVolume; $current.Size - $current.SizeRemaining } else { Get-StorageTreeBytes $p.Target }
          if ($used -le $p.ReclaimTo) { break }
        }
        Remove-StorageTree $item.FullName $p.Target
      }
    } finally { $lock.Dispose() }
  }
  # Reclaim the outer dynamic VHD as well as space inside its NTFS filesystem.
  if ($active) {
    $volume | Optimize-Volume -ReTrim
    Dismount-VHD -Path $p.Vhd
    try { Optimize-VHD -Path $p.Vhd -Mode Quick } finally { Mount-StorageCache }
  }
  return 'Cleaned'
}

function Get-StorageWslDiskPath {
  $registrations = @(Get-ChildItem HKCU:\Software\Microsoft\Windows\CurrentVersion\Lxss | ForEach-Object { Get-ItemProperty $_.PSPath } | Where-Object DistributionName -eq $p.Distro)
  if ($registrations.Count -ne 1 -or $registrations[0].BasePath.TrimEnd('\') -ine $p.WslRoot) { throw 'WSL registration path does not match the fixed allowlist.' }
  $path = Join-Path $p.WslRoot 'ext4.vhdx'
  Assert-StoragePlainPath $path
  if ((Get-Item -LiteralPath $path).Attributes -band ([IO.FileAttributes]::SparseFile -bor [IO.FileAttributes]::Compressed -bor [IO.FileAttributes]::Encrypted)) { throw 'Unsupported WSL disk attributes; no unsafe conversion will be attempted.' }
  return $path
}

function Write-StorageManualOperation {
  param([string]$Status, [string]$Stage, [string]$Result = '', [long]$ReleasedBytes = 0)
  Write-StorageJson (Join-Path $p.Root 'last-manual-operation.json') @{
    Status=$Status; Stage=$Stage; Result=$Result; ReleasedBytes=$ReleasedBytes
    UpdatedUtc=[DateTime]::UtcNow.ToString('o'); Pid=$PID
  }
}

function Invoke-StorageForceStopAndClean {
  param([bool]$HasConfirmation, $State, [bool]$SkipWindows = $false)
  if (-not $HasConfirmation) { throw 'Explicit saved-work confirmation is required before WSL shutdown.' }
  # All code and helpers run on Windows/D:, so stopping WSL cannot kill this owner.
  Write-StorageManualOperation 'Running' 'Preflight'
  try {
    $vhdPath = Get-StorageWslDiskPath
    if (-not $SkipWindows -and (Test-StorageBuildBusy $p.Target)) {
      Write-StorageManualOperation 'Deferred' 'Preflight' 'DeferredBuildBusy'
      return 'DeferredBuildBusy'
    }
    Write-StorageManualOperation 'Running' 'CleaningWslCache'
    $argsWsl = "-d $($p.Distro) -u root --exec /usr/bin/python3 -I /mnt/d/DeveloperToolbox/storage-guard/wsl-build-storage.py --apply"
    $report = Invoke-StorageProcess "$env:SystemRoot\System32\wsl.exe" $argsWsl $false 600 | ConvertFrom-Json
    if ($report.status -eq 'busy') {
      Write-StorageManualOperation 'Deferred' 'CleaningWslCache' 'DeferredBuildBusy'
      return 'DeferredBuildBusy'
    }
    if ($report.status -ne 'cleaned') { throw 'WSL cache cleanup and trim not confirmed.' }
    Write-StorageManualOperation 'Running' 'StoppingWsl'
    $null = Invoke-StorageProcess "$env:SystemRoot\System32\wsl.exe" '--shutdown' $true 60
    # A desktop client may reconnect before --shutdown returns. Keep the
    # service stopped only for this confirmed operation, without changing startup.
    $restoreService = $false
    $mounted = $false
    try {
      if (Test-AnyStorageWslRunning) {
        $service = Get-Service -Name WslService -ErrorAction Stop
        if ($service.Status -ne 'Running') { throw 'Cannot verify WSL service state.' }
        $restoreService = $true
        Stop-Service -Name WslService -ErrorAction Stop
        if ((Get-Service -Name WslService).Status -ne 'Stopped') { throw 'WSL did not stop.' }
      }
      Mount-VHD -Path $vhdPath -ReadOnly -NoDriveLetter
      $mounted = $true
      if ($restoreService) {
        if ((Get-Service -Name WslService).Status -ne 'Stopped') { throw 'WSL service restarted.' }
      } elseif (Test-AnyStorageWslRunning) { throw 'WSL restarted; cleanup refused.' }
      if (-not $SkipWindows) {
        Write-StorageManualOperation 'Running' 'CleaningWindowsCache'
        $cleanResult = Clear-StorageCache $true
        if ($cleanResult -eq 'BuildBusy') { throw 'A Windows build started; cleanup deferred.' }
      }
      Write-StorageManualOperation 'Running' 'CompactingWsl'
      $before = (Get-Item -LiteralPath $vhdPath).Length
      Optimize-VHD -Path $vhdPath -Mode Full
    } finally {
      try { if ($mounted) { Dismount-VHD -Path $vhdPath } }
      finally { if ($restoreService) { Start-Service -Name WslService -ErrorAction Stop } }
    }
    $State.LastCompactReleasedBytes = [Math]::Max([long]0, [long]($before - (Get-Item -LiteralPath $vhdPath).Length))
    $State.PendingCompact = $false
    $result = if ($SkipWindows) { 'WslCompacted' } else { 'ForcedWslStoppedAndCleaned' }
    Write-StorageManualOperation 'Completed' 'Finished' $result $State.LastCompactReleasedBytes
    return $result
  } catch {
    Write-StorageManualOperation 'Failed' 'Failed' $_.Exception.Message
    throw
  }
}

function Request-StorageWslCompact {
  param([bool]$Manual, $State)
  if (Test-StorageBuildBusy $p.Target) { return 'DeferredBuildBusy' }
  if (-not $Manual -and [DateTime]::UtcNow -lt [DateTime]::Parse($State.NextPromptUtc).ToUniversalTime()) { return 'AwaitingPermission' }
  if (-not (Confirm-StorageWslCompact)) {
    $State.NextPromptUtc = [DateTime]::UtcNow.AddHours(24).ToString('o')
    return 'PermissionDeclined'
  }
  return Invoke-StorageForceStopAndClean $true $State
}

function Confirm-StorageWslCompact {
  $shell = New-Object -ComObject WScript.Shell
  try {
    return 1 -eq $shell.Popup("已保存工作，允许清理 WSL 项目调试缓存并关闭所有 WSL 发行版？`nWSL 中的终端、服务、Codex 和构建会立即中断。`n随后清理 Windows 编译产物并压缩 Ubuntu-22.04 磁盘。`n仅本次授权；取消或 60 秒未响应均不执行。", 60, '构建存储管理 — WSL 停止与压缩授权', 0x131)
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
  if (-not $owned) {
    if ($Mode -eq 'ForceStopAndClean') { throw 'Another storage operation is running; WSL was not stopped.' }
    exit 0
  }
  $statePath = Join-Path $p.Root 'state.json'
  $state = if (Test-Path -LiteralPath $statePath) { Get-Content -LiteralPath $statePath -Raw | ConvertFrom-Json } else {
    [pscustomobject]@{ PendingCompact=$false; NextPromptUtc=[DateTime]::MinValue.ToString('o'); LastResult='Ready'; LastCompactReleasedBytes=0; LastRunUtc='' }
  }
  $maintenancePath = Join-Path $p.Root 'maintenance.json'
  Write-StorageJson $maintenancePath @{ Pid=$PID; StartedUtc=[DateTime]::UtcNow.ToString('o') }
  try {
    if ($Mode -eq 'ForceStopAndClean') {
      $state.LastResult = Invoke-StorageForceStopAndClean ([bool]$Confirmed) $state ([bool]$WslOnly)
      return
    }
    if (-not (Test-Path -LiteralPath (Join-Path $p.Root 'active.json')) -and (Test-Path -LiteralPath $p.Vhd)) {
      # Interrupted migration: keep the image and original cache. Manual cleanup
      # bypasses migration entirely and still works on the original plain target.
      $state.LastResult = 'CacheMigrationPending'
      return
    }
    Initialize-StorageCache
    if (-not (Test-Path -LiteralPath (Join-Path $p.Root 'active.json'))) { $state.LastResult='DeferredBuildBusy'; return }
    $snapshot = Get-StorageSnapshot
    if ($snapshot.Decision.CompactWsl -or $Mode -eq 'RequestCompact') { $state.PendingCompact = $true }
    if ($snapshot.Decision.Reclaim -or $Mode -eq 'Clean') {
      $state.LastResult = Clear-StorageCache ($Mode -eq 'Clean' -or $snapshot.DFreeBytes -lt $p.MinimumFree -or $snapshot.WslBytes -gt $p.WslLimit)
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
