using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.Drawing;
using System.Globalization;
using System.IO;
using System.Text.RegularExpressions;
using System.Threading;
using System.Threading.Tasks;
using System.Web.Script.Serialization;
using System.Windows.Forms;
using Microsoft.Win32;

// Windows inbox controls; no WebView, local HTTP server, or background GUI process.
internal sealed class BuildStorageManager : Form
{
    private const string GuardRoot = @"D:\DeveloperToolbox\storage-guard";
    private readonly string payload = Path.Combine(AppDomain.CurrentDomain.BaseDirectory, "payload", "windows");
    private readonly Label summary = new Label();
    private readonly Label build = new Label();
    private readonly Label remaining = new Label();
    private readonly Label disk = new Label();
    private readonly Label wsl = new Label();
    private readonly Label safety = new Label();
    private readonly Label result = new Label();
    private readonly Label operation = new Label();
    private readonly ProgressBar usage = new ProgressBar();
    private readonly Button refresh = new Button();
    private readonly Button install = new Button();
    private readonly Button clean = new Button();
    private readonly ComboBox theme = new ComboBox();
    private readonly System.Windows.Forms.Timer timer = new System.Windows.Forms.Timer();
    private readonly CancellationTokenSource closing = new CancellationTokenSource();
    private Process probe;
    private bool loading;
    private bool actionRunning;

    [STAThread]
    private static void Main(string[] args)
    {
        bool created;
        using (var singleton = new Mutex(true, @"Local\DeveloperToolbox-StorageGui", out created))
        {
            if (!created) { MessageBox.Show("构建存储管理已经打开。", "构建存储管理"); return; }
            Application.EnableVisualStyles();
            Application.SetCompatibleTextRenderingDefault(false);
            int themeIndex = Array.IndexOf(args, "--theme=dark") >= 0 ? 2 : Array.IndexOf(args, "--theme=light") >= 0 ? 1 : 0;
            Application.Run(new BuildStorageManager(themeIndex));
        }
    }

