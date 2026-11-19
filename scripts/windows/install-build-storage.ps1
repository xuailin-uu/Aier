param()
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
trap {
  try {
    @{ Error=$_.Exception.Message; Timestamp=[DateTime]::UtcNow.ToString('o') } | ConvertTo-Json | Set-Content -LiteralPath 'D:\DeveloperToolbox\storage-guard\install-error.json' -Encoding UTF8
  } catch { }
  exit 1
}
. (Join-Path $PSScriptRoot 'build-storage-policy.ps1')
$p = Get-BuildStoragePolicy
$identity = [Security.Principal.WindowsIdentity]::GetCurrent()
if (-not ([Security.Principal.WindowsPrincipal]$identity).IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)) { throw 'Installation requires Windows UAC administrator approval.' }
$installMutex = New-Object Threading.Mutex($false, 'Local\DeveloperToolbox-BuildStorage')
$installOwned = $false
try { $installOwned = $installMutex.WaitOne(0) } catch [Threading.AbandonedMutexException] { $installOwned = $true }
if (-not $installOwned) { throw 'Storage maintenance is running; installation deferred.' }
Assert-StoragePlainPath $p.Root
New-Item -ItemType Directory -Path $p.Root -Force | Out-Null

# Elevated maintenance must never execute installed scripts writable by a normal user.
$acl = New-Object Security.AccessControl.DirectorySecurity
$acl.SetAccessRuleProtection($true, $false)
$admins = New-Object Security.Principal.SecurityIdentifier('S-1-5-32-544')
$system = New-Object Security.Principal.SecurityIdentifier('S-1-5-18')
$owner = $identity.User
$acl.SetOwner($admins)
foreach ($sid in @($admins, $system)) {
  $acl.AddAccessRule((New-Object Security.AccessControl.FileSystemAccessRule($sid, 'FullControl', 'ContainerInherit,ObjectInherit', 'None', 'Allow')))
}
$acl.AddAccessRule((New-Object Security.AccessControl.FileSystemAccessRule($owner, 'ReadAndExecute', 'ContainerInherit,ObjectInherit', 'None', 'Allow')))
Set-Acl -LiteralPath $p.Root -AclObject $acl
foreach ($file in @('build-storage-policy.ps1', 'maintain-build-storage.ps1', 'install-build-storage.ps1')) {
  if ($PSScriptRoot -ine $p.Root) { Copy-Item -LiteralPath (Join-Path $PSScriptRoot $file) -Destination (Join-Path $p.Root $file) -Force }
}
$helper = Join-Path $PSScriptRoot '..\wsl-build-storage.py'
if (Test-Path -LiteralPath $helper) { Copy-Item -LiteralPath $helper -Destination (Join-Path $p.Root 'wsl-build-storage.py') -Force }
if (-not (Test-Path -LiteralPath (Join-Path $p.Root 'wsl-build-storage.py'))) { throw 'WSL safety helper is missing.' }
# Seal pre-existing child ACLs as well, not only newly created files.
& "$env:SystemRoot\System32\icacls.exe" ($p.Root + '\*') /reset /T /Q | Out-Null
if ($LASTEXITCODE -ne 0) { throw 'Could not seal storage task files.' }
Set-Acl -LiteralPath $p.Root -AclObject $acl

$legacyTask = Get-ScheduledTask -TaskPath '\' -ErrorAction Stop | Where-Object TaskName -eq $p.TaskName
if ($legacyTask -and $legacyTask.State -ne 'Disabled') {
  $legacyTask | Disable-ScheduledTask -ErrorAction Stop | Out-Null
}
Write-StorageJson (Join-Path $p.Root 'installed.json') @{ Version=1; InstalledUtc=[DateTime]::UtcNow.ToString('o'); LimitBytes=$p.HardLimit; ReclaimAtBytes=$p.ReclaimAt }
$installMutex.ReleaseMutex()
$installMutex.Dispose()
if (Test-Path -LiteralPath (Join-Path $p.Root 'install-error.json')) { Remove-Item -LiteralPath (Join-Path $p.Root 'install-error.json') -Force }
