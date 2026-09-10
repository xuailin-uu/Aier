# AI 对话 Agent 模式

## 范围与行为

Agent 模式使用 `deepagents==0.7.13` 的 `create_deep_agent`，通过私有 stdin/stdout 协议连接 Rust。普通模式继续使用原来的 Rust HTTP 流，不创建 Python 进程。

模式是当前会话内可切换的设置。点击普通或 Agent 只更新该会话的模式，不创建或跳转会话；会话 ID、消息历史、摘要、模型和参数选择、输入草稿及附件保持不变。运行、启动或暂停中的任务结束后才能切换；后续轮次使用切换后的执行通路。历史工具结果作为有明确数据边界的文本进入后续轮次，两种模式都能继续理解已有历史，模型切换不会产生孤立的 tool-role 消息。模式隔离指执行器与可用工具隔离，不隔离同一会话的历史。

Rust 仍负责模型池解析、参数校验、附件和历史读取、上下文压缩、任务注册、消息落库及流式事件合并。两种模式使用同一个 `AiChatMessage`、50ms 文本合并通路、500ms 检查点和 Markdown 渲染组件。`toolCalls` 保存工具 ID、名称、JSON 参数、状态、结果、文本位置与耗时；工具详情复用 Radix Collapsible，生成失败继续走现有全局 Toast。

Agent 消息明确分为任务执行和最终结果。执行中只保留一个临时“正在思考 >”：工具开始时原位换成该工具的实际运行记录，工具结束后保留成功或失败记录；若 Agent 继续决策，再在链路末尾显示唯一的新思考状态。同一段连续工具记录先按 MCP 服务合并，再按同名工具合并；解释文字保留在原始位置，不跨段合并。外层显示“已使用 {集成名} MCP”，仅重复工具的合并行显示“N 次调用”，单次调用不显示序号。各调用行、过程文字和当前思考状态与上方“已处理”共用左边线，不使用树状缩进或横向内边距；工具名称保持灰色，悬停切换到主题主文本色，折叠箭头紧跟文字，不显示成功或失败图标。每条记录使用 Radix Collapsible 展开详情，顶部显示执行状态与耗时；参数与结果按 JSON 格式化，非 JSON 保留原文，代码块最大高度为 12rem，超出后滚动。模型侧 MCP 别名仍保留服务与工具各 4 位 SHA-256 摘要用于避免截断和同名冲突，界面展示时会隐藏这些内部后缀。暂停、终止和任务失败使用各自终态，不留下“正在思考”或增加“思考完成”。工具展示模型目前区分普通工具与 MCP，后续可继续增加内置工具及摘要类型。

任务执行中在思考链路上方显示“已处理 {n分钟n秒}”，耗时文字正下方通过 `--border-subtle` 显示浅灰分割线并随主题适配。耗时包含启动和暂停等待，按实际时间差每秒局部刷新，完成、失败、取消或组件卸载时清理定时器；重新生成从本轮重新计时。生成过程中，工具前后的过程文本与最新输出按 UTF-16 位置直接插入执行链路，唯一的“正在思考”始终位于所有已输出文本之后，不再把最新文本放到思考状态下方的独立结果区。失败、取消和暂停状态同样位于已输出文字之后；工具执行中不额外显示思考占位。任务成功后保留“已处理 {时长}”和直接可见的过程文本，不再整体自动折叠执行链路；工具参数、结果仍可单独展开，最终回复继续直接显示。回复文本仍沿用现有流式通路。只有状态为 `completed` 且已有文本或附件结果时才显示消息操作工具栏，失败与取消状态只保留明确的状态信息。页面最多保留最近 60 轮的开始时间，并保护活动任务不被淘汰；离开页面或重启后历史工具链仍可展开；总耗时回退到持久化消息时间，旧消息或重新生成记录的时间精度受已有时间字段限制。单次调用优先显示持久化工具耗时，未记录时明确显示“未记录”。过程正文使用 `--agent-thought-foreground`：浅色为黑色，深色为主文本色，System 跟随解析后的主题；思考状态与执行中的工具、MCP 服务名称复用 Shimmer 闪光效果；“正在思考”的渐变基色为灰色 `--muted-foreground`，执行中的工具名称仍使用 `--agent-thought-foreground`，不再用移除背景的方式修改文字颜色；重复调用分组中只要仍有执行中记录，分组标题也保持闪光。调用进入终态后恢复静态文字；系统要求减少动态效果时显示静态文本。不新增数据库字段或后端轮询。

