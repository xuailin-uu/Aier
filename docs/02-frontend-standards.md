# 前端技术规范

> 技术基线：React + TypeScript + Vite  
> 适用范围：`src/` 下全部前端代码  
> 规范级别：后续开发与代码审查的强制依据  
> 最后更新：2026-08-18

## 1. 规范用语

- **必须/禁止**：合并前必须满足；例外需要 ADR 或规范维护者明确批准。
- **应该/不应该**：默认遵循；偏离时必须在变更说明中写明原因。
- **可以**：按场景选择，不形成默认依赖。

整体选型和跨端规则见：[项目整体技术栈方案](./01-technology-stack.md)、[Rust + React + Tauri 最佳实践规范](./04-rust-react-tauri-best-practices.md) 与根目录 [DESIGN.md](../DESIGN.md)。

## 2. 前端职责边界

前端负责：

- 应用外壳、导航、标签、布局与交互。
- 展示后端返回的数据和任务状态。
- 输入体验、即时格式校验和危险操作确认界面。
- UI 级缓存、筛选、排序、选择和乐观反馈。
- xterm.js、CodeMirror 等前端渲染器的生命周期。

前端不负责：

- 判断系统操作最终是否被授权。
- 拼接并执行任意 Shell 命令。
- 直接读写任意文件、注册表、服务或系统环境变量。
- 直接执行 SQLite SQL。
- 长期保存密码、AI Key、Token 或私钥口令。
- 持有终端子进程、扫描器、日志 Tail 等系统任务的真实所有权。

所有 WebView 输入在 Rust 端仍必须被视为不可信。

## 3. 目录与模块边界

```text
src/
├── app/                         # Provider、Router、应用启动
├── routes/                      # 页面级装配，不承载底层业务逻辑
├── components/
│   ├── ui/                      # shadcn/Radix 基础组件
│   └── shell/                   # AppShell、TitleBar、Sidebar 等
├── features/
│   └── <feature>/
│       ├── api/                 # 对生成 IPC client 的功能包装
│       ├── components/
│       ├── hooks/
│       ├── model/               # 纯前端派生模型
│       ├── schemas/             # 表单/输入 Zod schema
│       ├── stores/              # 仅该功能需要的 UI 状态
│       ├── mocks/
│       └── index.ts             # 功能公共出口
├── lib/
│   ├── ipc/
│   │   ├── bindings.ts          # 自动生成，禁止手改
│   │   ├── client.ts            # 统一 client 门面
│   │   └── errors.ts
│   ├── query/
│   ├── validation/
│   └── test/
├── stores/                      # 真正跨功能的 UI 状态
└── styles/
    └── tokens.css               # DESIGN.md 的令牌实现
```

边界规则：

- 功能模块只能通过对方的 `index.ts` 公共出口依赖，不得跨目录深层导入内部文件。
- `components/ui` 不得依赖具体业务功能。
- `routes` 负责组合 Feature，不直接调用裸 Tauri `invoke()`。
- 跨功能共享代码只有在至少两个真实调用方出现且语义稳定后才能上移。
- 禁止创建无边界的 `utils.ts`、`helpers.ts` 或超大 `common/` 目录。
- 平台差异应由 Rust 返回能力描述或统一 DTO，禁止在组件中散布 `navigator.platform` 判断。

### 3.1 pnpm 包与模块管理

pnpm 是本项目唯一允许的前端包管理器。

必须：

- `package.json` 使用精确的 `packageManager: "pnpm@<version>"`。
- Node 版本由根目录 `.node-version` 固定。
- 仓库只保留根目录一个 `pnpm-lock.yaml`，并提交到 Git。
- 安装使用 `pnpm install --frozen-lockfile`。
- 添加运行时依赖使用 `pnpm add <package>`，开发依赖使用 `pnpm add -D <package>`。
- 删除依赖使用 `pnpm remove <package>`，执行本地二进制使用 `pnpm exec <command>`。
- 一次性工具仅允许 `pnpm dlx <package>@<明确版本>`；不得使用未固定版本的 `latest`。
- `node_modules/` 必须在 `.gitignore` 中，并且只能由锁定版本的 pnpm 生成。

禁止：

