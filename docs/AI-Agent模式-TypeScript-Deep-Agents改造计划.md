# AI 对话 Agent 模式迁移到 TypeScript Deep Agents 的改造计划

2026-11-19 · 设计基线 `develop@897308931ef8` · 已实施，[验证与性能对照](./AI-Agent模式-TypeScript-Deep-Agents验证.md)

建议把每轮 Agent 对话使用的 Python 子进程替换为运行 TypeScript 版 Deep Agents 的 Node.js 子进程。Rust 继续管理会话、凭据、MCP 连接、任务和落库，React 继续消费现有事件。迁移的验收条件是同一会话在两种实现下具备相同的行为、权限与资源回收结果。性能单独报告，持平也可接受。

## 1. 现有调用链和改动范围

| 环节 | 当前实现 | 改造内容 |
| --- | --- | --- |
| 发送、重新生成与模式切换 | React 选择模式和 MCP 服务。Rust 在 `execute_generation` 准备历史、附件、摘要与参数，再分流到普通或 Agent 模式。 | 沿用 Tauri Command、Channel、Rust DTO 和 SQLite 记录。普通对话继续走 Rust HTTP，手动压缩继续走原分支。用迁移前的会话数据做读写回归。[聊天入口](../src/features/ai-chat/AiChatPage.tsx) · [Rust 会话分流](../src-tauri/src/modules/ai/chat.rs) |
| Agent 启动与执行 | `stream_agent` 取得并发槽、解析模型、打开所选 MCP 会话，`agent::stream` 启动子进程并处理逐行 JSON。`runtime.py` 使用 Python 3.12 和 `deepagents==0.7.13`。 | 在 `agent-runtime/` 内增加独立的 strict TypeScript 工作区包。迁移图、模型适配、工具中间件与私有管道处理。Rust 调整固定启动路径、装配和缺失运行时提示。[调用配置](../src-tauri/src/modules/ai/service.rs) · [进程与协议](../src-tauri/src/modules/ai/agent.rs) · [Python 实现](../agent-runtime/runtime.py) |
| 工具与 UI | Rust 获取 MCP Schema、验证选择、执行调用并脱敏。Rust 按已累积正文的 UTF-16 长度记录工具位置，并合并消息流。 | TS 只持有当轮工具描述和单次在途请求。MCP 连接、服务凭据与副作用仍归 Rust。保留工具折叠、耗时、失败 Toast 和历史回看所用的数据结构。[MCP 会话](../src-tauri/src/modules/mcp_plugins/service/agent.rs) · [MCP 调用](../src-tauri/src/modules/mcp_plugins/runtime/agent.rs) · [现有交互契约](./06-ai-agent-mode.md) |
| 开发与发行 | 桌面开发脚本通过 WSL 准备和启动 Python。Windows 发行用 PyInstaller 的目录包，Tauri 随程序分发。 | 开发入口和发行包都验证实际子进程。SDK 只进入 Agent 构建产物，用户打开首页、普通对话或设置时均无需加载它。[开发入口](../scripts/windows/tauri-dev.ps1) · [打包脚本](../scripts/windows/agent-runtime.cmd) · [发行复制](../scripts/windows/build-desktop.ps1) · [资源映射](../src-tauri/tauri.agent.conf.json) |

## 2. TypeScript SDK 接入方案

