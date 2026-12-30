# Rust + React + Tauri 最佳实践规范

> 定位：后续智能体和开发者实施功能时的核心执行规范  
> 技术组合：Rust + React + Tauri 2  
> 平台策略：Windows-first  
> 最后更新：2026-08-18

## 1. 使用方式与约束级别

本文不只是建议清单，而是功能设计、实现、审查和验收的工作协议。任何智能体或开发者在修改业务代码前，必须先阅读：

1. [项目整体技术栈方案](./01-technology-stack.md)
2. 与变更相关的[前端技术规范](./02-frontend-standards.md)和/或[后端技术规范](./03-backend-standards.md)
3. 涉及 UI 时阅读根目录 [DESIGN.md](../DESIGN.md)
4. 本文

规范用语：

- **必须/禁止**：强制要求。
- **应该/不应该**：默认要求，偏离需说明理由与风险。
- **可以**：允许的实现选择。

规范发生冲突时，项目内决策优先级为：

```text
已确认的当前需求
→ 已接受且适用于当前场景的 ADR
→ 本核心最佳实践
→ 前端/后端专项规范
→ 整体技术栈说明
→ 模块局部约定
```

任何例外必须局部、可审查、可回滚。不得用“先临时绕过”引入任意命令执行、明文密钥、无界队列或不可取消的长期任务。

## 2. 五维质量模型

所有垂直切片必须同时从以下五个维度完成设计，不能只实现成功路径：

| 维度 | 核心关键词 | 本项目的强制结果 | 典型失败 |
|---|---|---|---|
| 开发节奏 | 垂直切片、模块边界、Windows-first、版本锁定、接口契约 | 每次交付可在 Windows 上独立验收，契约与调用方同批完成 | 功能铺太大、跨平台过早、前后端反复改接口 |
| 开发效率 | 类型化 IPC、代码生成、统一错误、pnpm、组件复用 | Rust 契约生成 TS，前端模块单一 pnpm 管理，错误与组件有统一入口 | 大量手写 DTO、错误格式混乱、包管理器和依赖树混用 |
| 稳定性 | 生命周期、取消、超时、幂等、背压、资源清理、迁移 | 每个任务和资源都有所有者、终止路径和失败恢复 | 终端残留、任务无法停止、重复监听、数据库锁、退出卡死 |
| 安全 | 信任边界、Capabilities、Scopes、CSP、密钥存储、提权隔离 | WebView 最小权限，Rust 重验输入，敏感操作白名单与按需提权 | 任意命令、路径穿越、Token 泄露、整程序管理员运行 |
| 性能 | IPC 粒度、序列化、批处理、虚拟列表、阻塞隔离、懒加载 | 流数据批量传输且不驱动全局 React 更新，阻塞工作不占 async worker | 每字节 IPC、React 高频刷新、Rust async 线程被阻塞 |

任何一维未设计，切片都不进入编码完成状态。

## 3. 智能体强制工作协议

### 3.1 开始前

智能体必须先完成以下只读检查：

- 阅读仓库根目录和目标目录内的指令文件。
- 阅读本组技术规范中与任务相关的部分；UI 任务必须读取根目录 `DESIGN.md`。
- 检查工作树，保护用户已有修改。
- 找到现有 Feature、Command、DTO、Migration、Capability 和测试模式。
- 确认依赖和工具链锁定文件，不凭记忆随意升级库。
- 明确本次切片的用户可见结果和不做事项。

若任务会增加依赖、Capability、数据库表、高权限操作、远程内容或长期后台任务，必须在实施前明确说明影响。

### 3.2 编码前切片卡

中等及以上功能必须先形成简短切片卡，可写在计划、Issue 或 PR 描述中：

```markdown
## 切片：<用户可见能力>

- 用户结果：
- 本次不做：
- Windows 验收路径：
- 前端验收依据、复用组件、pnpm lint / pnpm typecheck / pnpm build 结果及截图结论
- 模块所有者：
- IPC：Command / Channel / Event；Request、Response、Error：
- 生命周期：启动、取消、超时、退出、异常清理：
- 安全：信任边界、Capability/Scope、路径、密钥、提权：
- 性能：数据量、刷新率、批处理、虚拟化、阻塞隔离：
- 数据：表、migration、事务、恢复：
- 验证：前端编译、Rust 测试、migration、必要的 Windows 平台验证：
```