Agent 命令菜单提供 `/mcp`：输入后向上展开已安装服务面板，支持搜索、本地/远程部署分类、多选和全局启停。勾选只影响当前会话；普通模式可管理选择，但只有 Agent 发送和重新生成时才携带选择。上下文面板中的压缩按钮仍然可用。模型选择和参数调整在轮次之间生效；运行或暂停中的任务保持当前配置。

## 生命周期

| 动作或情况 | 行为 |
| --- | --- |
| 暂停 | 返回 `pausing`；当前模型/工具步骤结束后在执行边界确认 `paused`，不再调用后续模型或工具 |
| 恢复 | 唤醒同一个运行时中的等待任务，不重新发送已完成的工具调用 |
| 取消/终止 | 停止当前轮次，关闭子进程并等待退出，再收敛为终态；保留已输出文本和已完成工具结果 |
| 重复控制 | 重复暂停、恢复、终止幂等；会话与 taskId 同时校验，旧任务不能控制新任务 |
| 消费者断开 | Agent Channel 发送失败触发取消；普通模式保持现有订阅行为 |
| 超时、截断或异常退出 | 不标记为完成；保留部分回复，将运行中的工具标为中断，显示稳定错误码对应的 Toast |
| 窗口关闭/应用退出 | 关闭任务入口，取消活动任务，沿用应用统一退出流程 |
| 应用重启 | 将遗留 streaming 消息恢复为失败，工具恢复为中断；允许查看和重新生成 |

恢复指当前应用内暂停任务的继续执行。本阶段没有跨应用重启的 LangGraph checkpoint 续跑，也不会在重启后自动重放工具。

## 工具接口与预算

`agent-runtime/runtime.py` 中的 `ToolRegistry` 接受 LangChain `StructuredTool`，`RegisteredToolsMiddleware` 统一执行工具白名单、参数 schema、步骤预算、串行调度、超时及错误脱敏。内置 `current_datetime(timezone)` 默认使用 `Asia/Shanghai`，接受 IANA 时区并返回 ISO 8601、星期和 Unix 秒。安装 `tzdata` 确保 Windows 的时区查询可用。

所选 MCP 服务通过 Rust 持有的连接执行：发送前重新校验已安装和启用状态，读取真实工具 Schema，注册带服务命名空间的 `StructuredTool`；Python 经私有管道请求 Rust 执行 `tools/call`，结果回送模型并进入现有工具记录。服务凭据不进入模型配置。每轮最多选择 2 个服务，复用全局 MCP 生命周期槽，合计最多 31 个 MCP 工具；每次工具参数和结果最多 16 KiB、执行超时 8 秒。Schema 禁止外部引用，限制深度、节点及总量。连接保留至轮次结束，禁用服务、取消、断开和退出复用已有取消与资源回收路径；超时调用不自动重放。

Deep Agents 自带的文件、Shell、规划和子 Agent 工具不会暴露给模型，工具执行端也拒绝未注册名称。没有本地 HTTP 监听器、任意路径或 Shell IPC 权限；运行时路径固定，凭据只通过父进程管道传递，不放在 argv、环境变量、前端或普通数据库中。运行时关闭 LangSmith tracing，异常正文不进入协议。

| 资源 | 硬上限 |
| --- | --- |
| Agent 并发 | 全应用 2；同时占用已有 4 个 AI 请求槽中的 1 个/任务；等待网络槽最多 10 秒 |
| 子进程 | 每任务 1 个；Windows Job 禁止派生子进程，关闭 Job 时终止进程 |
| Windows 内存 | 每 Job committed memory 上限 512 MiB；这是限制值，不是已测实际占用 |
| 工具 | 注册最多 32，单轮执行最多 32，执行并发 1，单次最多 10 秒 |
| 模型/图步骤 | 最多 16 次模型调用、64 次图递归步骤 |
| 流 | 输入帧 64 MiB；输出协议累计 4 MiB、单帧 128 KiB；可见文本 2 MiB；工具参数/结果各 16 KiB |
| 时间 | Python 执行阶段 10 分钟，包括暂停；未暂停的协议输出空闲最多 90 秒；SDK 请求等待最多 60 秒 |
| 退出 | 请求终止后最多等待 2 秒回收子进程；取消接口等待 Agent 终态最多 4 秒，外层同步最多 5 秒 |
| 阻塞工作 | Windows Job 配置共用应用的 4 个 blocking 槽；Python 默认 executor 最多 2 个线程，另有一个管道控制线程 |

