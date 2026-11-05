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

# Control-flow regressions: no real confirmation, stop, trim, or compact runs here.
$script:checks = 0
$script:prompts = 0
$script:nativeCalls = 0
function Invoke-StorageProcess { $script:nativeCalls++; throw 'A forbidden native operation was reached.' }
function Confirm-StorageWslCompact { $script:prompts++; return $false }
function Get-StorageWorkload { [pscustomobject]@{CodexActive=$true;BuildBusy=$false;WslRunning=$true} }
$state = [pscustomobject]@{NextPromptUtc=[DateTime]::MinValue.ToString('o');PendingCompact=$true;LastCompactReleasedBytes=0}
Assert-StorageTest ((Request-StorageWslCompact $true $state) -eq 'DeferredCodexActive') 'Codex blocks even a manual compact request'
Assert-StorageTest ($script:prompts -eq 0 -and $script:nativeCalls -eq 0) 'No popup or stop during Codex development'
function Get-StorageWorkload { [pscustomobject]@{CodexActive=$false;BuildBusy=$true;WslRunning=$true} }
Assert-StorageTest ((Request-StorageWslCompact $true $state) -eq 'DeferredBuildBusy') 'Build blocks compact'
function Get-StorageWorkload { [pscustomobject]@{CodexActive=$false;BuildBusy=$false;WslRunning=$true} }
Assert-StorageTest ((Request-StorageWslCompact $true $state) -eq 'PermissionDeclined') 'Cancel retains WSL'
Assert-StorageTest ($script:nativeCalls -eq 0 -and $state.PendingCompact) 'Cancel never stops WSL and retains pending request'
Assert-StorageTest ((Request-StorageWslCompact $false $state) -eq 'AwaitingPermission') 'Cancelled automatic prompt backs off for 24 hours'
function Confirm-StorageWslCompact { $script:prompts++; return $true }
function Get-StorageWorkload {
  $script:checks++
  [pscustomobject]@{CodexActive=($script:checks -gt 1);BuildBusy=$false;WslRunning=$true}
}
Assert-StorageTest ((Request-StorageWslCompact $true $state) -eq 'DeferredCodexActive') 'Codex starting during consent cancels stop'
Assert-StorageTest ($script:nativeCalls -eq 0) 'No stop after the post-consent guard rejects'
Write-Output "$passed passed, 0 failed"
