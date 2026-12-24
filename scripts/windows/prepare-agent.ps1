param([ValidateSet('dev','setup','bundle')][string]$Mode = 'dev')
$ErrorActionPreference = 'Stop'
# A CMD caller can inherit a PowerShell 7 module path. Use this host's built-in module.
Import-Module (Join-Path $PSHOME 'Modules\Microsoft.PowerShell.Utility\Microsoft.PowerShell.Utility.psd1')
. (Join-Path $PSScriptRoot 'build-environment.ps1')
. (Join-Path $PSScriptRoot 'agent-toolchain.ps1')
$repo = (Resolve-Path (Join-Path $PSScriptRoot '..\..')).ProviderPath
$package = '@tools-desktop/agent-runtime'
$stage = Join-Path $env:TOOLBOX_BUILD_ROOT 'agent-dev\win-x64'
$version = (Get-Content -LiteralPath (Join-Path $repo '.node-version') -Raw).Trim()
if ($version -ne '24.18.0' -or -not [Environment]::Is64BitOperatingSystem) { throw 'Unsupported Agent Node toolchain.' }
$expectedNode = '9a4eb5f1c29c6a2e93852ead46b999e284a6a5ca8bab4d4e241d587d025a52de'
New-Item -ItemType Directory -Force -Path $stage | Out-Null
$mutex = New-Object System.Threading.Mutex($false, 'Local\DeveloperToolboxAgentBuild')
$held = $false
function Publish-File($source, $destination) {
  $temporary = "$destination.new"
  [IO.File]::Copy($source, $temporary, $true)
  if ([IO.File]::Exists($destination)) { [IO.File]::Replace($temporary, $destination, [System.Management.Automation.Language.NullString]::Value) }
  else { [IO.File]::Move($temporary, $destination) }
}
try {
  try { $held = $mutex.WaitOne([TimeSpan]::FromMinutes(2)) }
  catch [Threading.AbandonedMutexException] { $held = $true }
  if (-not $held) { throw 'Another Agent build is still running.' }
  $files = @('.node-version','package.json','pnpm-lock.yaml','pnpm-workspace.yaml','agent-runtime/package.json',
    'agent-runtime/build.mjs','agent-runtime/tsconfig.json','scripts/windows/prepare-agent.ps1','scripts/windows/agent-toolchain.ps1')
  foreach ($sub in @('patches','agent-runtime/src','agent-runtime/licenses')) {
    $base = (Get-Item -LiteralPath (Join-Path $repo $sub)).FullName
    foreach ($file in (Get-ChildItem -LiteralPath $base -File -Recurse | Sort-Object FullName)) {
      $files += $sub + '/' + $file.FullName.Substring($base.Length + 1)
    }
  }
  $fingerprint = ($files | ForEach-Object { $_ + '=' + (Get-FileHash -LiteralPath (Join-Path $repo $_) -Algorithm SHA256).Hash }) -join [Environment]::NewLine
  $workspace = $repo
  if ($Mode -eq 'dev') {
    $workspace = Join-Path $stage 'workspace'
    $destination = Join-Path $stage "node-$version\runtime"
  } else {
    if ([IO.Path]::GetPathRoot($repo) -ine 'D:\') { throw 'Windows Agent packaging requires a Windows checkout on D:.' }
    $destination = Join-Path $repo 'src-tauri\binaries\tools-desktop-agent-ts'
    if ($Mode -eq 'bundle') {
      & (Join-Path $PSScriptRoot 'prepare-conpty.ps1') -Destination (Join-Path $repo 'src-tauri\binaries\conpty') -Offline:($env:TOOLBOX_CONPTY_OFFLINE -eq '1')
    }
  }
  $stamp = Join-Path $stage 'inputs.sha256'
  $ready = (Test-Path -LiteralPath (Join-Path $destination 'runtime.mjs')) -and (Test-Path -LiteralPath (Join-Path $destination 'node.exe')) -and (Test-Path -LiteralPath (Join-Path $destination 'skills-cli\bin\cli.mjs'))
  if ($Mode -eq 'dev' -and $ready -and [IO.File]::Exists($stamp) -and [IO.File]::ReadAllText($stamp) -ceq $fingerprint) {
    return $destination
  }
  if ($Mode -eq 'dev') {
    foreach ($file in $files) {
      $target = Join-Path $workspace $file
      New-Item -ItemType Directory -Force -Path (Split-Path $target) | Out-Null
      [IO.File]::Copy((Join-Path $repo $file), $target, $true)
    }
  }
  $toolchain = Get-AgentToolchain $version
  $env:PATH = "$toolchain;$env:PATH"
  $pnpm = Join-Path $toolchain 'pnpm.cmd'
  Push-Location $workspace
  try {
    if ((& $pnpm --version) -ne '11.14.0') { throw 'Expected pnpm 11.14.0.' }
    if ($Mode -ne 'bundle') {
      & $env:ComSpec /d /s /c "call `"$pnpm`" --filter $package install --frozen-lockfile --store-dir D:\.pnpm-store" | Out-Host
      if ($LASTEXITCODE -ne 0) { throw 'Locked Agent dependency installation failed.' }
    }
    & $env:ComSpec /d /s /c "call `"$pnpm`" --filter $package build" | Out-Host
    if ($LASTEXITCODE -ne 0) { throw 'Agent bundle failed.' }
  } finally { Pop-Location }
  New-Item -ItemType Directory -Force -Path $destination | Out-Null
  $dist = Join-Path $workspace 'agent-runtime\dist'
  foreach ($name in @('node.exe','runtime.mjs.LEGAL.txt','THIRD-PARTY-LICENSES.txt','runtime.mjs','skills-cli\package.json','skills-cli\bin\cli.mjs')) {
    $target = Join-Path $destination $name
    New-Item -ItemType Directory -Force -Path (Split-Path $target) | Out-Null
    if ($name -eq 'node.exe' -and [IO.File]::Exists($target) -and (Get-FileHash $target).Hash -ieq $expectedNode) { continue }
    Publish-File (Join-Path $dist $name) $target
  }
  if ($Mode -eq 'dev') { [IO.File]::WriteAllText($stamp, $fingerprint) }
  return $destination
} finally {
  if ($held) { $mutex.ReleaseMutex() }
  $mutex.Dispose()
}