- 使用 `npm install`、`npm run`、`npx`、Yarn、Bun 或其他包管理器。
- 出现 `package-lock.json`、`npm-shrinkwrap.json`、`yarn.lock`、`bun.lock`、`bun.lockb` 或子目录锁文件。
- 提交、复制、缓存进仓库、手工编辑或跨包管理器复用 `node_modules`。
- 手工编辑 `pnpm-lock.yaml`。
- 在没有真实使用点时安装大型 UI、工具或状态依赖。
- 为同一职责引入多个库。

若发现其他包管理器的锁文件或其生成的 `node_modules`，必须先停止安装，清理冲突产物后再执行 `pnpm install --frozen-lockfile`。不得在混合依赖树上继续开发。

## 4. TypeScript 规范

### 4.1 编译设置

必须启用严格模式，至少包括：

```json
{
  "compilerOptions": {
    "strict": true,
    "noUncheckedIndexedAccess": true,
    "exactOptionalPropertyTypes": true,
    "noImplicitOverride": true,
    "useUnknownInCatchVariables": true,
    "noFallthroughCasesInSwitch": true
  }
}
```

### 4.2 类型规则

- 禁止使用无理由的 `any`；边界数据先用 `unknown`，再缩窄。
- IPC Request/Response/Error 类型以 Rust 生成文件为事实来源，禁止手写镜像接口。
- UI 特有类型可在 Feature 内定义，但不得伪装成后端 DTO。
- 状态机和流事件必须使用可辨识联合类型，`switch` 必须穷尽检查。
- ID 使用语义名，如 `TaskId`、`TerminalSessionId`，避免在业务层到处传裸 `string`。
- 时间在 IPC 中使用明确格式：UTC RFC 3339 字符串或约定的 Unix 毫秒；字段名需体现语义。
- 字节数、持续时间、端口、PID 等字段不得只靠模糊的 `number` 名称表达单位。

示例：

```ts
type TaskEvent =
  | { type: "started"; taskId: string }
  | { type: "progress"; taskId: string; completed: number; total?: number }
  | { type: "completed"; taskId: string }
  | { type: "failed"; taskId: string; error: AppError };

function assertNever(value: never): never {
  throw new Error(`Unexpected variant: ${JSON.stringify(value)}`);
}
```

## 5. IPC 访问规范

### 5.1 唯一入口

- 组件、Hook 和 Store 禁止直接导入 Tauri 的裸 `invoke`。
- 所有 Command 通过生成的 `bindings.ts` 和 `lib/ipc/client.ts` 调用。
- `client.ts` 负责错误归一化、request ID、超时策略接入和测试替换点。
- 自动生成文件禁止手改；CI 必须验证重新生成后无 Diff。

推荐调用链：

```text
Component
  → feature hook/query
  → feature api
  → typed IPC client
  → generated binding
  → Tauri Command
```

### 5.2 Query 与 Mutation

- 只读、可缓存 Command 使用 TanStack Query。
- 写操作使用 Mutation；成功后精准失效相关 Query，不得清空全部缓存。
- Query key 使用集中工厂，必须包含影响结果的筛选、分页和 scope。
- 轮询只在页面可见且功能激活时运行；后台/失焦时降频或暂停。
- 用户主动取消与超时必须传播到 Rust 的任务取消接口，不能只隐藏 Loading。
- 危险 Mutation 不做隐式自动重试。

### 5.3 Channel 与 Event

- 终端、日志、AI 和扫描进度使用 Channel。
- Channel 回调只做轻量入队；按帧或时间片批量刷新视图。
- xterm 输出直接送入 `terminal.write()`，正文不得经过 React state。
- 低频 Event 监听必须在 Effect 清理函数中调用 `unlisten`。
- React Strict Mode 下重复执行 setup/cleanup 后必须仍然正确。
- 每个订阅必须明确所有者：组件、Feature Controller 或应用级 Service。
- 会创建进程、PTY、Watcher 或服务的 Effect 必须把启动延后到 Strict Mode 探测 setup/cleanup 之后，并由后端业务唯一键再次防重；只依赖前端布尔值不能作为唯一性保证。
- 组件 cleanup 必须立即停止回调、Observer、AnimationFrame、Timer 和本地缓冲，并调用可等待终态的后端关闭命令；不得用无法观察完成状态的 fire-and-forget 后端清理实现。

示例：

```ts
useEffect(() => {
  let disposed = false;
  let unlisten: undefined | (() => void);

  void subscribeToTask(taskId, (event) => {
    if (!disposed) enqueueTaskEvent(event);
  }).then((cleanup) => {
    if (disposed) cleanup();
    else unlisten = cleanup;
  });

  return () => {
    disposed = true;
    unlisten?.();
  };
}, [taskId]);
```

