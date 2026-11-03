$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'webview-proxy.ps1')
$passed = 0
function Check([bool]$Condition, [string]$Name) {
  if (-not $Condition) { throw "Proxy argument regression: $Name" }
  $script:passed++
}
$settings = [pscustomobject]@{ProxyEnable=1;ProxyServer='127.0.0.1:7897';ProxyOverride='<local>;*.intranet';AutoConfigURL=''}
$manual = Get-ToolboxWebViewProxyArguments '--remote-debugging-port=19891' $settings
Check ($manual.Mode -eq 'system_manual_with_loopback_bypass') 'manual mode'
Check ($manual.Arguments.Contains('--proxy-server="127.0.0.1:7897"')) 'remote proxy preserved'
Check ($manual.Arguments.Contains('<local>;*.intranet;127.0.0.1;localhost;[::1];*.localhost')) 'bypasses merged'
Check (-not $manual.Arguments.Contains('--no-proxy-server')) 'remote proxy remains enabled'
Check ($manual.Arguments.Contains('--remote-debugging-port=19891 ')) 'existing flags separated'
$pac = Get-ToolboxWebViewProxyArguments '' ([pscustomobject]@{ProxyEnable=1;ProxyServer='127.0.0.1:7897';ProxyOverride='';AutoConfigURL='https://pac.invalid/config'})
Check ($pac.Mode -eq 'system_pac_preserved' -and $pac.Arguments -eq '') 'PAC preserved'
$explicit = Get-ToolboxWebViewProxyArguments '--no-proxy-server' $settings
Check ($explicit.Mode -eq 'explicit_arguments_preserved' -and $explicit.Arguments -eq '--no-proxy-server') 'explicit flags preserved'
$invalid = Get-ToolboxWebViewProxyArguments '' ([pscustomobject]@{ProxyEnable=1;ProxyServer='unsafe"value';ProxyOverride='';AutoConfigURL=''})
Check ($invalid.Mode -eq 'unsupported_system_proxy_preserved' -and $invalid.Arguments -eq '') 'invalid value not interpolated'
$disabled = Get-ToolboxWebViewProxyArguments '' ([pscustomobject]@{ProxyEnable=0;ProxyServer='';ProxyOverride='';AutoConfigURL=''})
Check ($disabled.Arguments -eq '') 'disabled proxy preserved'
foreach ($file in @('tauri-dev.ps1','webview-proxy.ps1')) {
  $tokens=$null; $errors=$null
  [void][Management.Automation.Language.Parser]::ParseFile((Join-Path $PSScriptRoot $file), [ref]$tokens, [ref]$errors)
  Check ($errors.Count -eq 0) ($file + ' syntax')
}
Write-Output (@{passed=$passed;failed=0;systemSettingsWritten=$false} | ConvertTo-Json -Compress)
