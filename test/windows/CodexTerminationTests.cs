using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.IO;
using System.Linq;
using System.Threading;
using System.Windows.Forms;

internal static class CodexTerminationTests
{
    private static int passed;
    private static void Check(bool value, string name)
    {
        if (!value) throw new Exception("FAIL: " + name);
        passed++; Console.WriteLine("PASS: " + name);
    }

    [STAThread]
    private static int Main(string[] args)
    {
        if (args.Length > 0 && args[0] == "--stubborn") { Thread.Sleep(60000); return 0; }
        if (args.Length > 0 && args[0] == "--graceful") {
            var form = new Form { Text = "Codex termination test fixture", ShowInTaskbar = true,
                StartPosition = FormStartPosition.Manual, Left = -2000, Top = -2000 };
            Application.Run(form); return 0;
        }
        // A winexe has no console code page; write UTF-8 directly to the redirected pipe.
        Console.SetOut(new StreamWriter(Console.OpenStandardOutput(), new System.Text.UTF8Encoding(false)) { AutoFlush = true });
        var processes = new List<Process>();
        try {
            Check(CodexTermination.AllowedWindows(@"C:\Program Files\WindowsApps\OpenAI.Codex_1\app\ChatGPT.exe"), "Codex package desktop recognized");
            Check(!CodexTermination.AllowedWindows(@"C:\Program Files\WindowsApps\OpenAI.ChatGPT_1\app\ChatGPT.exe"), "ChatGPT product excluded");
            Check(!CodexTermination.AllowedWindows(@"D:\unrelated\codex.exe"), "Unrelated executable excluded");
            Check(!CodexTermination.AllowedWindows(@"D:\.codex\codex-windows-sandbox-service.exe"), "System service excluded");
            Check(!CodexTermination.AllowedWindows(@"D:\.codex\powershell.exe"), "Shell excluded");
            string root = Path.GetDirectoryName(typeof(CodexTerminationTests).Assembly.Location);
            string fixture = Path.Combine(root, "fixture", ".codex", "codex.exe");
            string unrelated = Path.Combine(root, "fixture", "unrelated", "codex.exe");
            Directory.CreateDirectory(Path.GetDirectoryName(fixture));
            Directory.CreateDirectory(Path.GetDirectoryName(unrelated));
            File.Copy(typeof(CodexTerminationTests).Assembly.Location, fixture, true);
            File.Copy(fixture, unrelated, true);
            var graceful = Process.Start(new ProcessStartInfo(fixture, "--graceful") { UseShellExecute = false }); processes.Add(graceful);
            var stubborn = Process.Start(new ProcessStartInfo(fixture, "--stubborn") { UseShellExecute = false }); processes.Add(stubborn);
            var stale = Process.Start(new ProcessStartInfo(fixture, "--stubborn") { UseShellExecute = false }); processes.Add(stale);
            var other = Process.Start(new ProcessStartInfo(unrelated, "--stubborn") { UseShellExecute = false }); processes.Add(other);
            var deadline = Stopwatch.StartNew();
            while (graceful.MainWindowHandle == IntPtr.Zero && deadline.ElapsedMilliseconds < 5000) { Thread.Sleep(50); graceful.Refresh(); }
            Check(graceful.MainWindowHandle != IntPtr.Zero, "Graceful fixture window ready");
            var all = CodexTermination.InspectWindows();
            Check(all.Any(p => p.Pid == graceful.Id) && all.Any(p => p.Pid == stubborn.Id), "Fixture executables discovered");
            Check(!all.Any(p => p.Pid == other.Id), "Unrelated process not discovered");
            var selected = all.Where(p => p.Pid == graceful.Id || p.Pid == stubborn.Id || p.Pid == stale.Id).ToList();
            Check(selected.Count == 3, "Stop snapshot contains only three owned fixtures");
            selected.Single(p => p.Pid == stale.Id).Start = 0;
            var snapshot = new CodexTermination.Snapshot { Windows = selected };
            string message = CodexTermination.Stop(snapshot, @"D:\DeveloperToolbox\storage-ui\payload\windows");
            Console.WriteLine(message);
            Check(graceful.HasExited, "Normal close completed");
            Check(stubborn.HasExited && message.Contains("强制终止 1 个"), "Stubborn fixture forcibly terminated and verified");
            Check(!stale.HasExited, "Changed identity never terminated");
            Check(!other.HasExited, "Unrelated process survives");
            Check(message.StartsWith("Codex 终止未完全确认"), "Partial failure is reported honestly");
            Check(File.Exists(Path.Combine(root, "codex-stop-result.txt")), "Result persisted");
            var live = CodexTermination.Inspect(@"D:\DeveloperToolbox\storage-ui\payload\windows");
            Console.WriteLine("READ ONLY live snapshot: Windows=" + live.Windows.Count + ", WSL=" + live.Linux.Length);
            Console.WriteLine(passed + " passed, 0 failed");
            return 0;
        }
        catch (Exception ex) { Console.Error.WriteLine(ex); return 1; }
        finally {
            foreach (var process in processes) using (process) {
                if (!process.HasExited) { process.Kill(); process.WaitForExit(3000); }
                Console.WriteLine("Fixture PID " + process.Id + " exited=" + process.HasExited);
            }
        }
    }
}