    internal BuildStorageManager(int themeIndex)
    {
        Text = "构建存储管理";
        Font = new Font("Microsoft YaHei UI", 9F);
        AutoScaleMode = AutoScaleMode.Dpi;
        ClientSize = new Size(820, 670);
        MinimumSize = new Size(800, 700);
        StartPosition = FormStartPosition.CenterScreen;
        var root = new TableLayoutPanel { Dock = DockStyle.Fill, Padding = new Padding(24), ColumnCount = 1, RowCount = 13, AutoScroll = true };
        root.ColumnStyles.Add(new ColumnStyle(SizeType.Percent, 100));
        Controls.Add(root);
        var title = new Label { Text = "构建存储", AutoSize = true, Font = new Font(Font.FontFamily, 18F, FontStyle.Bold), Margin = new Padding(0, 0, 0, 12) };
        root.Controls.Add(title);
        SetupLabel(summary, "正在读取实际占用…", 44); root.Controls.Add(summary);
        SetupLabel(build, "Windows Cargo 构建目录（含共享依赖）", 32); root.Controls.Add(build);
        usage.Dock = DockStyle.Fill; usage.Maximum = 1500; usage.Height = 18; usage.Margin = new Padding(0, 0, 0, 8); root.Controls.Add(usage);
        SetupLabel(remaining, "", 28); root.Controls.Add(remaining);
        var path = new Label { Text = @"D:\DeveloperToolbox\cargo-target", AutoSize = true, Margin = new Padding(0, 0, 0, 20), Font = new Font("Consolas", 9F) }; root.Controls.Add(path);
        SetupLabel(disk, "D 盘剩余空间：读取中", 36); root.Controls.Add(disk);
        SetupLabel(wsl, "WSL 目录占用：读取中", 52); root.Controls.Add(wsl);
        SetupLabel(safety, "正在检查开发与构建进程…", 52); root.Controls.Add(safety);
        SetupLabel(result, "", 56); root.Controls.Add(result);
        SetupLabel(operation, "手动清理：尚未执行", 60); root.Controls.Add(operation);
        var actions = new FlowLayoutPanel { Dock = DockStyle.Fill, AutoSize = true, WrapContents = true, Margin = new Padding(0, 12, 0, 0) };
        SetupButton(refresh, "刷新", 76); SetupButton(install, "启用自动维护", 132);
        SetupButton(clean, "强制关闭 WSL 并清理", 196);
        actions.Controls.AddRange(new Control[] { refresh, install, clean }); root.Controls.Add(actions);
        var footer = new FlowLayoutPanel { Dock = DockStyle.Fill, AutoSize = true, Margin = new Padding(0, 16, 0, 0) };
        footer.Controls.Add(new Label { Text = "主题", AutoSize = true, Padding = new Padding(0, 5, 4, 0) });
        theme.DropDownStyle = ComboBoxStyle.DropDownList; theme.Width = 100; theme.Items.AddRange(new object[] { "跟随系统", "浅色", "深色" });
        theme.SelectedIndex = themeIndex; footer.Controls.Add(theme);
        footer.Controls.Add(new Label { Text = "每 60 秒刷新 · 自动维护每 15 分钟检查 · 单位 GiB", AutoSize = true, Padding = new Padding(12, 5, 0, 0) }); root.Controls.Add(footer);
        refresh.Click += async delegate { await RefreshUsage(); };
        install.Click += async delegate { await RunAction(true, ""); };
        clean.Click += async delegate { await RunAction(false, "ForceStopAndClean"); };
        theme.SelectedIndexChanged += delegate { ApplyTheme(); };
        foreach (var button in new[] { install, clean }) button.EnabledChanged += delegate { ApplyTheme(); };
        Shown += async delegate { ApplyTheme(); await RefreshUsage(); };
        timer.Interval = 60000; timer.Tick += async delegate { if (!actionRunning) await RefreshUsage(); }; timer.Start();
        FormClosed += delegate {
            closing.Cancel(); timer.Stop(); timer.Dispose();
            // Only our read-only probe is terminated. Maintenance belongs to Windows.
            if (probe != null) { try { if (!probe.HasExited) { probe.Kill(); probe.WaitForExit(3000); } } catch (InvalidOperationException) { } }
            closing.Dispose();
        };
    }

    private static void SetupLabel(Label label, string text, int height)
    {
        label.Text = text; label.Dock = DockStyle.Fill; label.AutoSize = false; label.Height = height;
        label.MinimumSize = new Size(0, height); label.Margin = new Padding(0); label.AutoEllipsis = true;
    }

    private static void SetupButton(Button button, string text, int width)
    {
        button.Text = text; button.Width = width; button.Height = 32; button.Margin = new Padding(0, 0, 8, 8);
        button.FlatStyle = FlatStyle.Flat; button.AccessibleName = text; button.UseVisualStyleBackColor = false;
    }

    private string Script(string file)
    {
        string installed = Path.Combine(GuardRoot, file);
        return File.Exists(Path.Combine(GuardRoot, "installed.json")) && File.Exists(installed) ? installed : Path.Combine(payload, file);
    }