## 6. 状态管理分层

按以下顺序选择状态容器：

| 状态类型 | 首选位置 | 示例 |
|---|---|---|
| 单组件临时状态 | `useState`/`useReducer` | Popover 开关、当前输入 |
| URL/导航状态 | Memory Router | 当前功能页、可恢复导航 |
| 服务端/后端数据 | TanStack Query | 进程列表、端口、设置 |
| 跨页面 UI 状态 | Zustand | 标签页、布局、主题、密度 |
| 表单状态 | React Hook Form | SSH、代理、设置表单 |
| 高频外部缓冲 | 外部对象/专用 Controller | xterm 缓冲、日志 ring buffer |

禁止：

- 把 Query 数据复制进 Zustand 并手动同步。
- 把可以计算的派生值保存为第二份状态。
- 使用一个全局 Store 承载所有业务。
- 在 Store 中保存不可序列化且没有销毁协议的系统资源句柄。
- 把每个流事件触发成应用级状态更新。

Zustand selector 必须尽量窄；组合对象时使用稳定引用或浅比较，避免无关更新。

## 7. 组件与设计系统

### 7.1 组件层次

1. Radix UI：交互与可访问性原语。
2. shadcn/ui：项目内可维护的基础组件源码。
3. 桌面组件层：`AppShell`、`DataGrid`、`FilterBar`、`InspectorPanel`、`PermissionDialog` 等。
4. Feature 组件：具体功能组合。

禁止在多个页面复制同一组 Tailwind 字符串来模拟组件。出现两处真实重复且交互一致时，应提取桌面组件或 Variant。

### 7.2 设计令牌

根目录 [DESIGN.md](../DESIGN.md) 是视觉和设计令牌的单一事实来源，`src/styles/tokens.css` 负责实现。

- 令牌只分基础、语义、少量专用三层，禁止继续堆叠主题抽象。
- Light/Dark 通过根节点 `data-theme` 替换语义变量；组件不得自行判断主题。
- 业务组件只能使用 `background`、`foreground`、`primary`、`border`、`success` 等语义令牌。
- Sidebar、Table、Terminal、CodeMirror 等确有独立表面语义时使用 DESIGN.md 中的专用令牌。
- 禁止在业务组件使用 HEX、RGB、OKLCH 或 Tailwind 固定色，如 `bg-zinc-*`、`text-slate-*`。
- 必须同时支持舒适和紧凑密度，共享相同组件和状态规则。
- 新令牌必须证明现有语义不能表达；禁止为单个页面或单个组件增加一套颜色。

### 7.3 可访问性与桌面交互

- 所有操作必须有键盘路径；命令面板和数据表格尤其需要焦点管理。
- 图标按钮必须提供可访问名称和 Tooltip。
- Dialog 打开后焦点进入，关闭后返回触发点。
- 危险确认必须明确对象、影响和是否可恢复，不能只写“确定吗”。
- 不仅使用颜色表达状态；错误、警告和成功应同时有文字/图标。
- 尊重 `prefers-reduced-motion`。
- 自绘标题栏中的拖拽区和按钮区必须明确分离。

## 8. 表单与输入

- React Hook Form 管理表单，Zod 提供前端交互校验。
- Request DTO 与表单模型可不同；通过显式 mapper 转换。
- 提交中锁定重复提交，后台同时使用幂等键或业务幂等语义。
- 字段错误、表单错误、系统错误分层展示。
- 敏感字段默认掩码，不进入日志、URL、Zustand persist 或错误详情。
- 路径选择优先使用受控文件选择器；手输路径仍由 Rust 端规范化和授权。
- 对可能破坏数据的操作展示变更 Diff、备份策略和恢复入口。

## 9. 错误、空状态与反馈

前端统一消费 `AppError`：

```ts
type AppError = {
  code: string;
  message: string;
  retryable: boolean;
  requestId: string;
  field: string | null;
};
```

规则：

- 业务分支根据稳定 `code` 判断，不解析 `message`。
- 面向用户的文案应具体、可操作；技术详情可折叠展示并包含 request ID。
- 错误 Toast 不能替代页面内错误状态；长任务失败应保留上下文和重试入口。
- 列表必须区分首次加载、后台刷新、空数据、筛选无结果和加载失败。
- 可重试只用于安全、幂等操作；危险写操作默认不自动重试。
- Error Boundary 用于渲染故障，不用于吞掉业务错误。