原型以官方发布的 `deepagents@1.17.0` 和 `createDeepAgent` 为候选，使用显式的模型实例、工具注册表和中间件。沿用项目的 Node 24.18.0、pnpm 11.14.0。实施时校验 `langchain`、`@langchain/core`、LangGraph 和两个模型适配器的 peer 依赖，在根目录唯一的 `pnpm-lock.yaml` 锁定实际组合。上游这一版的性能示例使用了图检查点，与本应用每轮新建进程、由 Rust 保存会话的负载不同。[用户指定的中文概览](https://langchain-zh.cn/oss/javascript/deepagents/overview) · [官方版本说明](https://github.com/langchain-ai/deepagentsjs/releases/tag/deepagents@1.17.0)

1. **限定图的工具和上下文。** SDK 默认中间件会加入文件、委派和摘要能力，传入业务工具数组后仍须配置默认栈。按锁定版的 profile 和中间件接口关闭默认子 Agent、宿主文件/Shell、规划、自动卸载和额外模型摘要路径。在模型调用前按当轮注册表绑定工具和桌面系统提示，在工具执行前再次校验名称、Schema 和预算。用真实 SDK 图捕获模型实际收到的完整清单，再构造未注册调用验证执行端拒绝。记录模型请求数，覆盖长上下文触发条件。[官方定制文档](https://docs.langchain.com/oss/javascript/deepagents/customization) · [候选版本的图装配源码](https://github.com/langchain-ai/deepagentsjs/blob/deepagents@1.17.0/libs/deepagents/src/agent.ts)
2. **逐种映射模型协议。** OpenAI 的 Chat Completions 和 Responses 均使用 `@langchain/openai`，并显式选择协议。Anthropic Messages 使用 `@langchain/anthropic`。保留用户配置的 base URL 路径、模型 ID、可选参数、输出上限、工具 ID、附件内容块和 usage 口径。Anthropic 兼容网关要同时收到 `x-api-key`、Bearer 鉴权及版本头。用本地 HTTP 夹具核对最终路径、请求体和流结束原因，验证禁重定向、禁自动重试与 60 秒请求时限。
3. **保持 Rust 可直接读取的线协议。** 首帧使用现有配置，后续输入为 `{paused}` 或 `{mcpResult}`。输出沿用 `activity`、`delta`、`tool`、`state`、`mcpRequest`、`diagnostic`、`done`、`error`。严格按现有帧样本验证字段，尤其是 `done.input_tokens`、`done.output_tokens` 与 `mcpResult.isError`。从 SDK 消息流提取模型正文，从步骤更新读取 usage 和终止原因，防止重复拼接最终消息。按 UTF-8 字节限制分帧、处理拆包与粘包，stdout 写满时等待排空。诊断仅发固定类别和数字。[官方流式接口](https://docs.langchain.com/oss/javascript/deepagents/streaming) · [Rust 消费端](../src-tauri/src/modules/ai/agent.rs)
4. **按现有按钮语义暂停。** 收到暂停请求后，在下一模型或工具执行边界确认 `paused`，恢复同一进程内的等待点。取消用 `AbortSignal` 中止在途请求、解除暂停等待并关闭管道，最终由 Rust 等待进程退出。应用重启仍按遗留消息恢复规则处理。SDK 的工具审批与检查点恢复具有不同的触发条件，本次使用现有会话控制语义。[现有生命周期](./06-ai-agent-mode.md) · [官方人工审批机制](https://docs.langchain.com/oss/javascript/deepagents/human-in-the-loop)
5. **交付可独立运行的 Windows 目录包。** 建议随包放置固定版本且校验来源与摘要的 `node.exe`、编译后的 JS 和必要依赖，由 Rust 使用绝对路径直接启动。每轮一个进程，进入 Windows Job 后才发送配置。清除继承的 `NODE_OPTIONS`、`NODE_PATH` 和服务密钥，禁用 tracing，凭据仅通过首帧传递。用无全局 Node、Python、uv 和 pnpm 的运行环境验证安装产物。SDK 动态加载的模块、时区数据和三种协议适配器都要从产物实际调用。

**开发入口的选择。** 建议 Windows 宿主即使从 WSL 仓库启动，也直接使用 Windows 原生 Agent 目录包。这样桌面开发和发行共用 Job 的 512 MiB committed memory 限额，避免把 Python 的 WSL 地址空间限制直接套给 V8。现有桌面启动脚本按源码、锁文件、Node 版本和平台指纹自动准备或复用 D 盘开发产物，WSL 前端继续使用自己的依赖。Windows 侧在 D 盘独立准备构建输入、按唯一锁安装，禁止跨系统复制 `node_modules`。开发入口仍为 `C:\Users\Administrator\Desktop\DeveloperToolbox-Dev.cmd`。原型必须先证明这条路径能冷启动、收帧并回收，才切换该入口。

## 3. 功能一致性与资源边界

| 范围 | 可验收的行为 |
| --- | --- |
| 会话与历史 | 普通 → Agent → 普通 → Agent 使用同一会话 ID。草稿、附件、摘要、模型与参数保留。运行、启动或暂停期间禁止切换。发送及重新生成只使用该轮配置。旧工具历史以有边界的文本回送模型，重启可回看，旧记录缺少工具耗时时显示“未记录”。 |
| 命令与 MCP | Agent 命令面板提供 `/mcp`，跨会话保存所选服务，执行前再次校验已安装、启用及 Schema。发送和重新生成使用当前选择，手动压缩不带 MCP。Agent 拒绝联网搜索和非聊天生成。 |
| 内置工具与上下文 | `current_datetime` 默认 Asia/Shanghai，保留 IANA 时区、带偏移的 ISO 时间、英文星期、Unix 秒及非法时区响应。长历史按完整用户轮裁剪。工具结果仅超出模型可用上下文时保留完整工具记录，在模型输入中用带原调用 ID 的缩小查询提示替代。结果本身超过 10 MiB 时作为可纠正工具错误返回。 |
| 流和失败 | 中文、emoji、工具前后正文、不同模型步骤间换段、工具状态与耗时的顺序一致。保留 50 ms 文本合并、500 ms 落库检查点和 UTF-16 位置。部分文本后截断、空回复和异常退出有区分，未完成工具标记中断。沿用稳定错误码、可重试标记和全局 Toast。用户主动取消单独处理。 |
| 调用与时限 | 全应用最多 2 个 Agent，各占 4 个 AI 请求槽之一，等槽最多 10 秒。每轮最多 16 次模型调用、32 次工具调用、64 个图步骤，工具串行。总时限 10 分钟含暂停，非暂停协议空闲 90 秒。MCP 实际调用 8 秒、Rust 中转等待 9 秒、子进程等回包 9.5 秒、外层工具 10 秒。 |
| 大小与连接 | 注册表最多 32 项，含 1 个内置和最多 31 个 MCP 工具。应用级 MCP 连接最多 31 个，初始化并发 2。参数 16 KiB、工具结果 10 MiB、供应商流内容累计 8 MiB、可见正文 2 MiB。输入单帧、输出单帧及输出累计各限 64 MiB。每轮诊断最多 128 帧。大小按实际编码的 UTF-8 字节核对。 |
| 进程与退出 | 原生每任务 1 个进程，Job 禁止派生子进程，限额 512 MiB。沿用 2 秒子进程回收、4 秒 Agent 取消等待及 5 秒外层同步边界。为 Node 自有线程、libuv 和 V8 线程分别记录配置与实测峰值。JS 堆限制不能替代 Job 的进程内存限制。 |

## 4. 实施顺序与回退

| 阶段 | 工作 | 完成条件 |
| --- | --- | --- |
| 1　固定 Python 基线 | 在旧实现上复跑现有用例，用脚本化本地模型和 MCP 夹具记录请求、事件、最终数据库状态、进程回收和性能原始样本。归一化时间戳、随机 ID 和允许变化的分片边界，保留调用关联、文本顺序与终态。 | 同一套输入和判定可用于两种运行时。旧实现的失败单列。 |
| 2　验证 SDK 与 Windows 产物 | 建最小真实 TS 图，贯通本地模型 → 工具 → 最终回复。验证真实请求里的工具白名单、三协议、512 MiB Job、冷启动及无开发工具环境下的资源寻址。 | 每个可行性问题都有可复跑的断言。任一关键项失败时，产品入口继续使用 Python。 |
| 3　接入完整运行时 | 迁移中间件、双向协议、暂停取消、超限纠正、诊断及错误映射。让隔离测试从固定受信路径选择 Python 或 TS，对同一夹具串行运行。 | 第 3 节行为检查通过，同一工具副作用每次只发生一次。 |
| 4　桌面冒烟与性能复测 | 通过候选版的 Rust 启动路径分别测试开发目录包和发行目录包，再按第 6 节做交错对照。修复后重跑受影响用例，保存首次失败。 | 冒烟、资源回收和性能报告分别给出结果。未覆盖环境明确列出。 |
| 5　切换默认并收敛打包 | 将 `agent:setup`、`agent:bundle`、桌面准备、Tauri 资源映射和发行复制统一到 TS 产物，更新运行说明与第三方声明。再从默认入口跑短冒烟。 | 普通对话无需 Agent 产物。Agent 在干净 Windows 环境可用。Python 退出默认依赖链，旧版本及基线物料可供回退。 |

回退按完整应用与匹配的运行时目录一起执行。先停止接收新任务并等待活动任务收敛，再恢复上一个已验证构建。已有会话按原格式读取。单轮执行失败按现有方式上报，禁止自动换引擎重放已执行的 MCP 操作。验证分流仅供隔离测试使用。

## 5. 冒烟用例与复测入口

以下均为实施时的验收项。使用临时 SQLite、本地脚本化 HTTP/SSE 服务和 stdio MCP 服务，记录数据库结果、协议事件、调用计数与资源清理。模型和 MCP 各自正常返回一次，仍需确认模型实际消费了工具返回值。

| 用例 | 操作 | 通过条件 |
| --- | --- | --- |
| S1　会话与普通模式 | 载入旧会话、切换模式、发带附件的消息、调整模型参数、重新生成、手动压缩，再回到普通模式。 | 会话 ID、历史和草稿连续。夹具收到正确输入。普通轮无 Agent 子进程。 |
| S2　三种模型协议 | 每种协议各跑纯文本流和一次工具往返。Anthropic 使用带路径前缀的兼容网关夹具。注入截断和 401、429、5xx。 | 检查路径、鉴权、请求次数、参数、usage、正文及稳定错误。带半段文本的失败不会显示完成。 |
| S3　时间工具与权限 | 测默认时区、UTC、跨夏令时和非法值。分别选择零个、多个 MCP 服务，模型尝试未选工具和 SDK 默认工具。 | 名称集合与选择一致。核对时间字段和偏移。非法调用到达实际工具的次数为零。 |
| S4　MCP 成功与纠正 | 选 2 个、3 个服务，夹具返回只在工具结果中出现的标记。再测 `isError`、错误 Schema、16 KiB 参数、10 MiB 结果的边界与越界，以及符合传输预算但超过上下文的结果。 | 最终回复含标记。工具 ID、状态与模型输入对应。可安全缩小查询时只执行新参数。无参照的迟到回包不进入下一调用。 |
| S5　暂停、终止与回收 | 在启动中、工具执行中、暂停中分别控制或取消，重复发送控制命令并尝试旧 taskId。模拟订阅断开、stdin EOF、超时、宿主退出。 | 暂停确认后无后续调用，恢复继续原轮次。保留已有正文，PID 退出、任务终态、槽位归还，第三个并发 Agent 获得既有忙碌错误。 |
| S6　流、历史与协议异常 | 混排中文、emoji、过程文字、多次同名 MCP 工具和最终回复。重启读取旧记录。注入拆包、粘包、错 ID、无换行超限帧、空回复。 | 分组、UTF-16 位置和最终文本正确，结束后思考占位消失。错误按当前 Toast 呈现一次，日志中无测试密钥、提示词或工具正文。 |
| S7　开发和发行入口 | 桌面开发准备脚本与已打包程序分别发起本地夹具轮次。模拟运行时资源缺失，再发普通消息。 | 验证真实资源路径和单进程 Job。缺失时给出适配 TS 的可操作提示，普通模式仍能完成。全程记录并核对本轮创建的 PID 和端口。 |

现有 Python 测试源中有 22 个运行时用例、7 个 MCP 桥用例，逐项映射到 TS 测试或共享契约夹具，并记录对应关系。Rust 复用两项默认忽略的 `agent_runtime_` 联测、`conversation_mode_switch` 和本地 `mcp_agent_windows_` 生命周期测试。真实外部模型用例单列。前端复跑执行链、MCP 偏好和失败 Toast。现有 WSL 退出脚本假定暂停确认是第一帧，而运行时会先发诊断帧。建立旧基线时应在超时内读取到目标帧，并保留真实退出断言。[运行时测试](../agent-runtime/test_runtime.py) · [MCP 桥测试](../agent-runtime/test_mcp_bridge.py) · [Rust 联测](../src-tauri/src/modules/ai/agent_tests.rs) · [Windows MCP 联测](../src-tauri/src/modules/mcp_plugins/service/agent_tests.rs) · [WSL 退出脚本](../scripts/windows/test-agent-wsl.ps1)

由智能体执行现有的 `pnpm bindings:check`、`pnpm typecheck`、相关 Vitest、`pnpm build`、Rust fmt、Clippy 和 Cargo 测试，并显式运行上述被忽略的本地联测。候选版另跑 TS 运行时测试、打包和 S1–S7。报告写明实际命令、通过/失败/跳过数量、未验证项与遗留进程。Windows 验证和发行产物存入 `D:\DeveloperToolbox`。桌面外观使用已有可见样本，另开可见窗口实测沿用项目的单独授权要求。

## 6. Python 与 TypeScript 的性能对照

**主对照使用同机 Windows 原生 Python 与原生 TS 产物。** 使用同一 Rust 构建配置、隔离数据库快照、模型帧、工具响应、网络延时和缓存条件。按场景在同一台机器交错运行两侧，每侧至少 3 轮，交替谁先开始。每轮都新建 Agent 进程。区分应用启动后的首次请求与应用已热时的后续请求。原 WSL Python 开发链与新 Windows 开发链另表报告，后者的变化包含跨系统转发成本。

| 场景 | 主指标与计时边界 |
| --- | --- |
| 无工具短回复 | 从 Rust 接受发送到首个非空正文 delta、到终态分别计时。另记并发槽/MCP 准备、spawn 到运行时首个诊断、到首个模型请求。 |
| 时间工具、两个 MCP 服务、长历史或大结果 | 从工具请求到结果、从发送到最终正文及终态。分别记录模型/工具调用数、字节数和 token usage，以识别省略工作或额外摘要造成的差异。 |
| 并发两轮、暂停后取消、执行中退出 | 取消请求到资源实际回收的时长。记录 Agent 进程 CPU 时间、峰值工作集、私有提交量、线程/句柄峰值，以及收尾后的 PID、MCP 连接和剩余槽位。MCP 夹具开销单独列出。 |
| 桌面入口与交付体积 | 单列准备/构建耗时、运行时目录大小。开发启动准备发生变化时，用可比的已有可见样本核对首页和 AI 对话页。页面可操作、首个可见正文和 Agent 后端首帧各自计时。缺少前台样本标为未验证。 |

每项保留版本/产物指纹、夹具、缓存状态、原始样本、失败数、中位数、最差值和 `TS − Python` 差值。各指标分别判为更快、持平或更慢。样本波动覆盖差值时写“未观察到稳定提升”。页面沿用首页 1000 ms、功能页 500 ms 的目标。加上各 500 ms 容差后，绝对上限分别为 1500 ms 和 1000 ms。另核对中位数和最差值相对基线的 500 ms 回退容差。超过目标但在容差内写“容差内通过”。模型首字和整轮耗时按各自实测值报告。历史 AI 对话页 423.4/450.6 ms 是页面中位数/最差值。历史 2/3 服务 229/190 ms 是 MCP 启动值，两者都不能充当 Python Agent 首字基线。[项目性能规范 §16.1–16.2](./03-backend-standards.md) · [历史页面基线](./2026-11-06代码提交前验证.md) · [历史 MCP 基线](./06-ai-agent-mode.md)

功能等价、资源预算及清理通过时，可以如实交付“未观察到性能提升”。若某项实测回退，报告其幅度与发生阶段。出现越权、工具重放、历史丢失、超时误报完成或进程残留时，修复并重跑对应场景后再切换默认运行时。
