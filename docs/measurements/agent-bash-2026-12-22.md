# Agent Bash 优先与历史命令失败回放

2026-12-22 · WSL Ubuntu 22.04 · Node.js 24.18.0

## 执行规则

- 新 Agent 的模型工具名为 `bash`。普通命令先在 WSL 沙盒用 Bash 执行。Node.js、Python 和 Bash 脚本可按原样传递文件路径及参数。
- 默认普通命令执行预算为 15 秒。明确需要较长时间、下载或依赖代理时分别声明类别，仍由现有项目或临时工作区预算约束。已有检查点继续用原协议。
- Windows 仅用于 WSL Bash 确定无法执行的同一处理步骤。Node 根据当前用户轮的失败回执允许模型提出回退，Rust 在当前进程核对真实回执后进入原有宿主权限和审批。超时、拒绝、网络异常和不确定结果按各自原因处理。
- 已确认失败时，根据错误修正路径、依赖或命令后可以重试。宿主未确认结果时先读回目标。后台下载沿用 `task` 的提交、执行、取回与取消。前台长命令由 WSL worker 保持既有的独立进程和清理边界。

## 历史范围与 A/B

从历史 SQLite 的稳定隔离副本按任务和调用 ID 去重，查得 **360 条**命令或脚本失败记录，其中 **328 条**走 WSL 或脚本路径，**32 条**走 Windows 原生路径。诊断文字匹配出的超时记录为 **14 条**。该统计按可见回执归类，未能从回执明确区分原因的记录保持未分类。

A 是上次 Agent 精简验收冻结的运行时，B 是本次 `bash` 运行时。用六个历史类场景构造隔离数据，每侧三轮，总计 **36/36 条通过**。回放使用实际 sidecar 和回环模型夹具，以合成命令重现路由与失败条件。原任务正文、真实命令和外部服务没有在回放中执行。

| 历史场景 | A | B |
| --- | --- | --- |
| PowerShell 先执行失败，WSL 可处理 | 先派发 Windows，再转 WSL | Windows 提议在派发前被拒绝，WSL 完成 |
| WSL 运行环境确实不可用 | Windows 回退可作为普通路由提出 | WSL 失败后，凭该回执 ID 派发 Windows |
| 普通命令超时 | 模型声明的 60,000 ms 进入宿主请求 | 宿主请求为 15,000 ms；拒绝把超时当成 Windows 回退原因，修正后仍走 WSL |
| Node.js 脚本参数错误 | 原 WSL 脚本执行路径 | WSL 保留逐项字面参数，两次脚本调用均受普通预算约束 |
| 代理相关失败 | 请求使用声明的 45,000 ms | `proxy` 类别保留 45,000 ms，修正后继续用 WSL |
| 后台下载 | 提交、执行、产物收据、收取 | 同样四步，模拟下载占用已有后台作业而非前台 Bash |

实际 WSL 隔离 worker 用普通 Bash 完成读取夹具。18 秒阻塞夹具在 **15.138 秒**返回 `ai.task_shell_timeout`，随后修正命令在 **0.285 秒**完成。这里的 15.138 秒包括 worker 启动与回收。 [回放原始数据](<D:/DeveloperToolbox/agent-bash-replay-2026-12-22/historical-command-replay.json>) · [WSL worker 实测](<D:/DeveloperToolbox/agent-bash-replay-2026-12-22/isolated-wsl-worker.json>)

## 环境和安装验证

AI「通用」的检测入口只执行固定版本探针。本机 WSL 返回 Bash 5.1.16、Node.js 24.18.0、Python 3.10.12，隔离依赖检查通过。Windows Agent 发行配置启用 NSIS 安装前钩子，默认 Debian/Ubuntu WSL 中缺少的 Bash、Node.js、Python 和 bubblewrap 由发行版包仓准备，缺失时安装中止。Windows sidecar 使用现有已固定版本的随附 Node.js。Linux 包的首次准备需要包仓网络。已编译检查 NSIS 钩子语法，Windows 安装及真实原生回退尚未运行。 [WSL 的发行版与用户选项](https://learn.microsoft.com/en-us/windows/wsl/basic-commands) · [Tauri 的 Windows 安装钩子](https://v2.tauri.app/distribute/windows-installer/)

## 技术依据与验证边界

- 《开发技术参考》§4、§6、§14、§16 和《常见生产实践》§3–5 要求工具派发校验、独立超时、可验证回执和结果未知时先对账。锁定的 LangChain 工具钩子保留 `execute`、`run_script` 内部处理器，模型收到 `bash` 声明。Rust 承担 WSL 与 Windows 的实际路由、运行上限、审批及进程回收。 [开发技术参考](../ts-agent/typescript版本DeepAgent与Langchain框架开发技术参考文档.md) · [常见生产实践](../ts-agent/typescript版本DeepAgent框架开发常见生产实践.md)
- 《Agent 执行效率优化实施计划表》§4–6 与《智能体异常处理》§7、§9、§10 规定后台作业拥有独立生命周期，已执行与已确认必须区分。本轮保留既有下载服务、日志与回执，验证超时后修正及非重复派发。 [效率计划](../ts-agent/Agent执行效率优化实施计划表.md) · [异常处理](../ts-agent/智能体异常处理.md)
- `pnpm --dir agent-runtime test` 共 349 项，347 项通过、2 项跳过、0 项失败。`pnpm typecheck`、设置样式的 21 个用例、Rust 库编译检查和 NSIS 钩子语法检查通过。已对照 Rust 生成的 `AgentToolchainStatus` 核对前端 IPC 类型。 [Agent 测试记录](<D:/DeveloperToolbox/agent-bash-replay-2026-12-22/agent-smoke-final.tap>) · [Rust 编译记录](<D:/DeveloperToolbox/agent-bash-replay-2026-12-22/cargo-lib-final.log>)
- 回放验收覆盖路由顺序、回退凭证、命令预算、失败修正、脚本参数及后台回收。回环模型的响应由夹具提供，本轮未测真实模型的首 token 或上下文体积。未启动桌面界面进行验收。
