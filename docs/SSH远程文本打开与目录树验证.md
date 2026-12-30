# SSH 双击打开文本与文件树验证

2026-12-31，develop 工作区 91e0348（含既有未提交的目录与传输功能）。本地证据目录为 D:/DeveloperToolbox/ssh-open-01a2c7ad/，含 before.sha、after.sha、测试驱动、截图和日志。仅使用隔离的临时数据和回环 SSH，未访问业务服务器，未重启桌面应用。

## 打开速度

100 ms 往返下，1 KiB 文件的默认读取减少约 20%，512 KiB 减少约 67%。会话已启用高速目录时，1 KiB 读取与 Winc 同为约一次网络往返，512 KiB 仍慢约 20 ms。高速目录沿用本次会话选择，默认关闭。入口为远程文件 → 更多操作 → 高速目录（当前会话）。仅在可信的 Linux x86-64 主机、Shell 与 SFTP 路径相同、允许临时运行只读程序并具备 gzip 和 GNU dd 时启用。

### 已连接会话的文件读取

WSL Ubuntu 22.04，Rust 1.97.1 测试构建，项目 russh 客户端、AsyncSSH 2.25.0，对两方向各注入一半延迟。两个版本各自连接隔离服务，读取相同内容的临时文件。对照使用本机 Winc 的 Linux x86-64 服务端，在同一 SSH 连接另一通道发送协议 v6 READ，指定实际长度，校验分块、末尾与正文。表中 Winc 取改后同批。工具箱计时含 Rust 解码与版本计算，Winc 计至收到完整字节。未测 Winc 桌面交互、两端启动、用户公网与限带宽场景。每格为同会话 3 次中位数 / 最慢值，单位 ms。原始数据见 perf-before.log、perf-after.log，驱动见 before.in、after.in、peer.py。0 代表没有人工延迟。

| 往返 ms | KiB | 原 SFTP | 新 SFTP | 已启用高速 | Winc 服务端 |
|---:|---:|---:|---:|---:|---:|
| 0 | 1 | 5.81 / 8.50 | 3.15 / 3.55 | 0.86 / 0.91 | 0.88 / 2.20 |
| 0 | 64 | 6.28 / 6.78 | 5.84 / 17.61 | 3.09 / 3.66 | 2.27 / 2.70 |
| 0 | 512 | 117.50 / 149.40 | 101.76 / 108.78 | 21.96 / 57.64 | 27.93 / 39.80 |
| 100 | 1 | 515.82 / 519.42 | 413.48 / 417.58 | 102.42 / 102.54 | 102.83 / 104.56 |
| 100 | 64 | 511.49 / 513.24 | 413.79 / 443.31 | 110.66 / 115.37 | 102.88 / 103.26 |
| 100 | 512 | 1277.91 / 1289.46 | 423.67 / 441.26 | 128.57 / 186.03 | 108.16 / 144.64 |
| 250 | 1 | 1261.60 / 1265.97 | 1025.33 / 1065.32 | 252.30 / 256.96 | 254.28 / 254.72 |

### 双击至正文可见

真实 LocalTerminalPage 和 CodeMirror，Playwright 无头 Chromium，Vite 生产依赖，1400 × 760，DPR 0.75。目录和文件读取由测试桥调用 Rust 真实 SSH 代码，终端连接界面及其余 IPC 使用模拟数据。每次关闭编辑器后双击不同文件，从 dblclick 到首个含预期正文且有布局高度的动画帧。100 ms 往返，每份 1 KiB。读数不代表 Windows 实机绘制。第一次包含异步加载编辑器，已启用高速组在编辑器模块已加载后测量。高速目录首次启动和列目录另耗约 326–333 ms。