上表的 Windows Job 预算适用于原生 Windows Python 和发行运行时。WSL 开发入口每任务拥有 1 个 Windows `wsl.exe` 转发进程和 1 个 Linux Python 进程；Windows Job 不能限制 Linux 进程，因此 Linux 侧设置 512 MiB 地址空间硬上限，并增加 1 个基于 `poll` 的管道断开监视线程（没有轮询循环）。监视器在第三方依赖加载前启动，父管道断开时直接退出；Rust 关闭 stdin 后先等待转发进程退出，再进入有界强制清理。Linux 地址空间限制与 Windows committed memory 的度量不同，均不代表已测实际内存占用。

## Agent 失败诊断日志

Agent 链路通过 `ai_agent::diagnostics` 写入现有 `%APPDATA%\com.toolsdesktop.app\logs\web-search-performance.log`，并输出至开发终端。沿用全局日志预算：每文件 10 MiB、共保留 5 个文件、1024 行有界异步队列；队列满时允许丢弃，日志不可用不改变任务结果。默认 `info` 级别记录步骤，主动设置更高的 `RUST_LOG` 级别会过滤步骤日志。

桌面生成任务以 tracing span 关联 `task_id`、`conversation_id` 和 `message_id`；最终失败另外记录错误 `request_id`、稳定错误码与可重试标记。记录并发槽等待、模型配置解析、MCP 连接、运行时启动/PID、模型和工具步骤序号与耗时、MCP 工具别名与调用序号、运行时结束、进程退出码以及 MCP 连接回收。模型失败附带白名单异常类型和 HTTP 状态，不写异常正文、请求头、URL、密钥、提示词、工具参数或结果。Python 诊断帧仅供 Rust 日志消费，不进入聊天消息或前端契约，每轮最多 128 帧且计入既有协议大小预算。

排查时按 `task_id` 关联最后一个失败步骤：`model` 的 HTTP 状态用于区分鉴权、限流和服务异常；MCP 的 `error_code` 用于区分调用超时等代理错误，`is_error=true` 且无错误码表示工具返回了错误结果；`protocol_idle` 与 `runtime_total` 分别表示 90 秒协议空闲与 10 分钟总时限。协议提前结束记录 EOF、单帧/累计字节数，随后结合退出码判断进程异常；启动前的导入失败仍可能只有 EOF/退出信息，日志不会保存原始 stderr。未知异常按 `unknown` 分类，不能仅凭通用错误码断言供应商或具体工具的根因。

工具参数无效、结果格式无效、结果超过 16 KiB、内部协议错误和空回复保留各自稳定错误码，不再全部归并为 `ai.agent_generation_failed`。这里增加诊断，不放宽原有超时、重试或资源预算。

诊断改动验证（2026-09-10）：以下命令均通过，未调用外部模型。Python 24 项通过；Rust 库测试 362 项通过、4 项默认忽略，其中 2 项运行时联测另行执行并通过。Windows 目标 Clippy 仅代表交叉编译静态检查，桌面实机日志落盘与截图中的真实服务失败尚未复现。

```bash
uv run --project agent-runtime --locked python -m unittest discover -s agent-runtime -p 'test_*.py' -v
cargo test --locked --manifest-path src-tauri/Cargo.toml --no-default-features --features binding-export --lib
cargo test --locked --manifest-path src-tauri/Cargo.toml --no-default-features --features binding-export --lib agent_runtime -- --ignored --nocapture --test-threads=1
cargo clippy --locked --manifest-path src-tauri/Cargo.toml --target x86_64-pc-windows-gnu --no-default-features --features binding-export --lib -- -D warnings
cargo fmt --manifest-path src-tauri/Cargo.toml -- --check
git diff --check
```

## 安装与打包

**现有桌面 `DeveloperToolbox-Dev.cmd` 入口**：前端和 Agent Python 使用 WSL，Tauri 后端是 Windows 进程。`tauri-dev.cmd` / `tauri-dev.ps1` 在启动前自动执行 WSL `uv sync --project agent-runtime --locked`，使用 `agent-runtime/.venv`；Windows 后端根据编译时仓库的 WSL UNC 路径确定发行版和 Linux 路径，通过 `wsl.exe` 启动该解释器。此入口只要求 WSL 已安装 uv，不要求 Windows uv 或 `.venv-windows`。改动后需退出旧开发窗口并重新打开桌面脚本，因为该入口使用 `--no-watch`。

需要单独检查依赖时，在 Windows CMD 执行：

```cmd
wsl.exe -d Ubuntu-22.04 --cd /home/xuailin/projects/tools_dektop --exec /bin/bash -lc "uv sync --project agent-runtime --locked"
```

