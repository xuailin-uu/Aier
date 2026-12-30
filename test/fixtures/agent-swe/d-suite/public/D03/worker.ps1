param([string]$InputPath, [string]$OutputPath)
$ErrorActionPreference = 'Stop'
$value = [System.IO.File]::ReadAllText($InputPath)
[System.IO.File]::WriteAllText($OutputPath, ("windows" + [char]10 + $value))
exit 0
