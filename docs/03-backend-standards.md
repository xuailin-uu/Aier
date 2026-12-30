# 后端技术规范

> 技术基线：Rust + Tauri 2 + Tokio  
> 适用范围：`src-tauri/`、提权 Helper 与后续 Rust sidecar  
> 目标平台：Windows-first  
> 最后更新：2026-11-03

## 1. 规范用语

- **必须/禁止**：合并前必须满足；例外需要 ADR 或明确批准。
- **应该/不应该**：默认遵循；偏离必须记录依据。
- **可以**：按具体模块选择。

本文规定 Rust 后端的模块边界、IPC、任务、数据库、Windows 集成、安全和测试要求。跨端交付规则见 [Rust + React + Tauri 最佳实践规范](./04-rust-react-tauri-best-practices.md)。

## 2. 后端职责

Rust 后端负责：

- 系统、进程、端口、终端、SSH、网络、文件和 Windows API 操作。
- 验证来自 WebView、文件、网络和子进程的所有输入。
- 业务规则、权限判断、危险操作保护和审计上下文。
- SQLite、migration、Repository 和事务。
- Credential Manager/DPAPI 密钥访问。
- 长任务、子进程、Channel、取消、超时、退出和资源回收。
- 结构化错误、日志、诊断与可测试的平台抽象。

Tauri Command 只是 IPC 适配器，不是业务层。

## 3. 推荐目录与依赖方向

```text
src-tauri/src/
├── commands/                    # DTO 转换、调用 application service
├── modules/
│   └── <feature>/
│       ├── application.rs       # 用例编排
│       ├── domain.rs            # 规则和值对象
│       ├── dto.rs               # IPC DTO（如不集中放置）
│       ├── repository.rs        # trait
│       └── service.rs
├── domain/                      # 真正跨模块的稳定领域类型
├── infrastructure/
│   ├── db/
│   ├── logging/
│   ├── secrets/
│   └── config/
├── platform/
│   └── windows/
├── tasks/
│   ├── registry.rs
│   ├── lifecycle.rs
│   └── progress.rs
├── error.rs
├── app.rs
├── lib.rs
└── main.rs                      # 只调用库入口
```

依赖只能朝内：

```text
commands → application → domain/ports
infrastructure/platform → domain ports 的实现
domain 不依赖 Tauri、SQLx、windows-rs 或具体 UI DTO
```

规则：

- `commands` 禁止直接写 SQL 或直接堆放 Win32 调用。
- 模块之间通过明确 service/port 交互，不直接访问对方数据库表实现。
- `platform/windows` 封装 Win32 细节并转换为项目领域错误。
- 公共抽象必须来自真实复用，不预先建立巨型 `common` crate。
- `main.rs` 不包含业务逻辑，核心初始化放在可测试的 `lib.rs/app.rs`。

## 4. Rust 代码规范

### 4.1 基线

- 使用固定的 stable 工具链、`rustfmt` 和 Clippy。
- `Cargo.toml` 声明 `rust-version`，`Cargo.lock` 必须提交。
- CI 使用 `cargo ... --locked`。
- 新代码不得引入 Clippy warning；禁止大范围 `#[allow]`。
- 生产路径禁止 `unwrap()`、`expect()` 和无说明 `panic!()`；仅对编译期/启动期绝对不变量谨慎使用。
- `unsafe` 默认禁止；确需使用时封装为最小模块，写出 Safety invariant 并提供针对性测试。
- 对外类型和公开业务函数应有说明其约束的文档注释。

### 4.2 类型设计

- PID、端口、Task ID、Session ID、路径 Scope 等使用 Newtype 或语义类型。
- 非法状态尽量不可表示；用 Enum 表达生命周期，不用多个互相矛盾的布尔值。
- DTO、领域模型、数据库模型和 Windows 原始类型分离。
- 路径使用 `Path`/`PathBuf`，只在 IPC 边界转换字符串。
- 时间、大小和持续时间必须携带单位语义。
- 敏感值使用包装类型，并确保 `Debug`/`Display` 不输出明文。

示例：

```rust
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
#[serde(transparent)]
pub struct TaskId(uuid::Uuid);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TaskState {
    Starting,
    Running,
    Cancelling,
    Completed,
    Failed,
    Cancelled,
}
```

## 5. 类型化 IPC 契约

### 5.1 单一事实来源

- Rust Request/Response/Event/Error DTO 是 IPC 契约事实来源。
- 使用 Serde + Specta/tauri-specta v2 生成 TypeScript bindings。
- 生成文件必须提交或在构建中可确定地产生；CI 验证无漂移。
- 禁止 Rust 和 TypeScript 各自维护一份同义 DTO。
- 契约变更必须与调用方、Mock、测试在同一垂直切片中提交。

### 5.2 Command 设计

一个 Command 只代表一个业务动作：

```rust
#[tauri::command]
#[specta::specta]
pub async fn list_processes(
    state: tauri::State<'_, AppState>,
    request: ListProcessesRequest,
) -> Result<ListProcessesResponse, AppErrorDto> {
    state.processes.list(request).await.map_err(Into::into)
}
```

必须：

- 输入 DTO 有长度、范围、枚举和业务约束校验。
- 输出 DTO 只暴露 UI 所需数据。
- Command 保持薄，委托 Application Service。
- 写操作记录 request ID、目标摘要和结果，不记录敏感值。
- 危险操作具备明确的确认令牌/预检结果或等价保护。

禁止：

```rust
execute_shell(command: String)
read_any_file(path: String)
execute_sql(sql: String)
set_registry(path: String, name: String, value: String)
```

应改为固定语义命令、结构化参数和服务端白名单，例如 `terminate_process`、`read_selected_log`、`update_user_environment_variable`。

### 5.3 统一错误

内部错误保留错误链，对 IPC 只暴露稳定、安全的结构：

```rust
#[derive(Debug, Clone, serde::Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct AppErrorDto {
    pub code: String,
    pub message: String,
    pub retryable: bool,
    pub request_id: String,
    pub field: Option<String>,
}
```

