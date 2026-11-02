param(
  [Parameter(Mandatory=$true)][int]$ApplicationPid,
  [ValidateSet('narrow','restore')][string]$Action='narrow',
  [Parameter(Mandatory=$true)][string]$StatePath
)
$ErrorActionPreference='Stop'
[Console]::OutputEncoding=[Text.UTF8Encoding]::new($false)
if($StatePath -notmatch 'api-collections-p(?:12|13)-[^\\]+\\window-state\.json$'){throw 'Only the owned window state file is permitted'}
Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
public static class CollectionWindowFixture {
  [StructLayout(LayoutKind.Sequential)] public struct Point {public int X,Y;}
  [StructLayout(LayoutKind.Sequential)] public struct Rect {public int Left,Top,Right,Bottom;}
  [StructLayout(LayoutKind.Sequential)] public struct Placement {public uint Length,Flags,ShowCmd;public Point Minimum,Maximum;public Rect Normal;}
  [DllImport("user32.dll")] public static extern IntPtr SetThreadDpiAwarenessContext(IntPtr context);
  [DllImport("user32.dll")] public static extern uint GetDpiForWindow(IntPtr window);
  [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr window,out uint pid);
  [DllImport("user32.dll")] public static extern bool GetWindowPlacement(IntPtr window,ref Placement value);
  [DllImport("user32.dll")] public static extern bool SetWindowPlacement(IntPtr window,ref Placement value);
  [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr window,out Rect value);
  [DllImport("user32.dll")] public static extern bool GetClientRect(IntPtr window,out Rect value);
  [DllImport("user32.dll")] public static extern bool ShowWindow(IntPtr window,int state);
  [DllImport("user32.dll")] public static extern bool SetWindowPos(IntPtr window,IntPtr after,int x,int y,int width,int height,uint flags);
  public static Placement Read(IntPtr window){var value=new Placement();value.Length=(uint)Marshal.SizeOf(value);if(!GetWindowPlacement(window,ref value))throw new Exception("Window placement unavailable");return value;}
  public static void Narrow(IntPtr window){ShowWindow(window,9);Rect outer,client;if(!GetWindowRect(window,out outer)||!GetClientRect(window,out client))throw new Exception("Window bounds unavailable");var dpi=GetDpiForWindow(window);if(dpi<96||dpi>384)throw new Exception("DPI outside fixture budget");int width=(int)(960*dpi/96)+outer.Right-outer.Left-client.Right;int height=(int)(600*dpi/96)+outer.Bottom-outer.Top-client.Bottom;if(!SetWindowPos(window,IntPtr.Zero,0,0,width,height,0x14))throw new Exception("Owned window resize failed");}
}
'@
[void][CollectionWindowFixture]::SetThreadDpiAwarenessContext([IntPtr](-4))
$process=Get-Process -Id $ApplicationPid -ErrorAction Stop
if($process.ProcessName -ne 'tools-desktop'){throw 'Only the owned toolbox window is permitted'}
$window=$process.MainWindowHandle
[uint32]$owner=0
[void][CollectionWindowFixture]::GetWindowThreadProcessId($window,[ref]$owner)
if($window -eq [IntPtr]::Zero -or $owner -ne $ApplicationPid){throw 'Owned toolbox window not found'}
if($Action -eq 'narrow'){
  if(Test-Path -LiteralPath $StatePath){throw 'A window restoration is already pending'}
  $placement=[CollectionWindowFixture]::Read($window)
  @{ApplicationPid=$ApplicationPid;Placement=$placement} | ConvertTo-Json -Depth 5 | Set-Content -LiteralPath $StatePath -Encoding UTF8
  [CollectionWindowFixture]::Narrow($window)
}else{
  $saved=Get-Content -LiteralPath $StatePath -Raw | ConvertFrom-Json
  if($saved.ApplicationPid -ne $ApplicationPid){throw 'Window state belongs to another process'}
  $placement=[CollectionWindowFixture]::Read($window)
  $placement.Flags=$saved.Placement.Flags;$placement.ShowCmd=$saved.Placement.ShowCmd
  $point=$placement.Minimum;$point.X=$saved.Placement.Minimum.X;$point.Y=$saved.Placement.Minimum.Y;$placement.Minimum=$point
  $point=$placement.Maximum;$point.X=$saved.Placement.Maximum.X;$point.Y=$saved.Placement.Maximum.Y;$placement.Maximum=$point
  $normal=$placement.Normal;$normal.Left=$saved.Placement.Normal.Left;$normal.Top=$saved.Placement.Normal.Top;$normal.Right=$saved.Placement.Normal.Right;$normal.Bottom=$saved.Placement.Normal.Bottom;$placement.Normal=$normal
  if(![CollectionWindowFixture]::SetWindowPlacement($window,[ref]$placement)){throw 'Owned window restore failed'}
  Remove-Item -LiteralPath $StatePath
}
Write-Output '{"ownedWindowUpdated":true}'
