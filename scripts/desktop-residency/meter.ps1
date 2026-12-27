param([int] $Root, [int]$Interval = 400)
$ErrorActionPreference='Stop'
[Console]::OutputEncoding=[Text.UTF8Encoding]::new($false)
Add-Type -TypeDefinition @'
using System;
using System.Diagnostics;
using System.Runtime.InteropServices;
using System.Collections.Generic;
using System.Text;

public static class ResidencyMeter {
  [DllImport("ntdll.dll")]
  private static extern int NtQuerySystemInformation(int cls, IntPtr info, int n, out int need);
  [DllImport("user32.dll")]
  private static extern int GetGuiResources(IntPtr p, int type);
  [DllImport("user32.dll", CharSet=CharSet.Unicode)] static extern IntPtr FindWindowEx(IntPtr root,IntPtr last,string name,string title);
  [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr handle, out uint pid);
  [DllImport("user32.dll")] static extern bool PostMessage(IntPtr handle,uint msg,IntPtr arg,IntPtr param);
  static int Popup(int root, bool dismiss) {
    int count=0;
    IntPtr handle=IntPtr.Zero;
    while((handle=FindWindowEx(IntPtr.Zero,handle,"AierTrayPopup",null))!=IntPtr.Zero) {
      uint id;
      GetWindowThreadProcessId(handle,out id);
      if((int)id!=root)continue;
      count++;
      if(dismiss && Process.GetProcessById(root).ProcessName=="residency-fixture")
        PostMessage(handle,0x0010,IntPtr.Zero,IntPtr.Zero);
    }
    return count;
  }
  static int num(IntPtr p,int offset) => Marshal.ReadInt32(p,offset);
  static long big(IntPtr p,int offset) => Marshal.ReadInt64(p,offset);
  public static string Read(int root) => Snapshot(root, null);
  public static string Check(string keys) => Snapshot(0, new HashSet<string>(keys.Split(',')));
  static string Snapshot(int root, HashSet<string> watched) {
    bool close=root<0;root=Math.Abs(root);
    if(IntPtr.Size!=8) throw new NotSupportedException();
    int size=1024*1024*4;
    IntPtr mem=IntPtr.Zero;
    try {
      for(;;) {
        mem=Marshal.AllocHGlobal(size);
        int need;
        int s=NtQuerySystemInformation(5,mem,size,out need);
        if(s==0)break;
        if((uint)s!=0xc0000004 || need>134217728)throw new InvalidOperationException("Process list unavailable");
        Marshal.FreeHGlobal(mem);
        mem=IntPtr.Zero;
        size=Math.Max(size*2,need+65536);
      }
      var live=new Dictionary<int,IntPtr>();
      var nodes=new List<int>();
      var pos=mem;
      while(true) {
        int pid=num(pos,80);
        live[pid]=pos;
        if(num(pos,0)==0)break;
        pos+=num(pos,0);
      }
      if (watched != null) {
        foreach (var entry in live) {
          if (watched.Contains(entry.Key+":"+(big(entry.Value,32)/10000))) nodes.Add(entry.Key);
        }
        return "["+string.Join(",",nodes)+"]";
      }
      if(!live.ContainsKey(root))return "[]";
      nodes.Add(root);
      var seen=new HashSet<int>(){root};
      for(int i=0;i<nodes.Count;i++) {
        foreach(var row in live) {
          if(num(row.Value,88)==nodes[i] && big(row.Value,32)>=big(live[nodes[i]],32) && seen.Add(row.Key))nodes.Add(row.Key);
        }
      }
      var rows=new List<string>();
      foreach(int id in nodes) {
        IntPtr p=live[id];
        string nm=Marshal.PtrToStringUni(Marshal.ReadIntPtr(p,64),Marshal.ReadInt16(p,56)/2);
        string name=id==root?"host":string.Equals(nm,"msedgewebview2.exe",StringComparison.OrdinalIgnoreCase)?"webview":string.Equals(nm,"residency-fixture.exe",StringComparison.OrdinalIgnoreCase)?"symbol":string.Equals(nm,"conhost.exe",StringComparison.OrdinalIgnoreCase)?"conhost":"child";
        int gdi=0,user=0;
        if(id==root)try{
          using(Process pr=Process.GetProcessById(id)){
            gdi=GetGuiResources(pr.Handle,0);
            user=GetGuiResources(pr.Handle,1);
          }
        }catch(InvalidOperationException){}catch(ArgumentException){}catch(System.ComponentModel.Win32Exception){}
        rows.Add(string.Join(",",id,num(p,88),"\""+name+"\"",big(p,200),big(p,8),big(p,144),num(p,4),num(p,96),big(p,40)+big(p,48),gdi,user,big(p,32)/10000,id==root?Popup(root,close):0));
      }
      return "[["+string.Join("],[",rows)+"]]";
    } finally {if(mem!=IntPtr.Zero)Marshal.FreeHGlobal(mem);}
  }
}
'@
if ($Root -eq 0) {
  Write-Output 'ready'
  while ($line=[Console]::ReadLine()) {
    if($line.StartsWith('check ')) {
      [Console]::WriteLine([ResidencyMeter]::Check($line.Substring(6)))
      continue
    }
    $target=[int]$line
    if ($target -eq 0){break}
    [Console]::WriteLine([ResidencyMeter]::Read($target))
  }
} else {
  $row = [ResidencyMeter]::Read($Root)
  while($row -ne '[]') {
    Write-Output $row
    Start-Sleep -Milliseconds $Interval
    $row = [ResidencyMeter]::Read($Root)
  }
}