小型纯 UI 或纯函数修改可以缩短，但不能忽略适用的风险项。

### 3.3 推荐实现顺序

每个切片按以下顺序推进：

```text
用户结果与验收标准
→ Rust 契约/错误码/任务语义
→ 生成 TypeScript bindings
→ Rust Domain/Application + 测试
→ Platform/Repository 实现 + 测试
→ 可选 MockDesktopApi 场景
→ React Feature/UI + DESIGN.md 令牌
→ Capability/CSP/Migration
→ pnpm lint + pnpm typecheck + pnpm build
→ 核对复用依据，逐张检查实际界面截图
→ 必要的后端/Windows 平台验证
→ 文档与完成报告
```

不要求机械地逐层提交，但最终变更必须是完整可验收的垂直切片。禁止先创建十几个空模块或只完成一端后长期搁置。

### 3.4 完成报告

智能体完成开发后必须报告：

- 用户现在能做什么。
- 关键文件和架构决策。
- 执行了哪些验证，结果如何。涉及前端实现时附复用依据、截图路径和逐项判定。
- 未执行的测试及原因。
- 剩余风险、兼容性或迁移注意事项。
- 是否新增依赖、权限、数据迁移或提权动作。

不得只说“已完成”而不提供验证证据。

## 4. 开发节奏：以垂直切片控制复杂度

### 4.1 垂直切片定义

一个合格切片从可见交互贯穿到真实系统能力：

```text
React 页面/操作
→ typed IPC client
→ Tauri Command
→ Application Service
→ Windows/DB Adapter
→ 结构化结果/错误
→ UI 状态与反馈
→ 前端编译与适用的后端验证
```

例如“查看本机端口”首切片应包含：

- 一个可筛选的端口列表页。
- `list_ports` Request/Response/Error 契约。
- Rust 端口查询服务与 Windows 实现。
- 类型生成和可选 Mock。
- Loading/Empty/Error/Permission 状态。
- `pnpm typecheck`、`pnpm build` 与后端解析/Windows 平台测试。

它不需要同时加入结束进程、流量曲线、远程机器、macOS/Linux 适配和端口历史数据库。

### 4.2 切片大小

应该满足：

- 用户可单独理解和验收。
- 失败时可单独回滚。
- 不跨越多个尚未建立的核心抽象。
- 同时完成契约、实现、前端编译和适用的后端测试。

出现以下信号应拆分：

- 一个变更同时新增多个一级导航页面。
- 同时引入数据库、提权 Helper、流式协议和新平台支持。
- Request/Response 在实现过程中频繁推翻。
- 需要用大量临时布尔开关隐藏未完成路径。
- 无法用一段话描述用户可见结果。

### 4.3 模块边界

- Feature 按业务能力划分，不按技术名堆成 `api`, `utils`, `managers` 大杂烩。
- Command 只适配 IPC；Application Service 编排；Domain 表达规则；Adapter 接触外部世界。
- React Feature 只通过公共出口和 typed client 依赖其他模块。
- 跨模块交互优先调用服务接口，不跨表写数据库、不深层导入内部组件。
- 新抽象必须至少解决两个真实场景，或保护关键安全/生命周期边界。

### 4.4 Windows-first

- 首版验收基准是受支持的 Windows 版本和架构。
- Windows 能力允许做深，不因未来跨平台而退化为最小公分母。
- 可移植性通过窄 Platform trait 保留，不通过到处 `cfg` 和前端平台判断实现。
- 除非当前切片明确要求，禁止同时实现 macOS/Linux 版本。
- 非 Windows 环境可以完成前端编译和纯 Domain 测试，但不能替代高风险 Windows 系统能力的针对性验证。

### 4.5 版本锁定与 pnpm 单一管理

- Node、pnpm、Rust、Cargo 依赖必须由仓库文件锁定。
- pnpm 是唯一允许的前端包管理器；禁止 npm、npx、Yarn 和 Bun。
- 前端只能有根目录一个 `pnpm-lock.yaml`；禁止其他类型或嵌套锁文件。
- `node_modules/` 只能由锁定版本的 pnpm 生成，禁止提交、复制、手改或复用其他包管理器的依赖树。
- 安装使用 `pnpm install --frozen-lockfile`；本地工具使用 `pnpm exec`；一次性工具使用带确切版本的 `pnpm dlx`。
- `package.json#packageManager`、`.node-version`、`pnpm-lock.yaml` 必须保持一致。
- 功能开发不得顺手升级核心依赖。
- 新增依赖前检查：现有库能否完成、维护状态、许可证、体积、安全面和 Tauri 兼容性。
- 依赖升级独立变更，运行 frozen install、bindings、前端类型检查/生产编译、后端测试、migration 和打包。
- 禁止使用未锁定 Git branch 作为生产依赖；确需 Git revision 时固定 commit 并记录退出计划。

