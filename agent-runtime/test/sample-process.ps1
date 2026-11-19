$ErrorActionPreference = 'Stop'
[Console]::WriteLine('ready')
while ($line = [Console]::ReadLine()) {
  $child = [Diagnostics.Process]::GetProcessById([int]$line)
  try {
    $null = $child.Handle
    $working = 0L; $private = 0L; $threads = 0; $handles = 0; $cpu = 0.0
    do {
      $child.Refresh()
      if ($child.HasExited) { break }
      try {
        $working = [Math]::Max($working, $child.PeakWorkingSet64)
        $private = [Math]::Max($private, $child.PrivateMemorySize64)
        $threads = [Math]::Max($threads, $child.Threads.Count)
        $handles = [Math]::Max($handles, $child.HandleCount)
        $cpu = $child.TotalProcessorTime.TotalMilliseconds
      } catch { if (-not $child.HasExited) { throw } }
    } until ($child.WaitForExit(25))
    try { $cpu = $child.TotalProcessorTime.TotalMilliseconds } catch {}
    [Console]::WriteLine((@{cpuMs=$cpu; peakWorkingBytes=$working; sampledPrivateBytes=$private;
      sampledThreads=$threads; sampledHandles=$handles; pid=$child.Id; exited=$child.HasExited} | ConvertTo-Json -Compress))
  } finally { $child.Dispose() }
}
