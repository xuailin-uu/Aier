param(
  [Parameter(Mandatory=$true)][string]$DriverPath,
  [Parameter(Mandatory=$true)][ValidatePattern('^[a-fA-F0-9-]{36}$')][string]$NodeId,
  [Parameter(Mandatory=$true)][string]$ExpectedUrl
)
$ErrorActionPreference='Stop'
[Console]::OutputEncoding=[Text.UTF8Encoding]::new($false)
if($DriverPath -notmatch 'api-collections-p(?:12|13)-[^\\]+\\verify\.mjs$'){throw 'Only the owned acceptance driver is permitted'}
if($ExpectedUrl -notmatch '^http://(?:127\.0\.0\.1|localhost):[0-9]+/'){throw 'Only a local fixture URL is permitted'}
Add-Type -AssemblyName System.Windows.Forms
$original=[Windows.Forms.Clipboard]::GetDataObject()
$snapshot=[Windows.Forms.DataObject]::new()
if($null -ne $original){
  $formats=@($original.GetFormats($false))
  if($formats.Count -gt 32){throw 'Clipboard format budget exceeded'}
  $bytes=0
  foreach($format in $formats){
    $value=$original.GetData($format,$false)
    if($value -is [string]){$bytes += [Text.Encoding]::UTF8.GetByteCount($value)}
    elseif($value -is [IO.MemoryStream]){if($value.Length -gt 1048576){throw 'Clipboard snapshot budget exceeded'};$value=[IO.MemoryStream]::new($value.ToArray());$bytes += $value.Length}
    elseif($null -ne $value){throw 'Unsupported existing clipboard format; original clipboard retained'}
    if($bytes -gt 1048576){throw 'Clipboard snapshot budget exceeded'}
    if($null -ne $value){$snapshot.SetData($format,$false,$value)}
  }
}
$box=[Windows.Forms.TextBox]::new()
try {
  [Windows.Forms.Clipboard]::SetText('api-collections-owned-clipboard-sentinel')
  & 'C:\Program Files\nodejs\node.exe' $DriverPath clipboard $NodeId
  if($LASTEXITCODE -ne 0){throw 'Native copy URL driver failed'}
  $box.Multiline=$true
  $box.CreateControl()
  $box.Paste()
  if($box.Text -cne $ExpectedUrl){throw 'The separate Windows textbox did not paste the saved fixture URL'}
  Write-Output '{"externalWindowsPaste":true,"clipboardRestoredInFinally":true}'
} finally {
  $box.Dispose()
  if($null -eq $original){[Windows.Forms.Clipboard]::Clear()}else{[Windows.Forms.Clipboard]::SetDataObject($snapshot,$true,3,100)}
  foreach($format in @($snapshot.GetFormats($false))){$value=$snapshot.GetData($format,$false);if($value -is [IO.MemoryStream]){$value.Dispose()}}
}