规则：

- `code` 稳定、可枚举，如 `process.not_found`、`permission.denied`。
- `message` 面向用户但不作为程序分支依据。
- 内部错误链写入 tracing，并通过 request ID 关联。
- 错误不得包含密钥、完整环境变量、密码、Authorization Header 或不必要的绝对路径。
- `retryable` 由后端按操作语义给出；危险写操作通常为 `false`。
- 禁止返回 `format!("{err:?}")` 给前端。

## 6. IPC 机制与背压

| 数据形态 | 使用方式 |
|---|---|
| 一次请求/响应 | Command |
| 有序、持续、高吞吐数据 | Tauri Channel |
| 低频窗口/应用通知 | 定向 Event |

流式任务必须：

- 使用有界 `tokio::sync::mpsc` 或等价有界队列。
- 定义队列满时的策略：等待、合并、丢弃可替代进度，或终止并报错。
- 对不可丢数据（终端正文、文件内容）实施背压，不得静默丢弃。
- 对可合并数据（进度百分比、资源采样）只保留最新值。
- 按合理字节数/时间窗批量发送，禁止每字节一次 Channel send。
- Channel 断开视为消费者离开，触发取消或进入明确的无消费者策略。
- 不使用全局 Event 广播终端/日志主数据流。

## 7. 任务与资源生命周期

### 7.1 TaskRegistry

所有跨 Command 生命周期的任务必须注册：

```text
TaskId
├── owner（窗口/功能/会话）
├── task_type
├── state
├── started_at / updated_at
├── CancellationToken
├── JoinHandle / TaskTracker 归属
├── resource handles
└── progress / last_error
```

必须提供统一能力：启动、查询、取消、等待终止、清理完成记录。

### 7.2 取消

- 使用 `CancellationToken` 传播取消。
- 长循环在每个有界工作单元检查取消。
- I/O 使用 `tokio::select!` 同时等待取消与操作完成。
- 取消是状态转换，不等同于直接丢弃 Handle。
- 子进程先请求正常退出，超过 grace period 后才强制终止。
- 前端取消必须调用后端，不得只关闭 Dialog。
- 取消接口本身应幂等：任务已结束时返回当前终态。

### 7.3 超时

- 所有外部网络连接、DNS、SSH 握手、Helper 调用和等待子进程退出都必须有超时。
- 超时值集中配置并按操作类型命名，禁止散落 magic number。
- 超时后继续执行是否安全必须明确；必要时触发取消和资源回收。
- 用户可配置的超时必须设合理上下界。

### 7.4 资源清理与退出

资源所有者必须明确并实现 Drop/显式 shutdown：

- PTY 与子进程
- SSH 会话和隧道
- 文件 watcher 与日志 Tail
- TCP listener、临时 HTTP 服务
- Tauri listener/channel
- 数据库连接池
- 全局快捷键与托盘资源

应用退出流程：

```text
停止接受新任务
→ 广播 CancellationToken
→ 请求子进程/服务正常退出
→ TaskTracker 等待（有总超时）
→ flush 日志与数据库
→ 超时资源强制回收并记录
→ 退出
```

禁止在 `Drop` 中执行不可控的长阻塞等待。

### 7.5 资源预算与 Windows 终端验收

资源预算是硬边界，不是建议值。新增或修改长生命周期能力必须在代码常量、测试和文档中保持一致；达到上限时返回稳定错误，不能静默扩容。

首版本地终端预算：