### 4.6 接口契约优先

在写 UI 和平台实现前，先回答：

- 用户动作是查询、命令还是长任务？
- 输入边界和单位是什么？
- 成功输出是否稳定且只包含必要字段？
- 业务错误码有哪些？哪些可重试？
- 是否需要 task/session ID？
- 是否需要取消、进度和终态？
- 是否有兼容旧数据或旧前端的要求？

契约命名必须表达业务，不泄漏具体 Windows/SQLx 实现。破坏性契约变更与调用方同批完成；已发布插件/Helper 协议则必须版本化兼容。

## 5. 开发效率：让正确路径最省力

### 5.1 类型化 IPC 与代码生成

唯一允许的标准链路：

```text
Rust DTO + Serde + Specta
→ 生成 TypeScript bindings/client
→ Feature API
→ Query/Mutation/Channel controller
```

强制规则：

- 禁止组件直接写字符串命令名和裸 `invoke()`。
- 禁止 TypeScript 手写 Rust DTO 的镜像。
- 生成文件有“禁止手改”声明。
- CI 执行 bindings 生成并要求工作树无变化。
- DTO 变更必须使不兼容调用在编译期失败。
- Stream event 使用可辨识联合类型，新增 Variant 时前端穷尽检查失败。

代码生成工具自身必须锁定版本。若生成器不可用，修复生成链路优先于继续复制 DTO。

### 5.2 统一错误体系

错误分三层：

```text
内部错误：thiserror + source chain
→ 应用错误：稳定 code、retryable、上下文
→ IPC 错误：安全 DTO + requestId
```

必须建立中心错误目录和错误码注册表。相同原因在不同 Command 中使用相同语义码；前端不解析字符串。用户提示、日志详情和敏感信息分离。

错误处理要求：

- 用户可修复：给出具体下一步。
- 权限不足：说明所需权限，不自动让整个应用提权。
- 不可恢复：保留上下文，安全结束任务。
- 取消：使用明确 `cancelled` 终态，不显示成未知失败。
- 超时：区分连接、响应、取消/清理超时。

### 5.3 可选 Mock 调试

复杂功能可以提供 `MockDesktopApi` 缩短开发反馈，截图验收时须标明模拟范围。Mock 与真实实现必须共享生成类型。

如果提供 Mock，应优先覆盖：

- 成功数据。
- 空数据。
- 典型业务错误。
- 权限拒绝。
- 慢响应和超时。
- 若为流式任务：批量数据、取消、中途失败、消费者断开。

Rust Application Service 通过 trait 注入 Platform/Repository/Clock/Spawner，以 Fake 测试，不要求每次测试都调用真实 Win32。

Mock 不得改变生产行为定义，也不得放宽生产 Capability/CSP。

### 5.4 组件与能力复用

优先复用的桌面模式：

- `DataGrid` + `FilterBar`
- `InspectorPanel`
- `TaskProgress` / `TaskActions`
- `PermissionDialog` / `DangerousActionDialog`
- `EmptyState` / `ErrorState`
- `ResizableWorkspace`
- `TerminalTabs`
- `PathPicker`

抽取规则：

- 两个真实页面具有相同语义和交互后再抽取。
- 不用几十个布尔 props 制造万能组件。
- 基础组件不依赖业务 Store 或 IPC。
- Feature 组件可组合基础组件，但不修改 shadcn 原语去塞具体业务。
- 颜色、间距、圆角、密度和组件状态必须来自根目录 `DESIGN.md`；禁止在业务组件硬编码主题色。

### 5.5 统一开发命令

脚手架完成后必须提供稳定入口，具体可由 package scripts/任务工具编排：

```text
pnpm install --frozen-lockfile
pnpm dev              # Vite 开发服务，由 Tauri dev 使用
pnpm tauri dev        # 完整桌面开发
pnpm bindings:generate
pnpm bindings:check
pnpm lint
pnpm typecheck
pnpm build
pnpm check            # 包含 lint、bindings:check、typecheck、build 和专项检查
```