    private async Task RefreshUsage()
    {
        if (loading || actionRunning || closing.IsCancellationRequested) return;
        loading = true; refresh.Enabled = false;
        try
        {
            string script = Script("maintain-build-storage.ps1");
            var info = new ProcessStartInfo("powershell.exe", "-NoProfile -NonInteractive -ExecutionPolicy Bypass -File \"" + script + "\" -Mode Inspect") {
                UseShellExecute = false, CreateNoWindow = true, RedirectStandardOutput = true, RedirectStandardError = true
            };
            using (var process = new Process { StartInfo = info })
            {
                probe = process; process.Start();
                var outputTask = process.StandardOutput.ReadToEndAsync();
                var errorTask = process.StandardError.ReadToEndAsync();
                bool ended = await Task.Run(delegate { return process.WaitForExit(90000); });
                if (!ended) { process.Kill(); process.WaitForExit(); throw new IOException("读取占用超时，请稍后刷新。"); }
                string output = await outputTask; string errors = await errorTask;
                if (closing.IsCancellationRequested) return;
                if (process.ExitCode != 0) throw new IOException("读取失败：" + errors.Trim());
                var data = new JavaScriptSerializer().Deserialize<Dictionary<string, object>>(output);
                double bytes = Number(data, "BuildBytes"), limit = Number(data, "LimitBytes");
                bool active = Convert.ToBoolean(data["Active"]), installed = Convert.ToBoolean(data["Installed"]);
                summary.Text = active ? "150 GiB 硬上限已启用；125 GiB 开始回收，回收到 100 GiB 以下。" : installed ? "计划：150 GiB 上限，125 GiB 回收。自动维护已安装。\r\n硬上限尚未生效；可直接使用“强制关闭 WSL 并清理”。" : "计划：150 GiB 上限，125 GiB 回收。尚未启用硬上限与自动维护。\r\n点击“启用自动维护”并批准 Windows 管理员授权。";
                build.Text = (active ? "Windows Cargo 卷用量（含共享依赖）：" : "Windows Cargo 文件合计（迁移前）：") + GiB(bytes) + " / " + GiB(limit);
                remaining.Text = (active ? "距离硬上限还剩 " : "距离计划上限还剩 ") + GiB(Math.Max(0, limit - bytes)) + "；距离回收线还剩 " + GiB(Math.Max(0, Number(data, "ReclaimAtBytes") - bytes));
                usage.Value = Math.Max(0, Math.Min(1500, (int)Math.Round(bytes / limit * 1500)));
                disk.Text = "D 盘剩余：" + GiB(Number(data, "DFreeBytes")) + "　·　低于 100 GiB 触发回收";
                wsl.Text = "WSL 目录：" + GiB(Number(data, "WslBytes")) + "　·　超过 300 GiB 触发维护\r\n" + @"D:\WSL\Ubuntu-22.04";
                var workload = (Dictionary<string, object>)data["Workload"];
                bool busy = Convert.ToBoolean(workload["BuildBusy"]);
                safety.Text = busy ? "Windows 构建或目标目录内程序正在运行：清理暂缓。" : "手动清理会先强制关闭所有 WSL 发行版，再清理 Windows 编译产物并压缩 Ubuntu-22.04 磁盘。\r\n请先保存全部工作；该操作会中断当前对话、WSL 终端、服务和构建。";
                bool running = false;
                var manual = data.ContainsKey("ManualOperation") ? data["ManualOperation"] as Dictionary<string, object> : null;
                if (manual != null) {
                    running = Convert.ToString(manual["Status"]) == "Running";
                    operation.Text = "手动清理：" + TranslateStage(Convert.ToString(manual["Stage"])) +
                        "\r\n" + Translate(Convert.ToString(manual["Result"])) + " · " + Convert.ToString(manual["UpdatedUtc"]);
                }
                clean.Enabled = installed && !busy && !running && !actionRunning;
                install.Enabled = !active && !running && !actionRunning;
                install.Text = installed ? "检查限容迁移" : "启用自动维护";
                result.Text = "自动维护：" + Translate(Convert.ToString(data["LastResult"])) + "；最近压缩释放 " + GiB(Number(data, "LastCompactReleasedBytes")) + "\r\n更新时间：" + DateTime.Now.ToString("HH:mm:ss");
            }
        }
        catch (Exception ex) { if (!closing.IsCancellationRequested) { result.Text = ex.Message; clean.Enabled = false; } }
        finally { probe = null; loading = false; if (!closing.IsCancellationRequested) refresh.Enabled = !actionRunning; }
    }

