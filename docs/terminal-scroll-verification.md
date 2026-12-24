# 终端渲染与 Tab 生命周期验证

## 侧栏历史按钮与终端页 Codex CLI 联调

依据下节的前端约束和宿主分工，两个入口共用 [TerminalPane](../src/features/local-terminal/TerminalPane.tsx)。本地 WSL 窗格统一请求独立编辑行并处理 Shell 输入阶段，Rust 继续按 ConPTY 特征判断是否启用。SSH 与数据库命令行不参与。侧栏移除为历史按钮预留的 40px，终端页保留工具栏入口。

[浏览器回归](../scripts/verify-terminal-scroll.mjs)在修改前测得网格顶边为 96px，按窗格位置和内边距应为 56px。修改后浅色、深色和跟随系统的两种配色下均符合预期，按钮可命中，悬停、按下和键盘聚焦不挤占网格。按钮没有独立的选中和禁用状态。浏览器回归 26 项、终端单测 115 项和类型检查通过。

将真实终端页连接至隔离的 Windows portable-pty 0.9.0、独立 ConPTY 和 WSL Codex CLI 0.180.0。161 列、31 行时执行 6 组本地命令。首次固定上滚 45 次只到第二组，增加滚动距离后确认首组可见，继续上滚未出现此前的 Shell 标记。向下回到第六组，退出后重新看到 Shell 标记。4 项通过，页面异常 0 个。另用系统及独立 ConPTY 的真实输出在终端页回放，两组符合下表。使用 Chromium 和测试桥，未操作运行中的桌面 WebView2，未请求外部模型。

## Codex CLI 全屏会话滚动

Windows 10 19045 的系统 ConPTY 把 Codex CLI 0.180.0 的全屏绘制转成普通屏幕重绘。xterm 没收到切换备用屏幕和启用鼠标报告的指令。向上滚动会露出之前的 Shell 输出。

