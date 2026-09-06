# 终端资产管理

本切片合并终端菜单中的本地终端与 SSH，用资产树与资产表格替换原会话工作台。SSH 支持密码、私钥与无凭据认证，并通过真实握手、认证和 session channel 验证连接。交互式 SSH 终端与 SFTP 不属于本切片。

## 交互

- 左侧资产树支持多级目录、名称/Host/User 搜索、定位选中项、全部收缩；创建按钮支持鼠标悬停和键盘打开菜单。
- 中间固定“资产列表”标签显示当前目录的表格，搜索时查询全部资产；名称、Host、User、创建时间、到期时间可排序。树中单击目录、表格中双击目录进入，面包屑可返回祖先或根目录。
- 树和表格共用选中项，右键菜单包含新标签页打开、编辑、克隆、删除、重命名、刷新。新标签页打开仅对本地终端启用；目录可进入，SSH 双击编辑配置。
- 本地资产保存 Shell、启动目录、名称和备注。打开资产新建独立标签，保留已有会话；资产删除或编辑不影响已打开会话。
- 本地终端创建/编辑弹窗包含名称、Shell、工作路径、备注，底部提供测试连接与保存。Shell 选项包含 CMD、Bash、PowerShell 7、Windows PowerShell、WSL；不可用项禁用，Bash 检测 Git 安装位置与 PATH（排除 Windows 旧 WSL bash.exe）。
- SSH 弹窗包含名称、Host、User、Port、认证方式与备注；密码输入使用非受控密码字段，只在本次 IPC 中读取，不进入 React state、Query mutation 缓存或配置明文。已有密码留空保持不变。
- 私钥认证打开“请选择私钥”二级弹窗，按名称、文件名、类型、更新时间展示，每页最多 12 行；支持新建、右键编辑/重命名/删除、双击或 Enter 选择。编辑可替换文件，引用该私钥的资产同步使用替换后的密钥；已被保存资产引用的私钥禁止删除。
- 新建/替换私钥通过系统文件选择器授权路径，保存时在后端解析校验 OpenSSH 或未加密 PEM 私钥；加密 OpenSSH 文件必须提供正确口令。只保留 DPAPI 加密后的标准私钥，不保存口令，不修改或删除原始文件。
- 测试 SSH 实际完成 TCP 连接、SSH 密钥交换、认证与 session channel 创建；只创建并关闭空会话，不运行远端命令。首次遇到主机先显示 SHA256 指纹确认，确认后才发送登录凭据；指纹随资产保存，后续不匹配即拒绝。改变 Host/Port 清除原指纹并重新确认。“不验证”只尝试 SSH none 认证，不会跳过主机校验，也不会将端口可达当作认证成功。
- 本地测试启动无 Profile 的固定退出命令并等待退出，工作目录无效会返回错误；取消与超时先终止测试子进程，再等待回收。已有到期时间在编辑时保留。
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
- 删除配置不可通过 UI 撤销；上一有效版本用于损坏恢复。快照封装 library 与 secrets：library 仅含元数据，secrets 仅含当前 Windows 用户 DPAPI 密文；读取兼容旧版纯资产快照。资产与对应密码/私钥密文在同一次快照中原子提交，失败保留旧值；克隆引用不可变凭据，替换密码不会影响副本。IPC 不返回密文或私钥内容。未修改 SQL migration。
- 没有新增后台常驻任务或轮询。连接测试最多同时 2 项，同一编辑窗口只允许 1 项，纳入 TaskRegistry；网络测试整体超时 15 秒，关闭 socket 后最多等待 2 秒释放屏障，释放失败会阻止继续测试直到重启。窗口卸载和应用退出都取消测试，退出流程等待测试结束。
- 私钥文件最大 256 KiB，最多 128 个；系统文件选择窗口最多 1 个，临时授权最多 8 项、有效期 5 分钟，关闭编辑窗口即撤销。拒绝 UNC、符号链接、重解析点与非普通文件；OpenSSH bcrypt KDF 轮数最多 64，避免恶意文件无界占用 CPU。文件和密钥解析共用全应用 4 个阻塞操作槽，槽满立即报繁忙。
- Rust SSH 依赖固定为 `russh = 0.63.2`（ring/RSA），按其依赖要求将 zeroize 更新为 1.9.0。协议 API 依据 [russh client](https://docs.rs/russh/0.63.2/russh/client/index.html)。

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

检查目录增删改/移动/克隆、搜索与定位、重启恢复、Light/Dark/System、键盘菜单、本地资产打开与关闭、切换列表保持终端会话、右侧文件树与分屏；退出后检查任务创建的进程释放。新增检查：分别测试正确/错误密码、正确/错误/加密私钥、首次主机指纹确认、主机指纹变化、无凭据认证、取消测试、私钥右键管理与重启恢复。真实生产服务器未经授权不得作为测试目标。


## 本次连接能力验证

SSH 协议测试使用进程内隔离 SSH 服务，仅监听 `127.0.0.1:0`，执行实际密钥交换与认证，结束后等待服务退出并检查监听端口不可连接。测试密钥为确定性测试数据，不连接外部主机。覆盖密码、私钥签名、none 认证、主机指纹阻断、session 拒绝、取消回收；存储与文件测试覆盖口令、格式、KDF 上限、引用保护、原文件保留、未授权/过期路径、DPAPI 接口边界与写入失败回滚。

当前验证环境为同一套 WSL Node 24.18.0 / pnpm 11.14.0 / Rust 1.97.1，仅生成 WSL 前端验证产物；不能代替 Windows 原生文件选择器、DPAPI、ConPTY 和 Shell 实机验收，也不能证明用户目标服务器可连接。


本次结果：前端 88 项通过、0 失败；SSH 过滤集 14 项与终端过滤集 31 项均通过，去重后为 39 个 Rust 测试、0 失败。TypeScript、Vite 生产构建、bindings 一致性、fmt、Clippy 与 Windows GNU 目标完整桌面特性编译检查通过。Clippy 沿用前一切片对既有 `default_constructed_unit_structs` 告警的单项豁免；没有新增告警。Vite 保留既有大于 500 kB 分包提示。

复现命令（在当前 WSL 仓库使用同一套 Node/pnpm；交叉编译检查不生成 Windows 发行安装包）：

```sh
pnpm install --frozen-lockfile
pnpm typecheck
pnpm test src/features/local-terminal src/stores/workspace-tabs-store.test.ts
pnpm build
cargo --config 'profile.test.package.tools-desktop.debug=0' test -j 2 --manifest-path src-tauri/Cargo.toml --no-default-features --features binding-export --lib ssh -- --nocapture
cargo --config 'profile.test.package.tools-desktop.debug=0' test -j 2 --manifest-path src-tauri/Cargo.toml --no-default-features --features binding-export --lib terminal
cargo --config 'profile.dev.package.tools-desktop.debug=0' clippy -j 2 --manifest-path src-tauri/Cargo.toml --no-default-features --features binding-export --lib -- -D warnings -A clippy::default_constructed_unit_structs
cargo --config 'profile.dev.package.tools-desktop.debug=0' check -j 2 --manifest-path src-tauri/Cargo.toml --target x86_64-pc-windows-gnu --lib
cargo --config 'profile.dev.package.tools-desktop.debug=0' run -j 2 --manifest-path src-tauri/Cargo.toml --no-default-features --features binding-export --bin export-bindings -- --check
cargo fmt --manifest-path src-tauri/Cargo.toml --all -- --check
git diff --check
```

本任务的测试进程与临时监听端口均已退出；没有启动应用开发服务。环境中已有 Vite 服务（127.0.0.1:1420）未停止。改动保留在 develop，未提交/推送；当前仓库没有配置 origin，无法进行远端同步比较。用户目标 SSH 主机、Windows 文件选择器/DPAPI/Shell 实机运行、明暗主题视觉与性能验收仍未验证。
