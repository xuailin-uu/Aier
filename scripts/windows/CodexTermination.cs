using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.IO;
using System.Linq;
using System.Text;
using System.Threading;
using System.Web.Script.Serialization;

// Fixed executable scope, current Windows session, no command-line substring kills.
internal static class CodexTermination
{
    internal sealed class Target
    {
        public int Pid;
        public long Start;
        public string Exe;
    }

    internal sealed class Snapshot
    {
        internal List<Target> Windows = new List<Target>();
        internal object[] Linux = new object[0];
        internal bool WslRunning;
        internal string Describe()
        {
            return "Windows：" + Windows.Count + " 个；WSL Ubuntu-22.04：" + Linux.Length + " 个。\r\n" +
                string.Join("\r\n", Windows.GroupBy(t => Path.GetFileName(t.Exe), StringComparer.OrdinalIgnoreCase)
                    .Select(group => group.Key + "：" + group.Count() + " 个").ToArray());
        }
    }

    internal static bool AllowedWindows(string path)
    {
        string name = Path.GetFileName(path).ToLowerInvariant();
        string normalized = path.Replace('/', '\\').ToLowerInvariant();
        if (normalized.Contains(@"\windowsapps\openai.codex_") && normalized.Contains(@"\app\"))
            return name == "chatgpt.exe" || name == "codex.exe";
        bool knownRoot = normalized.Contains(@"\appdata\local\openai\codex\") ||
            normalized.Contains(@"\.codex\") || normalized.Contains(@"\.vscode\extensions\openai.chatgpt-") ||
            normalized.Contains(@"\@openai\codex\");
        return knownRoot && (name == "codex.exe" || name == "codex-code-mode-host.exe" || name == "codex-computer-use-swift.exe");
    }

    internal static List<Target> InspectWindows()
    {
        var targets = new List<Target>();
        int session = Process.GetCurrentProcess().SessionId;
        foreach (var process in Process.GetProcesses()) using (process)
        {
            // Avoid querying protected/system processes unrelated to the allowlist.
            string name;
            try { name = process.ProcessName.ToLowerInvariant(); }
            catch (InvalidOperationException) { continue; }
            if (name != "chatgpt" && name != "codex" && name != "codex-code-mode-host" && name != "codex-computer-use-swift") continue;
            try
            {
                if (process.SessionId != session) continue;
                string exe = process.MainModule.FileName;
                if (AllowedWindows(exe)) targets.Add(new Target { Pid = process.Id, Start = process.StartTime.ToUniversalTime().Ticks, Exe = exe });
            }
            catch (InvalidOperationException) { }
            catch (System.ComponentModel.Win32Exception) { throw new IOException("无法检查 Codex 进程身份；请确认当前用户有访问权限。"); }
        }
        return targets;
    }

    private static string RunWsl(string args, string input, bool unicode)
    {
        var info = new ProcessStartInfo(Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.System), "wsl.exe"), args) {
            UseShellExecute = false, CreateNoWindow = true, RedirectStandardOutput = true, RedirectStandardError = true,
            RedirectStandardInput = input != null, StandardOutputEncoding = unicode ? Encoding.Unicode : Encoding.UTF8
        };
        using (var process = Process.Start(info))
        {
            var output = process.StandardOutput.ReadToEndAsync();
            var errors = process.StandardError.ReadToEndAsync();
            if (input != null) { process.StandardInput.Write(input); process.StandardInput.Close(); }
            if (!process.WaitForExit(25000)) {
                process.Kill(); process.WaitForExit(3000);
                throw new IOException("WSL 进程检查或终止超时；结果未知，请刷新后重试。");
            }
            if (process.ExitCode != 0) throw new IOException("WSL 操作失败：" + errors.GetAwaiter().GetResult().Trim());
            return output.GetAwaiter().GetResult().Trim('\0', '\r', '\n', ' ');
        }
    }

    private static string WslHelper(string payload, bool stop)
    {
        string path = Path.Combine(payload, "..", "stop-codex.py");
        // Deployment has a fixed D: location; do not interpolate arbitrary shell text.
        if (!File.Exists(path)) throw new IOException("缺少 Codex 终止辅助程序，请重新部署构建存储管理。");
        return "-d Ubuntu-22.04 -u root --exec /usr/bin/python3 /mnt/d/DeveloperToolbox/storage-ui/payload/stop-codex.py" + (stop ? " --stop" : "");
    }

    internal static Snapshot Inspect(string payload)
    {
        var result = new Snapshot { Windows = InspectWindows() };
        string running = RunWsl("--list --running --quiet", null, true);
        result.WslRunning = running.Replace("\0", "").Split(new[] { '\r', '\n' }, StringSplitOptions.RemoveEmptyEntries)
            .Any(line => line.Trim() == "Ubuntu-22.04");
        // Never start a stopped distribution to inspect or terminate Codex.
        if (result.WslRunning) result.Linux = new JavaScriptSerializer().Deserialize<object[]>(RunWsl(WslHelper(payload, false), null, false));
        return result;
    }

    internal static string Stop(Snapshot snapshot, string payload)
    {
        var failures = new List<string>();
        int forced = 0;
        // Finish WSL work before closing the desktop host that may own this chat.
        if (snapshot.WslRunning && snapshot.Linux.Length > 0) {
            try {
                var linux = new JavaScriptSerializer().Deserialize<Dictionary<string, object>>(
                    RunWsl(WslHelper(payload, true), new JavaScriptSerializer().Serialize(snapshot.Linux), false));
                forced += Convert.ToInt32(linux["forced"]);
                foreach (var error in (System.Collections.IEnumerable)linux["errors"]) failures.Add(Convert.ToString(error));
            }
            catch (Exception ex) { failures.Add(ex.Message); }
        }
        var handles = new List<Process>();
        try {
            foreach (var target in snapshot.Windows) {
                Process process = null;
                try {
                    process = Process.GetProcessById(target.Pid);
                    // Open and retain the OS handle before checking identity and acting.
                    IntPtr pinned = process.Handle;
                    if (process.HasExited) continue;
                    if (process.StartTime.ToUniversalTime().Ticks != target.Start ||
                        process.SessionId != Process.GetCurrentProcess().SessionId ||
                        !string.Equals(process.MainModule.FileName, target.Exe, StringComparison.OrdinalIgnoreCase) || !AllowedWindows(target.Exe))
                        throw new IOException("PID " + target.Pid + " 身份已变化，已跳过。");
                    handles.Add(process); process = null;
                }
                catch (ArgumentException) { }
                catch (InvalidOperationException) { }
                catch (Exception ex) { failures.Add(ex.Message); }
                finally { if (process != null) process.Dispose(); }
            }
            foreach (var process in handles) {
                try { if (!process.HasExited) process.CloseMainWindow(); }
                catch (Exception ex) { failures.Add("请求退出 PID " + process.Id + "：" + ex.Message); }
            }
            var deadline = Stopwatch.StartNew();
            while (deadline.ElapsedMilliseconds < 8000 && handles.Any(p => !p.HasExited)) Thread.Sleep(100);
            foreach (var process in handles) {
                try { if (!process.HasExited) { process.Kill(); forced++; } }
                catch (Exception ex) { failures.Add("强制终止 PID " + process.Id + "：" + ex.Message); }
            }
            deadline.Restart();
            foreach (var process in handles) {
                int wait = Math.Max(0, 3000 - (int)deadline.ElapsedMilliseconds);
                if (!process.WaitForExit(wait)) failures.Add("PID " + process.Id + " 尚未退出。");
            }
        }
        finally { foreach (var process in handles) process.Dispose(); }
        int remaining = -1;
        try { var after = Inspect(payload); remaining = after.Windows.Count + after.Linux.Length; }
        catch (Exception ex) { failures.Add("退出复查失败：" + ex.Message); }
        string message = remaining == 0 && failures.Count == 0 ? "Codex 已终止。" : "Codex 终止未完全确认。";
        message += " 强制终止 " + forced + " 个；剩余 " + (remaining < 0 ? "未知" : remaining.ToString()) + " 个。";
        if (remaining > 0) message += " 可能有进程自动重启，请刷新后重试。";
        if (failures.Count > 0) message += "\r\n" + string.Join("\r\n", failures.Take(8).ToArray());
        // Survives the Codex desktop closing; never record command lines or chat data.
        string report = Path.Combine(AppDomain.CurrentDomain.BaseDirectory, "codex-stop-result.txt");
        File.WriteAllText(report, DateTime.Now.ToString("s") + "\r\n" + message, Encoding.UTF8);
        return message;
    }
}
