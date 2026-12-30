# Agent 的 MCP 与 Skill 渐进式加载验收

## 模型实际收到的内容

对话选中的、已启用且能连接的 MCP 服务由 Rust 建立连接、读取实时工具清单。模型首轮只收到简短的 `mcp` 定义。`find` 返回匹配的工具标识和说明，唯一匹配时一并返回该工具的参数定义。`describe` 按精确工具标识返回定义，`call` 由 Rust 再核对选择范围、启用状态及参数。管理功能可用时，空选择也有 `mcp`。`describe manage_mcp` 返回动作目录，`describe manage_mcp.<action>` 返回单个管理操作的定义。安装并连通的服务可通过本轮管理连接验证，后续对话的常规使用仍取决于聊天选择器。

Skill 首轮只投影相关名称、标识、描述和状态。显式引用或激活后，下一次模型请求才收到固定修订的正文。引用文件由 `skill read` 单独读取。长正文沿用续读，重新扫描目录后现有激活仍使用固定修订。安装、检查、更新及移除通过同一个 `skill` 定义映射到既有 Rust 管理流程。

## 同步与回归

MCP 的 Agent 管理、设置「插件」和聊天选择器共用宿主的 SQLite 插件库。插件启停和连接鉴权由宿主再校验。Skill 设置页和聊天选择器调用同一个注册表扫描，项目级安装显示在相应项目范围。「已安装 Skill」提供列表和详情，安装管理由 Agent 发起。聊天收到成功的插件管理回执后刷新 MCP 查询，收到 Skill 安装、更新、移除或重扫的回执后刷新两个 Skill 列表。

本轮先在改造前的 sidecar 复现两项失败。空 MCP 选择加自然任务用语时，模型请求没有管理入口。Skill 正常投影元数据及正文，但精简版 `skill` 没有把安装动作派发到宿主。之前两类管理工具的完整定义依赖提示词关键词临时注入。改造后同一夹具两项均通过。 [修复前失败记录](<D:/DeveloperToolbox/agent-capabilities-2026-12-22/before.tap>) · [修复后测试](<D:/DeveloperToolbox/agent-capabilities-2026-12-22/focused.tap>)

Rust 预归档的长 MCP 回执原先只提示旧 `read_evidence` 工具。精简版将本轮宿主签发的引用转换为 `read` 路径，保留字节偏移和续读。黑盒测试复现宿主回执并验证模型下一轮按该路径取回内容。

## 技术依据和验证范围

- 技术参考 §4、§13、§16 规定模型只接收适用工具、Skill 以元数据和正文分阶段加载。锁定版 `deepagents@1.17.0` 的图仍调度原来的运行时和宿主工具，精简层只替换模型定义并校验映射后的调用参数。 [技术参考](../ts-agent/typescript版本DeepAgent与Langchain框架开发技术参考文档.md) · [Skill 集成](../ts-agent/本地编程智能体的Skill集成.md)
- 生产实践 §3–5 将目录授权、安装确认、连接关闭与任务回执交给宿主。MCP 使用隔离 SQLite 与回环 TLS 服务，Skill 使用真实文件和项目级注册表，模型的工具选择由确定性本地夹具提供。 [生产实践](../ts-agent/typescript版本DeepAgent框架开发常见生产实践.md)
- Rust 库测试使用 `cargo test --manifest-path src-tauri/Cargo.toml --locked --no-default-features --features binding-export --lib --no-run` 编译后运行三个过滤器。`registry_and_manual_install_matrix` 通过 120 份注册配置，每份分别经注册表和手动安装。在额外的同轮场景中，实测 Agent 安装、连接、查看参数、真实 TLS 工具调用及停用，设置接口重启用和卸载后，聊天选择与 Agent 列表都读到相同状态。`mcp_agent` 的 9 项协议和校验测试通过。 [MCP 宿主](<D:/DeveloperToolbox/agent-capabilities-2026-12-22/host-mcp.log>) · [MCP 协议](<D:/DeveloperToolbox/agent-capabilities-2026-12-22/host-mcp-protocol.log>)
- `skill_host_installs_verified_sources_without_a_provider_target --ignored` 实测了本地目录、ZIP 包和回环 HTTP 下载。一次拒绝未落盘，三种批准的安装均落盘、激活，且在设置及聊天的同项目列表显示相同的数据。本地目录案还实测正文激活后可见，以及单独读回引用文件。“本机技能”列表不包含该项目的安装。 [Skill 宿主](<D:/DeveloperToolbox/agent-capabilities-2026-12-22/host-skill.log>)
- `pnpm --dir agent-runtime test` 运行 352 项，350 项通过、2 项跳过、0 项失败。`pnpm typecheck` 和 63 项相关前端测试通过。 [运行时](<D:/DeveloperToolbox/agent-capabilities-2026-12-22/runtime-full.tap>) · [前端](<D:/DeveloperToolbox/agent-capabilities-2026-12-22/frontend.log>)
- 本轮没有调用外部模型或写入日常插件库。Windows 可见 WebView、第三方市场的实时可用性和真实模型自主选择能力未测。
