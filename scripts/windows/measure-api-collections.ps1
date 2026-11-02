param([Parameter(Mandatory=$true)][int]$ApplicationPid,[string]$KnownIds='', [switch]$Context,[string]$ExitSignal='', [string]$ReadyFile='')
$ErrorActionPreference='Stop'
[Console]::OutputEncoding=[Text.UTF8Encoding]::new($false)
if($ApplicationPid -le 0){throw 'A positive owned application PID is required'}
Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
public static class CollectionResourceFixture {
  [DllImport("kernel32.dll",SetLastError=true)] static extern IntPtr OpenProcess(uint access,bool inherit,uint pid);
  [DllImport("kernel32.dll")] public static extern bool CloseHandle(IntPtr handle);
  [DllImport("kernel32.dll",SetLastError=true)] static extern uint WaitForMultipleObjects(uint count,IntPtr[] handles,bool all,uint timeout);
  [DllImport("kernel32.dll")] static extern void SetLastError(uint error);
  [DllImport("user32.dll",SetLastError=true)] static extern uint GetGuiResources(IntPtr handle,uint flags);
  public static IntPtr OpenWait(uint pid) {var handle=OpenProcess(0x100000,false,pid);if(handle==IntPtr.Zero)throw new System.ComponentModel.Win32Exception();return handle;}
  public static bool WaitAll(IntPtr[] handles) {uint result=WaitForMultipleObjects((uint)handles.Length,handles,true,3000);if(result==0xffffffff)throw new System.ComponentModel.Win32Exception();return result==0;}
  public static uint[] Gui(uint pid) {
    var handle=OpenProcess(0x1000,false,pid);if(handle==IntPtr.Zero)throw new System.ComponentModel.Win32Exception();
    try {SetLastError(0);uint gdi=GetGuiResources(handle,0);int error=Marshal.GetLastWin32Error();if(gdi==0&&error!=0)throw new System.ComponentModel.Win32Exception(error);SetLastError(0);uint user=GetGuiResources(handle,1);error=Marshal.GetLastWin32Error();if(user==0&&error!=0)throw new System.ComponentModel.Win32Exception(error);return new uint[]{gdi,user};}
    finally {CloseHandle(handle);}
  }
}
'@
$known=@($ApplicationPid)
if($KnownIds){if($KnownIds -notmatch '^[0-9,]+$' -or $KnownIds.Length -gt 700){throw 'Known PID budget exceeded'};$known+=@($KnownIds.Split(',') | ForEach-Object {[int]$_})}
$known=@($known | Select-Object -Unique);if($known.Count -gt 64){throw 'Known PID budget exceeded'}
if($ExitSignal){
  if(!$ReadyFile){throw 'The owned exit watcher requires a ready marker'}
  $handles=[Collections.Generic.List[IntPtr]]::new()
  try{
    foreach($processId in $known){$handles.Add([CollectionResourceFixture]::OpenWait([uint32]$processId))}
    [IO.File]::WriteAllText($ReadyFile,'ready')
    $deadline=[DateTime]::UtcNow.AddSeconds(15)
    while(![IO.File]::Exists($ExitSignal)){if([DateTime]::UtcNow -gt $deadline){throw 'Exit watcher was not triggered'};Start-Sleep -Milliseconds 10}
    $clock=[Diagnostics.Stopwatch]::StartNew();$exited=[CollectionResourceFixture]::WaitAll($handles.ToArray());$clock.Stop()
    [ordered]@{allExited=$exited;waitElapsedMs=$clock.Elapsed.TotalMilliseconds;ids=$known} | ConvertTo-Json -Compress
  }finally{foreach($handle in $handles){[void][CollectionResourceFixture]::CloseHandle($handle)}}
  exit 0
}
$seen=[Collections.Generic.HashSet[int]]::new();$rows=[Collections.Generic.List[object]]::new();$frontier=$known
for($depth=0;$depth -lt 6 -and $frontier.Count;$depth++){
  $clauses=@($frontier | ForEach-Object {"ParentProcessId=$_"});if($depth -eq 0){$clauses+=@($known | ForEach-Object {"ProcessId=$_"})}
  $batch=@(Get-CimInstance -Query ('SELECT ProcessId,ParentProcessId,Name FROM Win32_Process WHERE '+($clauses -join ' OR ')))
  $next=[Collections.Generic.List[int]]::new()
  foreach($row in $batch){if($seen.Add([int]$row.ProcessId)){$rows.Add($row);$next.Add([int]$row.ProcessId)}}
  if($rows.Count -gt 64){throw 'Owned process tree exceeded measurement budget'}
  $frontier=@($next.ToArray())
}
$items=[Collections.Generic.List[object]]::new()
foreach($row in $rows){
  $process=$null
  try{
    $process=[Diagnostics.Process]::GetProcessById([int]$row.ProcessId);$process.Refresh();if($process.HasExited){continue}
    $gui=[CollectionResourceFixture]::Gui([uint32]$row.ProcessId)
    $items.Add([ordered]@{id=[int]$row.ProcessId;parent=[int]$row.ParentProcessId;name=$row.Name;handles=$process.HandleCount;threads=$process.Threads.Count;private=$process.PrivateMemorySize64;working=$process.WorkingSet64;cpuTicks=$process.TotalProcessorTime.Ticks;gdi=$gui[0];user=$gui[1];started=$process.StartTime.ToUniversalTime().Ticks.ToString()})
  }catch{$remaining=Get-Process -Id ([int]$row.ProcessId) -ErrorAction SilentlyContinue;try{if($remaining -and !$remaining.HasExited){throw}}finally{if($remaining){$remaining.Dispose()}}}
  finally{if($null -ne $process){$process.Dispose()}}
}
$main=@($items | Where-Object {$_.id -eq $ApplicationPid})
if($main.Count -and $main[0].name -ne 'tools-desktop.exe'){throw 'PID is not the owned toolbox process'}
$privateWorking=@{}
if($items.Count){
  $filter=(@($items | ForEach-Object {"IDProcess=$($_.id)"}) -join ' OR ')
  foreach($counter in @(Get-CimInstance -Query ('SELECT IDProcess,WorkingSetPrivate FROM Win32_PerfFormattedData_PerfProc_Process WHERE '+$filter))){$privateWorking[[int]$counter.IDProcess]=[long]$counter.WorkingSetPrivate}
}
foreach($item in $items){$item['privateWorking']=if($privateWorking.ContainsKey($item.id)){$privateWorking[$item.id]}else{0L}}
$total=[ordered]@{processes=$items.Count;handles=0;threads=0;private=0L;working=0L;privateWorking=0L;cpuTicks=0L;gdi=0;user=0}
foreach($item in $items){foreach($field in @('handles','threads','private','working','privateWorking','cpuTicks','gdi','user')){$total[$field]+=$item[$field]}}
$result=[ordered]@{at=[DateTimeOffset]::UtcNow.ToUnixTimeMilliseconds();applicationPid=$ApplicationPid;main=if($main.Count){$main[0]}else{$null};total=$total;items=@($items.ToArray())}
if($Context){$os=Get-CimInstance Win32_OperatingSystem;$cpu=Get-CimInstance Win32_Processor | Select-Object -First 1; $result['context']=[ordered]@{windows=$os.Caption;version=$os.Version;build=$os.BuildNumber;cpu=$cpu.Name;logicalCores=[Environment]::ProcessorCount;memoryKiB=$os.TotalVisibleMemorySize;profile='debug'}}
$result | ConvertTo-Json -Depth 6 -Compress
