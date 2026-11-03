# App-process settings only. Never write Internet Settings or change Rust HTTP proxy rules.
function Get-ToolboxWebViewProxyArguments {
  param([string]$CurrentArguments, [object]$InternetSettings)
  $mode = 'system_unchanged'
  $arguments = $CurrentArguments
  if ($CurrentArguments -match '(?i)(?:^|\s)--(?:no-proxy-server|proxy-server|proxy-bypass-list|proxy-pac-url|proxy-auto-detect)\b') {
    $mode = 'explicit_arguments_preserved'
  } elseif (-not [string]::IsNullOrWhiteSpace([string]$InternetSettings.AutoConfigURL)) {
    $mode = 'system_pac_preserved'
  } elseif ($InternetSettings.ProxyEnable -eq 1) {
    $server = [string]$InternetSettings.ProxyServer
    $bypass = [string]$InternetSettings.ProxyOverride
    if ($server.Length -gt 0 -and $server.Length -le 2048 -and $server -cmatch '^[A-Za-z0-9.\[\]:;=/_-]+$' -and
        $bypass.Length -le 4096 -and ($bypass.Length -eq 0 -or $bypass -cmatch '^[A-Za-z0-9.\[\]:;=/_*<>-]+$')) {
      # A bypass flag alone is ignored with system proxy discovery. Supplying
      # the existing manual proxy retains remote routing and skips discovery
      # for the application's own loopback resources.
      $localBypass = '127.0.0.1;localhost;[::1];*.localhost'
      if ($bypass.Length -gt 0) { $localBypass = $bypass + ';' + $localBypass }
      $arguments = ($CurrentArguments + ' --proxy-server="' + $server + '" --proxy-bypass-list="' + $localBypass + '"').Trim()
      $mode = 'system_manual_with_loopback_bypass'
    } else { $mode = 'unsupported_system_proxy_preserved' }
  }
  return [pscustomobject]@{ Arguments = $arguments; Mode = $mode }
}
