# 终端资产管理

本切片合并终端菜单中的本地终端与 SSH，用资产树与资产表格替换原会话工作台。SSH 支持密码、私钥与无凭据认证，并通过真实握手、认证和 session channel 验证连接；已确认主机指纹的 SSH 资产可直接打开交互式终端。SSH 终端的远程文件树使用 SFTP，右键“文件传输”使用终端内的收发协议。

## 交互

- 左侧资产树支持多级目录、名称/Host/User 搜索、定位选中项、全部收缩；创建按钮支持鼠标悬停和键盘打开菜单。
- 中间固定“资产列表”标签显示当前目录的表格，搜索时查询全部资产；名称、Host、User、创建时间、到期时间可排序。树中单击目录、表格中双击目录进入，面包屑可返回祖先或根目录。
- 树和表格共用选中项，右键菜单包含新标签页打开、编辑、克隆、删除、重命名、刷新。目录双击进入；本地终端与 SSH 资产在左侧树、右侧表格中双击或按 Enter 都会新建终端标签，不会打开编辑弹窗。
- 本地资产保存 Shell、启动目录、名称和备注；SSH 资产保存远端连接参数与凭据引用。打开资产新建独立标签，保留已有会话；资产删除或编辑不影响已打开会话。
- 本地终端创建/编辑弹窗包含名称、Shell、工作路径、备注，底部提供测试连接与保存。Shell 选项包含 CMD、Bash、PowerShell 7、Windows PowerShell、WSL；不可用项禁用，Bash 检测 Git 安装位置与 PATH（排除 Windows 旧 WSL bash.exe）。
- SSH 弹窗包含名称、Host、User、Port、认证方式与备注；密码输入使用非受控密码字段，只在本次 IPC 中读取，不进入 React state、Query mutation 缓存或配置明文。已有密码留空保持不变。
- 私钥认证打开“请选择私钥”二级弹窗，按名称、文件名、类型、更新时间展示，并在有界列表内直接滚动；支持新建、右键编辑/重命名/删除、双击或 Enter 选择。编辑可替换文件，引用该私钥的 SSH 资产同步使用替换后的密钥；已被保存资产引用的私钥禁止删除。
- 新建/替换私钥通过系统文件选择器授权路径，保存时在后端解析校验 OpenSSH 或未加密 PEM 私钥；加密 OpenSSH 文件必须提供正确口令。只保留 DPAPI 加密后的标准私钥，不保存口令，不修改或删除原始文件。
- 测试 SSH 实际完成 TCP 连接、SSH 密钥交换、认证与 session channel 创建；只创建并关闭空会话，不运行远端命令。首次遇到主机先显示 SHA256 指纹确认，确认后才发送登录凭据；指纹随资产保存，后续不匹配即拒绝。改变 Host/Port 清除原指纹并重新确认。“不验证”只尝试 SSH none 认证，不会跳过主机校验，也不会将端口可达当作认证成功。
- 打开 SSH 资产时，后端从受保护存储读取凭据，再次核对已确认指纹，申请 `xterm-256color` PTY 和交互式 Shell；密码、私钥内容不返回 WebView。远端输出复用现有 xterm 标签页，支持输入、Ctrl+C、窗口尺寸同步、分屏和关闭回收。未确认指纹或已过期资产会拒绝启动。
- 本地测试启动无 Profile 的固定退出命令并等待退出，工作目录无效会返回错误；取消与超时先终止测试子进程，再等待回收。已有到期时间在编辑时保留。
- 编辑时可移动资产到其他目录；禁止目录移动到自己或后代。克隆目录复制完整子树并生成新标识与无冲突名称。删除目录需确认子项数量。
- 资产视图收起文件树，终端视图恢复右侧文件树及分屏；SSH 终端通过同一会话的有界 SFTP 通道浏览远端目录，并在远端 Bash 支持集成时跟随 `cd` 同步。默认资产页不启动 Shell，切换列表不会关闭正在运行的终端。
- 表格支持 Enter 打开、空格选中、F2 重命名、Shift+F10 上下文菜单；Ctrl+F 聚焦列表搜索。树复用组件的方向键导航。

## 文件传输与目录跟随