    private async Task RunAction(bool setup, string mode)
    {
        if (actionRunning) return;
        actionRunning = true; refresh.Enabled = install.Enabled = clean.Enabled = false;
        string actionError = null;
        try
        {
            if (!setup && MessageBox.Show(this,
                "确认已保存全部工作，并强制关闭所有 WSL 发行版后清理？\r\n\r\nWSL 终端、服务、Codex 和进行中的构建会立即中断，未保存内容可能丢失。\r\n随后清理 Windows Cargo 编译产物，并压缩 Ubuntu-22.04 磁盘。下次构建需要重新编译。\r\n源码、应用数据和独立发行副本会保留。",
                "强制关闭 WSL 并清理", MessageBoxButtons.OKCancel, MessageBoxIcon.Warning, MessageBoxDefaultButton.Button2) != DialogResult.OK) {
                actionRunning = false; await RefreshUsage(); operation.Text = "手动清理：已取消，未关闭 WSL。"; return;
            }
            bool performInstall = setup && !File.Exists(Path.Combine(GuardRoot, "installed.json"));
            string path = performInstall ? Path.Combine(payload, "install-build-storage.ps1") : Path.Combine(GuardRoot, "maintain-build-storage.ps1");
            string args = "-NoProfile -ExecutionPolicy Bypass -WindowStyle Hidden -File \"" + path + "\"" + (performInstall ? "" : " -Mode " + (setup ? "Maintain" : mode) + (setup ? "" : " -Confirmed"));
            using (var process = Process.Start(new ProcessStartInfo("powershell.exe", args) { UseShellExecute = true, Verb = "runas", WindowStyle = ProcessWindowStyle.Hidden }))
            {
                operation.Text = setup ? "正在安装或检查维护任务。" : "已提交：关闭 WSL → 清理编译产物 → 压缩磁盘。任务将在 Windows 后台继续。";
                // The elevated owner continues safely even if the GUI is closed.
                bool finished = await Task.Run(delegate { return process.WaitForExit(30000); });
                if (finished && process.ExitCode != 0) throw new IOException("操作未完成，请查看手动清理结果。");
            }
        }
        catch (System.ComponentModel.Win32Exception ex) { actionError = ex.NativeErrorCode == 1223 ? "已取消 Windows 管理员授权，未关闭 WSL或执行清理。" : ex.Message; }
        catch (Exception ex) { actionError = ex.Message; }
        finally { actionRunning = false; }
        if (!closing.IsCancellationRequested) { await RefreshUsage(); if (actionError != null) operation.Text = actionError; }
    }

    private static double Number(Dictionary<string, object> data, string key) { return Convert.ToDouble(data[key], CultureInfo.InvariantCulture); }
    private static string GiB(double value) { return (value / 1073741824D).ToString("0.0", CultureInfo.InvariantCulture) + " GiB"; }
    private static string TranslateStage(string value)
    {
        switch (value) {
            case "Preflight": return "检查中"; case "StoppingWsl": return "正在强制关闭 WSL";
            case "CleaningWindowsCache": return "正在清理 Windows 编译产物";
            case "CompactingWsl": return "正在压缩 WSL 磁盘";
            case "Finished": return "已完成"; case "Failed": return "失败";
            default: return value;
        }
    }

    private static string Translate(string value)
    {
        switch (value) {
            case "CacheMigrationPending": return "限容迁移未完成，原缓存与旧镜像保留；可使用手动清理";
            case "ManualOperationInterrupted": return "上次手动清理进程已退出，结果未确认；可重新执行";
            case "ForcedWslStoppedAndCleaned": return "WSL 已关闭，Windows 编译产物清理及 WSL 磁盘压缩已完成";
            case "NotInstalled": return "尚未安装"; case "Ready": return "等待下一次检查";
            case "Cleaned": return "已清理编译产物"; case "NothingToClean": return "没有可回收的编译产物";
            case "DeferredBuildBusy": case "BuildBusy": return "构建或程序占用中，维护已暂缓";
            case "DeferredDevelopmentActive": return "发现开发活动，已取消停机";
            case "PermissionDeclined": return "未获得停机授权，24 小时后再提示（也可手动申请）";
            case "AwaitingPermission": return "等待下次授权提示"; case "WslCompacted": return "WSL 磁盘压缩完成";
            default: return value;
        }
    }

