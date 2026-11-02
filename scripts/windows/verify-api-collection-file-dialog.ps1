param(
  [Parameter(Mandatory=$true)][int]$ApplicationPid,
  [ValidateSet('select','cancel','inspect')][string]$Action = 'inspect',
  [string]$SelectedPath = '',
  [ValidateSet('选择请求体文件','选择 WebSocket 二进制文件','导入 Python 脚本','导出 Python 脚本')][string]$DialogTitle = '选择请求体文件'
)
$ErrorActionPreference = 'Stop'
[Console]::OutputEncoding = [Text.UTF8Encoding]::new($false)
Add-Type -TypeDefinition @'
using System;
using System.Collections.Generic;
using System.Text;
using System.Runtime.InteropServices;
public static class CollectionFileDialogFixture {
  public delegate bool Visit(IntPtr window, IntPtr data);
  [DllImport("user32.dll")] static extern bool EnumWindows(Visit visit, IntPtr data);
  [DllImport("user32.dll")] static extern bool EnumChildWindows(IntPtr parent, Visit visit, IntPtr data);
  [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr window, out uint process);
  [DllImport("user32.dll", CharSet=CharSet.Unicode)] static extern int GetWindowText(IntPtr window, StringBuilder text, int size);
  [DllImport("user32.dll", CharSet=CharSet.Unicode)] static extern int GetClassName(IntPtr window, StringBuilder text, int size);
  [DllImport("user32.dll")] static extern int GetDlgCtrlID(IntPtr window);
  [DllImport("user32.dll")] static extern bool IsWindowVisible(IntPtr window);
  [DllImport("user32.dll", CharSet=CharSet.Unicode, SetLastError=true)] static extern IntPtr SendMessageTimeout(IntPtr window, uint message, IntPtr wp, string lp, uint flags, uint timeout, out IntPtr result);
  [DllImport("user32.dll", SetLastError=true)] static extern bool PostMessage(IntPtr window, uint message, IntPtr wp, IntPtr lp);
  public static IntPtr Find(int process, string title) {
    IntPtr found=IntPtr.Zero;
    EnumWindows((window,data)=>{uint owner;GetWindowThreadProcessId(window,out owner);if(owner==(uint)process && IsWindowVisible(window) && Class(window)=="#32770" && Title(window)==title) {found=window;return false;}return true;},IntPtr.Zero);
    return found;
  }
  public static string Class(IntPtr window) {var value=new StringBuilder(256);GetClassName(window,value,value.Capacity);return value.ToString();}
  public static string Title(IntPtr window) {var value=new StringBuilder(1024);GetWindowText(window,value,value.Capacity);return value.ToString();}
  public static IntPtr[] Children(IntPtr parent) {var children=new List<IntPtr>();EnumChildWindows(parent,(window,data)=>{children.Add(window);return children.Count<256;},IntPtr.Zero);return children.ToArray();}
  public static int Id(IntPtr window) {return GetDlgCtrlID(window);}
  public static bool Visible(IntPtr window) {return IsWindowVisible(window);}
  public static void Select(IntPtr dialog, string path) {
    IntPtr input=IntPtr.Zero, button=IntPtr.Zero;
    int fileNameId=Title(dialog)=="导出 Python 脚本" ? 1001 : 1148;
    foreach(var child in Children(dialog)) {if(Id(child)==fileNameId && Class(child)=="Edit") input=child;if(Id(child)==1 && Class(child)=="Button")button=child;}
    if(input==IntPtr.Zero) throw new Exception("Owned file-name Edit not found");
    IntPtr result;
    if(SendMessageTimeout(input,0x000c,IntPtr.Zero,path,2,2000,out result)==IntPtr.Zero) throw new Exception("File-name input timed out");
    if(button==IntPtr.Zero || !PostMessage(button,0x00f5,IntPtr.Zero,IntPtr.Zero)) throw new Exception("Owned open button failed");
  }
  public static void Cancel(IntPtr dialog) {if(!PostMessage(dialog,0x0010,IntPtr.Zero,IntPtr.Zero)) throw new Exception("Owned dialog close failed");}
}
'@
$deadline = [DateTime]::UtcNow.AddSeconds(20)
$dialog=[IntPtr]::Zero
while ($dialog -eq [IntPtr]::Zero -and [DateTime]::UtcNow -lt $deadline) {
  $dialog=[CollectionFileDialogFixture]::Find($ApplicationPid,$DialogTitle)
  if ($dialog -eq [IntPtr]::Zero) { Start-Sleep -Milliseconds 100 }
}
if ($dialog -eq [IntPtr]::Zero) { throw 'Owned collection file dialog did not open' }
if ($Action -eq 'inspect') {
  $items=@([CollectionFileDialogFixture]::Children($dialog) | ForEach-Object { @{ id=[CollectionFileDialogFixture]::Id($_); class=[CollectionFileDialogFixture]::Class($_); visible=[CollectionFileDialogFixture]::Visible($_) } })
  ConvertTo-Json -InputObject $items -Compress
} elseif ($Action -eq 'select') {
  if (-not [IO.Path]::IsPathRooted($SelectedPath)) { throw 'An absolute fixture path is required' }
  [CollectionFileDialogFixture]::Select($dialog,$SelectedPath)
  Write-Output '{"selected":true}'
} else {
  [CollectionFileDialogFixture]::Cancel($dialog)
  Write-Output '{"cancelled":true}'
}