Rust 子命令仍保持标准 Cargo 用法。前端脚本只能由 pnpm 执行；文档和 CI 必须调用相同脚本，避免本地与流水线漂移。

## 6. 稳定性：所有后台能力都必须可终止

### 6.1 生命周期设计表

新增任何长期资源时必须填写：

| 项目 | 必答内容 |
|---|---|
| 资源 | PTY、Child、Socket、Watcher、Task、Transaction 等 |
| 所有者 | TaskRegistry、Session、Feature Controller 或 App |
| 启动条件 | 谁创建，如何防重复 |
| 正常完成 | 如何产生终态和回收 |
| 用户取消 | 取消信号如何到达底层 |
| 超时 | 哪个阶段超时，超时后如何清理 |
| 消费者断开 | Channel/窗口关闭后的策略 |
| 应用退出 | grace period 与强制回收策略 |
| 可观测性 | taskId、日志、指标 |
| 测试 | 成功、失败、取消、重复关闭、退出 |

未明确所有者的资源禁止创建。

### 6.2 统一状态机

任务至少遵循：

```mermaid
stateDiagram-v2
    [*] --> Starting
    Starting --> Running
    Starting --> Failed
    Starting --> Cancelling
    Running --> Completed
    Running --> Failed
    Running --> Cancelling
    Cancelling --> Cancelled
    Cancelling --> Failed: 清理失败
    Completed --> [*]
    Failed --> [*]
    Cancelled --> [*]
```

禁止把“取消请求已发送”当成“任务已经结束”。UI 只有收到终态后才能认为资源已释放。

### 6.3 取消与超时组合

```rust
tokio::select! {
    _ = cancellation.cancelled() => {
        cleanup().await?;
        Err(AppError::Cancelled)
    }
    result = tokio::time::timeout(timeout, operation()) => {
        match result {
            Ok(value) => value,
            Err(_) => {
                cleanup().await?;
                Err(AppError::Timeout)
            }
        }
    }
}
```

示例只表达语义；实际实现要避免重复 cleanup，并确保资源所有权清晰。取消、操作完成、超时并发发生时只能产生一个终态。

### 6.4 幂等

以下操作默认必须幂等：

- 取消任务。
- 关闭终端/SSH 会话。
- 停止临时服务。
- 注销 Listener。
- 删除已完成任务记录。
- 重复收到同一个 mutation ID 的写请求。

对于无法幂等的外部动作，必须禁用自动重试，向用户显示不确定状态并提供核查方式。

### 6.5 背压

按数据语义选择策略：

| 数据 | 队列策略 | 可否丢弃/合并 |
|---|---|---|
| 终端 stdout/stderr | 有界等待、批量 | 不可静默丢弃 |
| 日志 Tail | 有界；超限暂停/明确标记丢失 | 只有显式策略才可丢 |
| 扫描进度百分比 | 容量小、只保留最新 | 可合并 |
| 文件搜索结果 | 分页/批次、有界等待 | 通常不可静默丢弃 |
| CPU/内存采样 | Ring buffer/最新值 | 可丢旧样本 |
| AI 文本流 | 有界批次 | 不可破坏顺序 |

禁止默认使用无界 Channel。队列容量、批次大小和拥塞行为必须可测试、可观测。

### 6.6 React 生命周期

- Effect 只同步外部系统，并总是返回对称 cleanup。
- Strict Mode 下 setup → cleanup → setup 不能产生两个 Listener/终端实例。
- 异步订阅在 cleanup 先发生时，订阅完成后立即自行注销。
- Query 轮询与页面可见性绑定。
- xterm/CodeMirror 实例由明确组件或 Controller 所有，销毁时取消对应后端 Session。

### 6.7 数据库稳定性

- migration 只追加并有升级测试。
- 事务短小，不跨网络/用户等待。
- WAL + busy timeout + 有限连接池。
- `SQLITE_BUSY` 有限处理并记录，不无限循环。
- 重要修改先备份或保留恢复信息。
- 应用退出停止新写入后再关闭连接池。

## 7. 安全：把 WebView 当作不可信调用方

### 7.1 信任边界