- 终端右键“文件传输”在连接就绪后可用。本地窗格打开文件树，SSH 窗格使用当前交互通道收发文件，同一会话一次只能进行一项传输。YMODEM 对端需有兼容的接收端（如 rb）或发送端（如 sb），XMODEM 和 XMODEM-1K 对应 rx 和 sx。两端方向相反，协议须匹配。日常远程上传、下载可直接使用“远程文件”面板，要求服务器开放 SFTP 且账号拥有相应读写权限。
- 远端允许 SSH exec，支持 sh、Bash 与 /dev/fd 时，宿主通过单独的文件描述符加载交互式 Bash 初始化脚本，保留 .bashrc 和原有提示符钩子，无需向远端主目录上传脚本。每次提示符返回时读取带本会话标识的实际工作目录。只有收到有效路径后，文件树才启用“设为当前目录”。若服务器拒绝 exec，保留普通 Shell 和独立文件浏览能力。
- 依据《DeepAgent 与 Langchain 框架开发技术参考文档》第 14、15 节、《DeepAgent 框架开发常见生产实践》第 5 节和《本地编程智能体前端约束》第 2 节，沿用 Rust 对会话和有序 Channel 的管理。此处操作交互式 SSH 终端，不涉及 Agent 沙盒或模型工具。前端按会话处理目录变更，旧的启动响应不能覆盖已确认的目录。首次目录请求未完成时发生多次切换，完成后需再读取最新位置。验证覆盖只读主目录、带引号和中文的路径、切换失败、返回上级、返回上一目录及重连。

## AI 对话项目选择 SSH 目录

项目创建窗从资产库列出已保存的 SSH 资产，显示名称、用户、主机和端口。选择“测试连接”后，Rust 用资产已有的认证方式建立短连接，从账号登录目录列出子文件夹（含隐藏目录）。用户可以直接进入、返回上一级或输入绝对路径后按回车。“使用此文件夹”只确认当前读取成功的目录，取消保留原选择。创建项目时再次核对远端真实路径，并保存资产 ID、端点、账号、路径和已校验的主机公钥信息。资产不存在、过期、未确认指纹或主机指纹不匹配时拒绝操作。

- 《TypeScript 版本 DeepAgent 与 Langchain 框架开发技术参考文档》第 14 节和《TypeScript 版本 DeepAgent 框架开发常见生产实践》第 3、4 节将凭据和执行环境生命周期交给宿主。原流程从运行中的终端取公钥，再通过系统 OpenSSH 读目录，无法直接使用资产的密码或受保护私钥。现在由 ssh.rs 复用终端的认证与连接释放逻辑，remote_projects.rs 复用任务注册、并发槽和独立执行通道。目录读取要求服务端允许 SSH exec 并提供 sh，无需创建交互式终端。已绑定项目可复用相同端点、账号和已校验公钥的在线连接，离线时用保存的资产重新认证。命令发送后断线保留执行结果未知的回执，不自动重放。
- 《基于 Deep Agents TypeScript 的本地编程智能体前端约束》第 2 节要求前端消费宿主契约。目录选择是一次请求对应一次列表的交互，沿用类型化 IPC 和 TanStack Query，不启动模型或变更 Agent SDK。验收在无运行终端、无系统 SSH Agent 的隔离环境中检查资产列表、登录目录、下钻、绑定和项目文件读取，再检查已有终端复用与断线恢复。界面另外核对取消、错误恢复、切换资产、长列表键盘导航和颜色选择。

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
- 没有新增后台常驻轮询。连接测试最多同时 2 项，同一编辑窗口只允许 1 项，纳入 TaskRegistry；网络测试整体超时 15 秒，关闭 socket 后最多等待 2 秒释放屏障，释放失败会阻止继续测试直到重启。交互式 SSH 与本地终端共享最多 8 个活动会话，SSH 每会话使用 64 项有界输入队列、8 项协议通道缓冲和 30 秒 keepalive；窗口卸载、标签关闭和应用退出都会取消并有界等待连接释放。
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

