$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
. (Join-Path $PSScriptRoot 'build-environment.ps1')
$output = 'D:\DeveloperToolbox\storage-ui'
$payload = Join-Path $output 'payload\windows'
New-Item -ItemType Directory -Path $payload -Force | Out-Null
foreach ($file in @('install-build-storage.ps1', 'maintain-build-storage.ps1', 'build-storage-policy.ps1')) {
  # Windows PowerShell 5.1 needs a BOM for non-ASCII script source.
  $source = Get-Content -LiteralPath (Join-Path $PSScriptRoot $file) -Raw -Encoding UTF8
  $source | Set-Content -LiteralPath (Join-Path $payload $file) -Encoding UTF8
}
Copy-Item -LiteralPath (Join-Path $PSScriptRoot '..\wsl-build-storage.py') -Destination (Join-Path $output 'payload\wsl-build-storage.py') -Force
Copy-Item -LiteralPath (Join-Path $PSScriptRoot '..\..\src\styles\tokens.css') -Destination (Join-Path $output 'tokens.css') -Force
$executable = Join-Path $output 'BuildStorageManager.exe'
$compiler = Join-Path $env:WINDIR 'Microsoft.NET\Framework64\v4.0.30319\csc.exe'
if (-not (Test-Path -LiteralPath $compiler)) { throw 'Windows .NET Framework C# compiler is unavailable.' }
& $compiler /nologo /target:winexe /codepage:65001 /optimize+ /reference:System.Windows.Forms.dll /reference:System.Drawing.dll /reference:System.Core.dll /reference:System.Web.Extensions.dll "/out:$executable" (Join-Path $PSScriptRoot 'BuildStorageManager.cs')
if ($LASTEXITCODE -ne 0) { throw 'Build storage GUI compilation failed.' }
$shell = New-Object -ComObject WScript.Shell
try {
  $shortcutPath = Join-Path ([Environment]::GetFolderPath('Desktop')) '构建存储管理.lnk'
  $shortcut = $shell.CreateShortcut($shortcutPath)
  $shortcut.TargetPath = $executable
  $shortcut.WorkingDirectory = $output
  $shortcut.Description = '构建占用、150 GiB 硬上限与需授权的 WSL 压缩'
  $shortcut.Save()
  [Runtime.InteropServices.Marshal]::FinalReleaseComObject($shortcut) | Out-Null
} finally { [Runtime.InteropServices.Marshal]::FinalReleaseComObject($shell) | Out-Null }
Write-Output $executable
