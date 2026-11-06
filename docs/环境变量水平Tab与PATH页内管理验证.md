# 环境变量水平 Tab 与 PATH 页内管理验证

日期：2026-11-06。分支：develop。本次按用户授权准备本地提交，不推送；仓库未配置远端，无法核对 origin/develop 同步。

> 首版与后续样式记录保留当时口径；当前交付以 DESIGN.md 及文末“提交前验收”为准。创建日期列已移除，提交前已重新执行完整相关回归与性能对照。

## 改动范围

- 环境变量与 PATH 管理改为水平 Radix Tabs，复用项目 Table、Select、CopyButton、搜索样式与已有 dnd-kit 排序能力；搜索缩为22rem，来源默认全部，32px工具栏图标按钮统一对齐。
- 普通变量增加来源、创建日期列，双击行或聚焦后按 Enter 打开现有编辑弹窗，操作列常显打开目录、复制 `变量=值` 与更多菜单。脱敏值禁止复制。当前 Rust DTO 不提供单个变量创建时间，日期显示“—”并说明无法获取，不使用快照时间伪造创建时间。
- PATH 变为页内表格，双击进入输入框，Enter/失焦保留草稿，Escape还原本次输入。使用拖拽手柄和键盘排序，禁止跨用户/系统来源移动；提供文件夹、复制和移除图标，新增与保存位于右上角。
- PATH 草稿保留于页面内；筛选、切换 Tab 和刷新不覆盖编辑。显式保存沿用类型化 IPC、原值冲突校验及保存成功 Toast。多来源按序保存，部分失败时只保留失败来源为脏草稿；关闭工作区沿用现有离开保护，不自动保存系统变量。
- 相关文件为 `src/features/environment-variables/`、`scripts/verify-environment-variables.mjs`，以及 `DESIGN.md` 和 `src/styles/tokens.css` 中的环境变量规则/令牌。原有文件管理、网络、构建脚本、绑定和共享样式未提交改动予以保留；本次没有依赖、Rust DTO、数据库或 migration 变更。

## 环境与已执行检查

前端验证副本：`D:\DeveloperToolbox\environment-tabs-20261106\source`。由锁文件独立安装 Windows node_modules；全程 Windows CMD、`C:\Program Files\nodejs\node.exe` v24.12.0、`C:\Program Files\nodejs\pnpm.CMD` 11.14.0、同一 `D:\.pnpm-store\v11`，各入口加载项目 `scripts/windows/build-environment.cmd`。源码与验证副本的本次前端文件逐个 SHA-256 一致，未复用 WSL node_modules。

以下均由智能体执行，无需用户在终端操作：

| 检查 | 执行内容 | 最终结果 |
| --- | --- | --- |
| 锁文件安装 | pnpm install --frozen-lockfile --offline | 通过，无依赖变更 |
| 类型检查 | pnpm typecheck | 通过，0错误 |
| 相关测试 | pnpm test src/features/environment-variables --maxWorkers=2 | 3文件、11项通过，0失败 |
| 生产构建 | pnpm build | 通过，0错误；保留第三方 CSS :export 和大分块警告 |
| 定向界面回归 | pnpm exec node scripts/verify-environment-variables.mjs | 21场景通过，0失败，浏览器运行异常0 |
| 样式机械检查 | impeccable detect --json，针对本次页面、表格、PATH组件与CSS | 返回空结果，无命中 |
| 差异检查 | git diff --check | 通过 |

单测覆盖默认全部来源且排除 WSL、路径解析、稳定键排序、后台刷新保留原值、部分保存成功后保留失败来源、空 PATH 与新增来源。界面回归使用 Windows Edge headless 和完整 AppShell，所有环境 IPC 均为 Mock；未写真实注册表，未打开实际文件夹或系统设置。

21场景包含普通变量复制/打开目录、新建来源、双击编辑、失败重试、重复提交和关闭等待、后台刷新错误恢复；PATH 切换与刷新后的草稿保留、键盘拖拽、排序后保存、Escape取消编辑、新增/复制/移除、部分成功重试、关闭时取消放弃草稿；四种主题组合的两页在1280/960/480宽度下布局与滚动条；512项PATH、1200个普通变量虚拟化；离开页面释放状态栏；无浏览器异常。

## 主题、状态与证据

