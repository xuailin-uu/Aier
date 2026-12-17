$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
. (Join-Path $PSScriptRoot 'maintain-build-storage.ps1')
$passed = 0
function Assert-StorageTest {
  param([bool]$Condition, [string]$Name)
  if (-not $Condition) { throw "FAIL: $Name" }
  $script:passed++
}
Assert-StorageTest (-not (Get-BuildStorageDecision 124GB 100GB 300GB).Reclaim) 'No trigger below build high water, exact D/WSL boundaries'
Assert-StorageTest (Get-BuildStorageDecision 125GB 200GB 100GB).Reclaim '125 GiB triggers reclaim'
Assert-StorageTest (Get-BuildStorageDecision 150GB 200GB 100GB).Reclaim 'Hard limit triggers reclaim'
Assert-StorageTest (Get-BuildStorageDecision 1GB (100GB-1) 100GB).Reclaim 'Below 100 GiB free triggers reclaim'
Assert-StorageTest (Get-BuildStorageDecision 1GB 200GB (300GB+1)).CompactWsl 'Above 300 GiB WSL requests compact'
Assert-StorageTest (Get-BuildStorageDecision 1GB 200GB 100GB $true).CompactWsl 'Pending compact survives pressure recovery'
$thrown = $false
try { Get-BuildStorageDecision -1 0 0 | Out-Null } catch { $thrown=$true }
Assert-StorageTest $thrown 'Invalid measurements fail closed'

