param(
  [Parameter(Mandatory)]
  [string]$ManifestPath,
  [Parameter(Mandatory)]
  [string]$Repository,
  [string]$ReleaseNotesPath,
  [switch]$Validation
)
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'build-environment.ps1')

if ($Repository -notmatch '^[A-Za-z0-9-]+/[A-Za-z0-9_.-]+$' -or
    ($Repository.Split('/')[1] -in @('.', '..'))) {
  throw 'Use a GitHub release repository in owner/name form.'
}
$manifestFile = Get-Item -LiteralPath $ManifestPath
$releaseRoot = Join-Path $env:TOOLBOX_BUILD_ROOT 'release'
if (-not $manifestFile.FullName.StartsWith("$releaseRoot\", [StringComparison]::OrdinalIgnoreCase)) {
  throw 'Updater assets must come from a Windows release directory.'
}
$directory = $manifestFile.DirectoryName
$manifest = Get-Content -LiteralPath $manifestFile.FullName -Encoding UTF8 -Raw | ConvertFrom-Json
$expectedIdentifier = if ($Validation) { 'com.toolsdesktop.app.validation' } else { 'com.toolsdesktop.app' }
$isBeta = $manifest.version -cmatch '^(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)-beta\.[1-9][0-9]*$'
if ($manifest.schemaVersion -ne 1 -or $manifest.validation -ne [bool]$Validation -or
    $manifest.headlessValidation -ne $false -or $manifest.productName -cne 'Aier' -or
    $manifest.identifier -cne $expectedIdentifier -or $manifest.target -cne 'x86_64-pc-windows-msvc' -or
    (-not $isBeta -and $manifest.version -cnotmatch '^(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)$') -or
    $manifest.installer -cne "Aier-$($manifest.version)-Setup.exe") {
  throw 'The manifest does not describe a standard Windows x64 stable or beta installer for this channel.'
}

$installer = $manifest.installer
$setup = Get-Item -LiteralPath (Join-Path $directory $installer)
if ($setup.VersionInfo.ProductName -cne 'Aier' -or $setup.VersionInfo.ProductVersion -cne $manifest.version -or
    $setup.VersionInfo.InternalName -cne $expectedIdentifier) {
  throw 'The installer executable does not match the product, version and update channel.'
}
$signatureAsset = "$installer.sig"
$hashes = foreach ($name in @($installer, $signatureAsset)) {
  $entries = @($manifest.artifacts | Where-Object { $_.path -ceq $name })
  if ($entries.Count -ne 1) { throw "Missing unique manifest record for $name." }
  $file = Get-Item -LiteralPath (Join-Path $directory $name)
  if (($file.Attributes -band [IO.FileAttributes]::ReparsePoint) -ne 0 -or
      $file.Length -ne $entries[0].bytes) {
    throw "The staged asset does not match its manifest: $name."
  }
  $digest = (Get-FileHash -LiteralPath $file.FullName -Algorithm SHA256).Hash.ToLowerInvariant()
  if ($digest -cne $entries[0].sha256) { throw "The staged asset changed: $name." }
  "$digest  $name"
}
$signature = (Get-Content -LiteralPath (Join-Path $directory $signatureAsset) -Encoding UTF8 -Raw).Trim()
if ($signature -cnotmatch '^[A-Za-z0-9+/]+={0,2}$' -or $signature.Length % 4 -ne 0) {
  throw 'Expected the content of a Tauri updater signature file.'
}

$tag = "v$($manifest.version)"
$metadata = [ordered]@{
  version = $manifest.version
  pub_date = [DateTimeOffset]::UtcNow.ToString('o')
  platforms = [ordered]@{
    'windows-x86_64' = [ordered]@{
      url = "https://github.com/$Repository/releases/download/$tag/$installer"
      signature = $signature
    }
  }
}
if ($ReleaseNotesPath) {
  $metadata.notes = Get-Content -LiteralPath $ReleaseNotesPath -Encoding UTF8 -Raw
}
$checksumPath = Join-Path $directory 'SHA256SUMS.txt'
$metadataPath = Join-Path $directory 'latest.json'
if ((Test-Path -LiteralPath $metadataPath) -or (Test-Path -LiteralPath $checksumPath)) {
  throw 'GitHub release assets have already been prepared for this build.'
}
[IO.File]::WriteAllLines($checksumPath, [string[]]$hashes, [Text.UTF8Encoding]::new($false))
# Prereleases are installed manually. Keep them out of the stable updater feed.
if ($isBeta) {
  Write-Host "Prepared GitHub beta assets for $tag at $directory"
  return
}
$pending = Join-Path $directory '.latest.json.pending'
[IO.File]::WriteAllText($pending, ($metadata | ConvertTo-Json -Depth 5), [Text.UTF8Encoding]::new($false))
[IO.File]::Move($pending, $metadataPath)
Write-Host "Prepared GitHub release assets for $tag at $directory"
