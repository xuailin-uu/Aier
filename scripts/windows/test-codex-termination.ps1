param([string]$OutputRoot = 'D:\DeveloperToolbox\codex-termination-tests')
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'build-environment.ps1')
if (-not [IO.Path]::GetFullPath($OutputRoot).StartsWith('D:\DeveloperToolbox\', [StringComparison]::OrdinalIgnoreCase)) {
  throw 'Test output must stay under D:\DeveloperToolbox.'
}
New-Item -ItemType Directory -Path $OutputRoot -Force | Out-Null
function Invoke-CodexTestProcess([string]$File, [string]$Arguments, [int]$Seconds) {
  $info = New-Object Diagnostics.ProcessStartInfo
  $info.FileName = $File
  $info.Arguments = $Arguments
  $info.UseShellExecute = $false
  $info.CreateNoWindow = $true
  $info.RedirectStandardOutput = $true
  $info.RedirectStandardError = $true
  $info.StandardOutputEncoding = [Text.Encoding]::UTF8
  $info.StandardErrorEncoding = [Text.Encoding]::UTF8
  $process = [Diagnostics.Process]::Start($info)
  try {
    $stdout = $process.StandardOutput.ReadToEndAsync()
    $stderr = $process.StandardError.ReadToEndAsync()
    if (-not $process.WaitForExit($Seconds * 1000)) {
      $process.Kill()
      $null = $process.WaitForExit(3000)
      throw 'Codex termination test subprocess timed out.'
    }
    $text = $stdout.Result + $stderr.Result
    $text | Set-Content -LiteralPath (Join-Path $OutputRoot 'last-run.txt') -Encoding UTF8
    Write-Output $text
    if ($process.ExitCode -ne 0) { throw "Codex termination test subprocess failed: $($process.ExitCode)" }
  } finally { $process.Dispose() }
}
$compiler = Join-Path $env:WINDIR 'Microsoft.NET\Framework64\v4.0.30319\csc.exe'
$executable = Join-Path $OutputRoot 'CodexTerminationTests.exe'
# winexe prevents a shared console from turning CloseMainWindow into a console-wide close.
$arguments = '/nologo /target:winexe /codepage:65001 /reference:System.Windows.Forms.dll /reference:System.Core.dll /reference:System.Web.Extensions.dll "/out:{0}" "{1}" "{2}"' -f $executable, (Join-Path $PSScriptRoot 'CodexTermination.cs'), (Join-Path $PSScriptRoot '..\..\test\windows\CodexTerminationTests.cs')
Invoke-CodexTestProcess $compiler $arguments 30
Invoke-CodexTestProcess $executable '' 90
