$ErrorActionPreference = "Stop"
$repository = "/home/xuailin/projects/tools_dektop"
$distribution = "Ubuntu-22.04"
$runtime = "$repository/agent-runtime/runtime.py"
$python = "$repository/agent-runtime/.venv/bin/python"

foreach ($scenario in @("startup_eof", "paused_eof", "relay_killed")) {
  $marker = "owner-test-" + [Guid]::NewGuid().ToString("N")
  $start = New-Object System.Diagnostics.ProcessStartInfo
  $start.FileName = "$env:SystemRoot\System32\wsl.exe"
  $start.Arguments = "-d $distribution --exec $python -I -u $runtime --wsl-bridge $marker"
  $start.UseShellExecute = $false
  $start.CreateNoWindow = $true
  $start.RedirectStandardInput = $true
  $start.RedirectStandardOutput = $true
  $start.RedirectStandardError = $true
  $process = New-Object System.Diagnostics.Process
  $process.StartInfo = $start
  $linuxPid = $null
  try {
    if (-not $process.Start()) { throw "WSL process did not start." }
    # Locate only this test's Linux process, without touching other Agent tasks.
    for ($attempt = 0; $attempt -lt 30; $attempt++) {
      $linuxPid = & wsl.exe -d $distribution --exec /usr/bin/pgrep -f "^$python -I -u $runtime --wsl-bridge $marker`$"
      if ($LASTEXITCODE -eq 0) { break }
      Start-Sleep -Milliseconds 100
    }
    if (-not $linuxPid) { throw "Linux runtime was not observed." }
    if ($scenario -ne "startup_eof") {
      # Pause before the first model boundary; this test never calls a provider.
      $config = @{model="test"; baseUrl="http://127.0.0.1:9/v1"; apiKey="test";
        format="chatCompletions"; contextLimit=16000; parameters=@{max_tokens=256};
        messages=@(@{role="user"; content="test"})} | ConvertTo-Json -Depth 5 -Compress
      $process.StandardInput.Write($config + "`n" + '{"paused":true}' + "`n")
      $process.StandardInput.Flush()
      $deadline = [DateTime]::UtcNow.AddSeconds(15)
      do {
        $line = $process.StandardOutput.ReadLineAsync()
        $remaining = [int]($deadline - [DateTime]::UtcNow).TotalMilliseconds
        if ($remaining -le 0 -or -not $line.Wait($remaining) -or -not $line.Result) { throw "Pause acknowledgement timed out or stream ended." }
        $state = $line.Result | ConvertFrom-Json
      } while ($state.type -eq 'diagnostic')
      if ($state.type -ne "state" -or -not $state.paused) { throw "Agent did not pause before HTTP." }
    }
    if ($scenario -eq "relay_killed") { $process.Kill() }
    else { $process.StandardInput.Close() }
    if (-not $process.WaitForExit(5000)) { throw "Windows relay did not exit." }
    $released = $false
    for ($attempt = 0; $attempt -lt 30; $attempt++) {
      & wsl.exe -d $distribution --exec /usr/bin/test -d "/proc/$linuxPid"
      if ($LASTEXITCODE -ne 0) { $released = $true; break }
      Start-Sleep -Milliseconds 100
    }
    if (-not $released) { throw "Linux runtime survived owner disconnect." }
    Write-Host "PASS $scenario (Windows relay and Linux runtime exited)"
  } finally {
    if (-not $process.HasExited) { $process.Kill(); $process.WaitForExit() }
    $process.Dispose()
  }
}
