# 项目整体技术栈方案

> 状态：已确认（Accepted）  
> 适用范围：开发者桌面工具箱全部代码、构建、测试与发布流程  
> 核心平台：Windows-first  
> 前端结论：React  
> 最后更新：2026-08-18

## 1. 文档目的

本文是项目技术选型的单一事实来源，回答“使用什么技术、每项技术负责什么、边界在哪里”。具体编码要求分别见：

- [前端技术规范](./02-frontend-standards.md)
- [后端技术规范](./03-backend-standards.md)
- [Rust + React + Tauri 最佳实践规范](./04-rust-react-tauri-best-practices.md)
- [应用设计系统](../DESIGN.md)

除非通过 ADR（Architecture Decision Record）明确批准，不得在功能开发中自行替换核心框架、引入职责重叠的库，或绕过本文定义的安全边界。

## 2. 产品与技术目标

产品是一个独立运行、常驻桌面、以当前计算机为作用域的通用开发者工作台。首要平台为 Windows，深度能力包括终端、SSH、进程、端口、Windows 服务、环境诊断、网络工具、文件工具和本地数据管理。

技术目标按优先级排序：

1. 系统操作安全、可审计、可取消、可恢复。
2. 终端、日志和扫描等长任务稳定，不残留后台资源。
3. 高频数据下界面保持响应，不让 WebView 承担系统核心工作。
4. 前后端契约类型化并可自动生成，减少重复 DTO。
5. 先把 Windows 做深，同时通过平台适配层保留未来跨平台空间。
6. 功能以垂直切片交付，避免先铺设大量不可验收的空模块。

暂不追求：

- 首版同时实现 Windows、macOS、Linux 的功能对等。
- 在 React 中实现系统能力或直接访问敏感资源。
- 首版建立通用第三方原生插件 ABI。
- 为小规模本地数据引入独立数据库服务。

## 3. 总体架构

```mermaid
flowchart LR
    UI[React WebView] -->|类型化 Command| IPC[Tauri IPC 边界]
    CORE[Rust Application Core] -->|Channel 批量流| UI
    IPC --> CORE

    CORE --> TASKS[任务与资源生命周期]
    CORE --> SYSTEM[系统与 Windows 能力]
    CORE --> NETWORK[网络与 SSH]
    CORE --> FILES[文件与日志]
    CORE --> DATA[SQLite Repository]
    CORE --> SECRETS[Credential Manager / DPAPI]
    CORE --> HELPER[按需提权 Helper]

    SYSTEM --> WINAPI[Windows API]
    HELPER --> WINAPI
```

强制边界：

- React 负责显示、用户交互、视图状态和输入校验提示。
- Rust 负责业务规则、系统访问、数据持久化、密钥、权限校验和任务生命周期。
- 所有来自 WebView 的数据均视为不可信输入，Rust 必须重新验证。
- 前端不得获得“任意执行 Shell”“任意读写路径”“任意执行 SQL”等宽泛能力。
- 普通主程序不得长期以管理员身份运行；高权限操作由独立 Helper 白名单执行。

## 4. 已确认技术栈

### 4.1 桌面与运行时

| 层级 | 技术 | 职责 | 约束 |
|---|---|---|---|
| 桌面框架 | Tauri 2 | WebView、窗口、托盘、菜单、快捷键、打包、更新 | 仅启用需要的插件和权限 |
| 系统核心 | Rust stable（固定工具链） | 业务核心、系统操作、资源管理 | 禁止在 Command 中堆积业务逻辑 |
| 异步运行时 | Tokio | 网络、进程、Channel、任务调度 | 阻塞操作必须隔离 |
| Windows API | `windows` crate | 服务、注册表、凭据、窗口、网络与系统深度能力 | 封装在平台适配层 |
| 跨平台系统信息 | `sysinfo` | 基础进程和资源信息 | 不以最小公分母限制 Windows 功能 |