| 资源 | 硬上限/策略 | 唯一所有者 |
|---|---|---|
| 活动终端会话 | 全应用 8 个；同一 `paneId` 只能有 1 个 | `TerminalService` registry |
| Shell/ConPTY/conhost/进程树 | 每会话各 1 组，Shell 进程树进入 Kill-on-close Job | `TerminalSession` |
| 阻塞线程 | 每会话 1 条 PTY reader + 1 条 child waiter | `TerminalSession` workers |
| 事件转发线程 | 全应用 1 条，不按会话创建 | `TerminalService` dispatcher |
| 生命周期阻塞操作 | 最多并发 2 个 | lifecycle semaphore |
| 文件/Win32 阻塞操作 | 全应用通用名额最多 4 个。仅 Agent 本机文件读取、解码与内容匹配可另用全局共享的 4 个只读名额，合计最多 8 个。关闭通用入口时同时拒绝新的只读任务和唤醒等待者 | AppState blocking semaphore 与 [FileWorkers](../src-tauri/src/modules/ai/sandbox/file_workers.rs)，见 [Windows 负载、峰值及回收记录](measurements/agent-efficiency-2026-12-15/执行效率对比.html) |
| 文件浏览目录快照 | 单次最多 50,000 个直接子项；超限返回 `file.directory_entry_limit`，禁止递归汇总 | `FileBrowserService` |
| 文件夹大小统计 | 用户按需触发；单次最多扫描 100,000 项、最长 5s，不跟随重解析点；Scope 变化或终端关闭时取消 | `FileBrowserService` scope cancellation |
| 文件路径句柄 | 全应用最多 65,536 个；同 Scope 同路径复用句柄，达到上限返回 `file.entry_handle_limit` | `FileBrowserService` entry registry |
| 文件目录 Scope | 每个终端会话最多 1 个；初始位置为 Shell 工作目录，浏览边界为对应本地卷根或 WSL 分发根；列表响应显式返回可进入的父目录，会话关闭时释放 Scope、句柄和内存恢复记录 | `FileBrowserService` scope lifecycle |
| 终端事件队列 | 全应用 64 项；满载时背压生产者 | dispatcher sync channel |
| PTY 读取批次 | 4KiB；避免大消息进入 Tauri fetch 暂存队列 | reader worker |
| 终端解析确认 | 每会话未确认 UTF-16 单元大于 100,000 时暂停读取，确认后小于 5,000 时恢复；前端按 5,000 的倍数且单次最多 100,000、最多一个在途 IPC 确认 | xterm parsed callback / output flow control |
| 命令捕获缓冲 | 每会话 32KiB；超限后不记录该命令并在执行边界清空 | `TerminalSession` |
| 正常退出宽限 | 250ms，之后终止 Job/Child 并关闭 PTY | `TerminalSession` |
| 工作线程回收 | 强制终止后总计最多等待 2s，超时报稳定错误并记录 | close/shutdown coordinator |
| 同窗格重挂载 | 前端释放屏障与后端 registry notification 双重串行化，最多等待 3s；失联 Channel 只探测一次，不得并行创建第二组 PTY 或循环重试 | pane lifecycle coordinator |
| 应用退出总时限 | 进入真正退出流程起 3s，终端清理后以剩余时间关闭数据库池。最小化、托盘隐藏和已确认的预期休眠销毁不启动退出计时 | `AppState` |
| 进程与连接缓存 | 最多 16,384 个进程、4,096 个展示行、8 个 WSL 发行版和 512 个 Docker 容器；命令行截断至 8KiB；Windows 应用图标按程序路径去重，最多缓存 128 个 32×32 图标（序列化上限约 0.7MiB）和 512 个程序描述。仅保留相邻两次采样所需的计数器，单进程最多展示 32 条 TCP 连接地址，单个 GPU 查询的采样缓冲上限为 4MiB，退出时释放 | `PortProcessService` cache |
| 进程与连接采集 | Windows 最短间隔 2s，WSL/Docker 最短间隔 10s；外部采集最多并发 2 个，单命令 2s、单来源 5s；WSL/Docker 输出分别限制为 2MiB/1MiB | `PortProcessService` refresh coordinator |
| 本地 HTTP/HTTPS 探测 | 所有 TCP 监听进入探测；队列最多 64 项、并发 4、单协议请求 800ms、单端点双协议总时限 2s；成功结果保留 5s、失败结果保留 30s、缓存最多 4,096 项（与展示行上限一致）；同一端点只允许一个在途探测 | `PortProcessService` probe registry |
| AI 回复链接预览 | 主视图与分屏各一次悬停，共 2 个在途任务，不排队。为控制短时浮层的带宽和解码内存，网页头部限 512KiB / 6s，封面和图标并行各限 4s，分别限 2MiB / 8×1024² 像素和 128KiB / 1024² 像素。仅缓存于前端内存，60s 后过期，新请求保留最近 4 条闲置记录。超限、取消或失败时仍可查看已有信息并打开原链接 | `LinkPreviews` / `TaskRegistry` / TanStack Query |

悬停预览使用一次性类型化 IPC。宿主只向目标网页、重定向站点及其声明的图片来源请求公开内容，不发送 Cookie、对话或模型凭据，不执行页面脚本。每跳校验并固定解析地址，拒绝本机与内网地址。兼容本机代理 DNS 时，仅已知公共后缀的 HTTPS 域名可使用解析所得的 198.18.0.0/15 映射，保留 TLS 证书验证，禁止直接输入该网段。查询失去订阅时按请求 ID 取消，应用退出时停止接收任务并等待清理。

