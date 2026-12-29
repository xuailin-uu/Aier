param(
  [string]$SourceRevision,
  [switch]$OfflineDependencies,
  [switch]$OfflineInstaller,
  [switch]$Validation,
  [switch]$HeadlessValidation,
  [string]$UpdateRepository,
  [switch]$ValidationUpdateBaseline,
  [string]$UpdaterPublicKeyFile,
  [string]$ReleaseNotesPath
)
$ErrorActionPreference = 'Stop'

. (Join-Path $PSScriptRoot 'build-environment.ps1')
. (Join-Path $PSScriptRoot 'agent-toolchain.ps1')

$projectRoot = (Resolve-Path (Join-Path $PSScriptRoot '..\..')).ProviderPath
if ([IO.Path]::GetPathRoot($projectRoot) -ine 'D:\') {
  throw 'Windows release builds require a Windows checkout on D:.'
}

$cargoBin = Join-Path $env:USERPROFILE '.cargo\bin'
$rustc = Join-Path $cargoBin 'rustc.exe'
$winTarget = 'x86_64-pc-windows-msvc'
$windowsPnpmVersion = '11.14.0'
$resourceFiles = @(
  'node.exe', 'runtime.mjs', 'runtime.mjs.LEGAL.txt', 'THIRD-PARTY-LICENSES.txt',
  'skills-cli/package.json', 'skills-cli/bin/cli.mjs'
)

function Read-ReleaseJson([string]$relativePath) {
  Get-Content -LiteralPath (Join-Path $projectRoot $relativePath) -Raw -Encoding UTF8 |
    ConvertFrom-Json
}

function Copy-ReleaseFile([string]$source, [string]$relativePath) {
  $destination = Join-Path $stage $relativePath
  New-Item -ItemType Directory -Force -Path (Split-Path -Parent $destination) | Out-Null
  Copy-Item -LiteralPath $source -Destination $destination
  [ordered]@{
    path = $relativePath
    bytes = (Get-Item -LiteralPath $destination).Length
    sha256 = (Get-FileHash -LiteralPath $destination -Algorithm SHA256).Hash.ToLowerInvariant()
  }
}