### 4.2 前端

| 类别 | 技术 | 职责 |
|---|---|---|
| UI 框架 | React + TypeScript | 组件、交互与视图组合 |
| 构建 | Vite | 开发服务器与前端构建 |
| 包管理 | pnpm（固定版本） | 唯一的前端依赖、脚本和锁文件管理器 |
| 组件基础 | shadcn/ui + Radix UI | 可访问的无样式/可定制组件原语 |
| 样式 | Tailwind CSS v4 + CSS Variables | 设计令牌、主题、密度和布局 |
| 图标 | Lucide React | 统一图标体系 |
| UI 全局状态 | Zustand | 标签、布局、主题、当前选择等客户端状态 |
| 异步查询 | TanStack Query | Command 查询、缓存、失效和刷新 |
| 数据表格 | TanStack Table | 进程、端口、环境变量等表格模型 |
| 虚拟化 | TanStack Virtual | 日志、进程、文件结果等长列表 |
| 表单 | React Hook Form + Zod | 表单状态和前端即时校验 |
| 路由 | React Router（Memory Router） | 应用内页面与可恢复导航状态 |
| 终端 | xterm.js | 终端显示、输入、搜索和适配 |
| 编辑器 | CodeMirror 6 | 草稿、JSON、Markdown、SQL 等文本编辑 |
| 前端验收 | TypeScript + Vite production build | 通过 pnpm 执行类型检查与生产编译，零错误 |

说明：Zod 校验改善交互，但不构成安全边界；Rust 端必须对相同约束重新校验。

所有视觉实现以根目录 `DESIGN.md` 为事实来源。组件只使用语义令牌，并同时支持 Light、Dark 与 System；不得在业务组件硬编码颜色。

### 4.3 后端与数据

| 类别 | 技术 | 职责 |
|---|---|---|
| IPC 序列化 | Serde | Command、Channel 和错误 DTO 序列化 |
| 类型生成 | Specta + tauri-specta v2 | 从 Rust 契约生成 TypeScript bindings |
| 数据库 | SQLite + SQLx | 本地结构化数据、事务和迁移 |
| 全文检索 | SQLite FTS5 | 草稿、命令历史、收藏和 AI 对话检索 |
| HTTP/TLS | reqwest + rustls | 网络检测、HTTP 请求与 AI Provider |
| 错误 | thiserror | 内部错误分类与错误链 |
| 日志 | tracing + tracing-subscriber | 结构化日志、诊断和 request/task 关联 |
| 取消与任务 | tokio-util `CancellationToken`、`TaskTracker` | 长任务取消与退出等待 |
| 密钥 | Windows Credential Manager / DPAPI | AI Key、Token、密码等敏感数据 |
| Rust 测试 | `cargo test`、Clippy | 单元、集成和静态检查 |

`tauri-specta` 必须固定到与 Tauri 2/Specta 兼容的确切版本。若初始化时无满足稳定性要求的版本，只能通过 ADR 选择等价生成方案；不得退回长期手写两套 DTO。

### 4.4 终端、SSH 与提权

| 能力 | 首选方案 | 说明 |
|---|---|---|
| 本地终端 | xterm.js + Windows ConPTY/`portable-pty` | Rust 持有子进程与 PTY 生命周期 |
| SSH 终端 | `russh` + xterm.js | 后端持有认证、主机指纹、PTY 与连接生命周期，凭据不进入 WebView |
| 高级 SSH | 扩展现有 `russh` 会话层 | SFTP、隧道、SSH config、Agent 与 ProxyJump 按明确需求接入 |
| 高权限操作 | 独立提权 Helper | 版本一致、请求签名/握手、严格命令白名单 |
| 后续插件 | 子进程 JSON-RPC 或 WASM | 权限声明、协议版本和能力白名单 |

## 5. IPC 与数据流

### 5.1 机制选择

