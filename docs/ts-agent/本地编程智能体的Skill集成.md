# 本地编程智能体的 Skill 集成

在 Agent 对话中发送 `/skill:project/<目录名> 参数` 或 `/skill:user/<目录名> 参数` 可显式加载技能。名称唯一时也可用 `/skill:<名称> 参数`。配置目录的完整 ID 可通过技能列表或本地搜索取得。同名时需要带来源的 ID。自然语言任务可以让模型在开始处理时激活匹配的技能。

## 依据与边界

| 参考章节 | 实现与验证 |
| --- | --- |
| [技术参考 §13 技能与渐进加载、§7.1 压缩与恢复](./typescript版本DeepAgent与Langchain框架开发技术参考文档.md)，以及 [Skill 专题的源优先级与子智能体](./智能体skill技能.md) | 锁定版 `deepagents@1.17.0` 的技能中间件按来源顺序覆盖同名技能。桌面注册表保留跨来源的独立 ID。启动读取 YAML 头部，激活后才读取完整正文与资源。技能正文使用独立的模型上下文预算，任务检查点恢复从宿主保存的修订快照重建。 |
| [技术参考 §8、§11、§14、§16](./typescript版本DeepAgent与Langchain框架开发技术参考文档.md)，以及 [生产实践 §1、§3–5](./typescript版本DeepAgent框架开发常见生产实践.md) | Rust 管理注册表目录、确认和 CLI 进程。复用 Agent 任务存储、进程取消、WSL Task Shell、资源边界、工作区事务和证据回执。TypeScript 装配单个工具并投影候选与正文。在模型请求中，只会优先排列本轮已注册且被激活技能声明的 schema。MCP 凭据由各自的宿主连接持有。打包时让锁定 SDK 的 Linux `/proc/self/fd` 探测先检查 Node 已有读取权限。 |
| [子智能体专题 §3](./智能体的子代理与异步.md) | 复用既有同步 `context-reader`。父任务委派说明首行可写 `Skills: project/one, user/two`。子智能体获得指定的已激活修订、只读资源入口和现有工作目录范围。子任务返回短报告和必要的证据或产物引用。 |
| [Vercel CLI 命令与锁文件](https://github.com/vercel-labs/skills/blob/main/docs/commands.md) | 锁定 `skills@1.9.1` 并随 Agent Node 运行时打包。搜索、列表、检查、更新和卸载继续使用 CLI。新装通过同一捆绑进程调用锁定版公开接口 `installSkills`，支持 CLI 的 JSON 新装模式尚未覆盖的通用技能站点。安装沿用锁定库的实际目标目录和锁文件格式。 |

## 发现、管理与修订

- 依次扫描项目 `.agents/skills/`、用户 `~/.agents/skills/`，以及桌面进程环境变量 `TOOLBOX_SKILL_DIRS` 指定的绝对目录。多路径采用宿主的 PATH 分隔符。配置来源 ID 含目录哈希。错误技能保留诊断，其他记录继续可用。
- 启动候选按当前消息相关度与项目来源排序。目录摘要、激活正文、资源读取各有上限。未完整读取的记录以 CLI 锁哈希或头部指纹登记，并给出 `hashVerified: false`。检查详情或激活后计算正文与资源的完整内容哈希。
- `skills` 工具提供 `search/list/inspect/install/check/update/remove/activate/doctor/reload` 及 `read/run/status/cancel`。新装传入确切来源、技能名和范围，可使用本机技能目录、`SKILL.md`、ZIP 或 tar.gz 发布包、Git 仓库引用、HTTP(S) 直链或技能站点。仓库来源不限定托管商。相对本机路径以 `./` 开头并在所选范围内解析。下载和解包遵循锁定 SDK 的预算，进入注册表的文件仍遵循宿主的大小、数量和重解析点校验。
- 本地导入先确认来源和写入范围，再读取文件。远程来源先在隔离目录预检，确认时显示来源、写入范围和已声明的兼容要求。应用用预检通过的文件落盘，逐一核对目标与文件哈希，再由 Rust 原子发布预检生成的来源和修订记录。Windows 复用项目文件事务，在保留目录固定句柄时更新锁文件。预检或确认期间目标目录或锁文件发生变化时，宿主要求重新核对后再试。
- CLI 锁文件保留来源和修订。应用另存安装目标及哈希，用于发现本地修改。远程 Git 仓库可用其支持的分支、标签或提交引用重新安装。供应商本地包可用原目录或文件重新安装。管理回执记录变更文件哈希及原始备份引用。
- `reload` 刷新目录，活跃任务仍可使用其已保存的正文、脚本和资源。再次激活才使用刷新后的内容。摘要压缩后会按预算重新投影仍活跃的固定修订，放不下的正文标记 `needs-reload`。任务结束释放内存状态和进程，检查点记录由既有会话存储负责。

用户级安装使用 `scope: "user"`。省略 `agents` 时使用桌面 Agent 读取的共享目录。只有用户指定外部 Agent 时才传明确目标。已由其他安装器登记的用户级技能可以直接激活。扫描和激活会分别核验目录联接的实际目标，允许同名的用户 Codex 技能目录、明确配置的技能根目录，以及 Windows Ego Lite 安装版本中的官方技能目录。CLI 写操作继续校验实际安装路径和归属。对共享目标重复调用安装时，可以将已登记目录作为来源；宿主重新读取固定修订、核对内容哈希并返回 `alreadyInstalled`。Ego Lite 官方无版本限定的来源也支持这项核验。

超过 12 KiB 的说明以首段和续读位置进入模型上下文。Agent 通过 `skills.read` 的 `nextOffset` 读取固定修订的剩余内容。安装预检和落盘核验使用完整内容哈希。

## 运行与诊断

Agent 输入框输入 $ 时按需读取当前会话可用的 Skill 元数据，支持搜索及键盘选择。选中后插入形如 $project/skill-name 的引用，发送时由 Rust 复用 /skill: 的显式激活逻辑钉住修订。运行中选择的 Skill 随新一轮排队消息激活。执行行展示已加载的 Skill 名称、对应操作及脚本命令，完成回执使用宿主实际解析的脚本路径。本地目录和后台脚本继续使用现有范围校验及快照。依据技术参考第 13、15 节和生产实践第 3、5 节，验证元数据列表、显式加载事件、实际脚本回执与历史重放。

主 Agent 首次直接读取某项技能资源或请求其浏览能力时，运行时先通过宿主激活并固定该修订，再执行原操作。子代理仍只能读取父任务显式委派的技能。

Windows 上，用 `skills.activate` 加载 `ego-browser` 后，`skills.browse` 接受一个 HTTP(S) 地址。Rust 宿主校验目标并按任务权限处理审批，再以参数数组调用已安装的 Ego Lite 程序，检查当前版本指南，读取网页标题和有限的可见文本，关闭本次标签页并保存回执。需要视觉证据时，可选传入 `screenshot: true`。宿主核对模型的视觉输入能力。帮我批准模式下，浏览确认会说明截图用途。完全访问模式下，浏览和截图直接执行。Ego Lite 已能读取页面但截图接口超时或窗口最小化时，宿主回收本次标签页，然后用临时浏览器资料启动无界面的系统 Edge 访问同一地址。截图回执通过 `screenshotSource` 标为 `egoBrowser` 或 `edgeIsolated`。隔离页面使用独立会话，画面可能与 Ego Lite 读到的文本不同。成功后使用 `read_file` 读取返回的本任务截图路径，详见[执行中读图](../06-ai-agent-mode.md#工具接口与预算)。

`run` 根据已激活 `scripts/` 下的扩展名选择 Python、Node 或 Bash。脚本文件和参数按数组传入 WSL Task Shell。只读技能挂载通过 `SKILL_DIR` 提供，`SKILL_WORKSPACE_DIR` 指向工作范围，`cwd` 可定位到授权工作区或其中的目录。`env` 用于非敏感的 `SKILL_*` 配置。前台执行沿用原来的项目读写与暂存规则。后台执行固定项目只读视图，使用 `taskId` 查询、收取 `/work` 产物或取消。收取时检测并发文件修改，防止覆盖任务期间的编辑。

可在 `toolbox` frontmatter 中声明诊断需求。

```yaml
toolbox:
  commands: [python3]
  packages: [python:pydantic, node:zod]
  tools: [mcp__example]
  credentials: [EXAMPLE_TOKEN]
```

`doctor` 实测沙盒解释器和声明的模块，检查本轮注册的工具，仅返回凭据可用状态。标准的 `compatibility` 原样显示，供使用前核对。Agent 可先将小型依赖准备到 `/work/skill-env/python`、`/work/skill-env/node_modules` 或 `/work/skill-env/bin`，再运行探测和最小验证。大输出有固定容量，成功运行的长输出会落到任务的 `/work/skill-output-*/`。失败回执保留退出码与 stdout/stderr。

## 验收入口

- `agent-runtime/test/skills.smoke.mjs` 覆盖显式、自动、无关请求以及压缩后使用同一修订。模型由测试的回环服务模拟。
- Rust 的 `skills::registry::tests` 覆盖同名歧义、无效元数据、路径逃逸和本地修改后的修订快照。聊天集成场景 `skill_host_workflow_repairs_a_dependency_and_verifies_the_artifact` 通过回环模型、实际任务沙盒和 SQLite 回执验证环境修复、前后台产物与取消。另一个宿主场景会通过确认面板后执行真实跨 Agent 安装。
- CLI 实测使用隔离项目和用户目录。分别核验 `find`、Codex/Claude Code/Pi 安装位置，以及 `check` 报告旧版后由 `update` 切换锁文件修订。前端入口沿用 Agent 聊天与宿主确认回执。

## 2026-12-02 基线验证

- WSL 隔离项目使用真实 Vercel CLI 搜索和安装 `web-design-guidelines`。Codex 与 Pi 使用同一共享目录，Claude Code 使用链接。另用隔离用户目录验证 `--global --copy`，独立副本与共享文件内容一致。
- 历史修订 `ba46938889d4e58635362fb8f618e1178ac3ec46` 的隔离安装可由 `check` 识别为可更新，`update` 写入 `5a37a6329fbad3666c3207392a6a7c0110e92efb`。后者是本次验证观察到的修订。
- Windows CMD 使用锁定的 Node 与 pnpm 在 D 盘复装依赖并打包，捆绑 CLI 返回 `1.9.1`。在另设的项目和用户目录安装后，核对 Claude Code 的 Junction 与共享目录文件哈希。
- 前端 `pnpm test --maxWorkers=2` 通过 913 项，`pnpm build` 及生成契约检查通过。Windows 桌面 WebView 与真实模型自动选择留待实际使用验证。本次未执行专项性能检测。
- `cargo test --manifest-path src-tauri/Cargo.toml --locked --no-default-features --features binding-export --lib skill_host_ -- --ignored --nocapture --test-threads=1` 的两条宿主联调用例均通过。第一条完成搜索、确认、跨 Agent 安装、检查、更新和切换激活修订，第二条完成依赖修复、前后台脚本产物回读和取消。
- Agent runtime 全量 smoke 测试 133 项通过、2 项跳过。Rust 常规库测试 827 项通过、70 项忽略，1 项会话恢复排序断言失败。在接入前的测试二进制中可复现同一断言。

## 2026-12-03 Windows 实际调用验收

最近两条相关消息来自同一个会话。第一条询问浏览器技能，`skills.search` 找到 `user/ego-browser`，`inspect` 报告目录包含重解析点。第二条要求安装并浏览推特，CLI 清单已经列出全局安装，Agent 随后尝试移动目录联接，确认被拒绝后改用 Windows PowerShell 操作浏览器。两轮都有最终回复。第二轮缺少技能激活和浏览回执。

在隔离聊天数据库中，通过 Windows 的 `AiChatService::start_generation` 向已授权的真实模型发送原话：

> ego-browser这个skill给我安装一下然后测试调用一下浏览推特，这是因为我安装在别的地方，

排查时还观察到模型把已登记目录当作安装来源、先读取后激活，以及根据技能名推测远程仓库。工具现可核验已登记目录，首次读取会固定修订，启动上下文也会指明已完成的全局安装和浏览入口。

一次完整重放依次产生 `skills.inspect`、`skills.search`、`skills.install`、`skills.activate` 和 `skills.browse` 的成功回执。已有目录通过内容核验，Ego Lite 0.6.4.23 返回 `https://x.com/`、标题“X。尽是新鲜事 / X”和非空可见正文。测试按域名确认本次浏览，并检查整轮工具记录没有 `execute`。本机使用原有的用户级目录联接，官方来源与已登记本地路径均可作为重复安装核验的输入。最终构建连续 3 次原话重放均只有两次工具调用，即 `skills.activate` 和 `skills.browse`，三次都返回同一页面标题和非空正文。CLI 同时报告有可用的 Ego Lite 升级。

10 个新装用例分别使用独立的 Windows 用户目录。每轮核对远程搜索中的来源和名称、确认面板的用户范围、CLI 安装前后的内容哈希、每个目标回执、实际 `SKILL.md` 和激活修订。样本包括 `brainstorming`、`requesting-code-review`、`writing-plans`、`systematic-debugging`、`dispatching-parallel-agents`、`receiving-code-review`、`finishing-a-development-branch`、`verification-before-completion`、`test-driven-development` 和 `using-git-worktrees`。最终 10 项全部通过。加上 3 次原话重放和 2 次已有安装核验，15 次真实模型验收均无失败工具调用。验收结束后，隔离安装目录、测试宿主进程和本轮浏览器空间均已释放。

| 验证中使用的项目 | 当日 GitHub Star | 用途 |
| --- | ---: | --- |
| [obra/superpowers](https://github.com/obra/superpowers) | 331,200 | 10 个真实搜索和用户级安装样本，含超过 12 KiB 的技能正文 |
| [citrolabs/ego-lite](https://github.com/citrolabs/ego-lite) | 25,862 | 已安装的 Windows 浏览器技能与原话重放 |

真实模型验收入口为 `skill_live_tests.rs` 中的 `live_skill_acceptance`。运行时测试覆盖首次读取的隐式激活、修订复用及上下文子代理连续读取 20 份证据。Windows 宿主测试使用聊天服务、SQLite、捆绑的 Node 和 Vercel CLI；可见聊天窗口的按钮未单独操作。

回归命令为 `pnpm --filter @tools-desktop/agent-runtime test`（155 项通过，2 项按条件跳过），以及 Cargo 的 `skills::registry`（WSL 4 项通过）、`skill_host_`（2 项宿主联调通过）。Windows 注册表与链接验证 5 项通过，桌面二进制通过 `cargo check --locked --manifest-path src-tauri/Cargo.toml --bin tools-desktop`。Windows 测试构建同时修正了 `RuntimeLaunch.image_chat` 与 `ActiveChatTask` 的 crate 内可见性，以便同一 crate 的 MCP 测试装配宿主。