```text
不可信/低信任：React、剪贴板、拖放文件、网络响应、日志内容、插件输入
                         ↓ 严格 DTO + 校验 + Capability
高信任：Rust Application Core
                         ↓ 白名单协议 + 按需提权
最高权限：Elevated Helper
```

Rust 代码和 Tauri 插件一旦被调用，通常具有本地资源访问能力。因此前端校验、TypeScript 类型和隐藏按钮都不构成授权。

### 7.2 每个 Command 的安全评审

新增/修改 Command 必须回答：

1. 谁能调用：哪个窗口、哪个 Capability？
2. 能作用于什么对象：路径、PID、服务、Host、端口的 Scope？
3. 输入如何校验：长度、格式、范围、枚举、规范化？
4. 是否可能跨目录、跟随重解析点、命中设备路径？
5. 是否执行命令：可执行文件和参数是否白名单化？
6. 是否读取/写入敏感数据？数据是否会进入日志/前端？
7. 是否需要管理员权限？能否拆成预检 + Helper 动作？
8. 是否可恢复？是否需要备份、Diff、确认和审计？

### 7.3 Capabilities 与 Scopes

- 按窗口、功能、平台拆分最小 Capability。
- 应用自定义 Command 必须有明确 Permission/Permission Set，并由目标窗口 Capability 引用。
- 明确列出允许的插件 Command 和路径/URL/命令参数 Scope。
- 禁止 `shell:allow-execute` 配合任意参数。
- 禁止全文件系统读写 Scope。
- 默认不允许远程 URL 调用 Tauri API。
- Capability 合并会扩大窗口权限，新增文件时审查最终权限集合。
- 自定义 Command 的对象级校验不能省略。

### 7.4 CSP 与远程内容

- 启用严格 CSP，默认仅加载打包资源。
- 不从 CDN 加载脚本、组件和编辑器 Worker。
- 不把日志、Markdown、HTML 响应直接作为可执行 HTML 插入。
- `connect-src` 只为确需由 WebView 发起的连接开放；常规网络访问应在 Rust。
- 外部链接经协议/域名检查后由受控 API 打开。

### 7.5 密钥与隐私

- 密钥保存在 Credential Manager/DPAPI，不进 localStorage、Zustand persist 或普通 SQLite。
- 前端通常只知道“已配置”和凭据引用。确需由用户查看时，必须经显式交互调用最小权限专用 IPC，明文只能短暂存在于当前组件局部状态，并在隐藏或关闭后清除。
- 所有 Secret 类型默认脱敏 Debug。
- 日志和诊断导出对 Header、查询参数、环境变量和剪贴板内容脱敏。
- 向第三方上传文件/日志前单独确认目标、内容和隐私影响。

### 7.6 提权隔离

禁止整程序以管理员权限常驻。正确流程：

```text
普通权限预检
→ UI 展示准确变更与风险
→ 用户确认
→ 主程序构造枚举化请求
→ 短生命周期 Helper 提权
→ Helper 二次验证与执行
→ 结构化结果、审计和恢复信息
→ Helper 退出
```

Helper 不接受任意 Shell、任意文件写入或任意注册表路径。主程序和 Helper 协议必须版本化，避免旧 Helper 接受新语义请求。

### 7.7 供应链

- Rust/pnpm/Tauri 插件依赖必须锁定并定期审查。
- 默认不引入用途重叠的大型依赖。
- 安装包、更新包和 Helper 应签名；更新通道使用 TLS 和签名校验。
- CI 生成物可追踪到 commit 与锁文件。
- 安全更新不跳过前端编译、后端测试、migration 和安装包构建。

## 8. 性能：先控制数据流，再谈框架微优化

### 8.1 IPC 粒度决策

| 场景 | 错误做法 | 正确做法 |
|---|---|---|
| 终端输出 | 每字符一个 Event | Rust 批量 Channel → `xterm.write` |
| 日志 Tail | 每行全局 Zustand 更新 | 有界批次 → ring buffer/虚拟列表 |
| 进程采样 | 每进程一个 Command | 一次快照或增量批次 |
| 文件扫描 | 每文件触发 React render | 结果分页/批次 + 合并进度 |
| AI 流 | 每 token 更新全应用 | Channel 批量文本，只更新当前消息 |
| 保存设置 | 多字段各调一次 IPC | 一个有业务原子性的 Request |

IPC 不是函数调用的免费替代品；每次跨边界都有序列化、调度和渲染成本。

