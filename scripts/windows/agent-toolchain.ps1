# Loaded by Windows build entry points after build-environment.ps1.
function Get-AgentToolchain([string]$version) {
  if ($version -ne '24.18.0' -or -not [Environment]::Is64BitOperatingSystem) { throw 'Unsupported Agent Node toolchain.' }
  $expected = '9a4eb5f1c29c6a2e93852ead46b999e284a6a5ca8bab4d4e241d587d025a52de'
  $directory = Join-Path $env:TOOLBOX_BUILD_ROOT "agent-dev\win-x64\node-$version"
  New-Item -ItemType Directory -Force -Path $directory | Out-Null
  $node = Join-Path $directory 'node.exe'
  $lock = New-Object Threading.Mutex($false, 'Local\DeveloperToolboxAgentNode')
  $owned = $false
  try {
    try { $owned = $lock.WaitOne([TimeSpan]::FromMinutes(3)) }
    catch [Threading.AbandonedMutexException] { $owned = $true }
    if (-not $owned) { throw 'Timed out preparing the pinned Windows toolchain.' }
    if (-not [IO.File]::Exists($node) -or (Get-FileHash $node).Hash -ine $expected) {
      $download = "$node.download"
      $ProgressPreference = 'SilentlyContinue'
      Invoke-WebRequest -UseBasicParsing -TimeoutSec 120 -Uri "https://nodejs.org/dist/v$version/win-x64/node.exe" -OutFile $download
      if ((Get-FileHash $download).Hash -ine $expected) { throw 'Node executable checksum mismatch.' }
      Move-Item -Force -LiteralPath $download -Destination $node
    }
    $wrapper = Join-Path $directory 'pnpm.cmd'
    $cli = Get-Command pnpm.cmd -All | Where-Object { $_.Source -ne $wrapper } | ForEach-Object {
      $pnpmDir = Split-Path $_.Source
      foreach ($entry in @('node_modules\corepack\dist\pnpm.js','node_modules\pnpm\bin\pnpm.mjs','node_modules\pnpm\bin\pnpm.cjs')) {
        $candidate = Join-Path $pnpmDir $entry
        if (Test-Path -LiteralPath $candidate) { $candidate }
      }
    } | Select-Object -First 1
    if (-not $cli) { throw 'Cannot locate the JavaScript entry of the installed Windows pnpm.' }
    $contents = '@"%~dp0node.exe" "' + $cli + '" %*'
    if (-not [IO.File]::Exists($wrapper) -or [IO.File]::ReadAllText($wrapper) -ne $contents) {
      [IO.File]::WriteAllText($wrapper, $contents, [Text.Encoding]::Default)
    }
    return $directory
  } finally {
    if ($owned) { $lock.ReleaseMutex() }
    $lock.Dispose()
  }
}
