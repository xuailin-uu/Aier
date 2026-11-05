Set-StrictMode -Version Latest

function Get-BuildStoragePolicy {
  # Fixed allowlist: callers cannot supply paths to an elevated cleanup task.
  [pscustomobject]@{
    Version = 1
    Root = 'D:\DeveloperToolbox\storage-guard'
    Target = 'D:\DeveloperToolbox\cargo-target'
    Vhd = 'D:\DeveloperToolbox\storage-guard\cargo-cache.vhdx'
    Distro = 'Ubuntu-22.04'
    WslRoot = 'D:\WSL\Ubuntu-22.04'
    HardLimit = 150GB
    ReclaimAt = 125GB
    ReclaimTo = 100GB
    MinimumFree = 100GB
    WslLimit = 300GB
    TaskName = 'DeveloperToolbox-BuildStorage'
  }
}

function Get-BuildStorageDecision {
  param([long]$BuildBytes, [long]$FreeBytes, [long]$WslBytes, [bool]$PendingCompact = $false)
  $p = Get-BuildStoragePolicy
  if ($BuildBytes -lt 0 -or $FreeBytes -lt 0 -or $WslBytes -lt 0) { throw 'Invalid storage measurement.' }
  $reasons = @()
  if ($BuildBytes -ge $p.ReclaimAt) { $reasons += 'build-high-water' }
  if ($FreeBytes -lt $p.MinimumFree) { $reasons += 'd-low-space' }
  if ($WslBytes -gt $p.WslLimit) { $reasons += 'wsl-high-water' }
  [pscustomobject]@{
    Reclaim = $reasons.Count -gt 0
    CompactWsl = $PendingCompact -or ($FreeBytes -lt $p.MinimumFree) -or ($WslBytes -gt $p.WslLimit)
    Reasons = $reasons
  }
}

function Assert-StoragePlainPath {
  param([string]$Path)
  $current = [IO.Path]::GetFullPath($Path)
  while ($current) {
    if (Test-Path -LiteralPath $current) {
      $item = Get-Item -LiteralPath $current -Force
      if ($item.Attributes -band [IO.FileAttributes]::ReparsePoint) { throw "Reparse point refused: $current" }
    }
    $parent = [IO.Path]::GetDirectoryName($current.TrimEnd('\'))
    if ($parent -eq $current) { break }
    $current = $parent
  }
}

function Get-StorageTreeBytes {
  param([string]$Path, [switch]$AllowRootMount)
  if (-not (Test-Path -LiteralPath $Path)) { return [long]0 }
  if ($AllowRootMount) { Assert-StoragePlainPath (Split-Path $Path -Parent) }
  else { Assert-StoragePlainPath $Path }
  $bytes = [long]0
  $files = 0
  $deadline = [DateTime]::UtcNow.AddMinutes(2)
  $queue = New-Object 'System.Collections.Generic.Queue[string]'
  $queue.Enqueue($Path)
  while ($queue.Count) {
    if ($queue.Count -gt 50000 -or $files -gt 500000 -or [DateTime]::UtcNow -gt $deadline) { throw 'Storage scan exceeded its bounded resource budget.' }
    foreach ($item in Get-ChildItem -LiteralPath $queue.Dequeue() -Force -ErrorAction Stop) {
      if ($item.Attributes -band [IO.FileAttributes]::ReparsePoint) { throw "Reparse point refused: $($item.FullName)" }
      if ($item.PSIsContainer) { $queue.Enqueue($item.FullName) } else { $bytes += $item.Length; $files++ }
    }
  }
  return $bytes
}

function Remove-StorageTree {
  param([string]$Path, [string]$AllowedRoot)
  # The root may be our verified volume mount; every child must be a plain path.
  $root = [IO.Path]::GetFullPath($AllowedRoot).TrimEnd('\')
  $full = [IO.Path]::GetFullPath($Path).TrimEnd('\')
  if (-not $full.StartsWith($root + '\', [StringComparison]::OrdinalIgnoreCase)) { throw 'Cleanup escaped its allowlist.' }
  if (-not (Test-Path -LiteralPath $full)) { return }
  $relative = $full.Substring($root.Length + 1)
  $cursor = $root
  foreach ($part in $relative.Split('\')) {
    $cursor = Join-Path $cursor $part
    if ((Get-Item -LiteralPath $cursor -Force).Attributes -band [IO.FileAttributes]::ReparsePoint) { throw 'Cleanup refused a reparse point.' }
  }
  $item = Get-Item -LiteralPath $full -Force
  if ($item.PSIsContainer) {
    foreach ($child in Get-ChildItem -LiteralPath $full -Force) { Remove-StorageTree $child.FullName $root }
  }
  # Never ask Remove-Item to follow links recursively.
  Remove-Item -LiteralPath $full -Force -ErrorAction Stop
}

function Test-StorageBuildBusy {
  param([string]$Target)
  # Fail closed if process enumeration is unavailable; no forced process kills.
  $processes = @(Get-CimInstance Win32_Process -ErrorAction Stop)
  foreach ($process in $processes) {
    if ($process.Name -match '^(cargo|rustc|rustdoc|clippy-driver|link|lld-link)\.exe$') { return $true }
    if ($process.ExecutablePath -and $process.ExecutablePath.StartsWith($Target + '\', [StringComparison]::OrdinalIgnoreCase)) { return $true }
  }
  return $false
}

function Write-StorageJson {
  param([string]$Path, $Value)
  $temporary = $Path + '.new'
  $Value | ConvertTo-Json -Depth 8 | Set-Content -LiteralPath $temporary -Encoding UTF8
  if (Test-Path -LiteralPath $Path) {
    # PS 5.1 binds a null string argument as an empty backup path. Use a real
    # same-volume backup so both atomic replacement and crash recovery work.
    $backup = $Path + '.previous'
    [IO.File]::Replace($temporary, $Path, $backup)
    if (Test-Path -LiteralPath $backup) { Remove-Item -LiteralPath $backup -Force }
  }
  else { [IO.File]::Move($temporary, $Path) }
}