- Light、Dark、System→Light、System→Dark均经实际DOM与24张截图核对；复查深色两页和窄窗口PATH截图。两页内容使用云文档分栏内容表面，搜索、来源和图标按钮保持32px对齐，窄窗口搜索独占一行，宽表内部横向滚动。
- default、hover、focus-visible、active、selected、disabled完成源码层叠检查；双击、菜单、键盘排序、选中与禁用保存/复制等行为由定向回归覆盖。普通行内操作保持透明背景，复制成功/失败前景不被hover覆盖。完整原生窗口人工逐状态验收仍未执行。
- 构建与脚本日志：`D:\DeveloperToolbox\environment-tabs-20261106\build-verified.log`、`probe-stable.log`、`design-detect.json`。
- 最终JSON和24张截图：`D:\DeveloperToolbox\temp\environment-frontend-JOxM4D`，`results.json`记录21通过、0失败与测试端口。
- 调试阶段的失败证据保留于同级 `environment-frontend-nWMgaq`、`GrWESL`、`Xh3IJX`、`4tXLYj`、`mJsFDx`。旧探针存在键盘传感器就绪、来源切换后的行数假设、Select关闭焦点时序及截图尺寸切换超时问题；修正探针等待状态、前台绘制与尺寸/Tab切换顺序后，最终完整回归通过。上述失败记录未删除，未计作最终通过。

## 进程与未验证项

测试Vite、Edge及其子进程均已关闭；最终端口59159/59160无监听。Windows进程审计对所有本任务浏览器profile及验证副本检查为0保留进程，记录在 `D:\DeveloperToolbox\environment-tabs-20261106\process-audit.json`。未停止原有共享服务。

未执行真实用户/系统注册表写入、管理员Helper与真实文件夹打开验收；未构建Windows桌面发行包。创建日期数据源缺失仍是明确限制。构建通过和Mock回归不能替代这些原生操作验收。

按项目规则，此次非提交阶段未执行启动/页面性能专项测量、基线对照或三轮回归；保留既有埋点与预算，留待获授权提交时验收，不宣称性能达标。未扩大为全量无关功能测试。

## 后续样式调整（2026-11-06）

按用户新意见删除创建日期列、对应单元格、虚拟表格列跨度与日期宽度令牌，表格最小宽度从52rem调整为45rem。环境变量和PATH的来源列均复用现有badge样式：用户变量为浅蓝、系统变量为浅绿，深色主题映射为深色表面和浅色文字，保留文字区分。新增、添加目录、保存PATH等全部页面图标按钮取消蓝色背景，复用中性图标按钮的透明默认态、中性hover/open/active、焦点环和禁用反馈；弹窗底部文字按钮继续遵循全局语义。同步更新DESIGN.md与Light/Dark来源标签语义令牌。

本轮仍使用同一Windows验证副本、Node、pnpm和store，加载同一build-environment入口。智能体执行 `pnpm typecheck`、`pnpm test src/features/environment-variables --maxWorkers=2`、`pnpm build`：类型检查与构建通过，11项相关测试通过、0失败；保留既有第三方CSS与分块警告。`git diff --check`通过。

针对本次样式运行隔离的 `pnpm exec node scripts/verify-environment-source-tags.mjs`（临时验证脚本位于D盘验证副本），10项通过、0失败：删除日期列；Light、Dark、System→Light、System→Dark的两页来源标签配色、文本对比度≥4.5、所有图标按钮默认背景透明、480px下无页面外溢；浏览器运行异常0。共8张截图，人工复查浅色变量页与深色PATH页。hover/focus-visible/active/selected/disabled完成源码层叠检查；未进行原生桌面窗口人工逐状态验收。未扩大运行此前21项功能交互回归，未重新执行页面性能专项测量。

证据：`D:\DeveloperToolbox\temp\environment-frontend-VIU9Ie`；检查、构建与定向回归日志分别为 `D:\DeveloperToolbox\environment-tabs-20261106\source-tags-check.log`、`source-tags-build.log`、`source-tags-probe-final.log`。最初临时探针将隐藏PATH表头一并统计导致列数断言失败，已收窄到普通变量表；失败证据保留在 `environment-frontend-qvguuG`，未计为通过。

本轮Vite与Edge均已关闭，Windows进程审计0保留，61421/61422无监听；证据为同目录 `source-tags-process-audit.json`。保留原有共享服务与工作区改动，未提交代码。

## 提交前验收（2026-11-06）

提交范围限定为环境变量与 PATH 页内管理及其必要公共组件、令牌、验证脚本，共16个文件。共享 DESIGN.md 与 tokens.css 仅暂存本任务差异；网络、文件管理、构建存储等原有工作区改动均保留。本次无依赖、后端业务、契约或 migration 变更。基线为 `6ef40ddaac971b8d69ac81d8ebc342a7ade2eab6`；最终测量源码树为 `f877266b8cde60abe7f06d9a5aed20cf3ed41ccc`，此后仅更新本验证文档。

