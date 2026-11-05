# AGENTS.md

> 本文件约束仓库内所有智能体；详细依据见 `docs/` 与根目录 `DESIGN.md`。用户当前指令优先。

## 项目定位

- Windows-first 的常驻桌面开发者工具箱，以当前计算机为作用域，不围绕仓库或工作区。
- 技术基线：Tauri 2、Rust/Tokio/windows-rs、React/TypeScript/Vite、pnpm、shadcn/Radix/Tailwind、SQLite/SQLx。
- 采用垂直切片交付；先做深 Windows，未经需求不得提前扩展其他平台或铺设空模块。

## 目录职责

- `src/`：React 前端；按 `app/routes/components/features/lib/stores/styles` 分层，功能只能通过公共出口依赖。
- `src-tauri/`：Tauri/Rust 后端；`commands` 只做 IPC，业务放 `modules/domain`，外部实现放 `infrastructure/platform/windows`。
- `src-tauri/migrations/`：只追加 SQLx migration；已发布 migration 禁止修改。
- `test/`：项目测试，覆盖成功、失败、越权和边界输入；模块内纯单元测试可与源码同置。
- `docs/`：技术规范事实来源；`DESIGN.md`：视觉、主题和组件令牌事实来源。

## 前端规范

- pnpm 是唯一包管理器；仅允许根目录 `pnpm-lock.yaml`，禁止 npm/npx/Yarn/Bun、其他锁文件及混合来源的 `node_modules`。
- `node_modules/` 仅由锁定版本 pnpm 生成，禁止提交、复制或手改；依赖变更必须有任务理由并提交匹配锁文件。
- 同一工作区的依赖安装、检查与构建必须全程使用同一操作系统环境、同一 Node/pnpm 可执行文件和同一 pnpm store；禁止在 Windows CMD 与 WSL 之间复用或交替修改 `node_modules/`。WSL 环境只可生成该环境下的前端验证产物；Windows 桌面发行产物必须将仓库置于 Windows 文件系统，并在 Windows CMD 中从锁文件安装后全程使用同一套 Windows Node/pnpm 构建。
- TypeScript 必须 strict，禁止无理由 `any`、`@ts-ignore` 和手写 Rust DTO；重型功能按需加载，长列表虚拟化。
- Zustand 只存跨页面 UI 状态，TanStack Query 管后端数据；终端正文、日志流不得进入全局 React state。
- UI 只使用 `DESIGN.md` 语义令牌并支持 Light/Dark/System；禁止硬编码主题色或混用间距、圆角、阴影体系。
- 每次进行样式设计、配色建议或 UI 样式修改前，必须先读取根目录 `DESIGN.md`，核对 `src/styles/tokens.css`、已有组件及目标页面的实际样式来源；不得凭记忆另拟配色。交付前必须检查 Light/Dark/System、hover、focus-visible、active、selected、disabled 及层叠覆盖，并明确未验证项。用户指定新样式时，同批更新 DESIGN.md、全局令牌和目标页面，禁止只改业务 CSS。
- 功能区内容页的“左侧列表／右侧内容”布局统一使用 `DESIGN.md` 第 3.4 节的 `--split-pane-*` 令牌；选中态优先于悬停态。外层导航、设置页及主操作、编辑、删除、菜单、弹窗保留各自语义规范。
- 实现任何前端组件前，必须先检索项目已有组件与下列组件库并优先复用；基础组件按 [shadcn/ui](https://ui.shadcn.com/docs/components) → [Kibo UI](https://www.kibo-ui.com/) → [Chánh Đại Components](https://chanhdai.com/components/elastic-slider) 的顺序评估，AI 场景同时优先检索 [AI SDK Elements](https://elements.ai-sdk.dev/components)。
- 设置页面的基础控件优先使用 [Element React](https://elemefe.github.io/element-react/#/zh-CN/quick-start)，此优先级高于设置场景中的 shadcn/ui；仅可使用与当前 React 版本兼容的 Element 组件，仍依赖 legacy context、`findDOMNode` 或旧式挂载 API 的组件必须保留现有兼容实现，并在代码中收敛为同一套设置页样式。
- 若现有组件与上述组件库均无合适实现，必须先向用户说明检索结果、复用受阻原因和拟手写方案，获得明确确认后方可手写组件；不得以临时占位、自建近似组件或复制改名绕过确认。
- 用户对具体样式的修改意见优先于组件库默认样式、项目既有样式和其他视觉约定；复用第三方组件时允许按用户意见覆盖其样式，但必须保留可访问性、交互语义和必要状态反馈。
- 设置页面不得直接沿用 Element 默认蓝色主题；必须在页面边界内使用 `DESIGN.md` 语义令牌覆盖，并完整适配 Light/Dark/System。设置页以黑、白、灰为主；新建、保存等主要操作、Switch 开启态和分页当前页统一使用 `--settings-primary` 蓝色背景与 `--settings-primary-foreground` 白色前景，其他操作保持中性色，弹窗底部操作按钮遵循全局弹窗语义按钮规则。
- 设置页左侧功能区固定使用 `--sidebar-width` 与外部垂直功能区等宽，不提供折叠态；菜单采用扁平分组结构，浅色模式悬停背景必须通过设置页语义令牌映射为 `#eceaed`，深色模式使用对应的中性深灰令牌。
- “状态栏”默认指 `AppShell` 底部的全局 `bottom-status-bar`；页面状态与页面级快捷控件应分别进入其左、右插槽，不得在功能页面内部重复创建底部状态栏。全局状态栏右侧禁止显示功能页面名称或路由名，必须改为当前功能可操作、可判断的实时状态（如编辑器行列、编码、换行符、选择范围或视图快捷控件）；没有有效状态时保持为空，不得用占位文本撑开布局。
- 滚动条禁止使用浏览器/操作系统默认原生外观；允许项目自定义样式或前端框架自带滚动条。轨道和横纵交汇角必须与区域背景一致，所有方向均不得出现箭头或空白按钮槽；滚动条滑块可见边缘与列表项可见边界（含悬停/选中背景）保持2px净距，复用 DESIGN.md 第 7.0 节共享令牌与交互状态，按组件边界逐步接入，云文档优先。
- 组件样式必须限定在组件边界内，检查全局选择器、继承、层叠顺序和 specificity，避免与全局样式冲突或被其意外覆盖；新增或修改组件必须逐项适配 Light/Dark/System 以及 hover、focus-visible、active、disabled 等状态。
- 图标优先从 [Lucide](https://lucide.dev/icons/) 和 [IconPark](https://iconpark.oceanengine.com/official) 选择，SVG 应尽可能简洁、直观并保持统一的尺寸、线宽和视觉重量；无合适图标时再提出自绘方案并遵守手写组件确认规则。
- 主要或较大操作的按钮（删除操作除外）使用蓝色背景与白色图标、文字；颜色必须收敛为组件语义令牌，不得在业务组件中重复散落定义。
- 页面与菜单中的删除按钮统一使用 `#fae8ea` 背景和红色图标、文字；所有编辑按钮统一使用 `#e0f6ff` 背景和蓝色图标、文字。删除、编辑规则优先于一般主操作按钮规则，并需保证深浅模式下的对比度及完整交互状态。
- 所有页面的弹窗底部操作按钮统一使用 `height: 32px`、`line-height: 22px`、`padding: 4px 11px`、`font-size: 14px`、`border-radius: 6px`、`min-width: 80px`。确认、保存、替换和粘贴等确认语义使用 `--primary` 蓝色背景、白色文字和透明边框；取消、关闭等取消语义使用透明背景，浅色模式使用黑色文字与 `#d0d7de` 边框，深色模式使用白色文字与 `#505050` 边框；删除、放弃未保存更改等破坏性语义使用 `#e7594a` 背景、白色文字和透明边框。该规则必须通过统一的弹窗内容与底部操作区结构生效，不得按功能页面建立专用规则，也不得改变 ContextMenu、DropdownMenu 等右键或下拉菜单的按钮、菜单项及其状态样式。
- 用户主动触发表单保存成功后（包括同一保存动作执行的新建或更新），统一调用已有 Sonner 封装的保存成功 Toast：仅显示成功图标与单行简短文本，无关闭按钮并短暂展示；后台自动保存不得反复弹出 Toast，其他反馈继续按其原有语义处理。
- 所有 Toast 全局固定在顶部居中展示，Toast 顶边固定在窗口高度的 15% 位置（`top: 15vh`），不得由业务调用单独覆盖；所有 Toast 统一使用紧凑的图标加文本样式。浅色主题使用白色表面，深色主题映射对应的深色 `--popover`；标题使用主文本色、说明使用 `--muted-foreground`。成功图标固定使用绿色 `--success`，信息、警告和错误分别使用各自的图标语义色，语义色默认不作用于背景和正文。只有影响数据保存或核心功能可用性的严重警告、错误，才复用统一严重级别样式增加 3px 左侧语义色边框。
- AI 文本对话的消息已发出或重新生成开始后，除用户主动取消外，生成失败必须显示全局 Toast，不得再在输入面板上方重复显示内嵌失败警告，并按稳定错误码提供具体失败标题。可重试失败使用警告语义；不可重试或未知的严重失败使用错误语义和统一的 3px 严重侧边条；后端脱敏消息只作为说明文字。
- 禁止在同一可见界面或组件配色中同时使用 `#f6f8fa` 背景与 `#ddf4ff`。
- Effect、Listener、Timer、xterm/CodeMirror 实例必须有对称 cleanup；组件不得直接调用裸 `invoke()`。

## IPC 与后端规范

- Rust DTO 是契约源，使用 Serde + Specta/tauri-specta 生成 TypeScript；契约、调用方和现有 Mock 同批更新。
- 一次请求/响应用类型化 Command；终端、日志、AI、扫描等有序高频流用有界 Channel；Event 仅用于低频通知。
- Command 保持薄；Rust 重新校验全部 WebView 输入，统一返回稳定错误码、`requestId` 和脱敏消息。
- 长任务纳入 TaskRegistry，明确所有者、状态机、CancellationToken、超时、幂等、背压和退出清理。
- 禁止 async worker 直接执行阻塞 Win32/文件/CPU 工作；使用受限 `spawn_blocking`、Semaphore 或专用线程池。
- SQLite 只由 Repository 访问，短事务、WAL、foreign keys、busy timeout；禁止前端任意 SQL。

## 资源与性能硬规则

- 构建产物仅允许存入 D 盘或 WSL：Windows Cargo 使用 `D:\DeveloperToolbox\cargo-target`，验证副本、日志、fixture、临时文件与发行文件均放在 `D:\DeveloperToolbox`；禁止回退到 C 盘 LocalAppData、Temp 或桌面。Windows 入口统一加载 `scripts/windows/build-environment.ps1`（CMD 使用同名 `.cmd`），Windows Cargo 默认关闭增量缓存；WSL 沿用自身工具链与依赖。不得清理源码、未提交改动或应用业务数据来腾挪空间。

- 所有后续功能新增、扩展、修复及公共依赖/初始化变更都必须保持已验收的交互性能：原生进程启动至首页可见不超过 1000ms，功能页从用户点击至必要初始数据完成、内容真实可见且可操作不超过 500ms；首次进入和启动后立即进入均适用。构建准备时间单列，不得隐藏原生初始化、占位、骨架退出动画或数据等待来满足数字。
- 页面性能专项检查仅在用户授权代码提交、进入提交准备阶段时执行；功能开发、样式调整、普通修复、只读检查和非提交阶段交付不主动运行启动／页面耗时测量、性能基线对照或三轮性能回归，也不因尚未执行这些检查阻断非提交阶段工作。纯文档或规则修改不触发页面性能检查。既有耗时埋点、性能预算和资源上限保留；类型检查、构建、功能测试、界面状态验证及本任务进程清理照常执行。
- 功能开发前必须读取 `docs/03-backend-standards.md` 第 16.1、16.2 节及 `docs/启动加载与退出保护修复验证.md` 的已验收基线；准备代码提交时，在同一 Windows 环境、同一负载下对照至少 3 轮，覆盖首页、全部既有功能入口、新增入口及受影响的立即进入场景，报告中位数、最差值与所有失败样本。性能不得出现排除测量噪声后可重复的回退，即使仍在绝对预算内也须定位解决。
- 新增入口必须同步补齐前后端耗时埋点、合法路由与测量脚本覆盖；首次数据读取、命令式异步初始化和加载动画均须纳入真实可见检查。重型编辑器、扫描、外部模型等长任务不得阻塞页面进入，必须在 500ms 内显示可操作页面和真实任务状态，结果耗时另测，不得伪装数据就绪。
- 性能回归属于代码提交阻断项：提交前检查中任一测量超标、超时、查询失败或资源未释放，都必须修复并重跑完整受影响场景，不得删除失败样本、仅报平均值、提高阈值、关闭埋点或扩大资源预算绕过。非提交阶段按规则未执行性能专项检查时，如实标记留待提交前验收，不得宣称达标；提交阶段受环境限制无法验收、放宽标准或豁免验收，必须由用户针对该例外明确授权，普通功能/提交授权不构成豁免。
- 在满足已测交互延迟和吞吐目标的前提下，CPU、内存、线程、进程、句柄、队列、缓存与后台任务必须有显式预算和硬上限；禁止以无间隔轮询、重复拉起进程、无限队列或无界缓存换取表面性能。
- 每个资源必须只有一个生命周期所有者，并登记创建条件、防重复业务键、正常完成、取消、超时、消费者断开、窗口关闭、应用退出和失败回滚路径；“已发送取消/关闭请求”不等于“已释放”。
- 终端窗格与后端会话是一对一关系；单会话拥有 Shell/进程树、ConPTY、conhost、管道、Job Object、读写句柄、线程、Task 和 Channel。关闭接口必须幂等，并在返回成功前等待这些资源进入终态；同一 `paneId` 重挂载必须通过有界释放屏障串行化，禁止直接重复启动或循环重试。
- 主窗口关闭请求和应用退出都必须先停止接收新任务，再批量请求正常退出，经过统一 grace period 后强制终止并有界等待；不得遗留应用创建的孤儿进程或后台任务。
- 终端初始预算为最多 8 个活动会话、每会话 2 条阻塞 I/O/等待线程、全应用 1 条终端事件转发线程、64 项有界事件队列和最多 2 个并发阻塞生命周期操作；其他文件/Win32 阻塞操作全应用最多并发 4 个；修改预算必须附 Windows 实机基线、负载、峰值和回收结果。
- PowerShell 终端集成必须同时兼容 Windows PowerShell 5.1 与 PowerShell 7；控制序列必须写入真实 ESC/BEL 字节，启动注入命令不得进入用户可见输出或命令块，并以两种 Shell 的首次提示符、首条命令和退出码回归测试为门禁。
- “性能最佳/已优化/无泄漏”只能由同一环境、同一负载、可重复命令得到的前后对照证明；编译成功、主观体验和代码审阅只能证明实现完整性，不能替代性能验收。验收方法与记录项以 `docs/03-backend-standards.md` 为准。

## 配置与安全

- 非敏感配置类数据允许存入应用配置文件或 SQLite；必须类型化、版本化、校验未知/非法字段，并采用原子写入与可恢复策略。
- 密码、Token、AI Key、私钥口令存 Credential Manager/DPAPI，不进配置文件、前端状态、普通 SQLite、日志或提交。
- WebView 是低信任边界；Capabilities、Permissions、Scopes、CSP 按窗口和功能最小化，默认不开放远程 Tauri API。
- 禁止任意 Shell、任意路径、任意 SQL 和宽泛 shell/fs 权限；路径需校验 Scope、重解析点、UNC 与越界访问。
- 主程序不得常驻管理员权限；高权限动作使用短生命周期白名单 Helper，并提供预检、确认、备份/恢复和审计。

## 代码风格

- Rust 使用固定 stable、rustfmt、Clippy；生产路径禁止用 `unwrap/expect/panic` 处理可预期错误，`unsafe` 需最小封装和 Safety 说明。
- TS/React 使用语义命名、可辨识联合和穷尽检查；组件单一职责，不建万能 Store、Service、组件或无边界 `utils`。
- 注释解释原因与约束；不修改无关格式、不顺手清理旧代码。

## 本地开发与 Git

- 每次修改前运行 `git status --short --branch` 和 `git branch --show-current`，确认分支、上游、工作区与任务范围。
- `develop` 是唯一默认开发分支；不在该分支时先说明并获授权切换，再执行 `git pull --ff-only origin develop`（存在远端时）。
- 切换/拉取后再次检查；未提交或未跟踪内容必须先明确归属，禁止覆盖、混入、强制切换或丢弃。
- 日常单一职责修改、开发和测试直接在 `develop` 完成，不创建功能分支；修改本文件也默认直接在 `develop`。
- 只有用户当前任务明确要求才创建 `<type>/<简短主题>`，允许 `feature/bugfix/chore`，默认基线为最新 `develop`；名称小写英文加连字符。
- `hotfix/*` 仅在用户明确要求时基于最新 `master`，首个 PR 指向 `master`，合并后必须同步 `develop`；短期分支只处理一种职责并在授权后清理。
- 禁止含义不明的 `feature1/test/temp`，禁止 Git worktree 或额外工作目录绕过分支门禁。
- 提交格式：`<type>(<scope>): <中文简短说明>`；type 常用 `feat/fix/chore/docs/test/refactor`，一条提交只含一个可审查目的。
- 只暂存本任务确认文件，禁止 `git add .`；推送前复查差异与远端状态，获提交/推送授权后才可 `git push origin develop`。
- 提交、推送、建/合并 PR、删除远程分支、数据库迁移和生产操作均需授权；“完整开发闭环”仅授权提交、推送、PR、检查后合并和分支清理。
- 未经明确授权禁止 reset、stash、clean、restore、切换分支、强推或删除文件；完成后确认本地 `develop` 与 `origin/develop` 同步。

## 测试与交付

- 用户唯一接受的手动启动入口是 `C:\Users\Administrator\Desktop\DeveloperToolbox-Dev.cmd`；需要用户参与启动或界面复核时，只能请用户双击该文件并描述需检查的界面操作。
- 禁止要求用户在 Windows、WSL 或其他终端中手动输入或执行 pnpm、Cargo、Git、脚本及任何诊断命令；命令执行、测试、构建和日志诊断均由智能体自行完成。受环境限制无法执行时只报告未验证项，不得把命令转交给用户。除非用户在当前任务中明确改口，本条优先于其他“展示用户手动命令”要求。
- 安装、构建和前端检查前确认在 Windows CMD 使用项目唯一 pnpm；前端默认运行语法/类型检查，可按风险补充 Lint、单测和构建，不以浏览器自动化为默认门禁。
- 后端按风险运行 fmt、Clippy、Cargo test、migration 和 Windows 平台验证；不得把构建通过等同视觉验收。
- 验证结束必须关闭本任务启动的服务、端口、后台进程、浏览器和持续终端，并检查 PID/端口已释放；不得擅停原有共享服务。
- 测试环境真实接口/数据库可用环境变量连接且必须与生产隔离；凭据不得出现在代码、日志或提交。
- 禁止调用真实支付、生产接口/数据库或外部 AI，除非用户明确授权并提供隔离环境。
- 每次交付说明改动范围、执行命令、通过/失败数量、未验证项、保留进程和已知风险。
