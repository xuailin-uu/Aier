# 构建存储管理：Codex 安全强制终止

此页记录早期实现。2026-11-06 根据用户最新要求，界面与维护流程已改为[强制关闭 WSL 并清理](./构建存储管理-强制关闭WSL并清理验证.md)，不再使用 Codex 进程终止入口。

日期：2026-11-06。分支：develop。未提交、未推送。保留工作区原有未提交修改。

## 交付范围

桌面“构建存储管理”快捷方式继续指向 `D:\DeveloperToolbox\storage-ui\BuildStorageManager.exe`，操作栏新增“安全强制终止 Codex”。沿用现有 WinForms 按钮、主题和原生确认框。

- 先只读扫描，再显示 Windows/WSL 数量及 Windows 可执行文件分组。确认框默认选中取消，提示先保存工作、等待写入和构建结束，以及当前对话也会中断。
- Windows 限于当前 Windows 会话，联合检查可执行文件名与 Codex 安装路径；识别真实安装在 `OpenAI.Codex_*\app` 下、实际名为 `ChatGPT.exe` 的 Codex 桌面进程，不匹配独立 ChatGPT 产品。排除系统沙箱服务和通用 Shell。
- WSL 限于现有维护配置的 Ubuntu-22.04，仅识别 Codex/VS Code 扩展安装路径下的 `codex` 与 `codex-code-mode-host`。扫描前检查发行版运行状态，初始处于停止状态时跳过。
- 两侧分别请求正常退出、等待最多 8 秒，再强制终止残留并有界等待。只操作确认前的目标快照；Windows 保留进程句柄并复核启动时间、路径、会话，Linux 使用 pidfd 并复核启动时间与路径，避免 PID 复用误杀。
- 退出后重新扫描。权限失败、身份变化、残留或自动重启都报告未完全确认；不循环追杀新进程。结果保存为 `D:\DeveloperToolbox\storage-ui\codex-stop-result.txt`，不记录命令行、凭据或聊天内容。
- 操作不调用 WSL 停机/重启/压缩，不直接终止通用终端、编辑器、构建进程，不删除业务数据。强制终止不能保证未保存内容或进行中的写入无损，确认框已明确提示。
- 终止期间禁止重复操作与关闭管理器，结束后恢复按钮和存储状态刷新。

新增 `scripts/windows/CodexTermination.cs` 与 `scripts/stop-codex.py`，由 GUI 调用。部署脚本打包辅助程序，直接读取编译子进程退出码，编译成功后原子替换主程序，并保留上一版本。

## 已执行验证

所有命令由智能体执行，构建与证据输出均在 D 盘或 WSL。

| 验证 | 结果 |
| --- | --- |
| Windows `scripts/windows/test-codex-termination.ps1 -OutputRoot D:\DeveloperToolbox\codex-stop-20261106` | 15 通过，0 失败 |
| WSL `python3 test/test_stop_codex.py -v` | 9 通过，0 失败 |
| Windows `scripts/windows/test-build-storage.ps1` | 20 通过，0 失败 |
| WSL `python3 test/test_wsl_build_storage.py -v` | 6 通过，0 失败 |
| PowerShell Parser 检查部署/测试脚本 | 2 通过，0 失败 |
| `scripts/windows/deploy-build-storage-gui.ps1` | Windows .NET Framework C# 编译、部署及快捷方式核对通过 |
| `git diff --check` | 通过 |
| Impeccable detector（C# UI 文件） | 返回空结果；不能替代原生视觉验收 |

新增测试覆盖正常关闭、拒绝退出后的强制终止、等待退出、已退出幂等、启动身份变化、权限错误、路径/名称白名单、无关进程保留、部分失败和结果落盘，以及 Python CLI 的 JSON 协议。只终止测试创建的模拟进程；真实 Codex 会话未被终止。

Windows 最终只读扫描成功识别 19 个真实目标、WSL 5 个目标，这是测试时快照，不是固定数量。Windows 模拟终止报告显示“未完全确认”，因为测试主动保留真实目标和一个模拟身份变化目标，该结果符合预期。每轮 fixture 在 finally 中全部回收，最终再次检查没有本任务残留进程。

测试过程中已修正：控制台 fixture 共享窗口导致不能验证强制终止；WinForms 的无任务栏窗口不被 MainWindowHandle 选为主窗口；winexe 无控制台时不能设置 Console.OutputEncoding。最终 fixture 采用独立 winexe、真实主窗口/无窗口两种形态，UTF-8 直接写入重定向管道。

## 部署与备份

- 当前程序：`D:\DeveloperToolbox\storage-ui\BuildStorageManager.exe`
- 当前 SHA-256：`f52bd7a603354aef9fa3be676bffb97ee582be827f436738c8f30c0e451b148b`
- 原程序及原源码备份：`D:\DeveloperToolbox\codex-stop-20261106\before`
- 原程序 SHA-256：`3e47afbd3023c527d461a1bef215e0a723bffe9a6bd8f94def99f65f0a17c529`
- Windows 最终测试日志：`D:\DeveloperToolbox\codex-stop-20261106\last-run.txt`
- 部署后的 Python helper 与源码逐字节一致。

## 未验证项

- Computer Use 工具在初始化时报告 `sandboxCwd is not a local file URI`（当前 WSL 工作目录 URI），重置内核并重试后仍失败。因此未完成实际按钮点击、取消确认、Light/Dark/System 与键盘/hover/focus/disabled 的完整原生界面验收；未通过其他 UI 自动化方式绕过该工具故障。
- 未对真实 Codex 桌面/CLI 会话执行终止；正常关闭和强制终止由隔离 fixture 验证。未知安装路径、其他 WSL 发行版不在本次支持范围。
- 未执行真实 WSL 停机、压缩或缓存清理。
- 本次仅涉及独立 WinForms 工具和脚本，无 React/Rust 业务代码、依赖或数据库变更；未运行主应用全量前端/Rust 构建。未授权代码提交，按 AGENTS.md 不运行提交前专项性能回归，也不宣称性能重新达标。