### 精确源码与功能验证

独立验证副本 `D:\DeveloperToolbox\environment-tabs-commit-20261106\source` 由基线归档加本次暂存区文件生成，未包含其他未提交功能；本次所有非文档暂存文件与该副本逐字节一致。继续使用 Windows CMD、Node v24.12.0、pnpm 11.14.0、`D:\.pnpm-store\v11` 与项目 build-environment 入口，锁文件安装未变化。

`candidate-check.cmd` 执行 `pnpm test src/features/environment-variables --maxWorkers=2`、`pnpm desktop:prepare`、`pnpm exec node scripts/verify-environment-variables.mjs`。相关单测3文件11项通过，严格 TypeScript 检查与桌面前端构建通过，21项界面回归全部通过，最终失败0。构建准备10492ms单列，其中 Vite 构建6.51s；未计入原生启动或页面可见耗时。第三方 CSS `:export` 与大分块警告仍存在。

21项完整回归重新覆盖双击、复制、打开目录的类型化 IPC、来源筛选、新建、保存失败重试、PATH 草稿与部分成功、键盘排序、取消关闭、两页四种主题组合及1280/960/480宽度、512项PATH与1200个普通变量虚拟化、全局状态栏释放。证据为 `candidate-static-check.log` 与 `D:\DeveloperToolbox\temp\environment-frontend-N5WiX2`。前次10项来源标签专项检查仍保留；本次重新完成全部21项交互回归。

### 同环境性能对照

按后端规范16.1/16.2执行 Windows 实机对照：Windows 10.0.19045.0、20逻辑处理器、相同 Node、同一系统代理规则、同一隔离原生二进制及固定的空业务数据 fixture。二进制 `D:\DeveloperToolbox\environment-perf-after.exe` SHA-256 为 `0B4D985B45DF1A5F72C435CA4F2F42DD740BE9881C835FE803BD954FD4FBA27B`，复用此前已验收的隔离数据目录构建，业务 Rust 源码与基线一致。启动时检查隔离标识 `com.toolsdesktop.startup-perf-acceptance.environment` 与 `D:\DeveloperToolbox\environment-perf-data`，不连接用户业务数据库。

前端基线指纹为 `52ef25a8932762b8c8888ea50cd1a57d72f573c8d59d439265ff7c3fa6b3cab5`，变更后为 `742166db8a930044f5a620d1c4e39be263d2c80faa703c39ec4f258f839bedb6`。分别固化构建产物并核对 hash，不使用正在编辑的工作区作为性能页面。真实注册表只读数据为58个普通变量、103项PATH；没有执行注册表修改或外部AI请求。

测量用 `measure-gate.ps1 -Phase before/after` 调用本次暂存的 `scripts/measure-desktop-latency.mjs`：每个版本3轮全部11个入口，另3轮启动后立即进入环境变量，均使用新WebView profile。普通变量必须有真实数据行且无loading/busy；新增PATH页签必须真实行可见并连续两帧就绪。旧版没有PATH页签，不伪造对应基线。主操作、保存、资源预算与耗时阈值均未放宽。

分批前后对照（每个版本6轮）：

| 场景 | 基线中位 / 最差（ms） | 变更后中位 / 最差（ms） |
| --- | ---: | ---: |
| 原生启动至首页可见 | 701.75 / 944.70 | 690.50 / 753.40 |
| 文档导航至首页绘制 | 169.85 / 214.10 | 157.00 / 161.40 |
| 启动后立即进入环境变量 | 355.60 / 358.70 | 358.40 / 364.50 |
| 接口 | 421.50 / 448.20 | 420.00 / 422.80 |
| 数据库 | 377.70 / 381.30 | 371.20 / 373.20 |
| AI 对话 | 403.40 / 427.00 | 431.50 / 438.60 |
| 知识库 | 420.50 / 456.70 | 433.80 / 442.40 |
| 提示词 | 349.10 / 359.70 | 374.20 / 385.90 |
| 云文档 | 344.90 / 345.90 | 350.60 / 361.40 |
| 文件管理 | 379.40 / 402.60 | 391.30 / 408.50 |
| 终端 | 378.30 / 385.70 | 379.80 / 401.00 |
| 端口与进程 | 343.70 / 369.00 | 361.20 / 366.40 |
| 环境变量 | 343.70 / 349.20 | 367.20 / 379.60 |
| 网络 | 381.70 / 431.20 | 393.10 / 403.00 |
| 首次进入 PATH 页签 | 无此入口 | 31.55 / 43.00 |

