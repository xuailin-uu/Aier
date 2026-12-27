using System;
using System.IO;
using System.Diagnostics;
using System.Text;
using System.Text.RegularExpressions;
using System.Runtime.InteropServices;
using System.ComponentModel;

class IsolatedDesktop {
  [StructLayout(LayoutKind.Sequential, CharSet=CharSet.Unicode)]
  struct Start {
    public int size;
    public string reserved, desktop, title;
    public int x, y, width, height, charsX, charsY, fill, flags;
    public short show, reserved2;
    public IntPtr rb, stdin, stdout, stderr;
  }
  [StructLayout(LayoutKind.Sequential)]
  struct Child { public IntPtr process, thread; public int pid, tid; }
  [DllImport("user32.dll",SetLastError=true,CharSet=CharSet.Unicode)]
  static extern IntPtr CreateDesktop(string name, IntPtr device, IntPtr mode, int flags, int access, IntPtr attrs);
  [DllImport("user32.dll",SetLastError=true)] static extern IntPtr OpenInputDesktop(int flags, bool inherit, int access);
  [DllImport("user32.dll",SetLastError=true)] static extern bool CloseDesktop(IntPtr desktop);
  [DllImport("user32.dll",SetLastError=true)] static extern IntPtr GetThreadDesktop(int thread);
  [DllImport("user32.dll",SetLastError=true,CharSet=CharSet.Unicode)]
  static extern bool GetUserObjectInformation(IntPtr user, int index, StringBuilder data, int length, out int used);
  [DllImport("kernel32.dll")] static extern int GetCurrentThreadId();
  [DllImport("kernel32.dll",SetLastError=true)] static extern bool CloseHandle(IntPtr handle);
  [DllImport("kernel32.dll",SetLastError=true)] static extern IntPtr GetStdHandle(int id);
  [DllImport("kernel32.dll",SetLastError=true)] static extern bool SetHandleInformation(IntPtr handle, int mask, int flags);
  [DllImport("kernel32.dll",SetLastError=true,CharSet=CharSet.Unicode)]
  static extern bool CreateProcess(string app, StringBuilder args, IntPtr processAttr, IntPtr threadAttr,
    bool inherit, int flags, IntPtr env, string cwd, ref Start start, out Child child);
  [DllImport("kernel32.dll",SetLastError=true)] static extern uint WaitForSingleObject(IntPtr handle, uint ms);
  [DllImport("kernel32.dll",SetLastError=true)] static extern bool GetExitCodeProcess(IntPtr handle, out int code);
  [DllImport("kernel32.dll",SetLastError=true)] static extern bool TerminateProcess(IntPtr handle, uint code);

  static void Need(bool value) { if (!value) throw new Win32Exception(Marshal.GetLastWin32Error()); }
  static string Name(IntPtr d) {
    Need(d!=IntPtr.Zero);
    var name=new StringBuilder(256);int used;
    Need(GetUserObjectInformation(d,2,name,512,out used));
    return name.ToString();
  }
  static void CheckDesktop(string name, IntPtr chosen) {
    var input=OpenInputDesktop(0,false,1);
    try { if(Name(chosen)!=name || String.Equals(Name(input),name,StringComparison.OrdinalIgnoreCase)) throw new Exception("No isolated desktop"); }
    finally {if(input!=IntPtr.Zero)CloseDesktop(input);}
  }
  static IntPtr Pipe(int id) {
    var h=GetStdHandle(id);
    Need(SetHandleInformation(h,1,1));
    return h;
  }
  static int Run(string[] args) {
    string name=Environment.GetEnvironmentVariable("RESIDENCY_DESKTOP")??"";
    if (!Regex.IsMatch(name,@"\AToolboxMeasure_[a-f0-9]{32}\z")) throw new Exception("Private desktop required");
    if (args.Length==1 && args[0]=="verify") {
      CheckDesktop(name,GetThreadDesktop(GetCurrentThreadId()));
      Console.WriteLine("isolated");
      return 0;
    }
    var parent=Process.GetProcessById(int.Parse(Environment.GetEnvironmentVariable("RESIDENCY_PARENT")));
    if (parent.ProcessName!="node")throw new Exception("Node test runner required");
    var root=AppDomain.CurrentDomain.BaseDirectory;
    if (!root.StartsWith(@"D:\DeveloperToolbox\",StringComparison.OrdinalIgnoreCase))throw new Exception("Unexpected fixture location");
    bool fixture=false;
    string exe, extra="";
    if (args.Length==1 && args[0]=="meter") {
      exe=Environment.GetEnvironmentVariable("RESIDENCY_METER");
      if(!String.Equals(Path.GetFileName(exe),"pwsh.exe",StringComparison.OrdinalIgnoreCase)||!Path.IsPathRooted(exe))throw new Exception("PowerShell meter is unavailable");
      extra=" -NoProfile -NonInteractive -File \""+Path.Combine(root,"meter.ps1")+"\"";
    } else if (args.Length==1 && args[0]=="check") {
      exe=Process.GetCurrentProcess().MainModule.FileName;
      extra=" verify";
    } else if ((args.Length==2||args.Length==3&&args[2]=="--background") && args[0]=="fixture" && Regex.IsMatch(args[1],@"\A[a-zA-Z0-9-]+\z")) {
      exe=Path.Combine(Path.Combine(root,args[1]),"residency-fixture.exe");
      if(!Regex.IsMatch(Environment.GetEnvironmentVariable("RESIDENCY_PROFILE")??"", @"\A[a-zA-Z0-9-]+\z"))throw new Exception("No test profile");
      if(args.Length==3)extra=" --background";
      fixture=true;
    } else throw new Exception("Unknown test");
    if(!File.Exists(exe))throw new Exception("Missing test binary");
    IntPtr desk=CreateDesktop(name,IntPtr.Zero,IntPtr.Zero,0,0x83,IntPtr.Zero);
    Need(desk!=IntPtr.Zero);
    try {
      CheckDesktop(name,desk);
      Start info=new Start();
      info.size=Marshal.SizeOf(info);info.desktop=name; info.flags=0x100;
      info.stdin=Pipe(-10);info.stdout=Pipe(-11);info.stderr=Pipe(-12);
      Child child;
      Need(CreateProcess(exe,new StringBuilder("\""+exe+"\""+extra),IntPtr.Zero,IntPtr.Zero,true,
        0x08000000,IntPtr.Zero,Path.GetDirectoryName(exe),ref info,out child));
      try {
        if(fixture)Console.WriteLine("MEASURE fixture_pid "+child.pid);
        while(true) {
          uint result=WaitForSingleObject(child.process,500);
          if(result==0)break;
          if(result!=258||parent.HasExited) {
            TerminateProcess(child.process,74);
            WaitForSingleObject(child.process,5000); return 74;
          }
        }
        int code;Need(GetExitCodeProcess(child.process,out code));return code;
      } finally { CloseHandle(child.thread);CloseHandle(child.process); }
    } finally { CloseDesktop(desk); }
  }
  static int Main(string[] args) {
    try {return Run(args);}catch(Exception e){Console.Error.WriteLine(e.Message);return 78;}
  }
}