[Mostty 的 ConPTY 加载顺序](https://github.com/missdeer/mostty/blob/master/ARCHITECTURE.md)优先使用独立版本。项目锁定的 portable-pty 0.9.0 已支持从程序旁加载 conpty.dll。[开发入口](../scripts/windows/tauri-dev.ps1)和[发行构建](../scripts/windows/prepare-agent.ps1)用[同一脚本](../scripts/windows/prepare-conpty.ps1)准备微软 x64 ConPTY 1.25.261218001 和 OpenConsole.exe。首次准备从 NuGet 下载，离线构建复用已校验的文件或缓存。包或文件哈希不符会中止准备。升级两个文件后需重启宿主。

[前端约束 §1](ts-agent/基于DeepAgent-typescript版本本地编程智能体前端约束.md)、[技术参考 §15](ts-agent/typescript版本DeepAgent与Langchain框架开发技术参考文档.md)和[生产实践 §5](ts-agent/typescript版本DeepAgent框架开发常见生产实践.md)区分模型消息与宿主事件。这里由 Rust 管理 PTY，xterm 解析终端字节并转发滚轮。保留原有输入队列和输出回执，不从聊天记录重建终端内容。

在隔离的 WSL 会话中用 Codex 的本地命令输出多屏数据，未请求模型。将两次真实 PTY 输出回放至 Chromium 中的 React 项目侧栏，IPC 使用模拟实现。上滚时检查活动缓冲区、鼠标跟踪、是否发送滚轮报告，以及能否看到预先写入的 Shell 标记。

| ConPTY | 活动缓冲区 | 鼠标跟踪 | 发送滚轮报告 | 看到 Shell 标记 |
| --- | --- | --- | --- | --- |
| 系统版本 | normal | none | 否 | 是 |
| 独立版本 | alternate | any | 是 | 否 |

独立版本上滚后显示早先的命令输出和返回底部提示。退出 Codex 后普通缓冲区恢复，可再次查看 Shell 标记。两组回放和现有 25 项浏览器回归通过。未验证安装程序、运行中的 WebView2 或显式关闭备用屏幕的 Codex 配置。

## Agent 侧栏终端的输入与尺寸顺序

[Motty 的发送队列](https://github.com/t8y2/motty/blob/2cd1657be866edd11a78fac15ccc7e89e58f50e4/internal/sshconn/shell.go#L359-L409)把键盘输入和尺寸调整交给同一个消费者。[技术参考 §8、§15](ts-agent/typescript版本DeepAgent与Langchain框架开发技术参考文档.md)和[生产实践 §3–5](ts-agent/typescript版本DeepAgent框架开发常见生产实践.md)也要求执行资源由宿主拥有、增量有序送达、终态单独处理、可能产生副作用的输入不得盲目重试。Deep Agents 的工具执行后端和模型流式接口面向 Agent 任务。侧栏是用户直接操作的项目终端，由现有 Rust 终端服务拥有 PTY、进程和输出背压。

- [共享终端窗格](../src/features/local-terminal/TerminalPane.tsx)为每次挂载创建[队列](../src/features/local-terminal/terminal-input-queue.ts)。同一时刻只提交一个输入或尺寸请求。待发尺寸连续出现时保留最后一个，中间有输入时按顺序发送。ConPTY 仍以行列为单位。布局拖动及旧版 ConPTY 的 WSL Readline 延迟同步继续由原有 xterm 运行时处理。
- 沿用 16,384 个 UTF-16 码元的待发输入预算和 4,096 个码元的发送分块。队列积压时整次拒绝本次输入并提示，避免粘贴被截断后执行。尺寸同步的瞬时失败可以重试一次，写入失败清除待发输入。退出时停发并清理定时器，重启等待旧 PTY 的关闭回执再启动新 Shell。
- [Rust 输出流控](../src-tauri/src/modules/terminal/output_flow.rs)继续依据 [xterm 解析回执](../src/features/local-terminal/terminal-runtime.ts)控制读取。锁定版本的 xterm 自行分批解析。窗格按序列号丢弃重复事件，把退出文字排到已接收输出之后。
- 参照[后端规范 §16.1–16.2](03-backend-standards.md)及 11 月 3 日和 11 月 6 日的历史基线。WSL 下的 `pnpm test --reporter=dot` 通过 194 个测试文件、1,365 项用例，其中新增 10 项队列回归。`pnpm typecheck` 和使用独立临时目录的 Vite 构建均通过。按本轮要求跳过桌面及真实 PTY 验收。未执行专项性能检测（用户未要求）。

## 2026-12-14 复测 AI 侧栏 WSL 长路径与正在输入的命令

### 复现与实现依据

- 上一次联调的 WSL 提示符只有 `FIX> `，未覆盖目录跨行。改用含中文的长目录，在 Windows 10 构建 19045、Ubuntu 22.04 Bash 下，从 64 列拉宽到 99 列，再缩到 60 列，已能在侧栏看见两次相同的用户和主机名。WSL 的 TTY 实测已经是 60 列，ConPTY 输出中的下一次屏幕重绘却已带有上次的提示符残片。另一次在跨行命令尚未提交时测试，WSL 的宽度停在 93 列，后续原生调整返回 HRESULT -2147024664。该错误来自隔离复现，原用户窗口的报错没有对应的数值记录。
- 对照 [microsoft/vscode（约 195.6k stars）](https://github.com/microsoft/vscode) 的[尺寸传递](https://github.com/microsoft/vscode/blob/main/src/vs/workbench/contrib/terminal/browser/terminalInstance.ts#L841-L865)、[光标行选项](https://github.com/microsoft/vscode/blob/main/src/vs/workbench/contrib/terminal/browser/terminalInstance.ts#L923-L925)、[防抖](https://github.com/microsoft/vscode/blob/main/src/vs/workbench/contrib/terminal/browser/terminalResizeDebouncer.ts)、[Bash 集成](https://github.com/microsoft/vscode/blob/main/src/vs/workbench/contrib/terminal/common/scripts/shellIntegration-bash.sh)和 [ConPTY 重绘说明](https://code.visualstudio.com/docs/terminal/advanced#_windows-and-conpty)。先调整 xterm 再发送实际行列，光标行重排要考虑使用的 ConPTY。项目保留原有尺寸防抖和历史区保护，沿用锁定的 xterm 6.1.0-beta.303 在构建 21376 之前的换行判定边界。下述 Bash 分行与跨行保护是针对本机复现采用的兼容措施。
- [前端约束](ts-agent/基于DeepAgent-typescript版本本地编程智能体前端约束.md)第 2、4 节、[技术参考](ts-agent/typescript版本DeepAgent与Langchain框架开发技术参考文档.md)第 15 节、[生产实践](ts-agent/typescript版本DeepAgent框架开发常见生产实践.md)第 4、5 节约束输出顺序、终态和重试。模型 SDK 没有 PTY 调整能力，仍走原有的有序终端通道和尺寸命令。按[后端规范](03-backend-standards.md)第 16.1、16.2 节核对 11 月 3 日、11 月 6 日的历史基线，未改变会话预算和入口，未执行专项性能检测（用户未要求）。

### 改动与取舍

- [ProjectTerminalTab](../src/features/ai-chat/ProjectTerminalTab.tsx) 仅对 WSL 请求分行。[TerminalPane](../src/features/local-terminal/TerminalPane.tsx) 通过生成的可选启动参数传递，旧客户端默认关闭。[Rust 会话](../src-tauri/src/modules/terminal/service.rs) 仅在旧系统 ConPTY 上启用该选项，并由 Readline 处理输入行重绘。[Bash 启动脚本](../src-tauri/src/modules/terminal/profiles.rs) 在用户配置加载后，针对含 `\w` 且以 `\$ ` 结尾的单行 PS1，把输入符放到单独一行，保留动态路径、颜色、标题和目录钩子。已有多行格式和其他结尾不改写。不写入用户的 .bashrc，不清屏或按内容去重。
- [TerminalRuntime](../src/features/local-terminal/terminal-runtime.ts) 松手后按实际网格同步。旧版 WSL 在已确认命令输入且启用括号粘贴模式时，如果输入已经跨行或本次缩窄会使输入跨行，先在本地重排并定位光标。Readline 退出该模式、切换备用屏幕或到达下一个提示符后，只向 PTY 补发最后的尺寸。编辑期间 PTY 暂时保留旧尺寸，避免在 Readline 仍依赖旧输入高度时触发原生重绘。前端光标控制序列只写入 xterm。兼容代码复用了锁定版本的内部行标志，升级 xterm 时需复测缺少换行标志和末列恰好填满的情况。
- [侧栏布局](../src/features/ai-chat/project-companion.css) 按 [DESIGN.md](../DESIGN.md) 第 7.9 节保留历史浮动按钮，用已有控件高度和间距给首行留出空间，测试窗口中可用高度从 18 行变为 16 行，宽度不变。

### 验证结果

- [浏览器回归](../scripts/verify-terminal-scroll.mjs) 通过 24 项，页面异常 0 个。真实 React 侧栏、分隔条、xterm 和模拟 IPC。新增覆盖范围包括 WSL 启动选项、普通输入、跨行输入、光标、最终网格，以及历史按钮在浅色、深色、系统明暗下与首行无重叠。验证了悬停、按下、键盘聚焦和打开历史，无选中或禁用变体。
- 另用隔离测试桥连接无头 Chromium 中的实际侧栏与 Windows portable-pty 0.9.0、WSL Bash。用本次 Rust 脚本生成的提示符和隔离的启动配置测试。普通与带色标题两种提示符各测试单行和跨行输入，另加一组已有 42 条长记录的彩色提示符。每组 12 次拖动，列数依次为 64、99、60、72、97、58、92、64、91、57、101、64、87。共 60 次拖动、75 个检查点通过，页面异常和尺寸错误均为 0。每次核对实际内容、光标、容器网格和 WSL TTY 的行列数。单行时松手即同步，跨行编辑两组在提交后由 64 列一次同步到 87 列。命令回显、执行结果、新提示符和历史编号均符合预期。没有操作正在运行的桌面 WebView2，未覆盖任意第三方提示符、任意多行编辑动作或 SSH。
- Windows 隔离副本和 WSL 执行 cargo test 的 modules::terminal:: 筛选，分别通过 29、30 项。WSL 多一项使用 Bash 实际执行提示符脚本。rustfmt 检查、pnpm typecheck、pnpm bindings:check 和 pnpm exec vite build 通过。构建保留原有 CSS 伪类和大分包提示。终端与拖动专项 Vitest 20 个文件、111 项通过。
- 验证过程中曾出现可选布尔值赋值类型错误，以及输入恰好填满 70 列后再扩宽光标回到行首的问题，修复后重新通过类型检查和浏览器验证。并发导出期间的绑定检查曾报过期，单独复查通过。第一次 pnpm test 为 1,053 项通过。工作区内同时有文件管理器修改，其中一轮全仓测试为 1,052 项通过、1 项失败，单独执行 [EntryContextMenu.test.tsx](../src/features/file-manager/EntryContextMenu.test.tsx#L94) 也能复现，文件菜单含该断言排除的目录路径。该模块的并行改动更新测试后，最终重新执行 pnpm test，168 个文件、1,063 项全部通过。本任务未改动文件管理器。
- 已关闭测试桥、浏览器和临时服务。原有开发桌面和 1421 服务保持运行，需重新加载包含 Rust 改动的宿主并新建 WSL 会话才能使用新的启动脚本。

## 2026-12-14 AI 对话侧栏终端拖拽回归

### 复现与依据

- [前端约束](ts-agent/基于DeepAgent-typescript版本本地编程智能体前端约束.md)第 2、4 节、[技术参考](ts-agent/typescript版本DeepAgent与Langchain框架开发技术参考文档.md)第 15 节、[生产实践](ts-agent/typescript版本DeepAgent框架开发常见生产实践.md)第 4、5 节要求单一有序输出、区分终态、重试有界。侧栏的项目终端使用独立的 TerminalStreamEvent 通道，Deep Agents 的模型增量不参与 PTY 回滚。保留 Rust 对会话、输出顺序、行列上限和进程释放的所有权，前端只处理显示、测量和类型化尺寸请求。
- 此前的单次扩宽验证未覆盖已有多屏历史时的系统重绘。真实分隔条移动 12 步时，旧版在松手前发送了 12 个尺寸请求。Windows 10 构建 19045 的 PowerShell 7 输出 42 条编号记录，从 70 列到 110 列往返四次后只剩 21 个不同编号，另有 4 条重复。原逻辑强制 xterm 重排后，旧版 ConPTY 从视口顶部重绘，覆盖了移回视口的历史，或把当前内容留在回滚区。
- 旧版也会在 Shell 退出后继续尝试调整尺寸。模拟会话退出、在途请求迟到并继续拖动，原实现多发 1 次请求。现场日志没有这次提示对应的宿主错误码，不能断定当时是会话关闭还是系统调用失败。

### 前端修复

- [TerminalRuntime](../src/features/local-terminal/terminal-runtime.ts) 复用分隔条的布局拖动信号。拖动期间保留原网格并继续处理输出，释放或取消后重新测量。普通窗口调整仍沿用原有缓冲区防抖。旧版 ConPTY 使用临时标记固定回滚区与活动屏幕的分界，局部调整空白行，只向宿主发送最终网格。首行恰好是续行时使用锁定的 xterm 6.1.0-beta.303 的 BufferLineApiView 内部行标记。升级时如结构变化则退回原生布局，需重跑跨边界续行测试。光标下已有内容和备用屏幕保留原生行为。未复制历史或按文字去重。
- [TerminalPane](../src/features/local-terminal/TerminalPane.tsx) 将可用会话与待关闭的会话区分。退出、失败、会话已关闭或不存在后停止同步，并阻止迟到的启动结果恢复连接。每个窗格至多一个请求在途，最新尺寸发生 terminal.resize_failed 时延迟 100 ms 重试一次，持续失败保留提示。新网格、退出、卸载均取消待执行的重试。

### 验证

- WSL 使用 pnpm 11.14.0。pnpm typecheck 和 pnpm exec vite build 通过，构建保留原有 CSS 伪类和大分包告警。pnpm test 通过 165 个文件、1,051 项，失败 0 项。[终端缓冲测试](../src/features/local-terminal/terminal-transcript.test.ts) 新增两组连续重绘和一组光标下方内容、备用屏幕回归。两组重绘用例在修复前均失败。
- [浏览器脚本](../scripts/verify-terminal-scroll.mjs) 使用 Playwright 1.62.1、无头 Chromium、真实 AiChatCompanionPanel、ResizableHandle、ProjectTerminalTab 和 xterm，模拟 Tauri IPC。20 项通过、0 项失败、0 个页面异常。包含拖动中停顿和输出、合法同文重复、240 行历史往返、临时与持续失败、退出先于启动回执、关闭先于退出事件。
- 独立 Windows 验证使用 portable-pty 0.9.0。先将 PowerShell 5.1、PowerShell 7 和 CMD 的真实输出分块回放，5 组共 42 个检查点通过。随后用隔离测试桥把浏览器分隔条的最终列数传给 Windows ConPTY，再将真实重绘送回侧栏。PowerShell 5.1、PowerShell 7、CMD、WSL Bash 分别从 64 列出发，依次扩至 99、98、96、94 列，每次再缩回 64 列。共 32 次拖动，按住期间 0 次尺寸请求，每次松手 1 次。含初始状态的 36 个检查点中，42 条编号内容均完整、有序且仅出现一次，0 个尺寸错误和页面异常。
- 真实 ConPTY 联调使用测试桥，未在用户运行中的 Tauri WebView2 上执行，也未连接 SSH。未更改样式、启动入口和测量埋点。按[后端规范](03-backend-standards.md)第 16.1、16.2 节核对 11 月 3 日和 11 月 6 日基线，未执行专项性能检测（用户未要求）。

## 2026-12-14 终端历史、宽度变化和 Agent 差异摘要

### 依据与实现

- [本地编程智能体前端约束](ts-agent/基于DeepAgent-typescript版本本地编程智能体前端约束.md)第 2、4 节、[技术参考](ts-agent/typescript版本DeepAgent与Langchain框架开发技术参考文档.md)第 8、15 节和[生产实践](ts-agent/typescript版本DeepAgent框架开发常见生产实践.md)第 3、5 节要求按轮次显示宿主确认的文件变更，将工具结果和正文分开。已有 `latestAgentFileChange` 能提供最新净变更，输入区之前仅在无障碍名称中保留文件数。`AgentDiffPopover` 现在常显文件数和增减行数，撤销归零后入口不可展开。共享的 `AgentFileDiff` 文件行将操作类型保留给读屏，路径和行数仍可见。未改变回执、项目授权、历史查询范围或模型调用。
- 上述文档的模型流不提供本地 PTY 终端历史或画面重排能力。按 [DESIGN.md](../DESIGN.md) 第 7.9 节，`TerminalPane` 在历史浮层打开时查询当前 Shell 组，取代 AI 项目终端一直传入的空数组。终端页工具栏与 AI 侧边栏共用查询，保存成功后取消旧读并刷新，读取失败可重新打开重试。数据库命令行继续使用客户端自己的历史。Rust 负责 Shell 提示符、命令边界和持久化。Git Bash 用带会话标记的提示符通知恢复采集，运行中程序的输入不参与下一条命令拼接。
- 本机 Windows 10 构建号为 19045。锁定的 `@xterm/xterm 6.1.0-beta.303` 在 `CoreTerminal` 中为低于 21376 的 ConPTY 推断软换行，但 `Buffer._isReflowEnabled` 同时会关闭重排。`terminal-runtime.ts` 在同步改变列数时暂时只传 ConPTY 后端，随后恢复原构建号。正常解析保留旧版换行判断。宿主允许本地 ConPTY 重排光标行，窗格复显后刷新，启动中及拖动时只同步最新网格。保留 5,000 行回滚预算，未复制屏幕或重写历史输出。应用主动发出的硬换行和全屏程序的布局仍由其自身决定，旧版 ConPTY 恰好占满末列时的换行识别仍受 xterm 启发式判断限制。

### 验证范围

- WSL 执行 `pnpm typecheck`、`pnpm test` 和 `pnpm exec vite build`，类型检查和构建通过，164 个测试文件共 1,046 项通过。构建有 CSS 伪类及大分包告警。
- `scripts/verify-terminal-scroll.mjs` 使用无头 Chromium、真实 xterm 和模拟 IPC，13 项通过，页面异常为零。覆盖启动中拖动、连续调整尺寸、软换行与硬换行、回滚与隐藏恢复、全屏滚轮、历史失败重试、只插入不执行、侧边栏与工具栏共享以及连续 CMD 命令。
- 另用真实 React 组件和模拟差异回执检查浅色、深色、跟随系统的明暗两种解析，最窄 452px。悬停、点击固定、文件行展开、键盘 Enter、Escape、归零均通过。范围选择器和待办沿用现有组件，未新增禁用态。
- Windows 隔离验证用 `portable-pty 0.9.0` 采集 Windows PowerShell 5.1、PowerShell 7、CMD 与 Git Bash 的 ConPTY 输出。48 列扩至 105 列后，四组长文本在 xterm 本地重排和收到系统重绘后都完整出现一次。Windows `cargo test --lib --no-default-features --features binding-export` 筛选终端、存储与 DPAPI 测试，32 项通过。另有 1 项仅在验证副本中执行的读回测试，将两版 PowerShell 的真实标记分块送入项目解析器，校验首个提示符、首条命令、退出码 0 和 7、跨版本去重以及隔离 SQLite 关闭重开后的顺序。
- WSL 的 `cargo check --lib --no-default-features --features binding-export` 与改动文件的 rustfmt 检查通过。WSL 单测编译仍受 `file_browser/actions.rs` 在非 Windows 下缺少 `Command` 导入、测试构建未识别 MySQL 的 `retry_connection_refused` 方法影响。未改动这两处。未在运行中的桌面 WebView2 窗口或真实 SSH 会话上做整链路测试。
- 按[后端规范](03-backend-standards.md)第 16.1、16.2 节核对 11 月 3 日、11 月 6 日的历史基线。没有新增入口或改变性能埋点。未执行专项性能检测（用户未要求）。

## 2026-09-06 原始验证记录

日期：2026-09-06。分支：`develop`。基线提交：`416d2f5`，包含本次未提交修改。

## 实现边界

本轮把本地终端与 SSH 终端统一到 VS Code 提交
`48ac1875628144c02d79ff412e0323af9991dfc7` 的核心渲染生命周期，不移植 VS Code 的搜索、
图片、连字、装饰、持久会话或智能体标题识别：

- 原始 PTY 输出按 Channel 顺序仅调用一次 `xterm.write(data, parsedCallback)`。不再序列化活动屏幕、
  推断旧文本或把历史写回 xterm；普通滚轮完全由 xterm 处理。
- 固定 `@xterm/xterm 6.1.0-beta.303`、`@xterm/addon-webgl 0.20.0-beta.299`，测试使用
  `@xterm/headless 6.1.0-beta.302`；已移除 Fit 和 Serialize addon。当前 xterm 版本存在
  alternate buffer 小像素滚轮增量被吞掉的上游回归，因此通过 pnpm patch 原样引入 xterm.js
  PR #6118（提交 `87790812dbd86beacfa2446e060a56dbcf14c98a`）的修复；应用层不再注册
  `attachCustomWheelEventHandler`，普通历史滚动和 Codex/Vim 等全屏 TUI 的滚轮输入都交给 xterm。
- WebGL 动态加载；同一实例只有一个加载任务和上下文。加载/激活失败后全局保留 DOM renderer，
  上下文丢失时立即释放当前 WebGL addon。每次渲染器变化后重新测量网格。
- 使用公开的 `terminal.dimensions.css.cell` 计算网格。正常缓冲少于 200 行时立即 resize；长缓冲
  立即调整行数，把列数重排延迟 100ms；隐藏实例使用 idle job，恢复可见时 `flush()` 并重新测量。
- 已启动 Tab 保持 PTY 和 xterm 缓冲，但非活动 Tab 使用 `display:none`。Tab 与 Pane 使用 memo 边界，
  切换只改变旧、新两个 Tab 的可见性。
- `Started` 事件携带 ConPTY 特征。本地 Windows 会话读取 `CurrentBuildNumber`，失败时为 `null`；
  SSH 不设置 Windows PTY 特征。项目未捆绑 ConPTY DLL，因此 `reflowCursorLine` 为 `false`。
- xterm 解析完成后按 JavaScript UTF-16 code unit 确认输出。ACK 为 5,000 的倍数、单次最多
  100,000 且最多一个 IPC 在途；后端未确认量大于 100,000 时暂停，小于 5,000 时恢复。
  本地暂停 PTY 管道读取；SSH 仅暂停 output 分支，输入、resize 和取消仍可处理。
- Tab 关闭时先断开 Channel、输入/resize 调度与 WebGL，清空未发送输入并释放 UI，然后立即发起
  幂等后端关闭；不等待在途 ACK。原有 pane 释放屏障与 3 秒有界后端回收仍保留。

终端启用 `scrollOnEraseInDisplay: true` 和 5,000 行 scrollback。应用输出 ED2 时，旧视口进入
scrollback 的行为完全采用 xterm/VS Code 语义；不再用本地去重逻辑改变结果。

## 自动验证结果

环境：WSL，Node 24.18.0，pnpm 11.14.0，Rust 1.97.1；均使用仓库既有 WSL 依赖和同一 pnpm store。

```bash
pnpm test
pnpm typecheck
pnpm build
pnpm bindings:check
cargo fmt --all -- --check
cargo test --manifest-path src-tauri/Cargo.toml --lib --no-default-features
cargo clippy --manifest-path src-tauri/Cargo.toml --lib --no-default-features -- -D warnings -A clippy::default_constructed_unit_structs
cargo check --manifest-path src-tauri/Cargo.toml --target x86_64-pc-windows-gnu --lib
pnpm --package=playwright@1.62.1 dlx -c 'node scripts/verify-terminal-scroll.mjs /root/.cache/ms-playwright/chromium_headless_shell-1234/chrome-headless-shell-linux64/chrome-headless-shell'
```

- 前端：74 个测试文件、354 项通过、0 失败；类型检查与生产构建通过。
- Rust：245 项通过、0 失败；格式、bindings、一项既有 Clippy 告警豁免后的严格 Clippy、
  Windows GNU 目标编译检查通过。
- Chromium 页面回归：6 项通过、0 失败、0 页面异常。覆盖原始输出只写一次、原生滚轮在继续输出时
  保持 viewport、resize 不回灌、隐藏时继续解析/ACK 且不产生 render event、重新显示后刷新视口，
  以及 Codex 使用的 alternate buffer 中 `deltaY=-20/+20` 的平滑滚轮输入会发送 `ESC[A/B`。
- 单元测试覆盖 UTF-16 计数、ACK 高低水位和单在途限制、关闭唤醒、本地与 SSH 控制分支、
  200 行/100ms/隐藏/flush resize 分支、WebGL 激活失败与上下文丢失，以及 CJK/emoji、ANSI 覆盖、
  CSI 2J/3J、DEC 2026、alternate buffer、滚动和连续 resize 的固定转录比较。

未豁免的 `cargo clippy ... -D warnings` 仍会被任务外既有的
`modules/port_processes/service.rs:106` `default_constructed_unit_structs` 告警阻断；本轮没有修改该模块。

## WSL 诊断采样

`pnpm measure:terminal-scrollback` 使用锁定的 `@xterm/headless`，对 8 个会话、每会话 5,030 行和
502,998 字节重复运行三次：写入耗时中位数 109.5ms、最差 113.3ms；保留堆均为 17.58MiB，
释放后均为 2.48MiB。这只验证有界 headless buffer，不包含 WebView2、WebGL、IPC、ConPTY 或 SSH，
也不是满足仓库性能结论要求的 Windows 前后对照。

## Windows 实机门禁

当前环境不能执行 Windows WebView2 / ConPTY、Windows PowerShell 5.1、PowerShell 7 或真实 SSH
整链路验收，因此本轮状态只能表述为“实现与静态检查通过，性能待实机验证”。不得据此宣称
“性能已优化完成”或“无泄漏”。

实机必须按 `docs/03-backend-standards.md` 保存原始 CSV/JSON，每项至少重复三次并报告中位数与
最差值：冷启动及 1/4/8 会话、8 个空闲会话 5 分钟且整机平均 CPU 不超过 5%、单会话连续输出
不少于 100MiB、连续 30 次创建/关闭、主窗口关闭与应用退出，以及 PowerShell 5.1、PowerShell 7
和 SSH 的输出连续性与资源回收。还需确认移动窗口不触发 write、resize 不回灌、WebGL 与 DOM
fallback 内容一致、隐藏 Tab 无 render event，以及 Tab 新建/切换/关闭反馈不超过 100ms。关闭后
三秒内进程、线程、句柄与内存必须回到规定基线。