全量 Rust 测试 238 项、前端测试 372 项通过；类型检查、生产构建、bindings 一致性、Rust 格式检查和 Windows GNU 目标编译通过。严格 `--all-targets` Clippy 存在任务外既有告警：`port_processes/service.rs` 的 `default_constructed_unit_structs`，以及 `ai/chat.rs` 测试里的 `cloned_ref_to_slice_refs` 和 `useless_conversion`。未修改这些模块。仅对这 3 项既有告警放行后，完整 Clippy 通过：

```sh
cargo clippy --manifest-path src-tauri/Cargo.toml --all-targets -- -D warnings -A clippy::default_constructed_unit_structs -A clippy::cloned_ref_to_slice_refs -A clippy::useless_conversion
```

无桌面特性时默认 Cargo test 仍会编译桌面二进制入口，因此本次后端测试显式使用 `--lib`。Vite 仍提示部分其他分包超过 500 kB；终端资产入口与 xterm 已分为独立按需加载分包。未进行 Windows 实机视觉/ConPTY 验收，不据此宣称性能提升或无泄漏。

Windows 手动验收应在 Windows 文件系统中的仓库及 Windows CMD 使用同一套 Windows Node/pnpm，从锁文件安装，再执行：

```cmd
pnpm install --frozen-lockfile
pnpm typecheck
pnpm build
pnpm tauri:dev
```

检查目录增删改/移动/克隆、搜索与定位、重启恢复、Light/Dark/System、键盘菜单、本地资产打开与关闭、切换列表保持终端会话、右侧文件树与分屏；退出后检查任务创建的进程释放。新增检查：分别在左侧树与右侧表格双击 SSH 资产，确认打开远端终端而非编辑弹窗，并验证输入、Ctrl+C、尺寸调整、分屏、关闭、未确认/变化指纹、过期资产以及 SSH 标签不显示本机文件树。真实生产服务器未经授权不得作为测试目标。


## 本次连接能力验证

SSH 协议测试使用进程内隔离 SSH 服务，仅监听 `127.0.0.1:0`，执行实际密钥交换与认证，结束后等待服务退出并检查监听端口不可连接。测试密钥为确定性测试数据，不连接外部主机。覆盖密码、私钥签名、none 认证、主机指纹阻断、session 拒绝、取消回收，以及交互式 PTY 的输入回传、尺寸调整与关闭；存储与文件测试覆盖口令、格式、KDF 上限、引用保护、原文件保留、未授权/过期路径、DPAPI 接口边界与写入失败回滚。

当前验证环境为同一套 WSL Node 24.18.0 / pnpm 11.14.0 / Rust 1.97.1，仅生成 WSL 前端验证产物；不能代替 Windows 原生文件选择器、DPAPI、ConPTY 和 Shell 实机验收，也不能证明用户目标服务器可连接。


本次结果：前端 372 项、Rust 238 项通过，均为 0 失败。TypeScript、Vite 生产构建、bindings 一致性、fmt、Clippy 与 Windows GNU 目标完整桌面特性编译检查通过；新增 SSH 交互会话没有引入 Clippy 告警。Clippy 仅沿用上述 3 项任务外既有告警豁免。Vite 保留既有大于 500 kB 分包提示。

复现命令（在当前 WSL 仓库使用同一套 Node/pnpm；交叉编译检查不生成 Windows 发行安装包）：

```sh
pnpm install --frozen-lockfile
pnpm typecheck
pnpm test src/features/local-terminal src/stores/workspace-tabs-store.test.ts
pnpm build
cargo test --manifest-path src-tauri/Cargo.toml --all-targets
cargo clippy --manifest-path src-tauri/Cargo.toml --all-targets -- -D warnings -A clippy::default_constructed_unit_structs -A clippy::cloned_ref_to_slice_refs -A clippy::useless_conversion
cargo check --manifest-path src-tauri/Cargo.toml --target x86_64-pc-windows-gnu --lib
pnpm bindings:check
cargo fmt --manifest-path src-tauri/Cargo.toml --all -- --check
git diff --check
```

本任务的测试进程与临时监听端口均已退出；没有启动应用开发服务。环境中已有 Vite 服务（127.0.0.1:1420）未停止。改动保留在 develop，未提交/推送；当前仓库没有配置 origin，无法进行远端同步比较。用户目标 SSH 主机、Windows 文件选择器/DPAPI/Shell 实机运行、明暗主题视觉与性能验收仍未验证。