## 10. 高频界面性能

### 10.1 基本规则

- 超过约 200 行且持续增长的列表默认评估虚拟化；日志和文件搜索必须虚拟化。
- 数据刷新优先做增量或局部替换，避免重建整棵大对象树。
- 对高频流以 16–50ms 时间窗或合理字节阈值批量提交，具体值通过测量调整。
- 进程/端口采样默认不高于用户可感知所需频率，页面不可见时暂停或降频。
- 过滤大型数据集应使用 memoized model、Worker 或后端过滤，依据实际剖析决定。
- 重型功能、CodeMirror、xterm 和图表按路由/功能懒加载。

### 10.2 React 规则

- 先通过正确的状态归属和组件边界解决更新问题，再使用 `memo`/`useMemo`。
- 禁止无测量依据地遍地 `useMemo`、`useCallback`。
- Effect 只用于与外部系统同步，不用 Effect 计算普通派生状态。
- 所有定时器、监听器、订阅和外部实例都必须有清理逻辑。
- 列表项使用稳定业务 ID，禁止用索引作为可变列表 key。
- 不在 render 中执行 IPC、写 Store 或启动异步任务。

### 10.3 性能初始预算

以下为首版监控目标，不是对未经测量代码的猜测：

| 指标 | 初始目标 |
|---|---|
| 普通点击到视觉反馈 | 100ms 内 |
| 筛选/输入时主线程长任务 | 避免超过 50ms |
| 进程/端口列表常规刷新 | 不造成明显焦点丢失或滚动跳动 |
| 终端持续输出 | 不逐字触发 React render |
| 初始路由 | 不加载未访问的终端/编辑器重型包 |
| 终端待发送输入 | 每窗格最多 16K 字符，单批最多 4K 字符 |
| 命令输出快照 | 每命令最多 128KiB，单窗格首屏最多加载 50 条 |
| 文件浏览路径历史 | 每个已挂载文件浏览器最多 50 条；前进后退只复用该有界历史，不预读相邻目录 |
| 文件目录表格 | 只渲染当前目录并使用虚拟列表；汇总仅遍历当前响应一次，不递归读取子目录 |
| 文件夹大小统计 | 同一文件浏览器最多发起 1 个；完成、失败或卸载后解除加载状态，列表加载时禁止自动统计 |

### 10.4 每项功能实现的性能门禁