| 场景 | 机制 | 示例 |
|---|---|---|
| 有明确结果的一次性操作 | 类型化 Command | 查询进程、保存设置、更新 Hosts |
| 有序、高吞吐的数据流 | Tauri Channel | 终端输出、日志 Tail、AI 流、扫描进度 |
| 少量、低频、无返回值通知 | 定向 Event | 主题变化、窗口生命周期通知 |
| 前端内部通信 | React 状态/Store | 当前标签、筛选器、布局 |

禁止：每个字符/字节一次 IPC、使用全局 Event 传输主要数据流、把终端正文写入 Zustand、从多个组件直接散落调用裸 `invoke()`。

### 5.2 契约形态

每个公开操作都必须具有：

- 稳定且具业务含义的命令名。
- 明确的 Request/Response DTO。
- 可序列化的统一错误 DTO。
- 对长任务提供 `task_id`、状态查询和取消操作。
- 对危险写操作提供目标摘要、确认语义和审计上下文。
- 契约测试和生成后的 TypeScript bindings。

Command 层不返回数据库实体、Windows 原始结构体或不可控的字符串错误。

## 6. 数据与密钥方案

SQLite 保存：设置、草稿、历史、收藏、SSH 非敏感元数据、工具记录、任务元数据和后续接口定义。

默认数据库设置：

```sql
PRAGMA journal_mode = WAL;
PRAGMA foreign_keys = ON;
PRAGMA busy_timeout = 5000;
```

规则：

- 数据库结构只通过有序 migration 改变。
- 应用启动时先迁移，再开放依赖数据库的 Command。
- 一次业务写入应在单个短事务内完成。
- 禁止跨 `await` 长时间持有事务或锁。
- API Key、密码、私钥口令和长期 Token 不写入普通表。
- 数据库、日志、崩溃报告中均不得出现密钥明文。
- 全盘文件搜索未来使用独立索引，不把任意文件内容塞入主库。

## 7. 推荐仓库结构

```text
tools_dektop/
├── DESIGN.md                    # 视觉与设计令牌单一事实来源
├── docs/
├── src/                         # React 前端
│   ├── app/
│   ├── routes/
│   ├── components/
│   │   ├── ui/                  # shadcn 基础组件
│   │   └── shell/               # 应用外壳组件
│   ├── features/                # 垂直功能切片
│   ├── lib/
│   │   ├── ipc/                 # 生成 bindings 与包装层
│   │   ├── validation/
│   │   └── test/
│   └── stores/
├── src-tauri/
│   ├── capabilities/
│   ├── migrations/
│   ├── permissions/
│   ├── src/
│   │   ├── commands/            # 薄 IPC 适配器
│   │   ├── modules/             # 业务模块
│   │   ├── domain/              # 领域类型和规则
│   │   ├── infrastructure/      # DB、日志、密钥
│   │   ├── platform/windows/    # Windows 适配层
│   │   ├── tasks/               # TaskRegistry 与取消
│   │   ├── app.rs
│   │   ├── error.rs
│   │   └── lib.rs
│   ├── Cargo.toml
│   └── tauri.conf.json
├── package.json
├── .npmrc
├── .node-version
├── pnpm-lock.yaml
├── rust-toolchain.toml
└── vite.config.ts
```

首轮脚手架会替换当前根目录的普通 Rust `main.rs` 结构。Tauri 核心应放在 `src-tauri`，前端保留标准 Vite 布局。

## 8. 版本锁定与升级策略

版本必须可复现，但不在文档中伪造未来的补丁版本。初始化时记录实际验证版本：

