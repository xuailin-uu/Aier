# 构建存储管理：强制关闭 WSL 并清理

日期：2026-11-06。分支：develop。按用户最新要求替换原来的 Codex 进程终止入口，未提交或推送。

## 2026-12-17 修复与实测

上次仅回收 1 MiB。旧流程未调用已安装的 WSL 清理脚本，约 138 GiB 的调试产物仍在使用磁盘块。125 GiB 为 Windows 构建缓存的回收触发值，D 盘可用空间需独立测量。

手动确认后，Windows 维护脚本先调用固定路径的 wsl-build-storage.py。它检查构建进程和 Cargo 锁，清理项目 target 和 src-tauri/target 中的 debug 与 x86_64-pc-windows-gnu/debug，保留锁文件及 release，再执行 sync、fstrim。忙碌时暂缓，清理或 trim 失败时停止。停机后若有客户端已重连，则临时停止 WslService，并在卸载后恢复。只读挂载及停机复核通过后才压缩。桌面按钮仍保护 Windows 占用并沿用 Windows 清理逻辑。仅维护脚本的 -Mode ForceStopAndClean -Confirmed -WslOnly 跳过 Windows 缓存。

本次 Windows cargo run 正在托管工具箱，实测使用 WSL 单独清理路径。首次因后台重连安全退出，修正后 19:53 完成。ext4.vhdx 从 325.89 降至 180.66 GiB，释放 155937931264 字节。D 盘可用从 19.93 升至 165.16 GiB，Ubuntu 重启后 165.13 GiB，src-tauri/target 剩余 148 KiB。Windows 36 项、Python 7 项通过。已部署独立管理器并核对受保护脚本，未通过 GUI 点击执行双端清理，未修改旧限容迁移。

对照 docs/ts-agent/ 下《Deep Agents 与 LangChain 技术参考》第 14 节和《Deep Agents 常见生产实践》第 3 节，宿主负责执行环境和写回范围。现有独立维护程序已负责授权和离线压缩，缺少停机前的 Linux 文件回收和结果检查。本次由 PowerShell 和 Python 完成并读回实际磁盘结果，不涉及 Agent SDK 或 Rust 沙盒。

## 2026-11-06 历史行为

操作栏改为“刷新”“启用自动维护／检查限容迁移”“强制关闭 WSL 并清理”。不再枚举 Codex 进程、不逐个终止 Codex、不用 Codex 的存在阻止关停。

用户点击清理按钮后，确认框默认选择取消，并要求确认已经保存工作。确认后由 Windows 管理员 PowerShell 执行本机 D 盘受保护的维护脚本：

1. 检查固定 Ubuntu-22.04 注册路径、磁盘文件属性、Windows 构建占用和维护互斥锁。
2. 执行 `wsl.exe --shutdown`，关闭所有 WSL 发行版。
3. 查询所有运行中的发行版；仍有运行项时停止流程，不执行清理。
4. 只读挂载 `D:\WSL\Ubuntu-22.04\ext4.vhdx`，阻止该磁盘在压缩期间被 WSL 重新打开，再次确认停机。
5. 清理 `D:\DeveloperToolbox\cargo-target` 下 debug/release 中可重建的编译产物，保留 Cargo 锁文件、源码、应用数据和独立发行副本。Windows 构建占用、目录或锁文件为重解析点时拒绝清理。
6. 压缩已停止的 Ubuntu-22.04 磁盘，卸载只读挂载，记录结果及磁盘文件缩减字节数。

关停后不再调用任何启动 WSL 的辅助程序。所有维护脚本和后台所有者均位于 Windows/D 盘，GUI 退出或 WSL 停机后任务可以继续。这里的 WSL 回收是离线磁盘压缩，不是删除 Linux 文件系统中的源码、业务数据或 target 目录。

手动操作阶段及结果保存在 `D:\DeveloperToolbox\storage-guard\last-manual-operation.json`，在界面单独显示。自动维护结果仍来自 state.json，两者不会相互覆盖。上次手动进程异常退出时，快照将其标为结果未确认，避免永久禁用按钮。

## 中断的缓存迁移

实际检查时没有 active.json，但存在 `cargo-cache.vhdx`，大小为 43,826,282,496 字节。原 Windows Cargo 目录文件合计为 43,487,672,236 字节。这是未完成的限容迁移，150 GiB 硬上限当前未生效。

本次未重新格式化、删除或重新登记该 VHD。自动维护将此状态明确记录为 `CacheMigrationPending`，并保留原缓存及镜像。手动“关闭 WSL 并清理”在迁移初始化之前走独立路径，可以清理原有普通目录，无需先迁移或格式化旧镜像。该改动解决清理被旧镜像阻挡的问题，不表示限容迁移已修复完成。

## 已执行验证

- Windows `scripts/windows/test-build-storage.ps1`：31 项通过，0 失败。关停、挂载及压缩均为 mock；真实删除仅发生在本任务隔离 fixture 中。覆盖未确认、取消、Windows 构建占用、严格关停与确认停机后再清理、清理/压缩失败后卸载、普通缓存目录清理、保留旧镜像与业务数据、拒绝 profile junction 等场景。
- WSL `python3 test/test_wsl_build_storage.py -v`：6 项既有回归通过，0 失败。
- PowerShell Parser 检查维护、部署、测试脚本：3 项通过。
- Windows .NET Framework C# 编译、部署通过。
- 已安装维护脚本与仓库源码 SHA-256 一致：`79a307d1abfda5a1fb34de8e87067c59640a541670ccc33c906fa6d403c1be01`。
- 已安装脚本的 Inspect 实测成功；返回 `CacheMigrationPending`、BuildBusy=false、WslRunning=true、ManualOperation=null。
- `Get-StorageWslDiskPath` 对实际注册和磁盘属性校验通过，目标为 `D:\WSL\Ubuntu-22.04\ext4.vhdx`。
- 原管理器正常关闭，新管理器重新启动、存在主窗口并保持 Responding=true。它是替换用户原先打开的管理器而保留的应用，不是遗留测试服务。
- Impeccable detector 返回空结果；`git diff --check` 通过。

本次没有执行真实 `--shutdown`、清理真实缓存或压缩真实磁盘。真实停机仍由新按钮的保存工作确认框触发。未完成原生界面的视觉、取消点击及完整 Light/Dark/System 状态验收。未执行主应用 React/Rust 全量构建或提交前专项性能回归；本次修改为独立 WinForms 工具与维护脚本。

## 部署与备份

- 程序：`D:\DeveloperToolbox\storage-ui\BuildStorageManager.exe`
- 程序 SHA-256：`bf8d30011aeea0a37e80051b817b13a403e4c17580fd7131ccf606d063095317`
- 原程序、原仓库脚本、原已安装维护脚本及原状态：`D:\DeveloperToolbox\force-wsl-clean-20261106\before`
- 管理员更新结果：`D:\DeveloperToolbox\force-wsl-clean-20261106\update-result.json`
- 更新过程只替换受保护的维护脚本、备份文件和将旧迁移错误调整为真实的待迁移状态；未调用维护清理入口。
