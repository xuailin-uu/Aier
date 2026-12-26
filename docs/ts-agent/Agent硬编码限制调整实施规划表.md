# Agent 硬编码限制调整实施规划表

2026-12-22 · 规划与实施记录 · 本地 `develop`，基于 `094dc5c` 和当前工作树。

**首批处理命令提前超时、输出过长导致失败，以及重复宣告旧限制的提示词。** 第二批让长报告、搜索、文件和工具目录可续读，再移除缺乏依据的总数量门槛。设置参数的合并放在行为验证之后，沙盒存储和资源调整单独验收。 [Agent 硬编码限制审查报告](http://127.0.0.1:8765/agent-hardcoded-limits-audit.html) · [业务限制与配置语义](../../AGENTS.md#业务限制与配置语义)。

## 一、基线复核

| 项目 | 当前证据 |
| --- | --- |
| 运行参数 | 对 JSON 逐键计数，当前工作树和 Git HEAD 均为 **43 项、29 项默认值等于上界**。报告的 44/32 属原始审查口径。这 29 项需按作用逐个判断。 [参数目录](../../agent-runtime/src/runtime-parameters.json) · [12 月 18 日调整记录](./Agent长任务通信与运行参数审查.md#参数调整) |
| 文件链路 | 所审查的旧 2 MiB 单文件、3 MiB 总快照、6 MiB 帧、128 文件/操作等门槛在对应实现中已移除。系统提示和错误文案还有残留，执行仍全量封装、复制与扫描。列为越界旧值的功能复测项。 [提示词](../../agent-runtime/src/agent.ts#L64) · [宿主传输](../../src-tauri/src/modules/ai/sandbox.rs#L1801) · [WSL worker](../../src-tauri/src/modules/ai/task_shell/worker.py#L187) |
| 命令与日志 | WSL 项目、临时区、Windows 的配置默认分别为 360、30、60 秒，普通命令仍被 15 秒夹紧。WSL 非流式分支仍会因输出超过 32/128 KiB 失败。WSL 流式分支与 Windows 已有日志归档入口，其大输出仍在宿主内存累积，达到采集边界时可出现部分日志。 [命令预算](../../src-tauri/src/modules/ai/sandbox.rs#L118) · [WSL 输出分支](../../src-tauri/src/modules/ai/task_shell/worker.py#L311) · [日志归档](../../src-tauri/src/modules/ai/tool_logs.rs) |
| 模型出站 | 当前 TS 适配层在可选上限留空时省略字段，Anthropic Messages 必填上限由应用提供，设置页已标注应用默认。普通 Agent 总时长、模型调用数、工具调用数默认已为 0，即不另设总额。列为保留契约与回归项。 [适配器](../../agent-runtime/src/model.ts#L451) · [模型设置](../../src/features/ai-settings/AiModelsPage.tsx#L993) · [历史核对](./业务限制与配置语义审查.md#2026-12-15-输出限制与续写修复) |
| MCP | 186 同时用于插件选择、工具发现、会话合并和部分连接预算，512 KiB 是目录 Schema 总量拒绝门槛。标准聚合工具仍会携带溢出工具的大量定义，简洁工具已有查找、描述和调用，但 Rust 仍先向 Node 交付全量清单。 [发现](../../src-tauri/src/modules/mcp_plugins/runtime/agent.rs#L177) · [合并](../../src-tauri/src/modules/mcp_plugins/service/agent.rs#L372) · [标准工具](../../agent-runtime/src/tools.ts#L36) · [简洁工具](../../agent-runtime/src/core-tools.ts#L199) |

## 二、上游对照

按查阅时 GitHub stars 降序排列。Codex 使用发布标签源码核对。Claude Code CLI 使用官方行为、发行记录及 SDK 契约，内部实现以公开证据为限。

| 上游 | 版本和 stars | 实施时参考的行为 |
| --- | --- | --- |
| Claude Code | **160,051 stars** · v2.1.354，2026-12-21。[仓库](https://github.com/anthropics/claude-code) · [发行](https://github.com/anthropics/claude-code/releases/tag/v2.1.354) | 前台等待可配置，交互和无人值守后台采用不同期限。成功的大输出给路径和预览，会话日志仍有 64 MiB 截断，运行输出到 5 GB 会终止，失败通常只给头尾。可按需查 MCP Schema、技能正文和大文件区间。子代理已取消会话累计数限制，仍有并发和深度保护。可配置的 Linux/WSL 会话级 cgroup 说明资源保护有独立用途。 [命令](https://code.claude.com/docs/en/tools-reference#timeout-and-output-limits) · [工具发现](https://code.claude.com/docs/en/mcp#configure-tool-search) · [技能](https://code.claude.com/docs/en/skills#skill-descriptions-are-cut-short) · [子代理](https://code.claude.com/docs/en/sub-agents#concurrent-subagent-limit) · [资源](https://code.claude.com/docs/en/tools-reference#memory-limit-on-linux-and-wsl) |
| Codex CLI | **139,546 stars** · 0.179.0，2026-12-17。[仓库](https://github.com/openai/codex) · [发行](https://github.com/openai/codex/releases/tag/rust-v0.179.0) | unified exec 分开轮询等待、命令期限与输出预算。5 分钟是空 `write_stdin` 的单次轮询窗口。发布源码采用 10,000 token 单次输出预算与 1 MiB 头尾缓冲。MCP 按服务配置时限，标准目录有有界游标分页，延迟暴露工具可按搜索逐步加入模型请求。该标签默认 30 秒启动、300 秒执行，公开配置参考仍写 10/60 秒，版本对照采用标签源码。 [命令参数](https://github.com/openai/codex/blob/rust-v0.179.0/codex-rs/core/src/tools/handlers/unified_exec.rs#L67-L85) · [输出与会话预算](https://github.com/openai/codex/blob/rust-v0.179.0/codex-rs/core/src/unified_exec/mod.rs#L69-L78) · [MCP 时限源码](https://github.com/openai/codex/blob/rust-v0.179.0/codex-rs/codex-mcp/src/rmcp_client.rs#L127-L128) · [MCP 分页源码](https://github.com/openai/codex/blob/rust-v0.179.0/codex-rs/codex-mcp/src/pagination.rs#L37-L76) · [延迟暴露源码](https://github.com/openai/codex/blob/rust-v0.179.0/codex-rs/core/src/mcp_tool_exposure.rs#L145-L171) · [配置参考](https://learn.chatgpt.com/docs/config-file/config-reference) |

上游共同提供了可借鉴的分层。会话总体用量、进程等待和存活、上下文可见数据与宿主实际存储分别决策。自动压缩跟随模型或会话的有效窗口。暂态网络错误有限重试，调用方需区分首包、流空闲及服务端状态。本项目按现有 Windows/WSL 授权和生命周期落地，并使用自身验收样本确定资源预算。 [Codex 配置](https://learn.chatgpt.com/docs/config-file/config-reference) · [Claude 压缩](https://code.claude.com/docs/en/model-config#default-auto-compact-thresholds) · [Claude 重试](https://code.claude.com/docs/en/errors#tune-retry-behavior) · [Claude 沙箱平台](https://code.claude.com/docs/en/sandboxing)。

## 三、分阶段实施表

| 优先级 | 对象及处理 | 实施位置、条件与验收 | 完成状态 |
| --- | --- | --- | --- |
| **P0.1** | **删除已失效的文案**。清掉文件 2 MiB、操作 128 项的旧提示与错误文案。真实的 2 MiB 工具 JSON 预算继续在派发层校验，提供文件、分块或锚定编辑路径。 | TS 主图与子图、Rust 错误映射、worker/宿主链路。验证主子任务提示和错误一致。隔离夹具超过旧文件、快照、操作与帧阈值，核对文件字节、落盘读回和写回回执，失败按当前真实边界归因。 [主图提示](../../agent-runtime/src/agent.ts#L64) · [宿主文案](../../src-tauri/src/modules/ai/sandbox.rs#L267) · [TS 参数保护](../../agent-runtime/src/protocol.ts#L15) | 已实施，WSL 旧边界验收通过 |
| **P0.2** | **删普通命令 15 秒夹紧和同值隐式回退**。Rust 统一计算实际截止时间，首次落地保留三种执行环境现有留空默认。显式长时限按当前调用环境、任务剩余时限和宿主能力解析，派发前返回有效值或明确指出冲突。后续将前台等待与后台存活分开。 | 同步核对 TS 工具 Schema、Rust WSL 与 Windows、worker RuntimeMax、Node 回复截止和退出回收。模仿 Codex 的等待/期限分离。用普通命令跨过 15 秒、显式时限超过旧边界、取消和超时各测一轮，确认进程树、许可和回执归还。WSL 项目、无项目临时区、Windows CMD/PowerShell、技能命令分别覆盖。 [Rust 预算](../../src-tauri/src/modules/ai/sandbox.rs#L118) · [Windows 命令](../../src-tauri/src/modules/ai/windows_command.rs#L271) · [TS 等待](../../agent-runtime/src/protocol.ts#L17) | 已实施，真实模型和 Windows 对话复验通过 |
| **P0.3** | **取消输出长度对命令成败的判定**。复用现有日志和 `read_evidence` 契约，统一捕获各分支，按 stdout/stderr 有界写入受控存储，返回退出码、预览、归属引用与完整状态。实际存储耗尽、断连或取消时保留可用的部分证据及原因。 | Rust 持有捕获与回收。优先复用证据和日志通道，改造整条 String 入库方式或用既有受控工件存储挂索引，避免把 200 MiB 级数据同时留在多个内存缓冲。测试旧 32/128 KiB 阈值上下、成功与非零退出、两路末尾标记、跨块中文、脱敏、磁盘不可写、终帧缺失与重启续读。退出码和写入效果独立核实，展示或归档失败仅影响证据状态。 [worker 分支](../../src-tauri/src/modules/ai/task_shell/worker.py#L311) · [捕获](../../src-tauri/src/modules/ai/tool_logs.rs) · [证据仓库](../../src-tauri/src/infrastructure/ai_agent_repository/evidence.rs) | 已实施，分段日志与实际退出码已验 |
| **P1.1** | **用续读替代截断**。取消子图报告提示的硬字符上限，保存完整报告。父图按当前窗口载入预览和证据引用。给会话长行、项目文件列表与 Git diff 补可续读位置。 | 复用 `read_evidence`、检查点和现有分页，保留子任务、父调用和项目归属。子报告末尾、单行超过 1800B、项目超过 2048 项、读取超过 1 MiB、Git 输出超过 384 KiB，都能持续定位并读到尾部。验证无末尾换行和跨 UTF-8 边界。 [子报告](../../agent-runtime/src/context-reader.ts#L215) · [会话原文](../../src-tauri/src/modules/ai/context_files.rs#L74) · [项目文件](../../src-tauri/src/modules/ai/projects.rs#L899) · [Git](../../src-tauri/src/modules/ai/project_git.rs#L531) | 已实施，续读回归通过 |
| **P1.2** | **移除无依据的目录和单页总量门槛**。盘符 glob 的扫描时间、项目规则 17,000 字符、调研结果/摘要长度拆成预览、续查和实际输入预算。有游标的来源传递游标，来源只给有限结果时明确标记覆盖范围与可用筛选。项目必要约束优先纳入，如果最小必要信息仍超过窗口，在派发前明确缺口。原文可按授权引用核对。 | Rust 产生稳定游标或有界参考，TS 按有效窗口注入。盘符 glob、项目规则、调研搜索各造尾部命中，验证不会提前报告已扫完或已读全。路径长 240B、16 层先核对原生限制及具体消费者，移除冗余长度门槛时同步覆盖 Windows 长路径和原作用域校验。 [WSL 盘符查询](../../src-tauri/src/modules/ai/task_shell/drive_files.py) · [项目协议](../../agent-runtime/src/protocol.ts#L46) · [搜索参数](../../agent-runtime/src/runtime-parameters.json#L42) | 已实施，真实模型盘符续页已验 |
| **P1.3** | **将子图步数和累计任务数改为可选预算**。未设置的调研、验证、通用和后台复核沿用主图的无额外步数策略，保留已配置的限制和 `MAX_SUBAGENTS=0` 禁用语义。新配置留空时移除默认累计 6 个的业务门槛，保持在途并发与重进展检查。 | 复用 LangGraph `recursionLimit`、桌面父子共享计数与取消。验证 361 步、7 个依次委派，以及显式达限、禁用、并行排队、重启恢复和父任务取消。480/1600 字自动升档一起复核，长度只能提供路由线索，显式选择优先，配置不匹配时明确反馈。 [角色与路由](../../agent-runtime/src/context-reader.ts) · [主图与后台复核](../../agent-runtime/src/agent.ts#L1293) | 已实施，超过 360 步和旧委派总额已验 |
| **P1.4** | **移除默认澄清次数门槛，澄清等待改为显式策略**。交互任务持久化待用户回答，可继续、取消；无人值守保留可配置期限和可判断终态。真实操作授权沿用宿主审批。 | 复用问题状态和任务检查点，处理 `expiresAt` 与 TS 硬等待，等待时释放可释放资源。沿同一会话验收第 49 批、迟到答复、取消后答复、恢复以及无人值守超时。 [宿主提问](../../src-tauri/src/modules/ai/agent_questions.rs) · [Claude 等待策略](https://code.claude.com/docs/en/tools-reference#question-auto-continue-timeout) | 已实施，重建宿主和恢复回答已验 |
| **P2.1** | **Skills 按需索引、加载与安装**。先把 16 根、384 条、96 文件、256 KiB 包和 10 MiB 源包的拒绝改为按授权分页、按需复制和有界存储。放开默认 24 个激活总额前，确保可搜索目录、单次提示预算和快照引用协同。 | Rust 复用技能目录及资源分页，TS 控制实际注入。验证 17 根、385 条、97 文件、25 个技能、超过旧体积与正文/资源分页；正确读取末页与同名优先级，安装失败可回滚。16 KiB frontmatter、CLI 的 128 KiB/38 秒、截图与安装所有权记录分别按元数据、结构化响应、工件和完整性约束处理，结构化数据在正确解析后再显示预览。 [发现](../../src-tauri/src/modules/ai/skills/registry.rs) · [资源读取](../../src-tauri/src/modules/ai/skills/mod.rs#L409) · [安装来源](../../src-tauri/src/modules/ai/skills/source.rs) · [CLI](../../src-tauri/src/modules/ai/skills/cli.rs) | 已实施，打包 CLI 进程试验通过 |
| **P2.2** | **MCP 去掉跨层共用的 186 和 512 KiB 业务拒绝**。把已授权服务目录、并发连接、当前模型可见工具和真实校验分开。Rust 支持按服务分页与单条 Schema 取用，TS 复用查找、描述、调用。启动/调用各设所属服务的时限，协议等待与真实 deadline 对齐。 | 覆盖标准、简洁、全量直送旧模式及子代理。回环服务测试 187 项、多服务、Schema 总量大于 512 KiB、游标错误、目录变更、超时、取消、未获选的工具。模型请求仅注入当步必要声明，执行时仍验证完整 Schema 和审批。已派发写操作的断线先查回执。保留 2 MiB 参数和 200 MiB 单工具结果的硬边界，以及大结果优先存证。 [Rust 目录](../../src-tauri/src/modules/mcp_plugins/runtime/agent.rs) · [Rust 调度](../../src-tauri/src/modules/mcp_plugins/service/agent.rs) · [TS 查找](../../agent-runtime/src/core-tools.ts#L240) · [Claude 按服务时限](https://code.claude.com/docs/en/mcp#time-limits-on-mcp-tool-calls) | 已实施，目录、时限和真实模型 MCP 已验 |
| **P2.3** | **将批次和并发拆开**。把 `MAX_TOOL_BATCH=300` 的无差别整批失败改为已完整校验批次的有界调度。SDK 并发随任务/工具资源许可确定，模型或协议具有真实限制时在正确层反馈。 | 移除 LangGraph `maxConcurrency` 对 300 的派生。用 301 项测试调用 ID、同批读结果配对、写操作的合法顺序、任务预算、取消和恢复后的已完成回执。无效信封仍在派发前拒绝。 [批次校验](../../agent-runtime/src/agent.ts#L685) · [图配置](../../agent-runtime/src/agent.ts#L1318) | 已实施，301 项调用批次已验 |
| **P2.4** | **保留有效窗口和可恢复失败保护，合并重复计时**。模型流进展刷新空闲时限，重试和恢复受实际截止、退避及停滞检查控制。摘要分段跟进度续接，保留已提交覆盖边界；可选模型字段和协议必填字段沿已定义语义发送。 | 核对 Chat Completions、Responses、Messages、Gemini 的回环请求，覆盖未设置、清空、合法 0/false、别名冲突、主子任务、重试及恢复。Anthropic API 的 `max_tokens=0` 仅用于不生成内容的缓存填充，普通交互生成继续按本应用生成契约校验。用 429、首包前断线、流中断和写操作回执丢失断言仅安全步骤重试；已有独立摘要预算和模型身份一起断言。 [模型策略](../../agent-runtime/src/model.ts#L451) · [上下文](../../agent-runtime/src/context.ts) · [异常处理 §3、§9–10](./智能体异常处理.md) · [Messages API](https://platform.claude.com/docs/en/api/messages/create) | 已实施，模型协议与回执回归通过 |
| **P3.1** | **替换全量内存快照数据通路**。先验证有界分块、受控 WSL 磁盘 staging 与只读项目视图，写回沿原有事务。依据 Windows/WSL 的构建、验证、回收证据评估 256 MiB、32 进程、单核、64 MiB scratch 和两路并发；对有真实负载问题的资源逐项放宽。 | Rust 持有授权范围、版本校验、并发冲突、回执和回收，WSL 执行器执行隔离与终态报告。以大文件、多文件、pnpm/Cargo 隔离构建、用户同期修改、写回失败、取消和重启做功能验收。覆盖成功、资源拒绝和正常清理。直接写入工作树涉及写回语义变化，须单独论证等价性后才进入实现。 [沙盒实现](../../src-tauri/src/modules/ai/sandbox.rs#L2276) · [WSL 预算](../../src-tauri/src/modules/ai/task_shell/worker.py#L99) | 部分完成，只读磁盘暂存已验 |
| **P3.2** | **收敛参数目录与设置持久化**。按下表处理，先兼容读取旧键和显式配置，再合并或从设置界面退役。旧的三种环境超时可能各有用户设置，合并后的执行策略继续识别既有环境覆盖。 | 复用设置存储的版本化加载和原子写。Rust 校验、TS Schema、设置编辑器、恢复和 Mock 同步变更。验收新建、保存、重开、清空、合法边界、旧版项和真正未知键；确认新任务与恢复采用的设置。现有跨进程恢复会重新读取设置，验收须覆盖运行中修改设置后再恢复的情况。历史记录中等于默认值的项可能已被折叠为未配置，按现有持久化事实处理。 [迁移入口](../../src-tauri/src/infrastructure/ai_agent_settings.rs#L46) · [宿主校验](../../src-tauri/src/modules/ai/agent_settings.rs#L75) · [设置编辑器](../../src/features/ai-settings/AgentParameterEditor.tsx#L24) · [运行时 Schema](../../agent-runtime/src/protocol.ts#L7) | 已实施，运行参数快照恢复已验 |
| **P3.3** | **评估共用聊天和记忆存储**。普通聊天的 64 KiB/2 MiB、2000 会话/消息与 Agent 已解除的通信、存储门槛分开处理。先为长文本、历史列表和记忆检索验证有界读写、分页与可恢复状态，再移除证实没有物理依据的拒写门槛。 | 隔离 SQLite 验证计数边界、保存/重开、迁移前数据、断电或磁盘满后的完整性及会话归属。记忆索引保留分页，trace 继续有界、脱敏、可回收。将共用 Chat 的行为变更单独验收。 [聊天常量](../../src-tauri/src/modules/ai/chat.rs#L68) · [记忆文件](../../src-tauri/src/modules/ai/memory_files.rs) · [追踪队列](../../src-tauri/src/modules/ai/agent_trace.rs) | 已实施，长回复持久化和记忆回归通过 |

交付顺序为 **P0 → P1 → P2**。P0 的日志契约同时供子报告和 MCP 大结果使用。P3.1 是独立宿主改造，可在 P0 日志与命令生命周期验收后并行准备。P3.2 的删除发生在替代行为验收之后。首批可独立交付。P0 基线同时复核模型出站字段的现有契约，避免后续放宽误改该行为。

## 四、43 项运行参数的去向

| 决策 | 当前参数 | 迁移条件 |
| --- | --- | --- |
| 保留用户可选预算，共 3 项 | `TASK_TIMEOUT_S`、`MAX_MODEL_CALLS`、`MAX_TOOL_CALLS` | 默认 0，不另设总额。显式预算继续由父图、子图、恢复和受计量内部调用按现有契约共享。 |
| 放宽默认总量，共 5 项 | `QUESTION_TIMEOUT_S`、`MAX_QUESTION_BATCHES`、`MAX_SUBAGENTS`、`SUBAGENT_STEPS`、`READER_STEPS` | 复用可暂停状态、可选预算和有限并发。子图的 0 表示不另设步数，子代理数的 0 表示禁用委派。已有显式约束继续生效。 |
| 保留独立资源边界，共 3 项 | `SLOT_TIMEOUT_S`、`MAX_PARALLEL_SUBAGENTS`、`MAX_PARALLEL_READS` | 核对全应用许可与可取消排队，拆开在途额度和累计完成数。 |
| 退役默认业务门槛，共 4 项 | `STANDARD_TASK_CHARS`、`ADVANCED_TASK_CHARS`、`MAX_ACTIVE_SKILLS`、`MAX_TOOL_BATCH` | 路由尊重显式配置，技能按需查找，批次有界调度。按 P1/P2 验收后迁移旧键。 |
| 收敛阶段时限，共 8 项 | `MODEL_TIMEOUT_S`、`PROJECT_COMMAND_TIMEOUT_S`、`SANDBOX_COMMAND_TIMEOUT_S`、`WINDOWS_COMMAND_TIMEOUT_S`、`MCP_PREPARE_TIMEOUT_S`、`DEPENDENCY_TIMEOUT_S`、`PROBE_TIMEOUT_S`、`SEARCH_TIMEOUT_S` | 合并重复层，保留不同生命周期的语义。生效结果必须可观察，必需时限与取消继续生效。 |
| 保留有依据的恢复策略，共 8 项 | `MODEL_RETRIES`、`DEPENDENCY_RETRIES`、`PROBE_RETRIES`、`RETRY_BASE_MS`、`MAX_RECOVERIES`、`TOOL_CORRECTIONS`、`CHILD_TOOL_CORRECTIONS`、`STALLED_READ_ROUNDS` | 整合重复重试责任。暂态、前置修正、停滞与检查点恢复分别判断，核对实际 HTTP / 工具派发次数。 |
| 转为预览、窗口或分页预算，共 12 项 | `READER_REPORT_CHARS`、`RESEARCH_REPORT_CHARS`、`VERIFIER_REPORT_CHARS`、`GENERAL_REPORT_CHARS`、`CONTEXT_RESERVE_TOKENS`、`SKILL_CONTEXT_TOKENS`、`SUMMARY_PASSES`、`EVIDENCE_THRESHOLD_BYTES`、`EVIDENCE_PREVIEW_CHARS`、`FALLBACK_PREVIEW_CHARS`、`SEARCH_RESULTS`、`SEARCH_SNIPPET_CHARS` | 子报告保留完整证据，摘要按段恢复，搜索保留可判断下一页或覆盖范围，实际模型载荷取决于有效窗口。兼容原显示或请求偏好后再收敛设置项。 |

[运行参数原表](../../agent-runtime/src/runtime-parameters.json)。

## 五、技术依据与验收口径

| 技术依据 | 项目接点与成立条件 |
| --- | --- |
| 技术参考 §4、§8、§13–14 与生产实践 §3、§5 | 已从本地锁定依赖的声明核对 Deep Agents **1.17.0** 的 `BaseSandbox`、`FilesystemBackend`、`CompositeBackend`。继续走 `DesktopSandbox` 和现有文件中间件。直接使用本机文件后端不能替代 Rust 的授权、事务、证据归属和进程生命周期。技能按需加载须能从同一已授权版本读取。适用 P0.3、P1.1–2、P2.1–2、P3.1。 [技术参考](./typescript版本DeepAgent与Langchain框架开发技术参考文档.md) · [生产实践](./typescript版本DeepAgent框架开发常见生产实践.md) · [桌面沙盒](../../agent-runtime/src/sandbox.ts) |
| 技术参考 §6、§7.1、§9–10、§16 与生产实践 §4–5 | 已核对 **LangChain 1.6.4、LangGraph 1.6.1** 的 `summarizationMiddleware`、`recursionLimit` 与 `maxConcurrency`。现有主图已显式传 Infinity，子图独立装配；保留项目自己的摘要、重试和回执对账，避免 SDK 与宿主叠加同一职责。技术文档示例里的步数和重试数字仅用于解释接口。异步委派 SDK 的服务生命周期不自动适配桌面，继续复用现有 Rust 所有者。适用 P0.2、P1.1、P1.3–4、P2.3–4。 [技术参考](./typescript版本DeepAgent与Langchain框架开发技术参考文档.md) · [生产实践](./typescript版本DeepAgent框架开发常见生产实践.md) · [子代理与异步](./智能体的子代理与异步.md) |
| 项目专题 | 对照既有长任务调整结果、日志归档与恢复设计。计划中的边界样本以实际执行结果为准，历史验证结论保留原日期、版本和范围。 [长任务调整](./Agent长任务通信与运行参数审查.md) · [执行效率计划 §5–6](./Agent执行效率优化实施计划表.md#五环境预检失败处理和完整日志) · [技能渐进加载](./智能体skill技能.md#智能体看到的内容) · [异常及恢复](./智能体异常处理.md#10-断点恢复与幂等) |

- **WSL 功能验收。** 实施时先用现有 `pnpm --filter @tools-desktop/agent-runtime typecheck`、`pnpm --filter @tools-desktop/agent-runtime test` 和对应 Rust 集成测试，复用回环模型、假 MCP、临时项目与隔离 SQLite。每批记录实际发出的请求、日志字节与缺失状态、执行次数、退出状态、待运行任务和资源归还。
- **Windows 宿主验收。** 环境独立使用 Windows 锁定工具链与 D 盘产物，覆盖原生命令、WSL 调度、NTFS 写回事务、启动失败、运行中取消、任务恢复及应用退出。按受影响入口验收设置保存和回显。记录通过、失败、跳过、未验证项和进程清理。
- **性能边界。** 本计划依据后端规范 §16.1–16.2 与历史样本保留生命周期和资源预算。P3.1 若需调整硬资源数值，先以同环境真实负载及峰值、回收证据确定新值。交互延迟专项按用户明确要求触发。 [后端规范](../03-backend-standards.md#161-启动与页面耗时) · [启动历史基线](../启动加载与退出保护修复验证.md) · [提交历史基线](../2026-11-06代码提交前验证.md)

本节记录规划时的验收口径。实际执行范围和结果见下节。

## 六、2026-12-22 实施记录

本轮在本地 develop 实施 P0–P3 的改动。实施前后参数目录均为 43 项，默认值等于上界的项目由 29 项降到 24 项。新增的留空语义与保存的显式值分开，`MAX_SUBAGENTS=0` 仍表示关闭委派。 [运行参数](../../agent-runtime/src/runtime-parameters.json) · [Rust 解析](../../src-tauri/src/modules/ai/agent_settings.rs) · [设置编辑器](../../src/features/ai-settings/AgentParameterEditor.tsx)

| 阶段 | 已落实的行为 | 后续覆盖 |
| --- | --- | --- |
| P0 | 清除旧文件和普通命令提示，移除简洁工具、运行时和宿主的 15 秒覆盖。WSL 与 Windows 区分退出码、预览和证据。两路输出边读边脱敏并按段保存，大日志返回可续读证据。 | 360 秒单命令执行租约继续生效。前台等待与后台存活尚未拆开。运行中强制退出可能来不及提交段清单，已提交的段保留原任务归属。 |
| P1 | 子报告先保存原文。会话长行、项目文件和 Git diff 支持续读，大目录用文件名游标。项目规则去掉 17,000 字符的重复拒绝。澄清问答支持可取消等待，已完成回答可从原任务账本复用，移除运行时第 8 批后的拒绝。子图步数和委派量默认无额外业务上限。 | 盘符 glob 继续标记部分扫描，游标续扫待实现。源搜索接口未提供通用的远端续页契约。项目规则仍受文件读取保护和模型上下文窗口约束。进程退出前未提交的单项回答尚不能恢复。 |
| P2 | Skills 目录取消旧扫描项数限制，激活只持有清单与预览，按修订读取资源。CLI 搜索分页移除 256 条结果截断。MCP 目录取消 186 项和 512 KiB 的总量拒绝，大目录由宿主保留 Schema，模型按需发现并调用。301 项工具批次可进入既有有界调度，显式较低预算仍生效。 | MCP 保留独立连接容量和传输防护，按服务配置启动和调用时限待实现。Skill CLI 独立捕获与时限预算、完整恢复演练仍待覆盖。 |
| P3 | Rust 和 WSL 间的项目快照通过分块二进制传输。取消普通会话和消息的 2000 项拒写以及常规发送时的 64 KiB 文本拒绝，并保留原有分页和事务语义。 | 磁盘 staging、WSL cgroup 与 scratch 新数值、普通 Chat 的 2 MiB 生成缓冲、记忆配额仍需专门验证。配置保留旧键并取消若干默认业务门槛，独立超时和预览控制仍在目录中。 |

技术参考 §4、§7、§9、§13–16 的文件后端、证据续读、独立子图和渐进加载结论，已经落实到现有 `DesktopSandbox`、`read_evidence` 和工具调度。生产实践 §3–5 的宿主授权、写回事务、流式脱敏、取消和回执归属仍由 Rust 承担。锁定版 LangGraph 在途执行由现有工具槽约束，图负责接收完整已校验批次。 [架构技术参考](./typescript版本DeepAgent与Langchain框架开发技术参考文档.md) · [生产实践](./typescript版本DeepAgent框架开发常见生产实践.md) · [命令和执行模式](../06-ai-agent-mode.md)

### 验证记录

- WSL 执行 `pnpm --filter @tools-desktop/agent-runtime build` 与运行时完整测试，353 项通过，2 项跳过，包含 49 批不同问题的回环测试。全仓 `pnpm typecheck` 通过，前端 4 个定向 Vitest 文件共 17 项通过。模型配置使用回环接口核对。
- WSL worker 的 Python 定向测试 9 项通过。Rust 的 WSL 实例测试 2 项通过，覆盖命令运行超过 15 秒和 7 MiB 二进制快照的字节往返。隔离 Git 项目中 456,127 B diff 分 10 页完整恢复，工作树改动后旧版本游标被拒绝。澄清通过真实 Rust 宿主与回环模型验证，覆盖面板重新订阅、回答保留、显式时限及超时后继续。
- WSL Rust 定向回归 30 项通过，覆盖 Skills 搜索越过第 256 条、跨段长行日志和旧配置快照。回归使用隔离源码副本，为工作树已有的供应商 DTO 测试夹具补齐缺省字段。当前工作树的 Rust 测试入口仍会在这两处初始化器编译失败。
- Windows 的 `cargo check --lib` 在 D 盘隔离副本通过。原生测试构建另遇到两处既有 Windows 测试夹具缺少 `api_key_id`，只在验证副本补齐。Windows 原生命令定向测试 6 项通过，1 项桌面调用链测试跳过。尚未验证真实 Tauri 界面、远端 MCP、跨进程澄清恢复和新资源预算。

## 七、剩余项实施与实际验收

本节按原任务编号更新状态。验收使用隔离 SQLite、临时项目、真实 WSL 执行器和 Windows 原生宿主。真模型只收到验收题及临时项目数据。技术参考 §6、§7.1、§10、§13–15 及生产实践 §3–5 对应宿主回执、后台任务、Skill 捕获和分段发送。锁定 SDK 编排工具，Rust 管理进程授权、截止时间和结果归属。

| 任务 | 本轮行为 | 实际验收 |
| --- | --- | --- |
| P0.1 | 解除 240 字节和 16 层的旧拒绝，路径仍受系统调用预算和作用域校验。 | WSL 超过 2 MiB 的文件、7 MiB 快照和 20 层 Unicode 路径验收通过。 |
| P0.2 | 后台只读 WSL 命令立即返回句柄，收取支持等待或立即查询，进程时限由宿主执行。 | 真实模型 gpt-6.2-sol 发起 16 秒命令，明确设置 25 秒执行时限。复跑确认退出码 0 和 stdout 末行，任务登记只保存命令摘要。 |
| P0.3 | 后台命令走 stdout/stderr 分段证据，异常回执携带已归档段的引用。 | WSL 大输出、非零退出、独立日志流、脱敏和证据续读通过。注入 SQLite 归档失败后退出码仍为 7，证据标记部分可用。 |
| P1.1 | 子代理报告、项目文件和差异支持续读。 | 实际读取 2058 个目录项和超过 1 MiB 的单行 UTF-8 文件。首轮 456,127 B Git diff 分 10 页取回，工作树变化后拒绝旧位置。 |
| P1.2 | 盘符扫描返回任务所属的续页路径，目录变更后拒绝旧位置。SerpApi 研究搜索按返回的数值位置续页。 | 真实模型 gpt-6.2-sol 使用续页路径，从 Windows D 盘夹具读出 170 项。独立夹具验证路径无重复，目录改动后旧页失效。SerpApi 通过回环请求验证数值位置与凭据来源。 |
| P1.3 | 默认放开子图步数和累计委派，保留显式配置和在途资源限制。 | 186 次连续只读调用跨过原 360 图步数。在显式预算下完成两批共 100 个子任务。 |
| P1.4 | 已回答的项目和原期限写入账本，重开时按任务和调用恢复。 | 49 批问题及面板重订阅通过。用隔离 SQLite 快照重建宿主和 Node 运行时，确认部分回答、原期限和原任务参数得到恢复。无其他在途工作时释放模型槽，回答后按现有许可重新获取。 |
| P2.1 | Skill CLI 使用宿主依赖时限，结构化 stdout 和 stderr 诊断预览各自处理。 | 打包 Node 进程产生 150,000 字符结构化输出和 200,000 字节 stderr。结构化输出可解析；慢进程按独立时限结束。 |
| P2.2 | 每个 MCP 服务可设置连接和调用时限，队列到执行沿用同一调用截止时间。 | 实际回环传输覆盖大目录、12 页发现和调用超时。隔离 SQLite 验证设置保存、重开、清空。Windows 的真实模型完成两个本机 MCP 服务调用并回收进程。 |
| P2.3 | 完整校验的批次进入现有并发调度。 | 本轮再次通过 301 项调用和显式较低预算的回归。 |
| P2.4 | 供应商默认字段与流进展处理沿现有契约。MCP 和 Skill 的工具等待由宿主负责。 | 运行时回归覆盖实际模型请求字段、重试和流中断。 |
| P3.1 | WSL 只读项目数据暂存在 systemd 管理的私有磁盘目录。可写区和 scratch 继续受资源预算约束。 | 只读磁盘和有界可写区经实机挂载验证，pnpm 和 Cargo 离线构建通过。当前 WSL 在既有隔离权限内拒绝 OverlayFS 挂载，可写候选继续使用原有 tmpfs。 |
| P3.2 | 四项旧业务门槛从新配置入口退役，已保存值可改可清空。新任务保存运行参数快照。 | 前端和 Rust 参数保存、边界、留空及显式默认值通过。重建宿主时沿用旧任务快照。 |
| P3.3 | 普通 Chat 正文对齐宿主可重放预算，增量分段发送。记忆和跟踪沿用既有存储与保留规则。 | Windows 和 WSL 均通过超过 2 MiB 的 SSE、持久化与逐字符读回。旧记忆作用域、删改和重开回归通过。 |

SerpApi 续页仅从供应商返回的链接提取数值位置，在配置的端点重新发送同一查询。其他供应商按实际返回范围展示。 [SerpApi 分页契约](https://serpapi.com/pagination)


### 验收结果与环境边界

- WSL 运行时全套 353 项通过、2 项跳过，另有 1 项超过旧 360 图步数的定向回环测试通过。全仓类型检查通过，设置与 MCP 选择定向测试 10 项通过。
- WSL Rust 综合验收 22 项通过，包含两项真实模型验收。追加的 10 项定向回归覆盖澄清恢复、旧设置、记忆文件和多页 MCP。最终修订复跑的真实模型后台命令任务 b05128cd-f2ef-4e42-89fe-419aa2b490f6，Windows D 盘续页任务 edd90aed-a5c4-4d33-a90e-c4faec6f96a5。
- Windows 原生第一轮综合验收中，CMD、PowerShell、取消和真实 MCP 成功，两个经过 Windows 转发到 WSL 的用例失败。Windows 实测旧启动方式返回系统错误 206。两段内置脚本已改由私有管道传输。修复后，直接探针返回 Linux 和退出码 0，5 项原生定向复验通过，覆盖 Windows CMD/PowerShell 与默认 WSL 对话调用、MCP 项目读取、Skill CLI、NTFS 写回冲突和历史回执复用。 [CreateProcessW 命令行长度](https://learn.microsoft.com/zh-cn/windows/win32/api/processthreadsapi/nf-processthreadsapi-createprocessw)
- 当前 WSL 隔离权限内 OverlayFS 挂载被拒绝。磁盘暂存已覆盖只读快照，可写工作区继续受原 tmpfs 和 cgroup 约束。实际 pnpm、Cargo 离线样本通过，64 MiB scratch 超界会明确返回 ENOSPC。交互延迟专项和可见 Tauri 界面未纳入本次自动验收。

验证入口包括 `pnpm --filter @tools-desktop/agent-runtime test`、`pnpm typecheck`、`python3 -B test/fixtures/agent-swe/test_task_shell.py`、`cargo test --locked --offline --no-default-features --features binding-export --lib` 与设置模块定向 Vitest。Windows 使用 D 盘 Windows Node/pnpm 环境生成运行时。最后检查未发现本轮残留的 WSL 工作单元或 Windows 测试进程。