$fixture = Join-Path 'D:\DeveloperToolbox\temp' ('storage-tests-' + [guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Path $fixture -Force | Out-Null
try {
  $json = Join-Path $fixture 'atomic.json'
  Write-StorageJson $json @{Generation=1}
  Write-StorageJson $json @{Generation=2}
  Assert-StorageTest ((Get-Content -LiteralPath $json -Raw | ConvertFrom-Json).Generation -eq 2) 'Atomic status replacement works on Windows PowerShell 5.1'
  $inside = Join-Path $fixture 'inside'
  $outside = Join-Path $fixture 'outside'
  New-Item -ItemType Directory -Path $inside,$outside | Out-Null
  Set-Content -LiteralPath (Join-Path $outside 'preserved.txt') -Value 'preserved'
  $thrown = $false
  try { Remove-StorageTree $outside $inside } catch { $thrown=$true }
  Assert-StorageTest ($thrown -and (Test-Path -LiteralPath (Join-Path $outside 'preserved.txt'))) 'Reject sibling path prefix escape'
  New-Item -ItemType Junction -Path (Join-Path $inside 'linked') -Target $outside | Out-Null
  $thrown=$false
  try { Remove-StorageTree (Join-Path $inside 'linked') $inside } catch { $thrown=$true }
  Assert-StorageTest ($thrown -and (Test-Path -LiteralPath (Join-Path $outside 'preserved.txt'))) 'Refuse directory junction without following it'
  [IO.Directory]::Delete((Join-Path $inside 'linked'))
  Set-Content -LiteralPath (Join-Path $inside 'cache.bin') -Value 'cache'
  Remove-StorageTree (Join-Path $inside 'cache.bin') $inside
  Assert-StorageTest (-not (Test-Path -LiteralPath (Join-Path $inside 'cache.bin'))) 'Delete only allowlisted cache file'
  $thrown=$false
  try { Remove-StorageTree $inside $inside } catch { $thrown=$true }
  Assert-StorageTest $thrown 'Refuse cleanup root itself'
} finally { Remove-Item -LiteralPath $fixture -Recurse -Force }

# Control-flow regressions: all shutdown/mount/compact calls below are mocked.
$script:events = New-Object 'System.Collections.Generic.List[string]'
$script:nativeCalls = 0
$script:prompts = 0
$script:windowsBusy = $false
$script:stillRunning = $false
$script:failCompact = $false
$script:failClean = $false
$script:operationStatus = ''
$forceFixture = Join-Path 'D:\DeveloperToolbox\temp' ('force-clean-tests-' + [guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Path $forceFixture -Force | Out-Null
$script:testDisk = Join-Path $forceFixture 'ext4.vhdx'
[IO.File]::WriteAllBytes($script:testDisk, (New-Object byte[] 100))
$originalClear = (Get-Item Function:Clear-StorageCache).ScriptBlock
$originalPolicy = $p
function Get-StorageWslDiskPath { return $script:testDisk }
function Test-StorageBuildBusy { return $script:windowsBusy }
function Get-StorageWorkload { throw 'Codex/development workload must not be queried.' }
function Invoke-StorageProcess {
  param($File, $Arguments)
  $script:nativeCalls++
  if ($Arguments -like '*wsl-build-storage.py --apply') {
    $script:events.Add('trim')
    return $script:report
  }
  if ($Arguments -ne '--shutdown') { throw "Unexpected subprocess: $Arguments" }
  $script:events.Add('shutdown')
  return ''
}
$script:serviceState='Running'
$script:allowStop=$false
function Get-Service { [pscustomobject]@{Status=$script:serviceState} }
function Stop-Service {
  if ($script:allowStop) { $script:serviceState='Stopped' }
}
function Start-Service { $script:serviceState='Running'; $script:events.Add('restore') }
function Test-AnyStorageWslRunning { $script:events.Add('check-stopped'); return $script:stillRunning }
function Mount-VHD { param($Path,[switch]$ReadOnly,[switch]$NoDriveLetter)
  if (-not $ReadOnly -or -not $NoDriveLetter) { throw 'Mount must be read-only without a drive letter.' }
  $script:events.Add('mount')
}
function Dismount-VHD { param($Path) $script:events.Add('dismount') }
function Optimize-VHD { param($Path,$Mode)
  if ($Path -ne $script:testDisk -or $Mode -ne 'Full') { throw 'Unexpected compaction target.' }
  $script:events.Add('compact')
  if ($script:failCompact) { throw 'fixture compaction failure' }
  [IO.File]::WriteAllBytes($Path, (New-Object byte[] 60))
}
function Clear-StorageCache { param([bool]$Force)
  if (-not $Force) { throw 'Manual action must clear the selected rebuildable profiles.' }
  $script:events.Add('clean')
  if ($script:failClean) { throw 'fixture cleanup failure' }
  return 'Cleaned'
}
function Write-StorageManualOperation { param($Status,$Stage,$Result='', $ReleasedBytes=0)
  $script:operationStatus = $Status
  $script:events.Add('status:' + $Stage)
}
function Confirm-StorageWslCompact { $script:prompts++; return $false }
$state = [pscustomobject]@{NextPromptUtc=[DateTime]::MinValue.ToString('o');PendingCompact=$true;LastCompactReleasedBytes=0}
try {
  $thrown=$false
  try { Invoke-StorageForceStopAndClean $false $state | Out-Null } catch { $thrown=$true }
  Assert-StorageTest ($thrown -and $script:nativeCalls -eq 0 -and $script:events.Count -eq 0) 'No saved-work confirmation means no shutdown or cleanup'
  Assert-StorageTest ((Request-StorageWslCompact $true $state) -eq 'PermissionDeclined') 'Cancel retains WSL'
  Assert-StorageTest ($script:nativeCalls -eq 0 -and $state.PendingCompact) 'Cancel cannot reach shutdown or clear pending request'
  Assert-StorageTest ((Request-StorageWslCompact $false $state) -eq 'AwaitingPermission') 'Automatic prompts back off after cancel'
  $script:windowsBusy=$true
  Assert-StorageTest ((Invoke-StorageForceStopAndClean $true $state) -eq 'DeferredBuildBusy') 'Windows build retains its protection'
  Assert-StorageTest ($script:nativeCalls -eq 0 -and $script:operationStatus -eq 'Deferred') 'Build busy never stops WSL'
  $script:report='{"status":"busy"}'
  Assert-StorageTest ((Invoke-StorageForceStopAndClean $true $state $true) -eq 'DeferredBuildBusy' -and -not $script:events.Contains('shutdown')) 'WSL busy preserves session'
  $script:report='{"status":"failed"}'
  $thrown=$false
  try { Invoke-StorageForceStopAndClean $true $state $true } catch { $thrown=$true }
  Assert-StorageTest ($thrown -and -not $script:events.Contains('shutdown')) 'Trim failure prevents shutdown'
  $script:report='{"status":"cleaned"}'
  $script:events.Clear()
  Assert-StorageTest ((Invoke-StorageForceStopAndClean $true $state $true) -eq 'WslCompacted' -and -not $script:events.Contains('clean')) 'WSL only preserves Windows build'
  Assert-StorageTest ($script:events.Contains('trim') -and $script:events.IndexOf('trim') -lt $script:events.IndexOf('shutdown')) 'Trim before shutdown'
  [IO.File]::WriteAllBytes($script:testDisk, (New-Object byte[] 100))
  $script:windowsBusy=$false; $script:events.Clear()
  Assert-StorageTest ((Invoke-StorageForceStopAndClean $true $state) -eq 'ForcedWslStoppedAndCleaned') 'Confirmed force workflow completes without querying Codex'
  Assert-StorageTest (($script:events.IndexOf('shutdown') -lt $script:events.IndexOf('clean')) -and ($script:events.IndexOf('check-stopped') -lt $script:events.IndexOf('clean'))) 'Shutdown and stopped verification precede deletion'
  Assert-StorageTest (($script:events.IndexOf('mount') -lt $script:events.IndexOf('clean')) -and ($script:events.IndexOf('clean') -lt $script:events.IndexOf('compact'))) 'Restart barrier and cleanup precede compaction'
  Assert-StorageTest ($script:events.Contains('dismount') -and $script:operationStatus -eq 'Completed') 'Disk detached before reporting completion'
  Assert-StorageTest (-not $state.PendingCompact -and $state.LastCompactReleasedBytes -eq 40) 'Released bytes and completed state recorded'
  $script:stillRunning=$true; $script:events.Clear(); $thrown=$false
  try { Invoke-StorageForceStopAndClean $true $state | Out-Null } catch { $thrown=$true }
  Assert-StorageTest ($thrown -and -not $script:events.Contains('clean') -and -not $script:events.Contains('mount')) 'Failed shutdown blocks all cleanup'
  Assert-StorageTest ($script:operationStatus -eq 'Failed') 'Shutdown failure is persisted'
  $script:allowStop=$true; $script:events.Clear()
  Assert-StorageTest ((Invoke-StorageForceStopAndClean $true $state $true) -eq 'WslCompacted' -and $script:events.IndexOf('restore') -gt $script:events.IndexOf('dismount')) 'Reconnect handled and service restored'
  $script:stillRunning=$false; $script:failClean=$true; $script:events.Clear(); $thrown=$false
  try { Invoke-StorageForceStopAndClean $true $state | Out-Null } catch { $thrown=$true }
  Assert-StorageTest ($thrown -and $script:events.Contains('dismount') -and -not $script:events.Contains('compact')) 'Cleanup failure detaches disk and prevents compaction'
  $script:failClean=$false; $script:failCompact=$true; $script:events.Clear(); $thrown=$false
  try { Invoke-StorageForceStopAndClean $true $state | Out-Null } catch { $thrown=$true }
  Assert-StorageTest ($thrown -and $script:events.Contains('dismount') -and $script:operationStatus -eq 'Failed') 'Compaction failure detaches disk and reports failure'

  # Real scoped deletion only inside an isolated fixture; no active.json or VHD required.
  $target = Join-Path $forceFixture 'cargo-target'
  New-Item -ItemType Directory -Path (Join-Path $target 'debug'),(Join-Path $target 'release'),(Join-Path $target 'business') -Force | Out-Null
  Set-Content (Join-Path $target 'debug\cache.bin') 'debug'
  Set-Content (Join-Path $target 'release\cache.bin') 'release'
  Set-Content (Join-Path $target 'business\preserved.txt') 'business'
  $p = [pscustomobject]@{Root=$forceFixture;Target=$target;ReclaimTo=0;Vhd=(Join-Path $forceFixture 'orphan.vhdx')}
  Set-Content $p.Vhd 'preserved interrupted image'
  $result = & $originalClear $true
  Assert-StorageTest ($result -eq 'Cleaned' -and -not (Test-Path (Join-Path $target 'debug\cache.bin')) -and -not (Test-Path (Join-Path $target 'release\cache.bin'))) 'Plain Cargo cache clears without migration'
  Assert-StorageTest ((Test-Path (Join-Path $target 'business\preserved.txt')) -and (Test-Path $p.Vhd)) 'Business data and interrupted VHD preserved'
  Assert-StorageTest (Test-Path (Join-Path $target 'debug\.cargo-lock')) 'Cargo lock inode retained'
  $outside = Join-Path $forceFixture 'outside'
  New-Item -ItemType Directory -Path $outside -Force | Out-Null
  Set-Content (Join-Path $outside 'preserved.txt') 'preserved'
  Remove-Item -LiteralPath (Join-Path $target 'release\.cargo-lock')
  [IO.Directory]::Delete((Join-Path $target 'release'))
  New-Item -ItemType Junction -Path (Join-Path $target 'release') -Target $outside | Out-Null
  $thrown=$false
  try { & $originalClear $true | Out-Null } catch { $thrown=$true }
  Assert-StorageTest ($thrown -and (Test-Path (Join-Path $outside 'preserved.txt'))) 'Profile junction refused before opening its Cargo lock'
  [IO.Directory]::Delete((Join-Path $target 'release'))
} finally {
  $p = $originalPolicy
  Remove-Item -LiteralPath $forceFixture -Recurse -Force
}
Write-Output "$passed passed, 0 failed"