- pnpm 是唯一允许的前端包管理器；安装、添加依赖、执行脚本和运行二进制均通过 `pnpm`/`pnpm exec`。
- 仓库只允许根目录一个 `pnpm-lock.yaml`；禁止 `package-lock.json`、`npm-shrinkwrap.json`、`yarn.lock`、`bun.lock`、`bun.lockb` 和嵌套锁文件。
- `node_modules/` 只能由当前锁定版本的 pnpm 生成，必须被 Git 忽略；禁止提交、复制、手工修改或复用其他包管理器产生的 `node_modules`。
- 提交 `pnpm-lock.yaml` 和 `Cargo.lock`，不得手工编辑锁文件。
- `package.json` 使用固定 `packageManager` 版本。
- `.node-version` 固定经验证的 Node LTS 补丁版本。
- `rust-toolchain.toml` 固定 Rust stable 具体版本及 `rustfmt`、`clippy`。
- `Cargo.toml` 设置与工具链策略一致的 `rust-version`。
- Tauri Rust crate、JavaScript API 和 CLI 保持兼容版本组。
- 前端安装使用 `pnpm install --frozen-lockfile`；Rust 使用 `cargo ... --locked`。
- 依赖升级单独提交，禁止混入功能改动。
- 重大升级先写 ADR，运行前端类型检查/生产编译、契约检查、后端测试、迁移和安装包构建。

每月可集中评估补丁/小版本；安全更新可走快速通道，但仍必须通过质量门禁。

## 9. 配置与环境

- 开发、测试、生产配置必须分层，禁止把环境密钥提交到仓库。
- 非敏感配置使用类型化配置对象；未知字段和非法值应产生明确错误。
- 开发期允许 Mock adapter，不允许通过放宽生产 Capability 来换取调试方便。
- 前端不得依赖 Node.js 运行时在最终安装包中存在。
- 平台差异通过 Rust trait/adapter 处理，禁止在 React 组件散落平台判断。

## 10. 质量门禁

合并前至少通过：

```text
前端依赖：pnpm install --frozen-lockfile
前端代码：pnpm lint → pnpm typecheck → pnpm build（零错误）
后端：fmt --check → clippy -D warnings → test --locked
契约：重新生成 bindings → git diff 必须为空
数据库：从空库迁移 → 从受支持旧版本升级
安全：Capability/CSP/敏感日志检查
```

前端实现还必须满足[AGENTS.md 的组件复用与截图核验要求](../AGENTS.md#组件复用与前端验收强制)。后端系统能力仍按其风险执行 Rust 测试、migration 检查和必要的 Windows 平台验证。

涉及终端、日志、扫描、下载或子进程的切片，额外测试：取消、超时、重复启动、窗口关闭、应用退出和异常子进程退出。

## 11. 交付顺序

每个阶段按垂直切片交付，不按“先写完全部后端，再写全部前端”推进：

1. 应用外壳、设计令牌、类型化 IPC、统一错误、日志与 pnpm 编译门禁。
2. 一个只读系统切片打通完整链路，例如端口/进程查询。
3. TaskRegistry、Channel、取消和退出流程，通过一个流式切片验证。
4. SQLite migration、设置/历史等持久化切片。
5. 危险操作确认、Capability/Scope 与按需提权设计。
6. 再扩展终端、SSH、网络、文件、智能剪贴板和工具箱。

## 12. 官方依据

- [Tauri Architecture](https://v2.tauri.app/concept/architecture/)
- [Tauri：Calling Rust from the Frontend](https://v2.tauri.app/develop/calling-rust/)
- [Tauri Security](https://v2.tauri.app/security/)
- [Tauri Capabilities](https://v2.tauri.app/security/capabilities/)
- [Tauri CSP](https://v2.tauri.app/security/csp/)
- [Tauri Sidecar](https://v2.tauri.app/develop/sidecar/)
- [React：Lifecycle of Reactive Effects](https://react.dev/learn/lifecycle-of-reactive-effects)
- [Tokio：Graceful Shutdown](https://tokio.rs/tokio/topics/shutdown)
- [Cargo：Rust version](https://doc.rust-lang.org/stable/cargo/reference/rust-version.html)
- [tauri-specta](https://github.com/specta-rs/tauri-specta)
