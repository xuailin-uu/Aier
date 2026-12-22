param(
  [string]$SourceRevision,
  [switch]$OfflineDependencies,
  [switch]$Validation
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
  if ($base.identifier -cne 'com.toolsdesktop.app' -or $packaging.mainBinaryName -cne 'tools-desktop' -or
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
  if ($Validation) {
    $productName = 'DeveloperToolbox Validation'
    $identifier = "$identifier.validation"
    $configPath = Join-Path $stage 'validation-config.json'
    $validationConfig = @{
      productName = $productName
      identifier = $identifier
      app = @{ windows = @(@{
        label = 'main'; title = $productName; visible = $false; dragDropEnabled = $false
        dataDirectory = 'D:\DeveloperToolbox\release-validation\webview'
      }) }
    } | ConvertTo-Json -Depth 6
    [IO.File]::WriteAllText($configPath, $validationConfig, [Text.UTF8Encoding]::new($false))
    $configArgument = "--config `"$configPath`""
  }

  $releaseLock = [Threading.Mutex]::new($false, 'Local\DeveloperToolboxReleaseBuild')
  $ownsReleaseLock = $false
  try {
    try { $ownsReleaseLock = $releaseLock.WaitOne(0) }
    catch [Threading.AbandonedMutexException] { $ownsReleaseLock = $true }
    if (-not $ownsReleaseLock) { throw 'Another desktop release build is active.' }
    $started = [DateTime]::UtcNow
    $priorReleaseFlag = $env:TOOLBOX_RELEASE_BUILD
    try {
      $env:TOOLBOX_RELEASE_BUILD = '1'
      & $env:ComSpec /d /s /c "call `"$pnpm`" tauri:build --ci $configArgument"
      if ($LASTEXITCODE -ne 0) { throw "Tauri build failed with code $LASTEXITCODE." }
    } finally {
      $env:TOOLBOX_RELEASE_BUILD = $priorReleaseFlag
    }

    $buildOutput = Join-Path $env:CARGO_TARGET_DIR 'release'
    $binaryName = "$($packaging.mainBinaryName).exe"
    $setupName = "${productName}_${version}_x64-setup.exe"
    $setup = Get-Item -LiteralPath (Join-Path $buildOutput "bundle\nsis\$setupName")
    if ($setup.Length -eq 0 -or $setup.LastWriteTimeUtc -lt $started) {
      throw 'The build returned no fresh NSIS installer for this product and version.'
    }
    $artifacts = @(
      Copy-ReleaseFile (Join-Path $buildOutput $binaryName) $binaryName
      Copy-ReleaseFile $setup.FullName 'DeveloperToolbox-Setup.exe'
      foreach ($relative in $resourceFiles) {
        $bundleRoot = Join-Path $projectRoot 'src-tauri\binaries\tools-desktop-agent-ts'
        Copy-ReleaseFile (Join-Path $bundleRoot $relative) "tools-desktop-agent-ts/$relative"
      }
      if (Test-Path -LiteralPath "$($setup.FullName).sig" -PathType Leaf) {
        $signature = Get-Item -LiteralPath "$($setup.FullName).sig"
        if ($signature.LastWriteTimeUtc -ge $started) {
          Copy-ReleaseFile $signature.FullName 'DeveloperToolbox-Setup.exe.sig'
        }
      }
    )
    $manifest = [ordered]@{
      schemaVersion = 1
      sourceRevision = $SourceRevision
      validation = [bool]$Validation
      identifier = $identifier
      productName = $productName
      version = $version
      target = $winTarget
      node = $nodeVersion
      pnpm = $actualPnpm
      rust = ($rustVersion | Select-Object -First 1)
      tauriCli = $frontend.devDependencies.'@tauri-apps/cli'
      installer = 'DeveloperToolbox-Setup.exe'
      artifacts = $artifacts
    } | ConvertTo-Json -Depth 5
    [IO.File]::WriteAllText((Join-Path $stage 'release-manifest.json'), $manifest, [Text.UTF8Encoding]::new($false))
    [IO.Directory]::Move($stage, $published)
    Write-Host "Windows release: $published"
  } finally {
    if ($ownsReleaseLock) { $releaseLock.ReleaseMutex() }
    $releaseLock.Dispose()
  }
} finally {
  Pop-Location
}