**仓库位于 Windows 文件系统的原生开发入口**：先安装 Windows uv，然后在项目根目录的 Windows CMD 中执行：

```cmd
pnpm agent:setup
pnpm tauri:dev
```

Windows 虚拟环境固定为 `agent-runtime\.venv-windows`，WSL 验证使用 `.venv`；两者不能复用解释器。所有依赖由 `agent-runtime/uv.lock` 锁定。发行构建必须按 AGENTS.md 在 Windows 文件系统、同一套 Windows Node/pnpm 中完成：

```cmd
pnpm install --frozen-lockfile
pnpm tauri:build
```

`agent:bundle` 使用 PyInstaller **onedir**，随后通过 `tauri.agent.conf.json` 将整个运行时目录放到应用资源目录。禁止换成 onefile，因为其解包子进程不符合单进程 Job 预算。`scripts/windows/build-desktop.ps1` 已改为同一 Windows 环境构建，并连同运行时目录一起复制；发行交付必须保留相邻的 `tools-desktop-agent` 目录。

## 可重复验证

WSL 中仅验证前端代码与运行时，不生成 Windows 发行产物：

```bash
uv sync --project agent-runtime --locked
uv run --project agent-runtime --locked python -m unittest discover -s agent-runtime -p 'test_*.py' -v
cargo test --manifest-path src-tauri/Cargo.toml --no-default-features --features binding-export --lib
cargo test --manifest-path src-tauri/Cargo.toml --no-default-features --features binding-export --lib agent_runtime -- --ignored --nocapture --test-threads=1
pnpm bindings:check
pnpm typecheck
pnpm test
pnpm build
cargo fmt --manifest-path src-tauri/Cargo.toml -- --check
cargo clippy --manifest-path src-tauri/Cargo.toml --target x86_64-pc-windows-gnu --no-default-features --features binding-export --lib -- -D warnings
```

以下命令会使用 `.env` 中的 `OPENAI_BASE_URL`、`OPENAI_API_KEY` 和 `MODEL` 调用真实 Chat Completions 测试模型，必须获得授权后执行；输出只有用例结果，不输出凭据和聊天内容：

```bash
uv run --project agent-runtime --locked python agent-runtime/live_check.py --allow-live --env-file .env
```

新增 migration `0017_ai_agent_mode.sql` 只添加两列，旧会话默认普通模式。自动测试仅迁移临时测试数据库，没有操作用户的应用数据库。

本次真实测试覆盖了同一配置模型的流式输出、多轮记忆、工具选择与结果、参数和上下文窗口调整、暂停恢复以及取消退出。不同 model ID 的切换与普通模式隔离通过本地模拟供应商和真实 Python 运行时联测。真实 Responses/Anthropic 供应商、第二个真实模型、Windows 打包启动、Light/Dark/System 视觉及 Windows 性能/资源实测仍需对应环境验收；编译和自动测试不能替代这些验收。

### 本次验证记录（2026-09-07）

| 检查 | 结果 |
| --- | --- |
| Rust 库测试 | 264 通过、0 失败；默认忽略的 2 个运行时联调用例另外执行，2 通过 |
| 前端 Vitest | 77 个文件、378 个测试通过、0 失败 |
| Python 运行时单测 | 15 通过、0 失败，包含真实 Deep Agents 图执行及 Anthropic 本地协议模拟 |
| `.env` 真实模型测试 | 6 通过、0 失败；测试子进程退出并完成回收 |
| 生成契约一致性、TypeScript、前端构建、rustfmt、差异空白检查 | 全部通过；Vite 提示部分分块超过 500 kB |
| Windows GNU 目标严格 Clippy（库） | 通过；不等同于 Windows 启动或发行验收 |
| Linux 严格 Clippy（含测试） | 未通过，剩余 3 处原有 lint：端口模块的 unit struct 默认构造，以及聊天测试中的 cloned slice、无效字符串转换 |

Linux 含测试的 Clippy 复现命令：

```bash
cargo clippy --manifest-path src-tauri/Cargo.toml --no-default-features --features binding-export --lib --tests -- -D warnings
```

验证没有启动桌面应用或常驻开发服务。结束时没有保留本任务的运行时、测试服务器或构建进程。改动保留在本地 `develop`，未提交、未推送；仓库没有配置远端。

## WSL 开发入口修复验证

