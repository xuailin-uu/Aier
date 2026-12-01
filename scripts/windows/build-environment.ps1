param([switch]$PrintCmd)

$ErrorActionPreference = 'Stop'
$buildRoot = 'D:\DeveloperToolbox'
if (-not (Test-Path -LiteralPath 'D:\' -PathType Container)) {
  throw 'The D: build volume is unavailable; refusing to write build artifacts to C:.'
}

$storageRoot = Join-Path $buildRoot 'storage-guard'
if (Test-Path -LiteralPath (Join-Path $storageRoot 'maintenance.json')) {
  throw 'Storage maintenance is active or needs recovery; refusing a concurrent build.'
}
if (Test-Path -LiteralPath (Join-Path $storageRoot 'active.json')) {
  $cacheVolume = Get-Volume -FilePath (Join-Path $buildRoot 'cargo-target\') -ErrorAction Stop
  if ($cacheVolume.FileSystemLabel -ne 'ToolboxBuildCache' -or $cacheVolume.Size -gt 150GB -or $cacheVolume.Size -lt 149GB) {
    throw 'The capped Cargo volume is unavailable; refusing an uncapped fallback.'
  }
  if ($cacheVolume.SizeRemaining -lt 2GB) {
    throw 'Cargo cache has less than 2 GiB free; open Build Storage Manager to check usage and run maintenance manually.'
  }
}

# Keep compiler/linker scratch files and validation caches off the system drive.
$values = [ordered]@{
  TOOLBOX_BUILD_ROOT = $buildRoot
  CARGO_TARGET_DIR = Join-Path $buildRoot 'cargo-target'
  CARGO_INCREMENTAL = '0'
  # Keep the user-selected concurrency limit for native builds.
  CARGO_BUILD_JOBS = '12'
  TEMP = Join-Path $buildRoot 'temp'
  TMP = Join-Path $buildRoot 'temp'
  NPM_CONFIG_STORE_DIR = 'D:\.pnpm-store'
  NPM_CONFIG_CACHE = Join-Path $buildRoot 'cache\native-node'
  UV_CACHE_DIR = Join-Path $buildRoot 'cache\uv'
  NODE_COMPILE_CACHE = Join-Path $buildRoot 'cache\node'
}
foreach ($directory in @($buildRoot, $values.TEMP, $values.UV_CACHE_DIR, $values.NODE_COMPILE_CACHE)) {
  New-Item -ItemType Directory -Path $directory -Force | Out-Null
}
foreach ($entry in $values.GetEnumerator()) {
  [Environment]::SetEnvironmentVariable($entry.Key, $entry.Value, 'Process')
}

# Batch callers import only these fixed, validated assignments, never the host environment.
if ($PrintCmd) {
  foreach ($entry in $values.GetEnumerator()) {
    Write-Output ('set "{0}={1}"' -f $entry.Key, $entry.Value)
  }
}
