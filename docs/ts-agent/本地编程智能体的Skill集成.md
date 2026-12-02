# 本地编程智能体的 Skill 集成

在 Agent 对话中发送 `/skill:project/<目录名> 参数` 或 `/skill:user/<目录名> 参数` 可显式加载技能。名称唯一时也可用 `/skill:<名称> 参数`。配置目录的完整 ID 可通过技能列表或本地搜索取得。同名时需要带来源的 ID。自然语言任务可以让模型在开始处理时激活匹配的技能。

## 依据与边界

| 参考章节 | 实现与验证 |
| --- | --- |
| [技术参考 §13 技能与渐进加载、§7.1 压缩与恢复](./typescript版本DeepAgent与Langchain框架开发技术参考文档.md)，以及 [Skill 专题的源优先级与子智能体](./智能体skill技能.md) | 锁定版 `deepagents@1.17.0` 的技能中间件按来源顺序覆盖同名技能。桌面注册表保留跨来源的独立 ID。启动读取 YAML 头部，激活后才读取完整正文与资源。技能正文使用独立的模型上下文预算，任务检查点恢复从宿主保存的修订快照重建。 |
| [技术参考 §8、§11、§14、§16](./typescript版本DeepAgent与Langchain框架开发技术参考文档.md)，以及 [生产实践 §1、§3–5](./typescript版本DeepAgent框架开发常见生产实践.md) | Rust 管理注册表目录、确认和 CLI 进程。复用 Agent 任务存储、进程取消、WSL Task Shell、资源边界、工作区事务和证据回执。TypeScript 装配单个工具并投影候选与正文。在模型请求中，只会优先排列本轮已注册且被激活技能声明的 schema。MCP 凭据由各自的宿主连接持有。打包时让锁定 SDK 的 Linux `/proc/self/fd` 探测先检查 Node 已有读取权限。 |
| [子智能体专题 §3](./智能体的子代理与异步.md) | 复用既有同步 `context-reader`。父任务委派说明首行可写 `Skills: project/one, user/two`。子智能体获得指定的已激活修订、只读资源入口和现有工作目录范围。子任务返回短报告和必要的证据或产物引用。 |
| [Vercel CLI 命令与锁文件](https://github.com/vercel-labs/skills/blob/main/docs/commands.md) | 锁定 `skills@1.9.1` 并随 Agent Node 运行时打包。使用参数数组调用 CLI 的 `find/list/add/check/update/remove`。按锁定 CLI 实现解析实际安装目录，区分共享目录、链接和独立副本。 |

## 发现、管理与修订

- 依次扫描项目 `.agents/skills/`、用户 `~/.agents/skills/`，以及桌面进程环境变量 `TOOLBOX_SKILL_DIRS` 指定的绝对目录。多路径采用宿主的 PATH 分隔符。配置来源 ID 含目录哈希。错误技能保留诊断，其他记录继续可用。
- 启动候选按当前消息相关度与项目来源排序。目录摘要、激活正文、资源读取各有上限。未完整读取的记录以 CLI 锁哈希或头部指纹登记，并给出 `hashVerified: false`。检查详情或激活后计算正文与资源的完整内容哈希。
- `skills` 工具使用 `request.action` 选择操作，提供 `search/list/inspect/install/check/update/remove/activate/doctor/reload` 及 `read/run/status/cancel`。远程管理接受明确的 GitHub 来源、技能名、安装范围与目标，下载候选进行预检后用现有确认面板授权。安装后复核目标路径和内容，失败目标可以单独重试。
- CLI 锁文件保留来源和修订权威。应用自己的安装记录只保存已核验目标及文件哈希，用于发现修改和判断目录归属。更新前保留安装快照及锁文件条目，检测到本地修改时跳过写入。已有修订可在相同来源下用 `owner/repo@commit` 重新安装；管理回执记录变更文件哈希及原始备份引用。
- `reload` 刷新目录，活跃任务仍可使用其已保存的正文、脚本和资源。再次激活才使用刷新后的内容。摘要压缩后会按预算重新投影仍活跃的固定修订，放不下的正文标记 `needs-reload`。任务结束释放内存状态和进程，检查点记录由既有会话存储负责。

## 运行与诊断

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

## 本次验证记录

- WSL 隔离项目使用真实 Vercel CLI 搜索和安装 `web-design-guidelines`。Codex 与 Pi 使用同一共享目录，Claude Code 使用链接。另用隔离用户目录验证 `--global --copy`，独立副本与共享文件内容一致。
- 历史修订 `ba46938889d4e58635362fb8f618e1178ac3ec46` 的隔离安装可由 `check` 识别为可更新，`update` 写入 `5a37a6329fbad3666c3207392a6a7c0110e92efb`。后者是本次验证观察到的修订。
- Windows CMD 使用锁定的 Node 与 pnpm 在 D 盘复装依赖并打包，捆绑 CLI 返回 `1.9.1`。在另设的项目和用户目录安装后，核对 Claude Code 的 Junction 与共享目录文件哈希。
- 前端 `pnpm test --maxWorkers=2` 通过 913 项，`pnpm build` 及生成契约检查通过。Windows 桌面 WebView 与真实模型自动选择留待实际使用验证。本次未执行专项性能检测。
- `cargo test --manifest-path src-tauri/Cargo.toml --locked --no-default-features --features binding-export --lib skill_host_ -- --ignored --nocapture --test-threads=1` 的两条宿主联调用例均通过。第一条完成搜索、确认、跨 Agent 安装、检查、更新和切换激活修订，第二条完成依赖修复、前后台脚本产物回读和取消。
- Agent runtime 全量 smoke 测试 133 项通过、2 项跳过。Rust 常规库测试 827 项通过、70 项忽略，1 项会话恢复排序断言失败。在接入前的测试二进制中可复现同一断言。