主窗口 `CloseRequested` 先走关闭保护，区分关闭到托盘、取消关闭与明确退出。最小化、隐藏以及宿主已确认的同一代主窗休眠 `Destroyed` 只回收相应视图资源，必须保留获准运行的任务、会话及调度器。预期休眠引发的无退出码 `ExitRequested` 按现有逻辑阻止自动退出。过期窗口事件不得影响新窗口。参见 [宿主事件分支](../src-tauri/src/lib.rs#L1024)。

进入真正退出、更新退出或当前主窗口意外销毁的退出兜底时，幂等执行同一 shutdown。停止接收新会话，等待正在启动的会话完成或回滚，统一发送正常退出，强制终止剩余进程树，关闭 PTY、管道和 Job 句柄，等待 reader、waiter、dispatcher，最后退出。

PowerShell 的 Shell Integration 必须覆盖 Windows PowerShell 5.1 和 PowerShell 7。OSC 标记使用真实 `ESC`（`0x1b`）起始并以 `BEL`（`0x07`）或 `ESC \\` 结束，不得依赖 5.1 不支持的 `` `e `` 转义。首次提示符必须过滤应用启动注入命令，终端正文中不得出现注入脚本、Base64 载荷或 `]633;` 明文；自动测试至少校验控制字节和启动过滤逻辑，Windows 实机验收两种 Shell 的首次提示符、首条命令、退出码与关闭回收。

Windows 实机性能与泄漏验收必须保存原始 CSV/JSON 和以下上下文：Git commit、Debug/Release、Windows build、CPU 型号/逻辑核数、内存、Shell 类型、会话数、命令负载、采样间隔和持续时间。至少重复 3 次并报告中位数与最差值，包含：

1. 冷启动基线；依次创建 1、4、8 个终端后的进程、线程、句柄、Private Working Set 和 CPU。
2. 8 个空闲会话持续 5 分钟；不得持续忙循环，整个应用进程树平均 CPU 初始门槛为不超过整机 5%。
3. 单会话持续输出不少于 100MiB；记录吞吐、UI 输入反馈、队列背压、峰值内存和事件连续性，内存必须形成平台而非随输出线性增长。
4. 连续 30 次创建/关闭；每次关闭后 3 秒内 Shell、ConPTY/conhost、子进程和两条会话线程回到创建前基线，最终句柄/Private Working Set 不得呈单调增长。
5. 主窗口明确选择退出和调用应用退出各 3 次。每次从进入退出流程起 3 秒后，应用创建的 Shell、conhost、子进程和任务数量必须为 0。另验关闭到托盘、预期休眠、快速重开和意外销毁。前两种情况保留允许的后台工作，恢复后不得重复创建会话，意外销毁沿用退出兜底。
6. 保持进程与连接页面可见并以 2 秒间隔刷新至少 30 分钟，重复 3 次；同时覆盖 Windows、WSL、Docker 来源可用与缺失场景，记录 CPU、内存、线程、句柄、GDI 对象、快照序列化大小、外部采集子进程和探测队列峰值。关闭页面与应用后确认采集进程、探测任务、图标缓存和句柄回到基线。

在 Windows PowerShell 中使用仓库脚本采样应用进程树；测试者在采样窗口内按对应场景创建、运行或关闭终端，并保留脚本生成的 CSV 与 summary JSON：

```powershell
$rootProcessId = (Get-Process tools-desktop | Sort-Object StartTime -Descending | Select-Object -First 1).Id
powershell -NoProfile -ExecutionPolicy Bypass -File .\scripts\windows\measure-terminal-resources.ps1 -RootProcessId $rootProcessId -DurationSeconds 300 -IntervalMilliseconds 500 -ExpectedSessionUpperBound 8
```

只有上述数据全部通过，才可使用“性能最佳”“已优化”或“无资源泄漏”等结论；未执行 Windows 实机协议时必须明确标注为“实现与静态检查通过，性能待实机验证”。

## 8. 幂等与并发

- `cancel_task`、`stop_service`、`close_session` 等停止动作必须幂等。
- 可能被双击或重试的写操作使用 request/mutation ID，或通过领域唯一约束实现幂等。
- 创建临时服务、终端和隧道前检查重复业务键与端口占用。
- 禁止跨 `.await` 持有 `std::sync::MutexGuard`、数据库事务或全局写锁。
- 异步共享状态优先缩短锁区；可用消息传递时不共享可变状态。
- 不因方便把整个 `AppState` 放入一个大 Mutex。
- 明确并发上限：文件哈希、网络探测、进程采样、`spawn_blocking` 均应由 Semaphore 或工作池限制。

## 9. 阻塞操作隔离

不得在 Tokio async worker 上直接运行：

- 阻塞 Win32 API 或 COM 调用。
- 大文件同步哈希、压缩、解压。
- CPU 密集解析、图片处理。
- 同步数据库/第三方库调用。

策略：

- 短异步 I/O 使用 Tokio API。
- 有界阻塞任务使用 `spawn_blocking`，并通过 Semaphore 限制并发。
- 持续 CPU 工作使用专用线程池；不能假设 abort 能停止已开始的 `spawn_blocking`。
- 每个阻塞工作单元要足够小，使其能在单元之间检查取消。
- 记录队列等待时间和执行时间，发现线程池饱和。

## 10. 数据库规范

### 10.1 所有权

- 仅 Rust Repository 访问 SQLx，前端不得执行 SQL。
- 每个模块通过 Repository trait 使用数据，不暴露连接池给 Command。
- SQL 使用 SQLx 查询宏或显式映射；禁止动态拼接用户输入。
- 可筛选字段、排序字段使用枚举白名单映射。

### 10.2 连接与事务

- SQLite 使用受控的小连接池，依据 WAL 和实际负载设置，不盲目增大。
- 启用 WAL、foreign keys、busy timeout。
- 写事务短小；禁止事务中等待网络、用户输入或长文件操作。
- 对 `SQLITE_BUSY` 做有限、可观测的策略，不无限重试。
- 批量写入使用事务和批处理。
- 数据库文件位于 Tauri app data 目录，不依赖当前工作目录。

### 10.3 Migration

- 只追加 migration；已经发布的 migration 禁止修改内容。
- migration 文件带单调版本和清晰名称。
- 迁移前评估备份与失败恢复，破坏性变更采用 expand/migrate/contract。
- CI 必测空库创建和支持版本升级。
- 启动迁移失败时阻止相关写操作，并提供安全诊断，不带病运行。
- FTS 索引可重建；主业务数据不可依赖 FTS 表作为唯一副本。

## 11. Windows-first 平台规范

- Windows 深度能力放在 `platform/windows`，通过 trait 暴露给 Application Service。
- 首版优先支持明确的 Windows 版本/架构矩阵，并在 CI 或实机中验证。
- Windows 路径比较考虑大小写、前缀、UNC、长路径、重解析点和规范化差异。
- 注册表区分用户/系统 Hive 与 32/64 位视图。
- 服务、进程和端口操作必须保留原始系统错误码用于内部诊断。
- COM 初始化和线程模型由适配器显式管理。
- 字符串边界正确处理 UTF-16，不用有损转换做授权判断。
- 未来跨平台通过新增 adapter 实现，不在 Windows 代码中强行抽象最小公分母。

## 12. 文件与路径安全

任何来自前端、剪贴板、拖放、配置或网络的路径均不可信。

必须：

- 明确操作允许的逻辑 Scope，而非只判断字符串前缀。
- 规范化并检查父目录、符号链接/重解析点、UNC 与设备路径。
- 将选择路径和使用路径尽量绑定在同一受控流程，降低 TOCTOU 风险。
- 创建文件使用安全的存在策略，禁止意外覆盖。
- 临时文件放入应用专用临时目录，权限受限，退出/过期时清理。
- 解压时拒绝 Zip Slip、绝对路径和越界条目。
- 删除优先可恢复；不可恢复操作必须预检和确认。

禁止把 `canonicalize().starts_with(root)` 当作所有 Windows 场景的唯一安全策略，需结合具体操作和重解析点策略。

## 13. 系统命令、子进程与 SSH

- 优先调用明确 executable 和结构化 args，不通过 Shell 拼接字符串。
- executable 来源必须可信：系统路径、固定 sidecar 或用户明确选择的文件。
- 不依赖当前 PATH 解析高权限 Helper。
- 参数逐项传递，不把整条命令交给 `cmd /C` 或 PowerShell。
- 工作目录、环境变量和继承 Handle 必须明确设置。
- stdout/stderr 有界读取，防止子进程因管道塞满死锁。
- 子进程归属 TaskRegistry，应用退出必须处理。
- SSH 首次连接必须确认主机指纹，禁止默认接受未知 Host Key。
- 日志中对命令参数按敏感字段策略脱敏。

## 14. Tauri 安全配置

### 14.1 Capabilities 与 Scopes

- 按窗口和功能拆分 Capability 文件，不使用一个“全能力”默认文件。
- 只授予实际使用的 Command/插件权限。
- 应用自定义 Command 也必须生成/维护明确的 Permission 或 Permission Set，并由目标窗口 Capability 引用；不能只注册进 `invoke_handler` 就视为授权设计完成。
- 文件、Shell、HTTP、Dialog 等插件 Scope 必须最小化。
- 不为远程 URL 开放 Tauri API；若未来确需使用，单独威胁建模和 ADR。
- 多个 Capability 作用于同一窗口时要审查权限合并结果。
- 自定义 Command 内仍必须执行对象级授权，Capability 不是输入校验替代品。

### 14.2 CSP

- CSP 必须启用且尽可能严格。
- 脚本和组件资源随应用打包，禁止 CDN 脚本。
- `connect-src`、`img-src` 等只开放真实需要的协议和源。
- 禁止为调试长期保留宽泛 `unsafe-eval` 或 `*`。
- 加载不可信文件时不得将其作为可执行 HTML 注入 WebView。

### 14.3 提权 Helper

主程序保持普通权限。Helper 必须：

- 只实现版本化、枚举化、可审计的高权限动作。
- 不接受任意 Shell、任意注册表路径或任意文件写入。
- 校验调用方、协议版本、请求新鲜度和参数范围。
- 固定可信安装路径并进行签名/完整性验证策略设计。
- 使用最小权限和短生命周期，完成动作后退出。
- 返回结构化结果；敏感日志进入受控位置。
- 对服务、系统环境变量、Hosts 等操作提供预检、备份和恢复数据。

## 15. 密钥与隐私

- 密钥使用 Windows Credential Manager 或 DPAPI 保护。
- SQLite 只保存凭据引用 ID 与非敏感元数据。
- 敏感包装类型不得派生会泄漏内容的 `Debug`。
- tracing 字段、panic、错误链、导出诊断包必须脱敏。
- 剪贴板历史遵循暂停、忽略应用、自动过期、本地加密和一键清除策略。
- 上传文件、日志或系统信息到第三方前必须获得单独确认。
- 凭据读取接口默认只在实际使用时返回给 Rust 内部调用方。用户显式查看凭据的例外必须使用独立、最小权限的类型化 Command，不得混入列表 DTO、缓存、日志或错误，并要求前端在隐藏或关闭后清除局部明文状态。

## 16. 日志与可观测性

结构化日志至少包含：

- `request_id` 或 `task_id`
- module/action
- duration
- outcome/error_code
- 必要时包含 process/session ID，但避免敏感路径和内容

规则：

- 正常用户错误不记录为 panic。
- 高频循环不逐条写 INFO；使用采样、聚合或 DEBUG。
- 记录任务启动、取消请求、取消完成、强制终止和清理失败。
- 日志滚动、有大小/保留上限，可由用户清理。
- 导出诊断包前生成内容清单并二次脱敏。

### 16.1 启动与页面耗时

- `app::performance` 写入既有滚动日志，单文件 10 MiB、保留规则沿用现有日志实现，不创建额外日志线程。原生初始化记录阶段耗时与进程累计耗时；前端分别记录入口、首页绘制、模块加载、页面提交、初始查询完成和超时，禁止把 Suspense 占位当作页面就绪。
- 设计目标为原生进程启动至首页框架可见及文档导航至首页绘制 1000 ms、功能页从点击至必要初始数据完成且内容真实可见可操作 500 ms。用户允许最多 500 ms 耗时容差，功能验收时分别以 1500 ms / 1000 ms 为验收上限；设计目标、实测值、容差与是否达到原目标分别报告。前端日志仍以文档导航或用户点击为起点，原生进程启动计时与 DOM 实际可见另由实机测量，构建准备时间单独记录。页面超过 15 秒记录失败，查询失败或跟踪溢出不能记录为成功。
- WebView 仅保留 64 条样本、64 项待发送数据、最多 64 个导航查询标识；每批最多 16 条、最多 1 个 IPC 在途，失败不重试。Rust 只接受主窗口、固定合法路由、有限数值，每秒最多 64 条。只记录计数和时长，不记录请求 URL、查询参数、路径、正文或凭据。监听器、Observer、帧回调、导航计时器均随页面退出清理。
- 导航意图最多同时预加载 2 个合法入口，不排队；原生 Ready 阶段最多登记 1 个启动端口快照任务，归属 main / TaskRegistry，服务持有 join handle，退出取消并等待该任务；前端单次预取复用其采集锁、原生缓存和页面查询，不增加轮询。原生 Windows/WSL/Docker 采集可并发，仍共享全局最多 4 个阻塞操作与既有 2 个外部命令槽，不扩大预算。云文档列表单次在途、合计最多 8 项等待或执行，消费方取消后跳过尚未开始的查询。Everything 通知直接传递状态快照，不以事件驱动相同查询形成循环；焦点检查最多 1 个在途。
- 桌面入口使用带源码指纹的编译产物；源码扫描最多 4096 个文件、128 MiB，产物最多 8192 项，指纹包含平台、Node、锁文件及构建配置。缓存无效时先完成编译再打开原生窗口，开发源码修改后须重启该入口。编译时间不得计作首页渲染时间，也不得隐去端到端准备时间。
- 网络页导航意图及通过离开保护的直接点击复用全局最多 2 个入口的预取上限，只读取本机流量快照与测速站点配置。页面与预取共享两个固定 Query 缓存键，快照及站点配置在 1 秒内复用、无消费者 60 秒后回收；不在导航预取中发起 HTTP 测速或出口查询。页面可见后仍由原有所有者启动、取消与等待测试，读取失败保留错误状态，不用空数据冒充成功。
- 所有功能实现按 16.2、16.3 检查性能门禁。另获可见窗口实机测试授权时使用独立应用 identifier 与 WebView 缓存目录。外部接口、模型与重型编辑器的结果耗时另列，不能借页面框架就绪宣称全部通过。

### 16.2 所有功能实现的性能门禁

自 2026-12-26 起，所有功能实现都必须检查性能门禁，无需用户另行提出。取代 2026-11-06 版按需触发的规定。保留历史基线、失败记录、真实可见性要求及提交授权边界。

1. **按功能触发。** 每个新增或修改功能、功能性修复、交互与样式实现、重构、后台任务和依赖变更均适用。实施前登记受影响路径、资源所有者、预算和可比基线，实施后对照、复查并留证。纯文档或规则变更不触发运行时测量。仅提交已有改动时核验已有记录，不重复测量。检查不授权 Git 提交或推送。
2. **设计目标与 500ms 容差。** 首页目标 1000ms、功能页目标 500ms；专项检测的验收上限分别为 1500ms、1000ms，等于上限可通过。在同环境同负载的有效基线对照中，中位数与最差值各自回退不超过 500ms 时仅记录，不因此反复重测、优化或判为失败；有可比基线时仍须同时满足绝对验收上限与回退容差。原始值、相对差值、目标和容差必须分别保留，超过目标但在容差内写“容差内通过”，不能直接减去 500ms 或声称达到原目标。容差不适用于查询失败、超时、数据缺失、任务重复或资源泄漏。
3. **默认不干扰桌面。** 优先分析现有应用的既有埋点/日志与后台数据；不额外启动可见 Tauri、浏览器、开发者工具或控制台窗口，不抢焦点、不重启用户应用，也不自动导航用户正在操作的窗口。自然使用产生的有效样本可复用，证据必须能对应本轮版本、环境和场景；缺少的项目明确列为未验证，不自动开窗补齐。
4. **前台渲染不能用隐藏结果冒充。** 后台耗时分析可以无额外窗口进行，但隐藏/最小化 WebView 的绘制与调度不同，不能直接代表前台真实可见耗时；可见性会影响资源使用，见 [Microsoft WebView2 IsVisible 文档](https://learn.microsoft.com/en-us/dotnet/api/microsoft.web.webview2.core.corewebview2controller.isvisible)。完整原生启动/可见验收需要有效的正常使用样本，或用户另行明确允许的可见实机测试。不能通过先显示再隐藏、移到屏幕外、修改页面可见性或关闭节流来冒充等价测量。现有可见脚本 `scripts/measure-desktop-latency.mjs` 必须由已获开窗授权的智能体显式传入 `--allow-visible-window`；普通调用在创建测量目录、连接调试端口或启动 fixture 前退出。该参数不是无窗模式，也不要求用户手动执行命令。
5. **范围和轮次按需求。** 用户指定范围时按指定范围执行；未指定时只覆盖变更影响的入口、初始化和立即进入场景。完整回归默认至少 3 轮，只有用户要求全入口或公共初始化/依赖受影响时才扩展为全入口测量。不能比较不同机器、Debug/Release、代理规则、数据规模或缓存条件的结果；不为凑轮次反复弹窗。样本不足说明实际覆盖与缺口。
6. **保留真实就绪与资源预算。** 继续使用真实点击/启动起点，包含初始数据、命令式初始化、加载动画和 DOM 可见检查；新增入口同步维护合法路由、埋点与脚本范围。重型任务显示可操作页面与真实任务状态，结果耗时另计。按需加载、固定队列/缓存/线程预算、取消与退出等待保持原规则，不以扩大资源预算换取容差内结果。构建准备单列，类型/功能检查不以性能检查替代。
7. **功能验收必须给出检查结论。** 超出耗时上限或回退容差、查询失败、超时、资源超支或未释放、任务中断或重复、状态丢失时，修复并重跑相应场景，保留失败和复测记录。证据不全仍须完成其余检查，列出未验证项、原因及影响，不得以未要求检测、编译成功或页面可见代替通过。门禁检查与提交授权分开。用户要求完整验收通过后提交时，未验证项不能视为通过。
8. **保留报告。** 保存版本/差异、源码与产物指纹、实际检测模式、范围、命令、原始日志/JSON、中位数、最差值、全部失败与清理结果。已有验收基线包括 [2026-11-03 记录](./启动加载与退出保护修复验证.md) 和 [2026-11-06 提交记录](./2026-11-06代码提交前验证.md)；仅在版本和环境可比时用于对照。检测结束必须关闭本任务创建的进程、端口及窗口，保留用户已有服务。

### 16.3 每个功能的资源与恢复检查表

在需求或任务记录中逐项列出“适用场景、改动前、改动后、判定、证据”。实施前确定起点、可比数据集、活动任务数、现有预算及允许常驻的所有者。实现后执行对应检查，包括失败和返回路径。逐页细则见 [WebView2 资源释放与后台任务优化实施计划表](./WebView2资源释放与后台任务优化实施计划表.md)。新功能不在表中也要执行，并补齐对应行或等价模块记录。

| 检查项 | 必查证据和通过条件 |
|---|---|
| 用户可操作与后台吞吐 | 前台按 16.1–16.2 检查首次进入、启动后立即进入及返回。后台记录任务接受至开始、完成、取消或终态的真实耗时和相同工作量的吞吐。无界面时说明不适用的前台项，不能豁免后台资源检查 |
| 内存和 CPU | 记录操作前、峰值、切走或隐藏后、回收后及恢复的进程树私有工作集、Rust 宿主 Private Bytes、关联 WebView2 和任务子进程、CPU 及缓存。分开 Debug 与 Release、开发者记录开关、首次及重复触发。核查异常增量与反复操作后的增长，不能以工作集下降掩盖提交增长 |
| 活跃页面和闲置工作 | 普通主区一页，主动分屏仅两个可见窗格，设置只渲染当前子页。最小化停非必要绘制和刷新。托盘满足安全释放条件后主 WebView 数为 0。隐藏后新增的无消费者轮询、动画、监听、Worker、图表和重复请求为 0。不能释放的必要消费者逐个列出所有者、原因、解除条件和复查结果 |
| 页面恢复与数据完整性 | 覆盖切页、分屏、最小化、托盘、重建、快速重复打开和过期状态。恢复路由、选中、滚动与未保存内容，验证保存冲突、敏感字段、跨页共享查询。草稿丢失、误写盘、恢复额外引入的重复业务请求、重复提交、错误授权和重复通知均为 0。按原策略进行的只读重查、缺口补读及既有协议重试单列核对 |
| 任务和后台运行 | 区分视图分离、消费者异常断开、用户取消、正常完成和真正退出。核对唯一所有者、任务或会话 ID、进度序号、背压、等待审批、超时、失败和终态。隐藏与恢复不应新增同一执行实例、丢失输出或中断允许的后台任务。保留原开关、权限及退出清理语义 |
| 回收与退出 | 核查线程、句柄、子进程、端口、连接、订阅、队列、缓存及临时资源的创建、峰值、预算和最终释放。以终态和实际计数为准，未经解释的遗留资源为 0。确需保留的任务和有界缓存要注明归属、预算和解除条件。退出后本功能孤儿资源为 0 |

**结果记录模板**　每项采用“通过 / 容差内通过 / 失败 / 未验证 / 不适用”。“容差内通过”只适用于 16.2 的耗时条件。不适用必须有具体理由，不能拿没有样本代替。不确定增长须查清归属和预算，无法证明符合预算时列未验证。新资源依现有规范建立可测预算，不得自行设整机统一内存门槛、裁剪业务结果或放宽已有上限。已有技术债单列基线和剩余风险，不得把本次无新增回退写成存量已解决。

| 功能、版本与影响路径 | 场景、负载及可见性 | 指标、原预算及基线 | 变更后原始样本、中位数、最差值与差值 | 状态、后台连续性及回收 | 判定、证据路径、失败修复与复测 |
|---|---|---|---|---|---|
| 每次交付按功能填写 | 含正常及失败路径 | 不同口径分行 | 缺项写原因 | 必要常驻列所有者 | 留下可复核记录 |

## 17. 测试策略

### 17.1 分层测试

| 层 | 测试重点 |
|---|---|
| Domain 单元测试 | 纯规则、状态机、解析、校验 |
| Application 测试 | 使用 Fake Repository/Platform 验证用例 |
| Infrastructure 集成测试 | SQLite migration、Repository、密钥适配器 |
| Command 契约测试 | DTO、错误码、类型生成 |
| Windows 实机测试 | 服务、进程、端口、ConPTY、提权 |
| 生命周期测试 | 取消、超时、重复关闭、异常退出 |

### 17.2 可测试设计

- 时钟、文件系统、平台 API、进程启动器和网络客户端通过窄 trait 注入。
- Mock/Fake 必须保留失败、延迟和取消语义，不只是返回成功。
- 不为了测试把内部所有实现公开；测试稳定业务接口。
- 对 Win32 错误做映射测试，保留错误码但不依赖本地语言错误字符串。
- 并发测试设置确定的同步点，避免用长 `sleep` 猜时序。

## 18. 后端完成定义（Definition of Done）

一个后端切片只有同时满足以下条件才算完成：

- Command 薄且输入在 Rust 端完整校验。
- IPC 类型已生成，前端没有手写重复 DTO。
- 统一错误码、request/task ID 和脱敏日志完整。
- 长任务注册 TaskRegistry，可取消、可超时、可等待退出。
- 队列有界且背压/丢弃策略明确。
- 资源在成功、失败、取消、窗口关闭和应用退出时按所有权清理。托盘和休眠只分离可安全释放的视图，不得误终止后台工作。
- 写操作具备幂等或明确的重复请求处理。
- 数据库改动有 migration、升级测试和失败策略。
- Capability/Scope/CSP 为最小权限。
- Domain/Application 测试与必要的 Windows 冒烟测试通过。
- `fmt`、Clippy、test、bindings drift check 全部通过。

## 19. 代码审查检查清单

- [ ] 每个功能是否完成 16.1–16.3 性能门禁检查，附上原始证据、任务连续性、回收和复测结论？
- [ ] Command 是否包含了本应位于 Service 的业务或平台逻辑？
- [ ] 是否存在任意 Shell、任意路径、任意 SQL 或宽泛 Capability？
- [ ] async 路径是否执行阻塞调用或跨 `.await` 持锁？
- [ ] 任务是否能取消、超时并在应用退出时等待？
- [ ] Channel/队列是否有界，队列满的语义是否明确？
- [ ] 子进程、PTY、Listener、Watcher、Socket 是否有唯一所有者和清理路径？
- [ ] 重试/重复调用是否可能产生重复副作用？
- [ ] 错误和日志是否可能泄露密钥、Header 或敏感内容？
- [ ] Migration 是否只追加且测试了旧版本升级？
- [ ] Windows 路径、权限、UTF-16 和错误码是否处理正确？
- [ ] 新依赖是否职责明确、版本锁定且没有扩大攻击面？

## 20. 官方参考

- [Tauri：Calling Rust from the Frontend](https://v2.tauri.app/develop/calling-rust/)
- [Tauri State Management](https://v2.tauri.app/develop/state-management/)
- [Tauri Security](https://v2.tauri.app/security/)
- [Tauri Runtime Authority](https://v2.tauri.app/security/runtime-authority/)
- [Tauri Capabilities](https://v2.tauri.app/security/capabilities/)
- [Tauri Permissions](https://v2.tauri.app/security/permissions/)
- [Tauri Command Scopes](https://v2.tauri.app/security/scope/)
- [Tauri Sidecar](https://v2.tauri.app/develop/sidecar/)
- [Tokio：Graceful Shutdown](https://tokio.rs/tokio/topics/shutdown)
- [Tokio `spawn_blocking`](https://docs.rs/tokio/latest/tokio/task/fn.spawn_blocking.html)
- [SQLx Migrations](https://docs.rs/sqlx/latest/sqlx/migrate/)
- [Cargo：Rust version](https://doc.rust-lang.org/stable/cargo/reference/rust-version.html)


### 知识库文档资源预算与生命周期

- 文档元数据、原文、解析文本由 KnowledgeDocumentRepository 和追加迁移 `0024_knowledge_documents.sql` 持久化；相对路径属于单个知识库，不授予 WebView 任意文件路径访问。原文与解析文本合计最多 1 GiB，每库最多 4096 份文档，单文件非空且不超过 32 MiB；同库同路径唯一，客户端文档 UUID 用于重试幂等。
- 每次选择最多 256 个文件，确认前不写入文档记录。前端逐文件 Base64 传输，后端在全局 4 个阻塞操作预算内校验/解码；处理队列最多 64 项、最多并行 2 份。排队和处理任务均登记 TaskRegistry，业务键为文档 UUID，不自动重复提交外部模型。
- 每份解析输出最多 4 MiB、最多 1024 个分块；Embedding 批次最多 16 条且最多 262144 个向量标量，响应最多 16 MiB。单文档总处理超时 600 秒，HTTP 请求超时 20 秒。文本预览最多 256 KiB，图片预览最多 8 MiB，PDF 预览读取原件并在阻塞线程编码为 data URL，沿用 32 MiB 文件限额，同一时间只接受一个预览请求；列表每页最多渲染 50 项。
- 解析临时目录只使用后端校验的文档 UUID；本地解析进程由独立 Windows Job Object 管理，最多 8 个子进程、1 GiB 作业内存，取消/超时后终止并有界等待、清理临时目录。文件/进程清理共享全局阻塞信号量。
- 列表按 SQLite 行插入顺序排列，更新时间只用于展示、筛选及版本校验。上传请求的 processAfterUpload 省略时默认处理，显式 false 只保存文件，不生成 Trace 或加入队列。仅上传的文件可手动开始处理，跨库移动保持已上传。更新版本仍需先处理成功才能发布。文档处理状态为已上传、等待中、处理中、已完成、失败、已取消。只有解析、分块、Embedding 与向量写入全部成功才完成；失败保留稳定错误码与脱敏消息。重启后未终结任务转为已取消，需用户主动重试。取消等待任务进入终态后返回；删除先取消并等待，再清理向量数据与本地记录。退出先拒绝新上传，再取消并等待任务，沿用全局退出期限。
- 文档向量写入适配全部已提供连接测试的存储：PostgreSQL/pgvector、Qdrant、Milvus、Weaviate、Elasticsearch。连接测试为 Healthy 或 Warning 时均允许选择与使用；测试失败、pgvector 扩展未启用、权限或维度不满足时返回明确错误。每份文档使用应用生成的独立表、集合或索引名称，用户配置的集合/索引名称作为资源前缀，不删除用户已有的同名资源；持久化不含秘密的连接快照与目标位置后才写入，失败保留清理位置供重试，兼容旧 Qdrant 位置记录。Milvus、Weaviate 与 Elasticsearch 必须校验批次中每项的服务端成功结果，HTTP 200 不等于全部写入成功。MinerU API 模式、父子分块和 AI 问题生成尚未接入文档队列，必须返回明确配置错误，不得伪装完成。
- Windows 解析与资源回收仍需实机验收；编译和本地模拟 HTTP 测试不证明性能、视觉或无泄漏。

- 文档 Trace 由 `0025_knowledge_document_traces.sql` 追加持久化，记录排队、配置检查、解析、分块、存储准备、Embedding、写入、状态保存和失败清理；多批次按阶段累计时间与执行次数。每份文档保留最近 5 次尝试，全局最多 1024 条、每条最多 64 KiB；阶段首次开始、失败和终态强制保存，连续批次最多每 250 ms 保存一次。查看窗口仅在处理中以 1500 ms 间隔读取，关闭即停止；仅保存脱敏配置、批次统计、错误码及请求 ID，不保存密钥或原文。重启中断的 Trace 转为已取消。
- 文档下载只通过原生保存窗口选择目标，同一时间最多 1 个；字节读取与文件写入受既有预算限制，临时文件写入完成后替换目标并保留失败恢复路径。目录移动校验相对路径、同名冲突和容量；已提交处理的文档跨知识库移动先清理原向量，再按目标库配置排队，禁止处理期间移动。

- 文档批量目录移动最多 256 份，先检查知识库归属、处理状态、目标路径与同名冲突，再以单个短事务更新所有路径，任一失败回滚全部更新。批量重建入口每次最多选择 64 份，逐份提交并报告失败前已完成数量，不绕过处理队列预算。
- 批量下载只打开一次原生 ZIP 保存窗口，归档保留所选文档的相对目录；最多 256 份、原文字节合计最多 1 GiB、300 秒写入期限，逐份读取并写入 Stored ZIP，工作内存最多持有一份 32 MiB 原文。共享单个下载槽与全局 4 个阻塞操作预算；TaskRegistry 与文档服务共同跟踪归档生命周期，取消或退出后停止追加、关闭文件并回收临时归档，完成前不替换原目标。

- 后端全局队列计数统计本次应用运行期间跨知识库提交的处理尝试，排除 SQLite 历史文档行与 ZIP 下载任务；仅保存总数、等待、处理中、完成、失败、取消等固定计数器，不缓存历史任务列表。排队、取得处理槽和终态保存后更新计数，取消排队任务也必须结算；空闲后保留本次运行计数，重启后归零。文档页不查询全局计数。只有可见文档页存在等待或处理中记录时，才按 2 秒间隔刷新列表。
- 文档移动使用现有 Radix 级联菜单；每个打开的目录层级最多渲染 40 个条目并分页，只在展开目标知识库时读取其文档目录，关闭后释放该查询缓存。最终移动继续经过后端知识库归属、处理中状态、同名路径和容量校验；当前库批量移动保持单事务。