| 样本 ms | 首次默认 | 后续默认 | 已启用高速 |
|---|---:|---|---|
| ui-before.log | 1211.3 | 573.7、585.7 | 未提供 |
| ui-final.log | 791.3 | 479.9、456.5 | 155.6、145.6、161.9 |
| repeat.log 最终协议校验复测 | 861.4 | 439.9、450.3 | 146.9、147.2、156.2 |

首次基线只有一次，受 Vite 模块加载与机器负载影响。最后一轮和截图轮之间增加了 SFTP 矛盾 EOF 检查，前端相同。后续默认合计 4 次中位数 / 最慢为 453.4 / 479.9 ms，原 2 次为 579.7 / 585.7 ms。高速 6 次为 151.4 / 161.9 ms。

## 依据和实现

- 核对 docs/ts-agent/Agent执行效率优化实施计划表.md 第一、三节的独立读取并发和同输入对照，《typescript版本DeepAgent与Langchain框架开发技术参考文档》第 8 节的文件隔离，以及《typescript版本DeepAgent框架开发常见生产实践》第 3、4 节的宿主写回、取消和重试。终端直接操作不经 Agent SDK。原有会话与写回版本检查可复用，缺少按偏移合并读取和编辑器首次并行加载。
- src/features/local-terminal/LocalTerminalPage.tsx 与 TextEditorDialog.tsx 仅在第一次打开远程文件且没有既有标签时，提前发起一次 IPC 并交给编辑器消费。后续保留已打开文档与草稿，关闭再开读取新内容。未增加正文缓存、轮询和文件预取。
- src-tauri/src/infrastructure/ssh.rs 保留 LSTAT、OPEN 与确认 CLOSE。在现有会话锁内每窗口最多发 8 个既有 64 KiB 块，覆盖 512 KiB，并在到达预期结尾时加一个单字节探测。此窗口只约束在途内存，超过后继续。按 ID 归序，短读从连续位置重读，增长继续到实际 EOF，错误排空，残帧或重复 ID 禁止复用。仍适用原 4 MiB 编辑上限。
- modules/terminal_connections/service.rs 沿用任务登记、许可、取消和超时。infrastructure/ssh/directory.rs 配合 remote-directory/main.rs 和重新生成的压缩包，在原会话的只读通道中使用长度高位区分文本请求。未启动时用 SFTP，双击本身不创建远端程序。校验规范路径、文件类型、大小和已打开文件身份，拒绝末级符号链接。失败不重放写入。保存前仍通过 SFTP 读取校验版本。会话关闭或禁用后随普通目录读取释放通道。
- DESIGN.md 第 0、7.4、7.7、7.9、12 节与 src/styles/tokens.css、app.css 共同约束。对照 CloudDocumentPage、CloudDocumentsHome 和 src/components/ui/Table.tsx、Tree.tsx，保留 FileTree 的现有虚拟表格和 FileTypeIcon，使用固定尺寸令牌，文件名省略。复用骨架、刷新按钮、DropdownMenu 和 ConfirmDialog。对照 [Table](https://ui.shadcn.com/docs/components/table)、[Alert Dialog](https://ui.shadcn.com/docs/components/alert-dialog)、[Tree](https://www.kibo-ui.com/components/tree)、[Folder](https://lucide.dev/icons/folder)。[Elastic Slider](https://chanhdai.com/components/elastic-slider) 用于连续取值，与分栏图标无关。没有新控件。

## 验收记录

- ui-before/light.png 和 expanded.png 复现长目录图标宽 6.89 → 15.27 → 7.53 px，高 18 px。ui-final 下逐张核对 light、expanded、dark、system，拖宽及收窄时普通目录和上级均为 18 × 18 CSS px，名称省略，选中与悬停可分辨。loading、cache 核对骨架、禁用刷新和保留统计，confirm 核对权限说明、键盘焦点和按压，editor1、editor4 核对正文，error、empty 核对失败与重试后空态。目标区域未见遮挡。系统切回浅色的截图中左侧资产文字偏淡，位于本次远程文件树之外，未调整。初次 ui-after 断言捕获屏幕阅读器隐藏文字，改用无障碍标签后复测通过。样式与事件日志见 ui-final.log。
- WSL Node 24.18.0、pnpm 11.14.0。pnpm exec vitest run src/features/local-terminal 共 25 文件 160 通过，pnpm lint、pnpm typecheck、pnpm build、pnpm check:selectors、pnpm check:tabs 均通过。初检同工作区传输功能的 RevealEntryRequest 正在生成，曾报 openDirectory 类型错误，生成完成后完整复测通过。保留 CSS :export、混合导入和大分块构建提示。见 finalchecks 和 final-*.log。
- 定向 rustfmt 与 git diff --check 通过。隔离 rustc --test 实际 SSH 和终端模块，诊断桩，62 通过，另跑 AsyncSSH 两项通过。MySQL 及独立 OpenSSH 场景未运行。clippy-driver 保留远程循环、文件浏览器类型复杂度两项提示，读取程序无警告。bash src-tauri/remote-directory/build.sh 与 python3 src-tauri/remote-directory/verify.py 通过。edge.log 两模式实测取消、符号链接、目录、缺失文件、空文件、4 MiB、超限、二进制、BOM、外部修改冲突、重新读取与保存，以及关闭高速后读回。未跑整仓 Cargo 全量测试。

## 性能门禁与回收

按 docs/03-backend-standards.md 第 16.1–16.3 节及 docs/WebView2资源释放与后台任务优化实施计划表.md 第 4.3 节，仅测受影响的终端读文件路径。历史 docs/2026-11-06代码提交前验证.md 终端入口中位数 / 最慢 396.6 / 418.3 ms，口径不同。未新增入口。功能页 500 ms 目标与 1000 ms 专项上限不能用打开文件耗时判定。

WSL 每组三轮，每轮新建隔离会话、列一次目录、顺序打开 6 份 1 KiB 文件后退出，100 ms 往返。包含测试夹具和连接准备，不含浏览器。约每 40 ms 采样，进程树 CPU 与总耗时列出中位数 / 最慢，资源列为三轮峰值。证据见 round2/resource.json、round2/resource.log 和 cleanup.txt。

| 组别 | 总耗时 ms | CPU ms | 私有驻留 KiB | 线程 | 文件描述符 |
|---|---:|---:|---:|---:|---:|
| 原版 | 5878.61 / 6718.09 | 764.97 / 982.09 | 49272 | 5 | 24 |
| 默认 SFTP | 5543.24 / 6219.33 | 783.18 / 1030.39 | 50652 | 5 | 24 |
| 已启用高速 | 3775.43 / 3799.86 | 734.79 / 752.35 | 52244 | 8 | 34 |

默认组 CPU 和私有驻留略升，高速组含原有只读进程及通道。9 轮均确认被测进程和监听端口已释放。已有两个长时运行的其他 Winc 服务进程未动。未启动可见窗口。Windows 同环境前台就绪、实际吞吐、进程树工作集、宿主私有提交、CPU、线程、句柄、队列峰值、堆回收、切页、分屏、最小化、托盘休眠与恢复、原生关闭与退出连续性缺少实测证据，完整 Windows 性能门禁未验证。

## 交付前补测

同一工作区的传输中心在验收期间更新了 LocalTerminalPage 和传输样式。打开文件的调用仍在，更新后重跑终端 160 项、lint、typecheck、build 和真实页面交互均通过，见 current.sha、current.log 和 current-ui.log。新一轮首次 602.3 ms，普通后续 443.6、440.9 ms，高速 143.8、204.3、141.9 ms。合并三轮改后样本，首次 3 次中位数 / 最慢为 791.3 / 861.4 ms，默认后续 6 次为 447.0 / 479.9 ms，高速 9 次为 147.2 / 204.3 ms。最初基线仅一轮，不能推断真实公网提升比例。