    private void ApplyTheme()
    {
        bool dark = theme.SelectedIndex == 2;
        if (theme.SelectedIndex == 0) using (var key = Registry.CurrentUser.OpenSubKey(@"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize")) { dark = key != null && Convert.ToInt32(key.GetValue("AppsUseLightTheme", 1)) == 0; }
        var palette = new Palette(Path.Combine(AppDomain.CurrentDomain.BaseDirectory, "tokens.css"), dark);
        ApplyControlTheme(this, palette);
        if (install.Enabled && !SystemInformation.HighContrast) { install.BackColor = palette.Get("primary"); install.ForeColor = palette.Get("primary-foreground"); }
        install.FlatAppearance.MouseOverBackColor = palette.Get("primary-hover");
        foreach (var label in new[] { remaining, disk, wsl, safety, result, operation }) label.ForeColor = palette.Get("muted-foreground");
    }

    private static void ApplyControlTheme(Control control, Palette palette)
    {
        control.BackColor = palette.Get("background"); control.ForeColor = palette.Get("foreground");
        var button = control as Button;
        if (button != null) {
            button.FlatAppearance.BorderColor = palette.Get("border"); button.FlatAppearance.MouseOverBackColor = palette.Get("secondary"); button.FlatAppearance.MouseDownBackColor = palette.Get("muted");
            // Inbox WinForms paints disabled text from the system palette. Pair it
            // with its native surface so it remains readable in either app theme.
            if (!button.Enabled || SystemInformation.HighContrast) { button.BackColor = SystemColors.Control; button.ForeColor = SystemColors.ControlText; }
        }
        foreach (Control child in control.Controls) ApplyControlTheme(child, palette);
    }

    private sealed class Palette
    {
        private readonly Dictionary<string, string> values = new Dictionary<string, string>();
        internal Palette(string path, bool dark)
        {
            string css = File.ReadAllText(path);
            string block = Regex.Match(css, @"(?s)\[data-theme=""" + (dark ? "dark" : "light") + @"""\]\s*\{(.*?)\}").Groups[1].Value;
            foreach (Match match in Regex.Matches(block, @"--([\w-]+)\s*:\s*([^;]+);")) values[match.Groups[1].Value] = match.Groups[2].Value.Trim();
        }
        internal Color Get(string name, int depth = 0)
        {
            if (SystemInformation.HighContrast || depth > 6 || !values.ContainsKey(name)) return name == "background" ? SystemColors.Window : SystemColors.WindowText;
            string value = values[name];
            if (value.StartsWith("var(--")) return Get(value.Substring(6).TrimEnd(')'), depth + 1);
            if (value.StartsWith("#")) return ColorTranslator.FromHtml(value);
            var match = Regex.Match(value, @"oklch\(([\d.]+)\s+([\d.]+)\s+([\d.]+)\)");
            if (!match.Success) return SystemColors.WindowText;
            double l = double.Parse(match.Groups[1].Value, CultureInfo.InvariantCulture), c = double.Parse(match.Groups[2].Value, CultureInfo.InvariantCulture), h = double.Parse(match.Groups[3].Value, CultureInfo.InvariantCulture) * Math.PI / 180;
            double a = c * Math.Cos(h), b = c * Math.Sin(h);
            double x = Math.Pow(l + .3963377774 * a + .2158037573 * b, 3), y = Math.Pow(l - .1055613458 * a - .0638541728 * b, 3), z = Math.Pow(l - .0894841775 * a - 1.291485548 * b, 3);
            return Color.FromArgb(Channel(4.0767416621 * x - 3.3077115913 * y + .2309699292 * z), Channel(-1.2684380046 * x + 2.6097574011 * y - .3413193965 * z), Channel(-.0041960863 * x - .7034186147 * y + 1.707614701 * z));
        }
        private static int Channel(double v) { return (int)Math.Round(Math.Max(0, Math.Min(1, v <= .0031308 ? 12.92 * v : 1.055 * Math.Pow(v, 1 / 2.4) - .055)) * 255); }
    }
}
