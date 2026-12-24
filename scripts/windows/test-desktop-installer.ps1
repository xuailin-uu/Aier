param(
  [Parameter(Mandatory)]
  [string]$ManifestPath,
  [string]$UpgradeManifestPath,
  [switch]$Launch
)
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'build-environment.ps1')

$releaseRoot = Join-Path $env:TOOLBOX_BUILD_ROOT 'release'
function Read-InstallerFixture([string]$Path) {
  $file = Get-Item -LiteralPath $Path
  if (-not $file.FullName.StartsWith("$releaseRoot\", [StringComparison]::OrdinalIgnoreCase)) {
    throw 'The installer fixture must come from the Windows release output.'
  }
  $manifest = Get-Content -LiteralPath $file.FullName -Encoding UTF8 -Raw | ConvertFrom-Json
  if ($manifest.schemaVersion -ne 1 -or $manifest.validation -ne $true -or
      $manifest.identifier -cne 'com.toolsdesktop.app.validation' -or
      $manifest.productName -cne 'Aier' -or
      $manifest.version -cnotmatch '^\d+\.\d+\.\d+$' -or
      $manifest.installer -cne "Aier-$($manifest.version)-Setup.exe") {
    throw 'Refusing to run a package that is not an isolated release fixture.'
  }
  $installer = Join-Path $file.DirectoryName $manifest.installer
  $records = @($manifest.artifacts | Where-Object { $_.path -ceq $manifest.installer })
  if ($records.Count -ne 1 -or (Get-FileHash -LiteralPath $installer).Hash -ine $records[0].sha256) {
    throw 'The installer is missing or no longer matches its release manifest.'
  }
  $binary = Get-Item -LiteralPath $installer
  if ($binary.VersionInfo.ProductVersion -cne $manifest.version -or
      $binary.VersionInfo.ProductName -cne $manifest.productName -or
      $binary.VersionInfo.InternalName -cne $manifest.identifier -or
      ($binary.Attributes -band [IO.FileAttributes]::ReparsePoint) -ne 0) {
    throw 'The installer version or file type does not match its release manifest.'
  }
  [pscustomobject]@{ Manifest = $manifest; Installer = $installer }
}

$fixture = Read-InstallerFixture $ManifestPath
$manifest = $fixture.Manifest
$installer = $fixture.Installer
# Validation builds that predate this field always used the local hidden profile.
if ($Launch -and $manifest.headlessValidation -eq $false) {
  throw 'Use a local -Validation -HeadlessValidation build for the hidden startup check.'
}
$upgrade = if ($UpgradeManifestPath) { Read-InstallerFixture $UpgradeManifestPath }
if ($upgrade -and [version]$upgrade.Manifest.version -le [version]$manifest.version) {
  throw 'The upgrade fixture must have a newer version than the initial installer.'
}
$profileDirectory = Join-Path $env:TOOLBOX_BUILD_ROOT 'release-validation\profile'
$caseRoot = Join-Path $env:TOOLBOX_BUILD_ROOT ('release-validation\case-' + [Guid]::NewGuid().ToString('N'))
$installDirectory = Join-Path $caseRoot '验证目录 空格'
$installKey = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\com.toolsdesktop.app.validation'
$legacyInstallKey = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\DeveloperToolbox Validation'
if ((Test-Path -LiteralPath $installKey) -or (Test-Path -LiteralPath $legacyInstallKey)) {
  throw 'A previous validation installation still owns the fixture registry key.'
}

function Invoke-FixtureInstaller([string[]]$InstallerArguments, [switch]$UseOtherPath, [string]$PackagePath = $installer) {
  $arguments = if ($UseOtherPath) { $InstallerArguments }
               else { $InstallerArguments + "/D=$installDirectory" }
  $process = Start-Process -FilePath $PackagePath -WorkingDirectory $caseRoot -ArgumentList $arguments -WindowStyle Hidden -Wait -PassThru
  if ($process.ExitCode -ne 0) {
    throw "Installer exited with code $($process.ExitCode)."
  }
}

function Assert-FixtureLocation($Expected = $manifest) {
  $record = Get-ItemProperty -LiteralPath $installKey
  if ($record.InstallLocation.Trim('"') -cne $installDirectory -or
      $record.DisplayVersion -cne $Expected.version) {
    throw 'The registered location or version differs from the release fixture.'
  }
  # Tauri patches the embedded executable with its bundle type, then restores the portable file.
  $exe = Get-Item -LiteralPath (Join-Path $installDirectory 'Aier.exe')
  if ($exe.VersionInfo.ProductVersion -cne $Expected.version) {
    throw 'The installed executable reports a different product version.'
  }
  foreach ($artifact in $Expected.artifacts) {
    if ($artifact.path -cnotin @('conpty.dll', 'OpenConsole.exe') -and
        $artifact.path -cnotmatch '^tools-desktop-agent-ts/[a-zA-Z0-9./_-]+$') { continue }
    if ($artifact.path.Split('/') -contains '..') { throw 'Invalid resource path in the manifest.' }
    $installed = Join-Path $installDirectory $artifact.path
    if ((Get-FileHash -LiteralPath $installed).Hash -ine $artifact.sha256) {
      throw "Installed file does not match the release: $($artifact.path)"
    }
  }
}

New-Item -ItemType Directory -Path $caseRoot | Out-Null
try {
  Invoke-FixtureInstaller -InstallerArguments @('/S','/NS')
  Assert-FixtureLocation
  Write-Host 'PASS installed into a Unicode directory with spaces, including the built-in Agent.'

  $sentinel = Join-Path $installDirectory 'unrelated-fixture.txt'
  [IO.File]::WriteAllText($sentinel, 'this file is not owned by setup')
  Invoke-FixtureInstaller -InstallerArguments @('/S','/NS') -UseOtherPath
  Assert-FixtureLocation
  if (-not [IO.File]::Exists($sentinel)) { throw 'In-place repair removed an unrelated file.' }
  Write-Host 'PASS same-version repair reused the original directory and preserved an unrelated file.'

  if ($Launch) {
    $start = [Diagnostics.ProcessStartInfo]::new((Join-Path $installDirectory 'Aier.exe'))
    $start.UseShellExecute = $false
    $start.CreateNoWindow = $true
    $start.WorkingDirectory = $caseRoot
    $start.EnvironmentVariables['PATH'] = "$env:SystemRoot\System32"
    $start.EnvironmentVariables['RUST_LOG'] = 'info'
    foreach ($key in @('TRACE_TO_LANGSMITH','LANGSMITH_CODEX_API_KEY','LANGSMITH_CODEX_ENDPOINT',
        'LANGSMITH_CODEX_PROJECT','LANGSMITH_CODEX_WORKSPACE_ID')) {
      $start.EnvironmentVariables.Remove($key)
    }
    $launchStarted = [DateTimeOffset]::UtcNow
    $active = [Diagnostics.Process]::Start($start)
    try {
      $log = Join-Path $profileDirectory 'logs\web-search-performance.log'
      $ready = $false
      $clock = [Diagnostics.Stopwatch]::StartNew()
      while (-not $active.HasExited -and $clock.Elapsed.TotalSeconds -lt 30) {
        if (Test-Path -LiteralPath $log) {
          $events = Get-Content -LiteralPath $log -Tail 30 -ErrorAction SilentlyContinue
          foreach ($eventLine in $events) {
            if ($eventLine -match '^(\S+).*stage="?setup_complete') {
              $eventTime = [DateTimeOffset]::MinValue
              if ([DateTimeOffset]::TryParse($Matches[1], [ref]$eventTime) -and $eventTime -ge $launchStarted) {
                $ready = $true
                break
              }
            }
          }
          if ($ready) { break }
        }
        Start-Sleep -Milliseconds 300
      }
      if (-not $ready -or $active.HasExited -or
          -not (Test-Path -LiteralPath (Join-Path $profileDirectory 'tools-desktop.sqlite3'))) {
        throw 'Isolated desktop startup did not initialize its database and report readiness.'
      }
      $blocked = Start-Process -FilePath $installer -ArgumentList @('/S','/NS','/UPDATE') -WindowStyle Hidden -Wait -PassThru
      if ($blocked.ExitCode -ne 6 -or $active.HasExited) {
        throw 'Setup replaced files or closed an application that had not exited.'
      }
      Write-Host 'PASS desktop initialized its isolated data and setup refused to force-close an active instance.'
    } finally {
      if (-not $active.HasExited) { $active.Kill(); $active.WaitForExit() }
      $active.Dispose()
    }
  }
  if ($upgrade) {
    $profileFilesBefore = @{}
    foreach ($name in @('tools-desktop.sqlite3', 'tools-desktop.sqlite3-wal', 'storage-initialized-v1')) {
      $file = Join-Path $profileDirectory $name
      if (Test-Path -LiteralPath $file -PathType Leaf) {
        $profileFilesBefore[$file] = (Get-FileHash -LiteralPath $file).Hash
      }
    }
    Invoke-FixtureInstaller -InstallerArguments @('/S','/NS','/UPDATE') -UseOtherPath -PackagePath $upgrade.Installer
    Assert-FixtureLocation -Expected $upgrade.Manifest
    if (-not [IO.File]::Exists($sentinel)) { throw 'Cross-version update removed an unrelated file.' }
    foreach ($file in $profileFilesBefore.Keys) {
      if ((Get-FileHash -LiteralPath $file).Hash -cne $profileFilesBefore[$file]) {
        throw 'Cross-version update changed application data before application startup.'
      }
    }
    Write-Host "PASS installed $($upgrade.Manifest.version) over $($manifest.version) without changing the installation location or profile files."
  }
} finally {
  $uninstaller = Join-Path $installDirectory 'uninstall.exe'
  if (Test-Path -LiteralPath $uninstaller -PathType Leaf) {
    $removed = Start-Process -FilePath $uninstaller -ArgumentList '/S' -WindowStyle Hidden -Wait -PassThru
    if ($removed.ExitCode -ne 0 -or (Test-Path -LiteralPath $installKey)) {
      throw "Validation uninstall did not finish. Check $caseRoot."
    }
  }
}
