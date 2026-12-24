param(
  [Parameter(Mandatory)][string]$Destination,
  [switch]$Offline
)
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'build-environment.ps1')

$Destination = [IO.Path]::GetFullPath($Destination)
if (-not $Destination.StartsWith("$env:TOOLBOX_BUILD_ROOT\", [StringComparison]::OrdinalIgnoreCase)) {
  throw 'ConPTY must be staged under the Windows build root.'
}
$version = '1.25.261218001'
$package = "microsoft.windows.console.conpty.$version.nupkg"
$packageHash = '86e2d70f26646b6d717471d31d3c66651de9c2d96fd3e893a798e1682c9054ed'
$files = [ordered]@{
  'build/native/runtimes/x64/OpenConsole.exe' = 'df8593637a0609b291633c5652bdf887b3d7375c2e68194f56a6593525744980'
  'runtimes/win-x64/native/conpty.dll' = '0942fb3251d93a0da10fdb14a67addd841ed884fa2e3198edebcf11a226d6a12'
}

function Test-ConPtyFile([string]$Path, [string]$Hash) {
  if (-not (Test-Path -LiteralPath $Path)) { return $false }
  if ((Get-FileHash -LiteralPath $Path -Algorithm SHA256).Hash -ne $Hash) {
    throw "Unexpected ConPTY file, refusing to overwrite: $Path"
  }
  return $true
}

function Publish-ConPtyFile([string]$TempFile, [string]$Target, [string]$Hash) {
  if (-not (Test-ConPtyFile $TempFile $Hash)) { throw "Missing file: $TempFile" }
  try { [IO.File]::Move($TempFile, $Target) }
  catch [IO.IOException] {
    # Concurrent dev and release builds may have published the same file.
    if (-not (Test-ConPtyFile $Target $Hash)) { throw }
  }
}

$missing = foreach ($entry in $files.Keys) {
  $target = Join-Path $Destination ([IO.Path]::GetFileName($entry))
  if (-not (Test-ConPtyFile $target $files[$entry])) { $entry }
}
if (-not $missing) { return }

$cache = Join-Path $env:TOOLBOX_BUILD_ROOT 'cache\conpty'
$archive = Join-Path $cache $package
[void][IO.Directory]::CreateDirectory($cache)
if (-not (Test-ConPtyFile $archive $packageHash)) {
  if ($Offline) { throw "Offline build requires the cached package: $archive" }
  $url = "https://api.nuget.org/v3-flatcontainer/microsoft.windows.console.conpty/$version/$package"
  $download = Join-Path $cache ([IO.Path]::GetRandomFileName())
  try {
    Invoke-WebRequest -UseBasicParsing -Uri $url -OutFile $download
    Publish-ConPtyFile $download $archive $packageHash
  } finally { [IO.File]::Delete($download) }
}

Add-Type -AssemblyName System.IO.Compression.FileSystem
[void][IO.Directory]::CreateDirectory($Destination)
$zip = [IO.Compression.ZipFile]::OpenRead($archive)
try {
  foreach ($entry in $missing) {
    $target = Join-Path $Destination ([IO.Path]::GetFileName($entry))
    $tempFile = Join-Path $Destination ([IO.Path]::GetRandomFileName())
    try {
      [IO.Compression.ZipFileExtensions]::ExtractToFile($zip.GetEntry($entry), $tempFile)
      Publish-ConPtyFile $tempFile $target $files[$entry]
    } finally { [IO.File]::Delete($tempFile) }
  }
} finally { $zip.Dispose() }