分批样本出现多页面同步偏移后，再按“基线→变更后”交替执行3组完整11入口，逐轮还原同一隔离fixture，用于分辨时段负载与真实回退。全部6轮通过：

| 场景 | 基线中位 / 最差（ms） | 变更后中位 / 最差（ms） |
| --- | ---: | ---: |
| 原生启动至首页可见 | 676.20 / 711.30 | 687.40 / 688.00 |
| 文档导航至首页绘制 | 165.10 / 167.30 | 166.90 / 169.60 |
| 接口 | 413.30 / 422.50 | 411.50 / 412.70 |
| 数据库 | 378.10 / 380.90 | 393.00 / 394.10 |
| AI 对话 | 429.70 / 435.00 | 416.60 / 421.00 |
| 知识库 | 446.20 / 446.50 | 454.50 / 463.30 |
| 提示词 | 371.20 / 376.40 | 355.30 / 370.70 |
| 云文档 | 354.90 / 359.10 | 358.70 / 359.90 |
| 文件管理 | 395.00 / 398.40 | 402.70 / 419.50 |
| 终端 | 386.50 / 403.50 | 402.60 / 411.40 |
| 端口与进程 | 363.90 / 370.10 | 372.10 / 379.30 |
| 环境变量 | 378.30 / 391.80 | 376.00 / 392.20 |
| 网络 | 404.40 / 418.50 | 386.90 / 451.80 |
| 首次进入 PATH 页签 | 无此入口 | 26.20 / 35.80 |

环境变量分批中位数增加23.5ms，但交替对照中基线378.3ms、变更后376.0ms，未复现持续回退；立即进入场景中位差2.8ms，样本范围与帧调度波动相当。其他入口交替结果也未显示每组均同向的回退。最终18轮全部通过：首页最差944.7ms，变更后首页最差753.4ms；变更后全部功能入口最差463.3ms，首次PATH页签最差43ms。每轮均正常退出、close请求成功、启动端口快照恰好1次、外部客户端清理成功、运行错误0。

### 发现、修正与保留的失败样本

最初版本提前挂载隐藏PATH拖拽表格、默认全部来源增加普通表格行数、每行复制图标创建动画实例，产生可复现的进入开销。现已将PATH首次访问才挂载且后续保留草稿实例，普通变量超过20项即虚拟化，行内CopyButton保留成功/失败与无障碍反馈但使用静态图标。未增加任务、队列、线程或缓存预算。

测量器旧逻辑将调试器连接/观察延迟计入首页可见时间，保留该诊断值，另以进程启动墙钟加浏览器 timeOrigin/实际绘制样本计算跨进程可见时间。旧关闭探针偶尔将 Tao 事件辅助窗口当成主窗口，导致应用未收到关闭请求；现按所属PID、可见性和 `Tauri Window` 类名定位真实窗口，通过有界 SendMessageTimeout 发送同一WM_CLOSE，继续走现有原生/前端关闭保护，不增加权限或绕过保护。相关API依据：[EnumWindows](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-enumwindows)、[GetClassNameW](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-getclassnamew)、[SendMessageTimeoutW](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-sendmessagetimeoutw)。

全部71份原始结果保留于 `D:\DeveloperToolbox\startup-perf-tabs-*`，索引 `environment-tabs-commit-20261106\all-runs.json`；其中历史15份至少有一项未通过（8份未通过耗时/就绪判断，8份退出异常，含重叠）。包括旧观察时钟1080ms、PATH点击探针未触发Radix激活、进入开销、一次AI对话500.2ms及关闭窗口误选等，均未删除、未改成通过。修正后重新执行上述完整18轮，而非筛选通过样本。变更后测量曾因检测到其他任务的原生编译而在启动前拒绝运行，证据 `gate-after-blocked-by-foreign-build.log`；编译开始于基线结束后，等待其完成才继续，没有停止该编译。

### 清理与限制

`final-process-audit.json` 确认本任务原生窗口、WebView、验证浏览器、Vite与端口1439/19891/51092/51093均已释放；原有桌面应用PID18488、cargo进程PID20924及共享服务保留。隔离fixture已恢复初始状态，历次快照保留于D盘。`git diff --cached --check`通过。

性能样本是同一Windows隔离fixture下的前后对照，不代表任意机器或重负载结果。真实用户/系统注册表写入、管理员Helper、实际文件夹打开、原生窗口人工逐状态验收和Windows发行包仍未验证；Mock界面检查与构建不能替代这些原生操作。Light/Dark/System和hover、focus-visible、active、selected、disabled已完成DOM回归或源码层叠核对，完整原生人工状态验收仍保留为未验证项。本次仅提交已授权任务，不推送，未混入其他并行修改。