### 8.2 序列化

- DTO 只传 UI 需要字段，不直接序列化大型内部模型。
- 大文本/二进制优先流式分块，不在 JSON 中反复复制。
- 稳定枚举使用紧凑明确的 Serde 表示。
- 结果集支持分页、游标或增量，避免无上限数组。
- 对性能敏感路径记录 payload 大小、批次数、队列等待和端到端延迟。

### 8.3 批处理

初始经验值仅作为测量起点：

- UI 流刷新窗口：约 16–50ms。
- 文本/字节批次：按 8–32KiB 起步评估。
- 进度更新：只传最新值，避免超过 UI 可见刷新需求。
- 表格采样：按功能设定 0.5–2 秒级默认频率，并在隐藏时暂停/降频。

具体值必须由负载测试调整。不可用固定数值掩盖无界内存增长或消费者跟不上。

### 8.4 React 渲染

- 终端正文不进入 React state。
- Query 数据不复制进 Zustand。
- 大列表使用 TanStack Virtual，行使用稳定 ID。
- Zustand selector 最小化，避免订阅整棵 Store。
- 重型 Feature 使用路由级懒加载。
- Effect 不计算派生值；性能优化以 Profiler 证据为依据。
- 任务进度与日志内容分离，避免一次字符追加重渲染整个页面。

### 8.5 Rust 阻塞隔离

- 异步线程不直接执行阻塞 Win32、同步文件或 CPU 密集任务。
- `spawn_blocking` 受 Semaphore 限制；长 CPU 任务使用专用池。
- 阻塞任务拆为可检查取消的工作单元。
- 不假设 abort 可以停止已经运行的阻塞闭包。
- 数据库锁、全局 Mutex 和 Channel send 的等待时间纳入诊断。

### 8.6 性能预算和验证

每个高频切片至少定义：

- 典型和极限数据量。
- 生产者速率与消费者速率。
- 队列容量和满载策略。
- 最大可接受内存增长。
- UI 反馈/刷新目标。
- 取消到资源释放目标。

性能专项可以使用 React Profiler、tracing span、任务/队列指标和 Windows 压力测试，但这些不构成默认前端验收门禁。没有测量证据不得宣称“已优化”。

## 9. 接口契约标准

### 9.1 Command 命名

使用业务动词 + 对象：

```text
list_processes
get_process_details
terminate_process
start_terminal_session
write_terminal_input
cancel_task
```

避免 `do_action`、`execute`、`handle_request` 等无语义命名。

### 9.2 Request/Response

- 一个 Command 使用一个顶层 Request DTO，便于扩展与生成。
- Response 表达业务结果，不返回裸 Tuple 或数据库 Row。
- 可选字段区分“未请求”“不存在”和“空值”。
- 分页包含游标/页信息和是否有更多。
- 变更操作返回变更后的标识、版本或摘要，便于前端精确刷新。

### 9.3 流协议

流事件必须包含明确终态：

```ts
type StreamEvent<T> =
  | { type: "started"; taskId: string }
  | { type: "data"; taskId: string; sequence: number; payload: T }
  | { type: "progress"; taskId: string; completed: number; total?: number }
  | { type: "completed"; taskId: string }
  | { type: "cancelled"; taskId: string }
  | { type: "failed"; taskId: string; error: AppError };
```

- 同一流 `sequence` 单调递增，便于发现缺失/乱序。
- 只产生一个终态。
- Channel 关闭但没有终态视为异常断开。
- 可恢复重连的流需单独定义 cursor/resume 语义，不能假装自动续传。

### 9.4 契约变更

变更流程：

1. 修改 Rust DTO/Command/Event。
2. 更新错误码和验证规则。
3. 重新生成 TypeScript。
4. 修复编译失败的调用方。
5. 更新存在的 Mock fixture 和契约测试。
6. 评估 Helper、持久化数据和已发布客户端兼容性。

禁止只在 TypeScript 端临时 `as unknown as NewType` 绕过不匹配。

## 10. 质量门禁与完成定义

### 10.1 自动门禁

脚手架落地后，合并前必须通过：

```text
仅存在 pnpm-lock.yaml，且无混合 node_modules
→ pnpm install --frozen-lockfile
→ bindings drift check
→ pnpm lint
→ pnpm typecheck
→ pnpm build
→ Rust fmt/clippy/test
→ 空库 migration + 旧版本升级测试
→ Capability/CSP 检查
```

