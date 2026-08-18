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
- TypeScript 必须 strict，禁止无理由 `any`、`@ts-ignore` 和手写 Rust DTO；重型功能按需加载，长列表虚拟化。
- Zustand 只存跨页面 UI 状态，TanStack Query 管后端数据；终端正文、日志流不得进入全局 React state。
- UI 只使用 `DESIGN.md` 语义令牌并支持 Light/Dark/System；禁止硬编码主题色或混用间距、圆角、阴影体系。
- Effect、Listener、Timer、xterm/CodeMirror 实例必须有对称 cleanup；组件不得直接调用裸 `invoke()`。

## IPC 与后端规范

- Rust DTO 是契约源，使用 Serde + Specta/tauri-specta 生成 TypeScript；契约、调用方和现有 Mock 同批更新。
- 一次请求/响应用类型化 Command；终端、日志、AI、扫描等有序高频流用有界 Channel；Event 仅用于低频通知。
- Command 保持薄；Rust 重新校验全部 WebView 输入，统一返回稳定错误码、`requestId` 和脱敏消息。
- 长任务纳入 TaskRegistry，明确所有者、状态机、CancellationToken、超时、幂等、背压和退出清理。
- 禁止 async worker 直接执行阻塞 Win32/文件/CPU 工作；使用受限 `spawn_blocking`、Semaphore 或专用线程池。
- SQLite 只由 Repository 访问，短事务、WAL、foreign keys、busy timeout；禁止前端任意 SQL。

## 配置与安全

- 非敏感配置类数据允许存入应用配置文件或 SQLite；必须类型化、版本化、校验未知/非法字段，并采用原子写入与可恢复策略。
- 密码、Token、AI Key、私钥口令存 Credential Manager/DPAPI，不进配置文件、前端状态、普通 SQLite、日志或提交。
- WebView 是低信任边界；Capabilities、Permissions、Scopes、CSP 按窗口和功能最小化，默认不开放远程 Tauri API。
- 禁止任意 Shell、任意路径、任意 SQL 和宽泛 shell/fs 权限；路径需校验 Scope、重解析点、UNC 与越界访问。
- 主程序不得常驻管理员权限；高权限动作使用短生命周期白名单 Helper，并提供预检、确认、备份/恢复和审计。

## 代码风格

- Rust 使用固定 stable、rustfmt、Clippy；生产路径禁止用 `unwrap/expect/panic` 处理可预期错误，`unsafe` 需最小封装和 Safety 说明。
- TS/React 使用语义命名、可辨识联合和穷尽检查；组件单一职责，不建万能 Store、Service、组件或无边界 `utils`。
- 注释解释原因与约束；不修改无关格式、不顺手清理旧代码，重叠改动先停下说明，不覆盖用户工作。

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

- 需要用户手动执行的命令必须在交互结果中完整展示。
- 安装、构建和前端检查前确认在 Windows CMD 使用项目唯一 pnpm；前端默认运行语法/类型检查，可按风险补充 Lint、单测和构建，不以浏览器自动化为默认门禁。
- 后端按风险运行 fmt、Clippy、Cargo test、migration 和 Windows 平台验证；不得把构建通过等同视觉验收。
- 验证结束必须关闭本任务启动的服务、端口、后台进程、浏览器和持续终端，并检查 PID/端口已释放；不得擅停原有共享服务。
- 测试环境真实接口/数据库可用环境变量连接且必须与生产隔离；凭据不得出现在代码、日志或提交。
- 禁止调用真实支付、生产接口/数据库或外部 AI，除非用户明确授权并提供隔离环境。
- 每次交付说明改动范围、执行命令、通过/失败数量、未验证项、保留进程和已知风险。