Push-Location $projectRoot
try {
  if ($UpdaterPublicKeyFile -and -not $UpdateRepository) {
    $UpdateRepository = 'xuailin-uu/Aier'
  }
  if ($HeadlessValidation -and (-not $Validation -or $UpdateRepository)) {
    throw 'Headless validation requires -Validation and cannot use a GitHub update channel.'
  }
  if ($UpdateRepository -and -not $UpdaterPublicKeyFile) {
    throw 'An update release requires its updater public key.'
  }
  if ($ValidationUpdateBaseline -and (-not $Validation -or -not $UpdateRepository)) {
    throw 'An unsigned updater baseline is available only for isolated update validation.'
  }
  if ($UpdateRepository) {
    if ($OfflineInstaller -or (-not $env:TAURI_SIGNING_PRIVATE_KEY -and -not $ValidationUpdateBaseline) -or
        $UpdateRepository -notmatch '^[A-Za-z0-9-]+/[A-Za-z0-9_.-]+$' -or
        ($UpdateRepository.Split('/')[1] -in @('.', '..'))) {
      throw 'Updater artifacts require the standard setup, a GitHub owner/name and a Tauri signer.'
    }
    $updaterKey = (Get-Content -LiteralPath $UpdaterPublicKeyFile -Encoding UTF8 -Raw).Trim()
    if ($updaterKey -cnotmatch '^[A-Za-z0-9+/]+={0,2}$' -or $updaterKey.Length % 4 -ne 0) {
      throw 'Use the public key file produced by the Tauri signer.'
    }
  }
  if ($SourceRevision -and -not $Validation) {
    throw 'A source revision override is only available for an exported validation checkout.'
  }
  if (-not $SourceRevision) {
    $SourceRevision = (git rev-parse HEAD)
    if ($LASTEXITCODE -ne 0) { throw 'The release source revision could not be read.' }
    $trackedChanges = git status --porcelain --untracked-files=no
    if ($LASTEXITCODE -ne 0) { throw 'The release source status could not be read.' }
    if ($trackedChanges -and -not $Validation) { throw 'Release requires a committed source checkout.' }
  }
  if ($SourceRevision -cnotmatch '^[0-9a-f]{40}$') {
    throw 'The source revision must be a full Git commit ID.'
  }

  $base = Read-ReleaseJson 'src-tauri/tauri.conf.json'
  $packaging = Read-ReleaseJson 'src-tauri/tauri.agent.conf.json'
  $frontend = Read-ReleaseJson 'package.json'
  $agent = Read-ReleaseJson 'agent-runtime/package.json'
  $version = $base.version
  $cargoPackage = [regex]::Match(
    (Get-Content -LiteralPath 'src-tauri/Cargo.toml' -Raw),
    '(?ms)^\[package\]\s*\r?\n(?<body>.*?)(?=^\[|\z)'
  ).Groups['body'].Value
  $cargoVersion = [regex]::Match($cargoPackage, '(?m)^version\s*=\s*"([^"]+)"').Groups[1].Value
  if ($version -notmatch '^[0-9]+\.[0-9]+\.[0-9]+(?:-[0-9A-Za-z.-]+)?$' -or
      $version -cne $frontend.version -or $version -cne $agent.version -or $version -cne $cargoVersion) {
    throw 'Tauri, Cargo, frontend and Agent package versions must match.'
  }
  if ($base.identifier -cne 'com.toolsdesktop.app' -or $base.productName -cne 'Aier' -or $packaging.mainBinaryName -cne 'Aier' -or
      -not $packaging.bundle.active -or @($packaging.bundle.targets).Count -ne 1 -or
      $packaging.bundle.targets[0] -cne 'nsis') {
    throw 'Unexpected Windows release identity or bundle target.'
  }

  $nodeVersion = (Get-Content -LiteralPath '.node-version' -Raw).Trim()
  $toolchain = Get-AgentToolchain $nodeVersion
  $pnpm = Join-Path $toolchain 'pnpm.cmd'
  $env:PATH = "$toolchain;$cargoBin;$env:PATH"
  $actualPnpm = & $env:ComSpec /d /s /c "call `"$pnpm`" --version"
  if ($LASTEXITCODE -ne 0 -or $actualPnpm -cne $windowsPnpmVersion -or
      $frontend.packageManager -cne "pnpm@$windowsPnpmVersion") {
    throw "Expected the locked Windows pnpm $windowsPnpmVersion."
  }
  $rustVersion = & $rustc -vV
  if ($LASTEXITCODE -ne 0 -or $rustVersion -cnotcontains "host: $winTarget") {
    throw "The release requires the $winTarget Rust toolchain."
  }

  $installFlags = if ($OfflineDependencies) { '--offline' } else { '' }
  & $env:ComSpec /d /s /c "call `"$pnpm`" install --frozen-lockfile --store-dir D:\.pnpm-store $installFlags"
  if ($LASTEXITCODE -ne 0) { throw "Locked dependency installation failed with code $LASTEXITCODE." }

  $buildId = "$version-$($SourceRevision.Substring(0,12))-$([Guid]::NewGuid().ToString('N').Substring(0,8))"
  $releaseRoot = Join-Path $env:TOOLBOX_BUILD_ROOT 'release'
  $stage = Join-Path $releaseRoot ".$buildId.pending"
  $published = Join-Path $releaseRoot $buildId
  New-Item -ItemType Directory -Path $stage -Force | Out-Null
  $configArgument = ''
  $productName = $base.productName
  $identifier = $base.identifier
  $releaseOverrides = @{}
  if ($Validation) {
    $identifier = "$identifier.validation"
    $releaseOverrides.identifier = $identifier
    $mainWindow = @{}
    foreach ($property in $base.app.windows[0].PSObject.Properties) {
      $mainWindow[$property.Name] = $property.Value
    }
    $mainWindow.title = $productName
    $mainWindow.visible = -not [bool]$HeadlessValidation
    if ($HeadlessValidation) {
      $mainWindow.dataDirectory = 'D:\DeveloperToolbox\release-validation\webview'
    }
    $releaseOverrides.app = @{ windows = @($mainWindow) }
  }
  if ($OfflineInstaller) {
    $releaseOverrides.bundle = @{ windows = @{ webviewInstallMode = @{ type = 'offlineInstaller'; silent = $true } } }
  }
  if ($UpdateRepository) {
    $releaseOverrides.bundle = @{ createUpdaterArtifacts = -not [bool]$ValidationUpdateBaseline }
    $releaseOverrides.plugins = @{
      updater = @{
        pubkey = $updaterKey
        endpoints = @("https://github.com/$UpdateRepository/releases/latest/download/latest.json")
        windows = @{ installMode = 'passive' }
      }
    }
  }
  if ($HeadlessValidation) {
    if (-not $releaseOverrides.plugins) { $releaseOverrides.plugins = @{} }
    $releaseOverrides.plugins.aierValidation = @{ headless = $true }
  }
  if ($releaseOverrides.Count -gt 0) {
    $configPath = Join-Path $stage 'release-overrides.json'
    $overrideJson = $releaseOverrides | ConvertTo-Json -Depth 6
    [IO.File]::WriteAllText($configPath, $overrideJson, [Text.UTF8Encoding]::new($false))
    $configArgument = "--config `"$configPath`""
  }

  $releaseLock = [Threading.Mutex]::new($false, 'Local\AierReleaseBuild')
  $ownsReleaseLock = $false
  try {
    try { $ownsReleaseLock = $releaseLock.WaitOne(0) }
    catch [Threading.AbandonedMutexException] { $ownsReleaseLock = $true }
    if (-not $ownsReleaseLock) { throw 'Another desktop release build is active.' }
    $started = [DateTime]::UtcNow
    $priorIndexService = $env:AIER_INDEX_SERVICE
    $priorReleaseFlag = $env:TOOLBOX_RELEASE_BUILD
    $priorConPtyOffline = $env:TOOLBOX_CONPTY_OFFLINE
    try {
      if ($Validation) {
        # Validation installs never register or remove the production service.
        $env:AIER_INDEX_SERVICE = $null
      } else {
        & cargo build --locked --manifest-path src-tauri/Cargo.toml --release -p toolbox-file-index --bin aier-index-service
        if ($LASTEXITCODE -ne 0) { throw 'Failed to build the isolated NTFS journal service.' }
        $env:AIER_INDEX_SERVICE = Join-Path $env:CARGO_TARGET_DIR 'release\aier-index-service.exe'
        if (-not (Test-Path -LiteralPath $env:AIER_INDEX_SERVICE -PathType Leaf)) {
          throw 'Missing NTFS journal service executable.'
        }
      }
      $env:TOOLBOX_RELEASE_BUILD = '1'
      $env:TOOLBOX_CONPTY_OFFLINE = if ($OfflineDependencies) { "1" } else { "0" }
      & $env:ComSpec /d /s /c "call `"$pnpm`" tauri:build --ci $configArgument"
      if ($LASTEXITCODE -ne 0) { throw "Tauri build failed with code $LASTEXITCODE." }
    } finally {
      $env:AIER_INDEX_SERVICE = $priorIndexService
      $env:TOOLBOX_RELEASE_BUILD = $priorReleaseFlag
      $env:TOOLBOX_CONPTY_OFFLINE = $priorConPtyOffline
    }

    $buildOutput = Join-Path $env:CARGO_TARGET_DIR 'release'
    $binaryName = "$($packaging.mainBinaryName).exe"
    $setupName = "${productName}_${version}_x64-setup.exe"
    $setup = Get-Item -LiteralPath (Join-Path $buildOutput "bundle\nsis\$setupName")
    if ($setup.Length -eq 0 -or $setup.LastWriteTimeUtc -lt $started) {
      throw 'The build returned no fresh NSIS installer for this product and version.'
    }
    $installerName = "Aier-$version-Setup.exe"
    $artifacts = @(
      Copy-ReleaseFile (Join-Path $buildOutput $binaryName) $binaryName
      Copy-ReleaseFile $setup.FullName $installerName
      foreach ($name in @('conpty.dll', 'OpenConsole.exe')) {
        Copy-ReleaseFile (Join-Path $projectRoot "src-tauri\binaries\conpty\$name") $name
      }
      foreach ($relative in $resourceFiles) {
        $bundleRoot = Join-Path $projectRoot 'src-tauri\binaries\tools-desktop-agent-ts'
        Copy-ReleaseFile (Join-Path $bundleRoot $relative) "tools-desktop-agent-ts/$relative"
      }
      if (Test-Path -LiteralPath "$($setup.FullName).sig" -PathType Leaf) {
        $signature = Get-Item -LiteralPath "$($setup.FullName).sig"
        if ($signature.LastWriteTimeUtc -ge $started) {
          Copy-ReleaseFile $signature.FullName "$installerName.sig"
        }
      }
    )
    $manifest = [ordered]@{
      schemaVersion = 1
      sourceRevision = $SourceRevision
      validation = [bool]$Validation
      headlessValidation = [bool]$HeadlessValidation
      validationUpdateBaseline = [bool]$ValidationUpdateBaseline
      identifier = $identifier
      productName = $productName
      version = $version
      target = $winTarget
      node = $nodeVersion
      pnpm = $actualPnpm
      rust = ($rustVersion | Select-Object -First 1)
      tauriCli = $frontend.devDependencies.'@tauri-apps/cli'
      installer = $installerName
      offlineInstaller = [bool]$OfflineInstaller
      artifacts = $artifacts
    } | ConvertTo-Json -Depth 5
    $manifestPath = Join-Path $stage 'release-manifest.json'
    [IO.File]::WriteAllText($manifestPath, $manifest, [Text.UTF8Encoding]::new($false))
    if ($UpdateRepository -and -not $ValidationUpdateBaseline) {
      & (Join-Path $PSScriptRoot 'new-github-release-assets.ps1') -ManifestPath $manifestPath -Repository $UpdateRepository -ReleaseNotesPath $ReleaseNotesPath -Validation:$Validation
    }
    [IO.Directory]::Move($stage, $published)
    Write-Host "Windows release: $published"
  } finally {
    if ($ownsReleaseLock) { $releaseLock.ReleaseMutex() }
    $releaseLock.Dispose()
  }
} finally {
  Pop-Location
}
