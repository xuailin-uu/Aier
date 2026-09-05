# 终端资产管理

本切片合并终端菜单中的本地终端与 SSH，用资产树与资产表格替换原会话工作台。SSH 仅保存连接配置，实际连接、认证、SFTP、延迟探测留待后续切片。

## 交互

- 左侧资产树支持多级目录、名称/Host/User 搜索、定位选中项、全部收缩；创建按钮支持鼠标悬停和键盘打开菜单。
- 中间固定“资产列表”标签显示当前目录的表格，搜索时查询全部资产；名称、Host、User、创建时间、到期时间可排序。树中单击目录、表格中双击目录进入，面包屑可返回祖先或根目录。
- 树和表格共用选中项，右键菜单包含新标签页打开、编辑、克隆、删除、重命名、刷新。新标签页打开仅对本地终端启用；目录可进入，SSH 双击编辑配置。
- 本地资产保存 Shell、启动目录、名称和备注。打开资产新建独立标签，保留已有会话；资产删除或编辑不影响已打开会话。
- SSH 保存 Host、端口、User、可选到期时间及备注；没有密码或私钥口令字段，没有网络探测或连接副作用。
- 编辑时可移动资产到其他目录；禁止目录移动到自己或后代。克隆目录复制完整子树并生成新标识与无冲突名称。删除目录需确认子项数量。
- 资产视图收起文件树，终端视图恢复右侧文件树及分屏。默认资产页不启动 Shell，切换列表不会关闭正在运行的终端。
- 表格支持 Enter 打开、空格选中、F2 重命名、Shift+F10 上下文菜单；Ctrl+F 聚焦列表搜索。树复用组件的方向键导航。

## 组件复用

先检查项目组件，并按规范评估 [shadcn/ui](https://ui.shadcn.com/docs/components)、[Kibo Tree](https://www.kibo-ui.com/components/tree) 和 [Chánh Đại](https://chanhdai.com/components/elastic-slider)。菜单、Select、ConfirmDialog、Resizable 复用项目现有 shadcn/Radix 组件，编辑窗复用项目 Radix Dialog 布局。Table 采用 [shadcn Table](https://ui.shadcn.com/docs/components/radix/table) 并组合已安装的 TanStack Virtual。

shadcn 当前无专用 Tree；Kibo Tree 主要面向组合式展开内容，本切片需要有界虚拟滚动、键盘导航和定位滚动，因此复用已安装的 [Ant Design Tree](https://ant.design/components/tree/)，不新增包。组件颜色、字体与状态在资产边界内映射项目语义令牌，适配 Light/Dark/System。

## 契约与存储

- Rust `modules/terminal_assets.rs` 是 DTO 和校验规则源；Serde 拒绝未知字段，Specta 生成前端类型。
- `list_terminal_assets` 读取资产；`mutate_terminal_asset` 支持 create/update/rename/clone/delete，携带 `expectedRevision` 防止过期视图覆盖新更改。
- Commands 只调度，文件读写在全应用现有 4 个阻塞操作预算内执行；Repository 串行化读改写，domain 应用变更并检查目录结构、名称、目标类型和字段长度。
- 非敏感配置位于应用数据目录 `terminal-assets/assets-0.json` 与 `assets-1.json`。版本为 1，最多 2048 项、16 层，每个快照最多 16 MiB。
- 写入固定临时文件，flush/sync 后原子重命名到轮换槽；成功快照最多两个，临时文件最多一个。新槽写入失败保留前一有效槽；启动读取最新有效槽，两槽都损坏时报告错误并阻止覆盖。未修改 SQL migration。
- 删除配置不可通过 UI 撤销；文件中的上一有效版本用于损坏恢复。配置文件只包含本机资产信息，不是凭据存储；后续认证需单独接入 Credential Manager/DPAPI。
- 无新增后台常驻任务、计时轮询或网络进程。树/表格窗口化渲染；Observer、定位帧、菜单关闭 Timer 有对称清理。终端仍沿用原会话资源预算与释放协议。

## 验证命令

本次前端验证在已有 WSL Node 24.18.0 / pnpm 11.14.0 / 同一 pnpm store 中执行，不生成 Windows 桌面发行产物。

```sh
pnpm install --frozen-lockfile
pnpm typecheck
pnpm test src/features/local-terminal src/stores/workspace-tabs-store.test.ts
pnpm build
cargo fmt --manifest-path src-tauri/Cargo.toml --all -- --check
cargo test --manifest-path src-tauri/Cargo.toml --no-default-features --features binding-export --lib terminal_assets -- --nocapture
cargo clippy --manifest-path src-tauri/Cargo.toml --no-default-features --features binding-export --lib -- -D warnings
pnpm bindings:check
git diff --check
```

库测试 11 项、前端相关测试 72 项通过；类型检查、生产构建和 Rust 格式检查通过。严格 `--all-targets` Clippy 存在任务外既有告警：`port_processes/service.rs` 的 `default_constructed_unit_structs`，以及 `ai/chat.rs` 测试里的 `cloned_ref_to_slice_refs` 和 `useless_conversion`。未修改这些模块。使用以下命令，仅对已有的非 Windows 单元结构体告警放行后，库 Clippy 通过：

```sh
cargo clippy --manifest-path src-tauri/Cargo.toml --no-default-features --features binding-export --lib -- -D warnings -A clippy::default_constructed_unit_structs
```

无桌面特性时默认 Cargo test 仍会编译桌面二进制入口，因此本次后端测试显式使用 `--lib`。Vite 仍提示部分其他分包超过 500 kB；终端资产入口与 xterm 已分为独立按需加载分包。未进行 Windows 实机视觉/ConPTY 验收，不据此宣称性能提升或无泄漏。

Windows 手动验收应在 Windows 文件系统中的仓库及 Windows CMD 使用同一套 Windows Node/pnpm，从锁文件安装，再执行：

```cmd
pnpm install --frozen-lockfile
pnpm typecheck
pnpm build
pnpm tauri:dev
```

检查目录增删改/移动/克隆、搜索与定位、重启恢复、Light/Dark/System、键盘菜单、本地资产打开与关闭、切换列表保持终端会话、右侧文件树与分屏；退出后检查任务创建的进程释放。SSH 连接不在本次验收范围。
