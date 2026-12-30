# SSH 远程目录第二、三阶段实测

2026-12-30 · develop 工作区 91e0348（含未提交改动）· 原始实现 9bbb62c 对应目录代码。版本摘要见 evidence/versions.txt。独立报告及原始证据保存在 D:/DeveloperToolbox/ssh-directory-01a2c675/。未连接业务主机，未替换运行中的桌面端。

## 结果与使用

第二阶段默认生效。返回已读目录时先显示快照，同时刷新，当前请求失败时移除旧内容。第三阶段在 SSH 终端的远程文件面板打开「更多操作 → 高速目录（当前会话） → 启用」，文件树和传输面板共同生效。仅适用于可信的 Linux x86-64 主机，要求 Shell 与 SFTP 路径一致、允许 SSH exec、/tmp 可执行、gzip 与 GNU dd 可用。关闭开关恢复 SFTP，重新连接默认关闭。远程编辑、上传与下载仍走原通道。

### 全量读取

实际 SSH 数据流经回环代理，双向各加入一半往返延迟。WSL Ubuntu 22.04 的 russh 客户端连接隔离的 AsyncSSH 2.25.0 服务，读临时目录的中文文件。对照用本机安装的 [Winc v0.4.0](https://github.com/DEEIX-AI/Winc/tree/v0.4.0)（调研时 ★ 9,064）的 Linux x86-64 服务端。测试驱动按协议发送 READ_DIR 并收齐所有响应，校验类型、名称与条数。Winc 列举名称及类型，我们还获取权限、时间、大小与属主等信息，逐条与 SFTP 序列化结果比对。Winc 的桌面 UI、缓存和启动未测。

单位为毫秒，下表为中位数。优化前、一阶段和二阶段各 3 次。二阶段沿用一阶段的 Rust 读取实现，另跑带 Winc 的对照。第三阶段每项 3 个独立会话，每次会话 3 轮，依次测 Winc、高速、普通 SFTP，三组各 9 次。连接和通道已经就绪，计时覆盖一次目录请求至解析完成，未使用前端快照。不同批次存在调度波动，小于几毫秒的差距不作排名。

| 注入往返 / 条数 | 优化前 | 一阶段 | 二阶段 | 二阶段 Winc | 三阶段普通 | 三阶段高速 | 三阶段 Winc |
|---|---:|---:|---:|---:|---:|---:|---:|
| 100 / 32 | 413.19 | 314.21 | 314.22 | 104.10 | 315.79 | 102.49 | 102.91 |
| 100 / 180 | 519.31 | 421.07 | 427.57 | 104.66 | 414.76 | 102.87 | 102.75 |
| 100 / 512 | 863.52 | 540.21 | 547.42 | 104.98 | 527.93 | 105.18 | 103.25 |
| 250 / 32 | 1010.75 | 765.93 | 770.20 | 254.21 | 761.47 | 252.87 | 254.58 |
| 0 / 4096 | 217.22 | 233.54 | 193.32 | 5.50 | 210.62 | 17.10 | 5.78 |

100 ms 往返、32 项与 512 项高速组最慢分别 106.49、118.12，Winc 最慢 123.58、116.03。完整 15 种组合的原始值、中位数和最慢值见 index.html 与 evidence/samples.json。三阶段首次启用另测 3 个已连接会话的通道创建、程序发送、握手及首次读取，100 ms 往返 32 项中位数 324.43，最慢 364.53。未计 SSH 登录。带宽受限、丢包、真实公网和不同远端文件系统的影响未验证。0 ms 表示未注入延迟，大目录仍比 Winc 慢。

### 已访问目录再打开

100 ms 往返，真实 LocalTerminalPage，Playwright 无头 Chromium，以生产环境依赖运行测试页面。目录 IPC 通过测试桥接到对应 Rust SSH 代码，其他 IPC、终端生命周期和本地文件使用模拟数据。每组 6 次，交替访问 /32 和 /32/archive，父目录含 32 文件、2 文件夹及外部变更，子目录含一个文件。可显示按点击后目标 DOM 存在的动画帧计，刷新完成按页面结束加载或刷新计。两项均为毫秒，中位数 / 最慢。无头动画帧不代表显示器实际绘制时间。

| 版本 | 可显示 | 刷新完成 |
|---|---:|---:|
| 原始 | 441.10 / 451.10 | 447.25 / 462.60 |
| 一阶段 | 332.45 / 370.00 | 354.10 / 378.20 |
| 二阶段 | 16.10 / 32.30 | 341.20 / 400.60 |
| 三阶段开启高速 | 12.75 / 18.10 | 113.90 / 201.30 |

二阶段的收益集中在回访显示，仍要等 SFTP 完成才能确认最新状态。三阶段把远端列举与元数据读取放在同一次请求中。两组缓存显示的毫秒级差异不单独归因于协议变化。原始记录见 evidence/{original,first,ui2c,ui3final}.log。运行驱动和夹具见 evidence/{finalui.mjs,fast.in,fastpeer.py,profile.py} 等，依赖本次 WSL 工作区的构建路径。

## 实现、验收依据与边界

- 对照 docs/ts-agent/Agent执行效率优化实施计划表.md 第 1、3 节的重复工作合并与同输入对比，以及《typescript版本DeepAgent与Langchain框架开发技术参考文档》第 8 节和《typescript版本DeepAgent框架开发常见生产实践》第 3、4 节的文件作用域、取消和重试边界。这里是用户直接操作终端，未经过 Agent SDK。读请求可合并，授权与 SSH 生命周期仍由 Rust 宿主处理，写入不自动重试。
- src/features/local-terminal/remote-directories.ts 在同一连接、代次和路径内用 TanStack Query 合并同时读取。复用目录历史上限 50 和估算元数据预算 2.5 MiB，超出预算只淘汰快照，单次结果超预算则直接交给页面。FileTree.tsx、TransferBrowser.tsx 共享读取，LocalTerminalPage.tsx 及 entry-transfers.ts 处理写入、传输和断开失效。旧代次或晚到请求不能覆盖当前视图。缓存测试覆盖并发、刷新、淘汰与隔离。右键菜单按需渲染，保留既有控件。
- src-tauri/src/commands/file_browser.rs 校验调用窗口，contracts.rs 和生成绑定增加可选 accelerated，缺省关闭。modules/terminal_connections/service.rs 与 infrastructure/ssh.rs 持有会话。infrastructure/ssh/directory.rs 复用已验证的 SSH 通道所属连接，每个启用的会话增加一个串行执行通道。程序只接受列目录请求，路径走长度前缀二进制帧，不拼入命令。沿用已有目录 4096 项及路径校验，超出时报错，不返回截断列表。回复有最大长度，取消或损坏时丢弃通道，下次读取重建。启用失败明确提示，可手动关闭。
- src-tauri/remote-directory/ 含 Rust 源码、构建脚本、约 191 KiB 的压缩程序和 verify.py。WSL Rust 1.97.1 补装 x86_64-unknown-linux-musl 标准库，重建校验一致。每次启动使用权限受限的单独临时目录和 stdin 传输，不开远端端口。正常关闭或断开后退出并清理，断电或强制杀死远端 Shell 可能留下临时文件。未改全局线程或终端会话预算。

### 界面与回归

核对 DESIGN.md 第 0、7.4、7.7、7.9、12 节、src/styles/tokens.css 与 app.css 中现有选项、焦点和选中态，参照 CloudDocumentsHome、CloudDocumentPage。FileTree 复用 src/components/ui/DropdownMenu.tsx 的 CheckboxItem 和 ConfirmDialog.tsx，原 ContextMenu、Tree、Table、PathBreadcrumbs 保留。当前会话的开关是独立复选项。参考 [Dropdown Menu](https://ui.shadcn.com/docs/components/dropdown-menu)、[Alert Dialog](https://ui.shadcn.com/docs/components/alert-dialog)、[Context Menu](https://ui.shadcn.com/docs/components/context-menu)、[Table](https://ui.shadcn.com/docs/components/table)、[Kibo Tree](https://www.kibo-ui.com/components/tree)。[Elastic Slider](https://chanhdai.com/components/elastic-slider) 用于连续取值，不适合此开关。未增加视觉组件或样式。

- 1400 × 760，DPR 0.75，evidence/ui2c 和 ui3final。已逐张查看终端面板 Light、Dark、System，light、menu、toggle、confirm、checked-dark、system 核对勾选、取消、确认、悬停、按压与键盘焦点。loading、cache-light、error、empty 核对刷新、禁用、清除过期内容、重试及空态。transfer 核对双栏列表。未见目标区域遮挡、文字截断或异常滚动条，刷新可看到外部新增项。Windows 原生显示未验证。
- WSL Node 24.18.0、pnpm 11.14。pnpm lint、pnpm typecheck、pnpm build、pnpm check:selectors、pnpm check:tabs、pnpm bindings:check 均通过。pnpm exec vitest run src/features/local-terminal 二阶段 152 通过，最终 25 文件 153 通过。scripts/verify-terminal-transfers.mjs 最终 3 组通过。构建保留 CSS :export、混合静动态导入和大分块提示，绑定检查编译有 20 项警告。
- 隔离 rustc --test 使用项目真实终端模块和测试诊断桩，61 通过、0 失败。黑盒压缩载荷检查与 SSH 异常组通过，含 UTF-8、软链接、空目录、缺失、越界、4097 项报错、拒绝启动、截断、异常回复长度、取消后重连、关闭后恢复 SFTP。rustfmt 定向检查通过，lib.rs 既有无关导入排序未改。定向 clippy-driver 保留原循环和类型复杂度两项警告，读取程序无警告。未跑完整 Cargo 测试和外部 MySQL/OpenSSH 集成。
- 初测存在不兼容的测试 Promise API、固定加载与弹窗数量断言、树表重复键、测试桥模式参数错误、绑定命令泛型缺失和短生命周期进程采样竞态。修正后重测，早期日志保留于 WSL /tmp/ssh-tree-next.Ka66EY，最终以 evidence/final-frontend.log、bindings3.log、rust-final.log、failure.log、helper.log、transfer-final.log、selectors.log 和 tabs.log 为准。

## 性能门禁与回收

对照 docs/03-backend-standards.md 第 16.1–16.3 节和 docs/WebView2资源释放与后台任务优化实施计划表.md 第 4.3 节。docs/2026-11-06代码提交前验证.md 中终端入口历史中位数 / 最慢为 408.0 / 412.5 → 396.6 / 418.3 ms，与 SSH 目录时延口径不同。未增加入口。页面进入设计目标 500 ms、专项上限 1000 ms 不能由本次目录读数判定。

WSL 另测每组 3 轮，每轮在 100 ms 往返下交替读取 6 次，包含夹具启动、对端和退出。每 40 ms 采样进程树。耗时和 CPU 为中位数 / 最慢，后三列为三轮最大值。二阶段与一阶段的后端相同。此处不含浏览器进程。

| 组别 | 总耗时 ms | CPU ms | 私有驻留 KiB | 线程 | 文件描述符 |
|---|---:|---:|---:|---:|---:|
| 原始 | 5205.31 / 5231.02 | 799.68 / 1030.96 | 49084 | 5 | 26 |
| 一、二阶段 | 4635.73 / 4693.54 | 775.03 / 856.43 | 49280 | 5 | 23 |
| 三阶段高速 | 3494.65 / 3828.67 | 725.91 / 954.53 | 51204 | 8 | 34 |

evidence/resource.json 的 9 轮结束后均无被测存活进程或监听端口。evidence/cleanup.txt 另核实读取程序、Winc 服务端、代理端口和临时目录。高速模式增加远端进程及通道资源。WSL 采样不代表 Windows 宿主。Windows 同环境前台就绪、实际吞吐、进程树私有工作集、宿主私有提交、CPU、线程、句柄、队列峰值、缓存实际堆占用、分屏、最小化、托盘休眠重建、原生关闭与退出连续性未验证。本次未获可见开窗授权，未重启已有桌面端。完整 Windows 性能门禁未判通过。