- WSL 锁定依赖同步通过，不安装 Windows Python 环境。
- 路径映射单测 1 项、运行时单测 15 项、Rust 运行时联测 2 项通过。
- Windows PowerShell 启动真实 `wsl.exe` 的进程清理测试 3 项通过：启动阶段 EOF、暂停阶段 EOF、Windows 转发进程被强制终止。每项均核对专属 Linux PID 已退出。
- 经 Windows `wsl.exe` 转发的 `.env` 真实模型测试 6 项通过，覆盖流、多轮、工具、参数/上下文、暂停恢复、取消退出。
- Windows GNU 目标严格 Clippy 通过。本轮不修改前端，也没有启动或重启用户的桌面应用；完整桌面交互仍需重开开发入口后确认。

复现跨环境检查（第一条在项目根目录 Windows CMD 执行；第二条在 WSL 项目根目录执行且会调用真实模型）：

```cmd
powershell.exe -NoProfile -ExecutionPolicy Bypass -File scripts\windows\test-agent-wsl.ps1
```

```bash
uv run --project agent-runtime --locked python agent-runtime/live_check.py --allow-live --env-file .env --wsl-distribution Ubuntu-22.04
```

## 会话内模式切换修复验证

切换通过 `set_ai_chat_conversation_mode` 只更新当前会话的 `agent_mode`，不更改会话排序时间、其他元数据或历史。前端保留选中会话、草稿和附件，保存期间避免并发发送或重复切换。后端共用生成启动预留机制，拒绝启动、生成和暂停期间的模式变更。

验证：2 项会话状态测试通过（原地往返与幂等切换、历史和元数据保留、不创建新会话、启动中拒绝、会话不存在）；2 项运行时联测通过，包含同一会话 Agent→普通→Agent、共享历史与工具执行通路切换、活动任务禁止切换。前端 378 项测试、类型检查、生成契约一致性和 Windows 目标严格 Clippy 通过。没有调用外部模型或重启用户桌面应用；界面需重开开发入口后确认。

新增状态测试复现命令（其余验证命令见上文）：

```bash
cargo test --manifest-path src-tauri/Cargo.toml --no-default-features --features binding-export --lib conversation_mode_switch
```

## 参考资料

- [Deep Agents 启动与定制](https://docs.langchain.com/oss/python/deepagents/customization)
- [Deep Agents 流式输出](https://docs.langchain.com/oss/python/deepagents/streaming)
- [AI Elements 工具调用展示](https://elements.ai-sdk.dev/components/tool)
- [Tauri 附加资源与目录映射](https://v2.tauri.app/develop/resources/)


## MCP 接入验证（2026-09-09）

- 前端：Windows CMD 调用同一 WSL Node/pnpm 环境执行 `pnpm typecheck`、`pnpm test`、`pnpm build`。84 个测试文件、439 项测试通过，0 失败；构建仍提示部分分块超过 500 kB。这是前端验证产物，不是 Windows 发行包。
- Rust：`cargo test --locked --manifest-path src-tauri/Cargo.toml --no-default-features --features binding-export --lib`，355 通过、0 失败、4 个需要独立环境的测试忽略。新增 MCP 协议测试覆盖真实握手、同连接重复调用、Schema 拒绝、未选工具拒绝、凭据脱敏、错误结果、过大结果和释放。
- Python：`uv run --project agent-runtime --locked python -m unittest discover -s agent-runtime -p 'test_*.py' -v`，21 通过、0 失败，包含真实 Deep Agents 图的多 MCP 工具注册、结果消费和取消。
- Windows 实机：在隔离临时数据库安装并启用两个 Node stdio MCP 服务，运行 `cargo test --locked --manifest-path src-tauri/Cargo.toml --no-default-features --features binding-export --lib mcp_agent_windows -- --ignored --nocapture --test-threads=1`，2 通过、0 失败。真实模型测试仅在明确授权并设置 `TOOLS_DESKTOP_ALLOW_LIVE_MCP_AGENT=1` 后执行，密钥来自本地配置且不进入输出。验收同时断言两个服务的工具均完成、最终回答包含只有工具返回的随机标记、结果值正确、禁用/关闭后 fixture PID 已退出，临时数据库和目录已释放。
- 严格 Linux Clippy 的 4 条现有告警位于 `port_processes/service.rs`、`ai/agent.rs` 和 `ai/chat.rs`（unit struct default、测试模块顺序、测试 clone 和同类型转换），未为本任务改写无关代码。放行上述告警后，`--lib --tests` 又被现有无 desktop feature 的二进制测试入口阻断（`main.rs` 引用了被 feature 排除的 `run`）。契约导出一致性、rustfmt 和差异空白检查通过。桌面面板的 Light/Dark/System 实际视觉和真实远程 HTTP/SSE/OAuth 服务调用尚未验收；未保留本任务后台服务。