所有功能实现都要检查[后端规范第 16.1–16.3 节](./03-backend-standards.md#161-启动与页面耗时)，结合[逐页实施表](./WebView2资源释放与后台任务优化实施计划表.md)记录受影响的入口和生命周期。新增页面、子页、对话框、分屏及隐藏消费者须补齐对应场景。功能交付附原始证据、前后对照、通过、失败和未验证项。

- 可见时仅渲染当前主页面与用户打开的分屏。进入设置只渲染当前子页。检查首次可操作、切换、返回、共享查询去重和实际响应。
- 隐藏时核对定时器、动画、观察器、查询、Worker、编辑器、图表和原生子视图的停止或释放。保留任务所需的最小消费者须说明原因、所有者和解除条件。
- 恢复时核对定位、草稿、未提交事务、授权、进度及序号，业务操作不得重放。测量须区分私有工作集和私有提交量，结合 IPC、tracing 和实例计数核实回收。没有可用前台样本时标明未验证，遵守可见开窗授权边界。

## 11. Mock 与独立调试（可选）

复杂页面可用 `MockDesktopApi` 提供隔离数据。截图须来自实际页面，注明模拟范围。

使用 Mock 时必须：

- 定义 `DesktopApi` 接口，由 `TauriDesktopApi` 与 `MockDesktopApi` 实现。
- Mock 使用与生成 bindings 相同的 DTO，不另造一套类型。
- Mock 不得放宽生产 CSP/Capability，也不能改变真实错误、取消和权限语义。
- Mock 代码按 Feature 放置，不进入生产 Tauri API 实现。

## 12. 前端验收规范

前端必须先通过依赖一致性、Lint、类型检查和生产构建。

```bash
pnpm install --frozen-lockfile
pnpm lint
pnpm typecheck
pnpm build
```

- `pnpm typecheck` 必须执行严格 TypeScript 检查且零错误。
- `pnpm build` 必须包含 TypeScript 构建检查与 Vite production build，且零错误。
- 禁止通过关闭 strict、扩大 exclude、添加 `@ts-ignore` 或把错误类型改成 `any` 来获得通过。
- 前端实现还必须遵守[AGENTS.md 的组件复用与截图核验要求](../AGENTS.md#组件复用与前端验收强制)。对照 DESIGN.md 核验实际页面、交互状态与主题，留存证据。默认使用桌面视口。

## 13. 安全规范

- 禁止渲染不可信 HTML；确有需求时必须采用经过评审的清洗策略。
- 禁止加载 CDN 脚本、远程 React 页面或启用宽泛 `unsafe-eval`。
- 外部链接必须经过协议和域名策略检查，再交由受控 opener 打开。
- 禁止在 Console、Toast、错误上报或 Query Devtools 中显示密钥。
- Clipboard 内容默认敏感，展示、持久化和自动过期遵循隐私设置。
- 文件拖放只产生候选路径；最终访问范围由 Rust 校验。
- Capabilities 不能为了前端开发方便授予 shell/fs 全局权限。

## 14. 命名与代码风格

- 组件和类型使用 `PascalCase`，函数和变量使用 `camelCase`。
- Hook 以 `use` 开头；Query key 工厂以 Feature 命名。
- 布尔变量使用 `is/has/can/should` 前缀。
- 事件处理器描述行为，如 `handleTerminateProcess`，避免 `handleClick1`。
- 一个组件只承担一个清晰职责；页面装配和复杂业务状态机应拆分。
- 注释解释“为什么”和约束，不逐行翻译代码。
- 禁止无边界 barrel export；Feature 根出口只暴露稳定 API。

## 15. 前端完成定义（Definition of Done）

一个前端切片只有同时满足以下条件才算完成：

- 只使用 pnpm，仓库中不存在其他锁文件或混合 `node_modules`。
- 使用生成 IPC 契约，无手写重复 DTO。
- UI 使用 DESIGN.md 的语义令牌，无硬编码主题色。
- 代码实现符合生命周期、安全、虚拟化和状态管理规范。
- 逐功能完成第 10.4 节性能门禁检查并记录证据，缺证不得宣称通过。
- `pnpm install --frozen-lockfile` 成功。
- `pnpm lint`、`pnpm typecheck` 零错误。
- `pnpm build` 零错误。
- 已记录组件复用依据，按第 12 节完成截图核验并确认合格。

## 16. 代码审查检查清单

- [ ] 已核对本功能的性能门禁、非活动视图回收、状态恢复及后台任务连续性，并列明证据和未验证项？
- [ ] 是否把后端数据错误地复制进 Zustand？
- [ ] 是否只使用 pnpm，并且只有一个 `pnpm-lock.yaml`？
- [ ] `node_modules` 是否仅由 pnpm 管理且未被提交或复制？
- [ ] 是否从组件直接调用裸 `invoke()`？
- [ ] 是否存在未注销 Listener、未清理计时器或外部实例？
- [ ] 高频事件是否导致 React 逐条更新？
- [ ] 是否出现手写后端 DTO、解析错误字符串或滥用 `any`？
- [ ] 危险操作是否显示准确目标、影响和恢复方式？
- [ ] 敏感字段是否可能进入 Store、日志、URL 或缓存？
- [ ] 大型依赖是否按需加载？
- [ ] 颜色、间距、圆角和组件状态是否来自 DESIGN.md？
- [ ] 新共享组件是否有真实复用场景且边界清晰？
- [ ] `pnpm lint`、`pnpm typecheck` 与 `pnpm build` 是否零错误？
- [ ] 能否从参考规范或网页追溯到复用实现和本次实际页面截图，逐项核实结论？

## 17. 官方参考

- [React：Lifecycle of Reactive Effects](https://react.dev/learn/lifecycle-of-reactive-effects)
- [React：You Might Not Need an Effect](https://react.dev/learn/you-might-not-need-an-effect)
- [Tauri：Calling Rust from the Frontend](https://v2.tauri.app/develop/calling-rust/)
- [Tauri Security](https://v2.tauri.app/security/)
- [Tauri CSP](https://v2.tauri.app/security/csp/)
- [TanStack Query](https://tanstack.com/query/latest/docs/framework/react/overview)
- [TanStack Virtual](https://tanstack.com/virtual/latest/docs/introduction)
- [xterm.js](https://xtermjs.org/docs/)