前端实现还必须满足[AGENTS.md 的组件复用与截图核验要求](../AGENTS.md#组件复用与前端验收强制)。不得通过关闭 TypeScript strict、扩大 exclude、滥用 `any`/`@ts-ignore` 或放宽权限来让编译通过。后端仍执行与风险相称的 Rust 和 Windows 平台验证。

### 10.2 五维完成清单

#### 开发节奏

- [ ] 本次是可独立验收的垂直切片。
- [ ] 不做事项明确，没有夹带跨平台或无关重构。
- [ ] 模块边界和依赖方向正确。
- [ ] 接口先定义并与调用方同批完成。
- [ ] 未擅自升级锁定依赖。

#### 开发效率

- [ ] IPC 类型由 Rust 生成，无重复 DTO。
- [ ] 使用统一 client、错误格式和错误码。
- [ ] 前端只使用 pnpm，且不存在其他锁文件或混合 `node_modules`。
- [ ] UI 遵循 DESIGN.md 的双主题语义令牌。
- [ ] 后端平台依赖可通过 Fake 测试。
- [ ] 复用了正确的桌面组件，没有制造万能组件。

#### 稳定性

- [ ] 长任务有 TaskId、唯一所有者和状态机。
- [ ] 取消、超时、重复操作和异常退出已处理。
- [ ] Channel 有界且背压策略明确。
- [ ] Listener、子进程、文件、Socket、锁和事务被清理。
- [ ] Migration 可从空库和受支持旧版本执行。

#### 安全

- [ ] Rust 对 WebView 输入重新验证。
- [ ] Capability/Scope/CSP 最小化。
- [ ] 无任意 Shell、任意 SQL、任意文件访问。
- [ ] 路径、重解析点、外部 URL 和命令参数已检查。
- [ ] 密钥未进入普通数据库、日志、全局前端状态或持久化前端存储；显式查看场景只进入短生命周期组件局部状态。
- [ ] 高权限操作使用隔离 Helper，而非整程序提权。

#### 性能

- [ ] IPC 粒度与数据形态匹配。
- [ ] 流数据批量传输，未逐项触发全局 React 更新。
- [ ] 长列表虚拟化或有测量依据。
- [ ] 阻塞/CPU 工作已隔离并限制并发。
- [ ] 重型功能懒加载。
- [ ] 每个功能实现都按[性能门禁第 16.1–16.3 节](./03-backend-standards.md#161-启动与页面耗时)检查并留证，包含就绪或吞吐、内存与 CPU、页面回收、状态恢复、后台任务连续性和退出。失败须复测，缺证不得宣称通过。
- [ ] `pnpm lint`、`pnpm typecheck` 和 `pnpm build` 零错误，组件复用依据与截图核验记录齐全且合格。

只有全部适用项满足，功能才达到 Definition of Done。

## 11. 明确禁止的模式

以下代码或设计不得进入主分支：

- `invoke("execute_shell", { command: userInput })`。
- 前端直接使用 shell/fs/sql 插件获得宽泛系统能力。
- AI Key、SSH 密码或 Token 写入 localStorage/普通 SQLite。
- 主 Tauri 应用配置为始终管理员运行。
- 无界 mpsc 保存终端、日志或扫描结果。
- 每字符、每字节、每文件一次 IPC/Event。
- 终端正文或完整日志进入 Zustand。
- 在 async worker 上直接执行长阻塞 Win32/文件/CPU 操作。
- `useEffect` 创建 Listener/Timer/实例却没有对称 cleanup。
- 把取消按钮实现为只隐藏 UI。
- 修改已经发布的 migration 文件。
- Rust 与 TypeScript 手工复制相同 DTO。
- 前端根据错误 message 字符串判断业务分支。
- 用 `unwrap()`/`expect()` 处理可预期运行时错误。
- 为“未来跨平台”在当前切片实现无需求的平台代码。
- 为复用创建具备大量布尔参数的万能组件/万能 Service。
- 混用 npm、npx、Yarn、Bun、多个锁文件或不同来源的 `node_modules`。
- 在业务组件硬编码 HEX/RGB/OKLCH 或 Tailwind 固定主题色。
- 以降低类型检查、关闭 CSP 或扩大 Capability 解决开发问题。

## 12. 常见场景决策表

| 场景 | 默认决策 |
|---|---|
| 查询一次系统快照 | Typed Command + TanStack Query |
| 持续终端/日志输出 | TaskRegistry + bounded Channel + 直接渲染器/虚拟列表 |
| 低频窗口通知 | 定向 Event + 对称 unlisten |
| 可缓存后端数据 | Query，不复制进 Zustand |
| 跨页面 UI 状态 | 小而专一的 Zustand slice |
| 大文件处理 | Rust 分块 + 取消 + 阻塞/CPU 隔离 |
| 用户路径 | 受控选择器 + Rust Scope/规范化校验 |
| 危险系统写入 | 预检/Diff → 明确确认 → 幂等执行 → 恢复信息 |
| 管理员操作 | 短生命周期白名单 Helper |
| 新平台能力 | Platform trait + Windows adapter，按需求添加其他实现 |
| 新表/字段 | 追加 SQLx migration + 空库/升级测试 |
| 新 IPC DTO | Rust 定义 → 自动生成 TS → 调用方及现有 Mock 同批更新 |
| 新重型 UI 包 | 路由/Feature 懒加载 + bundle/启动测量 |

## 13. 基准垂直切片示例：终止进程

这个示例展示五维规范如何融合，不代表当前立即实现。

### 13.1 用户流程

```text
端口/进程列表选择目标
→ 后端预检进程仍存在并返回 PID、路径、启动时间、权限需求
→ UI 展示准确目标与影响
→ 用户确认
→ terminate_process(requestId, processIdentity)
→ 后端再次核对 identity，执行并等待终态
→ UI 精确刷新目标行
```

### 13.2 五维落实

- 开发节奏：只实现 Windows 本地普通进程终止，不同时实现远程主机和服务管理。
- 开发效率：Request/Response/Error 从 Rust 生成 TS；前端由 pnpm 管理并通过类型检查/生产编译，可选 Mock 覆盖典型结果。
- 稳定性：请求带 mutation ID；重复请求返回同一终态；等待退出有超时。
- 安全：不接受 executable/命令字符串；PID 与启动时间共同校验，避免 PID 复用误杀；高权限场景走 Helper。
- 性能：列表刷新为一次快照或精确失效，不在每个进程上单独轮询。

## 14. 规范演进

出现以下情况必须更新本文或新增 ADR：

- 更换 IPC 生成器、状态库、数据库或终端方案。
- 引入远程 WebView 内容或远程 Tauri API。
- 引入提权 Helper、自动更新、第三方插件协议。
- 支持新的桌面平台。
- 改变任务状态机、错误 Envelope 或 migration 策略。
- 性能测试证明当前批处理/虚拟化规则需要调整。

规范更新需说明：背景、决策、替代方案、迁移影响、安全影响和回滚方式。

## 15. 官方依据

- [Tauri Security：WebView 与 Rust 信任边界](https://v2.tauri.app/security/)
- [Tauri Runtime Authority](https://v2.tauri.app/security/runtime-authority/)
- [Tauri Capabilities](https://v2.tauri.app/security/capabilities/)
- [Tauri Permissions](https://v2.tauri.app/security/permissions/)
- [Tauri Command Scopes](https://v2.tauri.app/security/scope/)
- [Tauri CSP](https://v2.tauri.app/security/csp/)
- [Tauri：Calling Rust from the Frontend（Command、Channel、Event）](https://v2.tauri.app/develop/calling-rust/)
- [Tauri Sidecar](https://v2.tauri.app/develop/sidecar/)
- [React：Lifecycle of Reactive Effects](https://react.dev/learn/lifecycle-of-reactive-effects)
- [React：You Might Not Need an Effect](https://react.dev/learn/you-might-not-need-an-effect)
- [Tokio：Graceful Shutdown](https://tokio.rs/tokio/topics/shutdown)
- [Tokio：Bridging with sync code](https://tokio.rs/tokio/topics/bridging)
- [Tokio `spawn_blocking`](https://docs.rs/tokio/latest/tokio/task/fn.spawn_blocking.html)
- [Cargo：Rust version](https://doc.rust-lang.org/stable/cargo/reference/rust-version.html)
- [Cargo：Dependency Resolution and Cargo.lock](https://doc.rust-lang.org/cargo/reference/resolver.html)
- [tauri-specta](https://github.com/specta-rs/tauri-specta)
