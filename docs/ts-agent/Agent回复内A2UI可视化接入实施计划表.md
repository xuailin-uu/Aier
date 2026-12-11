# Agent 回复内 A2UI 可视化接入实施计划表

制定日期 2026-12-10。仓库核对基线为 `develop@4b6f014` 及当前工作区代码。首版从现有 AI 对话的 Agent 入口发送自然语言请求，读入用户提供的表格数据，在**同一条助手回复**中流式展示折线图或柱状图及文字结论。图表出现后可以查看各系列数值，任务完成并自动折叠执行过程后仍可见，重开会话时可读回。首版的交互在本地完成。

## 一、上游源码与项目接入点

| 核对项 | 上游和项目现状 | 实施决定 |
| --- | --- | --- |
| 协议和发布版本 | [a2ui-project/a2ui，约 19.6k Stars](https://github.com/a2ui-project/a2ui)。官方将 v1.0 标为当前协议。React 和 Web Core 的 `0.17.0` 发布标签均指向 `f30d0c1bf36cdb69e6ed3ed412c17737b7b8575f`。React 发布包入口为 `@a2ui/react`，peer 范围覆盖仓库的 React 19，A2UI 使用 Zod 3.25，Agent workspace 锁定 Zod 4.3.6。 | 从两份 `0.17.0` 包开始集成。React 使用包根的 `A2uiSurface`、`createComponentImplementation`、`MessageProcessor` 和 `Catalog`，前端 Catalog 使用兼容的 Zod 3。Agent 侧保留 Zod 4，三层通过序列化数据交换。实施时核对根锁文件及 Vite 实际解析结果。[版本矩阵](https://github.com/a2ui-project/a2ui/blob/f30d0c1bf36cdb69e6ed3ed412c17737b7b8575f/specification/versions.json) · [React 发布清单](https://github.com/a2ui-project/a2ui/blob/f30d0c1bf36cdb69e6ed3ed412c17737b7b8575f/typescript/renderers/react/package.json) · [Web Core 公共导出](https://github.com/a2ui-project/a2ui/blob/f30d0c1bf36cdb69e6ed3ed412c17737b7b8575f/typescript/core/web_core/src/index.ts) |
| 一次发布完整图表 | v1.0 的 `createSurface` 可携带 `components`、`dataModel`，约定 `root` 为根组件。Web Core 会拒绝同一处理器中已存在的 surface ID，处理器提供 `dispose()`。官方传输约定要求明确帧边界和有序交付。 | 一张图使用一条完整的 `createSurface`，初始组件与数据一起提交。流式显示发生在图表提交和后续文字输出之间。首版交互范围为悬停和键盘查看数据，本地处理，不启用 A2UI 动作回传和函数调用。[协议规范](https://github.com/a2ui-project/a2ui/blob/f30d0c1bf36cdb69e6ed3ed412c17737b7b8575f/specification/v1_0/docs/a2ui_protocol.md#transport-decoupling) · [发布版消息 Schema](https://github.com/a2ui-project/a2ui/blob/f30d0c1bf36cdb69e6ed3ed412c17737b7b8575f/typescript/core/web_core/src/v1_0/schema/agent-to-renderer.ts#L27-L65) · [处理器判重](https://github.com/a2ui-project/a2ui/blob/f30d0c1bf36cdb69e6ed3ed412c17737b7b8575f/typescript/core/web_core/src/processing/message-processor.ts#L1242-L1260) |
| 图表渲染 | 官方 Basic Catalog 有文本、布局、卡片和表单控件，统计图需要自定义 Catalog。React 适配器支持绑定数据属性并渲染注册组件。仓库已有 AI Elements 消息容器，当前 AI 对话没有可复用的统计图渲染器。 | 复用 AI Elements 消息容器和 shadcn/ui Radix Chart 的 Recharts v3 实现。注册单一 `Chart` 组件，Catalog ID 固定为本地注册的 `urn:tools-desktop:a2ui:charts:v1`。色彩与交互状态映射项目语义令牌，渲染器和图表依赖只在回复有图时加载。[A2UI 基础目录](https://a2ui.org/specification/v1.0-basic-catalog-implementation-guide/) · [React 组件适配器](https://github.com/a2ui-project/a2ui/blob/f30d0c1bf36cdb69e6ed3ed412c17737b7b8575f/typescript/renderers/react/src/adapter.tsx#L64-L85) · [Catalog 注册示例](https://a2ui.org/guides/defining-a-catalog/#step-3-register-the-widget-on-your-client) · [shadcn/ui Chart](https://ui.shadcn.com/docs/components/radix/chart) · [项目 AI 对话设计](../../DESIGN.md#713-ai-对话) |
| 模型与宿主 | `deepagents@1.17.0`、`langchain@1.6.4`，本地安装的工具签名支持 Zod 4。当前主图使用 `graph.stream(..., { streamMode: "values" })`，`ModelStream` 仍负责正文增量，`DesktopToolPolicy` 负责模型可见和实际执行的工具。Rust 已为正文、工具和待办维护带任务 ID 和序号的 Tauri Channel。 | 主图注册 `render_chart`，渲染请求沿私有 Node/Rust 帧和现有 Tauri Channel。复用已存在的工具循环、取消、重订阅和终态。图表由 Rust 校验和保存，React 仅承担渲染和本地交互。[运行时依赖](../../agent-runtime/package.json) · [图与工具策略](../../agent-runtime/src/agent.ts) · [会话任务和事件](../../src-tauri/src/modules/ai/chat.rs) · [官方传输说明](https://a2ui.org/guides/agent-integration/#step-5-connect-to-a-transport) |

## 二、首版契约

- **工具输入**为图种 `line` 或 `bar`、标题、可选的单位、横轴标签和一个或多个命名数值系列。类别和系列值按索引对应，保留输入顺序和真实零值，缺失值以 `null` 表示。拒绝空数据、系列长度不齐、非有限数和未知字段。调用结果仅返回图表 ID 或可修正的错误码，Agent 按实际结果补充文字结论。CSV 通过现有项目读取工具获取，聊天文本中的表格也可直接作输入。
- **初始预算**为每条回复 2 张图、每图 120 个类别和 4 个数据系列。工具入参受现有 16 KiB 上限约束，另为 A2UI 帧及每条回复保存的数据设定 16 KiB 和 32 KiB 的上限，均按 UTF-8 字节核对。个数限制与字节限制同时生效。超限由 Agent 按真实数据缩小统计范围或明确说明，结果不得静默截断或编造。
- **私有帧与落盘**使用同一份经过校验的窄形状数据。Node 将工具输入编码成固定的 v1.0 `createSurface`，组件数组只有 `id = root` 的 `Chart`，属性用固定 `@path` 读取 `dataModel` 中的图表。Rust 核对帧属于当前任务的主图调用，复核版本、Catalog、根组件、绑定路径、数据与预算，并分配或确认作用域内的稳定 surface ID。模型输入仅接受图表数据字段，未知组件、表达式、RPC、URL 和其他操作均不进入渲染。图表文本按纯文本处理。
- **确认与顺序**沿用有时限的宿主请求回执；Rust 提交后才投递图表快照并返回成功。按任务和工具调用 ID 去重，相同调用重放返回原结果。同一图标识收到冲突内容时保留已提交的结果并报可诊断错误。发布前沿用宿主事件锁冲刷待发正文，记录 UTF-16 位置及同偏移处的工具先后。数据库写入不持有同步事件锁，任务取消、用户引导和快照按宿主已提交的顺序处理。
- **消息归属**由当前 `taskId`、助手消息 ID 和持久化的图表标识确定。续订使用全量有效快照，组件重复收到同一标识时不重复送 `createSurface`。已提交图表在后续取消或失败后仍可读回。重新生成清除同一消息上的旧图表，旧任务回执无法写入新轮次。分支复制原回复图表，渲染器按回复或图表隔离。完整 A2UI 帧仅用于展示与恢复，模型请求沿用现有正文和工具消息投影。

当前 Node 终态检查要求有正文或生图。首版让提示词和验收都要求图表附简短结论，因而可沿用现有成功条件。图表工具回执成功与整轮完成是两个状态，完成时间仍由现有任务终态决定。[运行时终态检查](../../agent-runtime/src/agent.ts) · [私有管道请求及 16 KiB 参数上限](../../agent-runtime/src/protocol.ts)

## 三、实施任务表

| 序号与前置 | 交付结果 | 实现位置与工作 | 通过条件 |
| --- | --- | --- | --- |
| 1，起点 | 确认发布包和图表 Catalog 能消费项目帧 | 在前端按项目 pnpm 工作区规范引入同版本 A2UI 包，锁定前端 Zod 3.25 与 Recharts 3 的实测兼容版本。用最小 `createSurface` 夹具建立 `Chart` 注册及数据绑定，确认消息处理器、数据模型和 `A2uiSurface` 的接口。锁定包 API 优先于网站的版本化导入示例。 | 在 React 19 下可处理合法单帧，读到 `root` 和期望数据。重复 surface ID 在接入适配层去重，非法版本或组件隔离到单张图，普通回复入口不载入图表包。 |
| 2，依赖 1 | 现有 Agent 真正能调用图表工具 | 在 [工具注册](../../agent-runtime/src/tools.ts) 与 [主图装配及执行白名单](../../agent-runtime/src/agent.ts) 复用 `tool()` 和现有调用预算。只向桌面主 Agent 提供工具，在 [运行时协议](../../agent-runtime/src/protocol.ts) 与 [管道入口](../../agent-runtime/src/main.ts) 扩展图表请求/结果帧、取消和有界等待。宿主未确认时工具不返回成功。 | 本地模拟模型捕获真实请求中的工具定义，模拟分片参数、合法图表、非法图表、取消和预算超限，核对最终工具回执及持续输出的文字。计划、审查、Bash-only 和子图请求保持各自现有白名单。 |
| 3，依赖 1、2 | 宿主校验、落盘和续订 | 在 [Agent 帧处理](../../src-tauri/src/modules/ai/agent.rs) 与 [会话任务和事件](../../src-tauri/src/modules/ai/chat.rs) 接入类型化分支。由 [Agent Repository](../../src-tauri/src/infrastructure/ai_agent_repository.rs) 落盘；追加带旧数据默认空值的 SQLx migration，在单条消息读回、分页、终态、重新生成及 [分支复制](../../src-tauri/src/infrastructure/ai_chat_branch_repository.rs) 同步处理快照。Rust DTO、Specta 绑定与 Mock 同批更新。 | 同任务同调用只存一张图，数据库失败或迟到帧不污染快照。完成、取消、失败和重启后读到一致结果；断开后重订阅无需再调用模型。旧会话无需补数据即可读，分支只复制选中范围内的图表。 |
| 4，依赖 1、3 | 图表在回复正文中可见，折叠过程后仍保留 | 复用 [回复容器](../../src/features/ai-chat/AiChatPage.tsx)、[执行展示](../../src/features/ai-chat/AgentThinking.tsx) 与 [正文及工具时序](../../src/features/ai-chat/agent-execution-model.ts)。在活动 Channel 处理时合并待发正文并接收快照。在 [引导拆分](../../src/features/ai-chat/message-cache.ts) 结合 UTF-16 偏移、工具顺序和引导处图表快照边界，区分同偏移处引导前后的图表，兼容无新字段的历史。按消息身份稳定挂载图表，让其位于折叠内容之外。 | 可观察到文字 → 图表 → 后续文字，且普通消息、旧消息、详细/简洁模式和重新生成均正常。emoji 边界、同偏移多图、正文替换快照、引导和终态不丢图、不重复、不切断字符。 |
| 5，依赖 4 | 可交互图表与原生视觉验收 | 用项目现有主题、焦点和滚动条令牌配置图表，按回复区域限定样式。渲染处理器与订阅随对应视图释放，容器尺寸改变时保持布局可用。渲染失败给出单图回退提示并继续显示正文；整轮失败继续使用全局 Toast。若需新增样式约定，同批更新 `DESIGN.md`、`src/styles/tokens.css` 及组件。 | 用图表的标题、单位、系列和数据提示核验键盘、悬停、可访问的数值读取、Light/Dark/System、窄窗和长标签。对存在的控件检查 hover、focus-visible、active、selected、disabled 与样式层叠。Strict Mode 重挂载与离开会话后无重复图表和遗留订阅。 |
| 6，依赖 2 至 5 | 从 AI 对话入口完成一轮真实工作流验收 | 先以本地模型协议夹具和隔离数据库覆盖工具调用到回复显示。再以获授权的隔离模型配置和 Windows WebView2 核对实际调用回执、DOM 可见结果和重开会话的数据读回。输出首测、修复复验、最终结果及未验证项。 | 使用下节固定 CSV 分别生成折线图和柱状图，查到实际宿主工具回执及正确数据，生成中图表已可见，执行过程折叠后仍可操作，重开后同样。真实模型和 WebView2 分别记录结果。 |

## 四、仓库技术依据与取舍

| 文档章节 | 做法及成立条件 | 接入时如何落实 |
| --- | --- | --- |
| 技术参考 §2、§4、§16 | 结构化结果适合可校验数据，图工具必须同时出现在模型工具定义和执行许可中，半截参数只用于展示进度。 | 使用现有 `tool()` 和 `DesktopToolPolicy`，在工具真正执行后提交图表。与正文共用此轮模型调用流程，不为生成图表额外调用模型或引入 A2UI Agent SDK。用模型协议夹具捕获实际请求和调用 ID。[结构化结果](./typescript版本DeepAgent与Langchain框架开发技术参考文档.md#2-langchain-models多模态与结构化结果) · [工具调用](./typescript版本DeepAgent与Langchain框架开发技术参考文档.md#4-内置工具与-function-calling) · [中间件](./typescript版本DeepAgent与Langchain框架开发技术参考文档.md#16-langchain-中间件) |
| 技术参考 §6、§15，生产实践 §1、§4、§5 | 有序送达、同轮归属、有限重试、确认副作用和持久化读回是桌面宿主的责任。文档 §15 对旧实现的 `graph.invoke` 描述已落后于当前主图的 `stream("values")` 入口。 | 保留当前模型回调作为正文来源。图表用已确认的宿主快照，通过现有通道推送和恢复。验证丢失回执时按同一标识重放，模型工具、持久状态、可见图表和终态分别有可核对的证据。诊断日志记录关联 ID、计数、耗时及错误码。[重试与副作用](./typescript版本DeepAgent与Langchain框架开发技术参考文档.md#6-重试异常与副作用) · [流式展示](./typescript版本DeepAgent与Langchain框架开发技术参考文档.md#15-流式传输与聊天展示) · [生产实践](./typescript版本DeepAgent框架开发常见生产实践.md) |
| 前端约束 §2、§4、§5，后端规范 §16.1、§16.2 | 活动事件复用对话订阅，显示状态属于组件，历史由 TanStack Query 从宿主读取。图表模块按需加载，历史基线用于明确请求的专项性能检测。 | 延续待办快照的消费模式，组件只保存渲染器和局部交互状态，拦住旧轮次事件。核查 renderer 依赖按需分块，常规验证覆盖类型、绑定、功能和资源释放。历史 AI 对话基线中位数 423.4 ms、最差 450.6 ms，本计划未测新增图表路径。[前端约束](./基于DeepAgent-typescript版本本地编程智能体前端约束.md#2-桌面端的流与状态归属) · [后端规范](../03-backend-standards.md#161-启动与页面耗时) · [历史验收基线](../2026-11-06代码提交前验证.md#windows-性能对照) |

## 五、验收数据与通过条件

```csv
月份,线上销量,门店销量
2026-01,120,90
2026-02,150,95
2026-03,135,110
2026-04,180,105
```

| 场景 | 可观察结果 |
| --- | --- |
| 绑定含 CSV 的隔离项目，问「按月份画线上和门店销量折线图，指出两个渠道各自最高的月份」 | 图表含四个月和两个系列，八个值与 CSV 一致，文字结论为线上 4 月 180、门店 3 月 110。宿主回执显示一次成功入库。换成并列柱状图的独立请求时，数据和排列顺序一致。 |
| 模拟模型在图表提交后暂停，再继续输出结论 | 等待期间可看到完整图表，继续后结论仍位于图表之后。执行过程自动折叠、切换简洁/详细模式时，图表仍直接可见。 |
| 源数据含 0、空单元格、负值、中文和 emoji，再注入错位、超限和未知组件 | 0 与空值可辨认，合法数据保留符号和标签。无效调用返回明确错误且没有新增 surface，后续合法调用或正常文字仍可显示。 |
| 图表落盘后丢弃回执、重复快照、切换会话、重开应用、建立历史分支 | 每个所属回复只显示一次，相同 ID 回执不再执行；其他会话没有串图。旧会话可读，分支中的原图表和文字顺序与来源一致。 |
| 生成中插入引导、取消和重新生成 | 引导前后的图表保持实际顺序。取消后保留已提交的图表和正文；新轮次起始图表为空，延迟到达的旧帧不改变它。 |

实施验证复用 `pnpm --filter @tools-desktop/agent-runtime typecheck`、`pnpm --filter @tools-desktop/agent-runtime test`、`pnpm check` 及受影响的 Rust 测试。命令和隔离测试由智能体执行，结果填写实际通过数、失败数和未覆盖项。SQLite 迁移先在夹具验证，实际库按仓库授权规则处理。真实模型验收使用授权的隔离配置，Windows 界面验收使用约定入口与隔离数据，结束后核对本次启动的进程和端口已释放。

## 六、总结

首版用一份小型图表契约打通主 Agent 工具、Rust 任务/消息持久化及 React 内联渲染。A2UI 负责组件和数据的声明式表达，Recharts 负责统计图，现有 Tauri Channel 负责把图表与正文保持在同一轮回复。

## 七、实现与验收记录

2026-12-10，折线图和并列柱状图已接入主 Agent。运行时复用私有宿主请求和工具回执，Rust 按任务、调用和消息定位后提交图表快照，React 将图表作为回复正文渲染。绑定、SQLite 迁移、分支复制和同偏移处的引导拆分一并更新。[Agent 工具](../../agent-runtime/src/charts.ts) · [宿主图表契约](../../src-tauri/src/modules/ai/agent_charts.rs) · [React 图表渲染](../../src/features/ai-chat/AgentChartSurface.tsx) · [验收 CSV](../../test/fixtures/agent-chart/sales.csv)

| 验收项 | 记录 |
| --- | --- |
| 前端及运行时 | 前端类型检查、155 个测试文件的 969 项测试通过。TS Agent 运行时 173 项通过、2 项按现有条件跳过。Specta 绑定检查通过。Windows CMD 的前端打包通过，构建清单确认图表渲染器是独立动态入口。 |
| Rust 宿主、本地模型协议 | 一项 CSV 集成测试覆盖两种图表，逐一断言生成中的快照、续订、工具回执、终态和 SQLite 分页读回。引导时序回归一项、会话分支回归四项通过。首轮曾因图表误依赖生图上下文而未提交，改为复用当前对话任务后复验通过。 |
| Windows WebView2、本地模型协议 | 在隔离窗口里，从 AI 对话的 Agent 输入区用同一份 CSV 发送两轮。折线图与并列柱状图均在生成中出现，执行过程默认折叠及手动展开再折叠后仍可见。重开同一会话后恢复，并从宿主消息读回 4 个月、2 个系列和 8 个数值。 |
| Windows WebView2、主题和数据提示 | 核对显式浅色、显式深色及跟随系统的深浅切换，卡片背景跟随主题令牌。柱状图获得键盘焦点后显示焦点环，方向键和指针悬停均显示完整月份、两个系列及数值。 |
| 真实模型 | 配置地址的根路径返回 HTML。核对到同一服务的 v1 API 路径后，模型请求返回 HTTP 403 `insufficient_user_quota`。真实模型未产生图表工具调用，待可用的隔离模型配置复验。 |

执行过的检查包括 `pnpm typecheck`、`pnpm test`、`pnpm --filter @tools-desktop/agent-runtime test`、`export-bindings --check`、`cargo test … agent_chart_csv_streams_and_reopens_from_sqlite -- --ignored`、`pnpm build --mode desktop` 和 `git diff --check`。Windows 验收使用 D 盘独立应用数据及 WebView2 缓存，验收进程和监听端口均已释放，原桌面应用继续运行。

## 八、官方基础组件目录接入

基础组件复用项目锁定的 A2UI 0.17.0 官方 React 渲染器及 v1.0 Basic Catalog。目录完整包含 7 个布局组件、5 个内容与媒体组件、6 个控件，另带格式化、输入校验、逻辑与链接等官方函数。主 Agent 可调用 `render_ui`，原 `render_chart` 继续接受折线图和并列柱状图数据。[官方基础目录](https://a2ui.org/concepts/catalogs/#the-basic-catalog) · [客户端接入](https://a2ui.org/guides/client-integration/)

| 技术依据 | 实际接入 | 验收 |
| --- | --- | --- |
| 技术参考 §2、§4、§16 的结构化数据、工具调用与策略校验 | 在主图登记 `render_ui` 并纳入现有 32 个工具名额。使用官方消息处理器的严格校验核对组件属性、树和绑定，工具收到宿主确认后才返回成功。 | 核对软件包的组件集合与夹具的 18 种类型相等，验证真实运行时呈现的工具定义、提交帧、成功回执和文字终态。[运行时工具](../../agent-runtime/src/reply-ui.ts) · [技术参考](./typescript版本DeepAgent与Langchain框架开发技术参考文档.md) |
| 技术参考 §15、生产实践 §1、§5 和前端约束 §2 的宿主归属及有序快照 | 两类组件共用现有回复快照、位置和持久化。沿用之前 SQLite 的列和序列化形状，旧图表可原样读回。Rust 再校验主图调用、目录、大小、媒体及事件参数。单组 48 节点、16 KiB，同一回复共两组、32 KiB。 | 验证两类的准入判断、流式显示和重开恢复。媒体接受已提供的公开 HTTPS 或小型受支持的内联资源。外部链接按钮走桌面链接入口。未知目录、任意函数和动态媒体 URL 在当前宿主配置中被拒绝。[类型与准入](../../src-tauri/src/modules/ai/agent_reply_ui.rs) · [流式展示](./基于DeepAgent-typescript版本本地编程智能体前端约束.md#2-桌面端的流与状态归属) |
| 官方用户动作与设计规范 §7.13 的回复交互 | 基础组件单独按需加载，样式映射项目语义令牌。标签页、弹窗及字段编辑由官方组件在本地处理。按钮事件按绑定参数把值加入当前会话草稿。 | 从 AI 对话发送覆盖 18 种组件的单轮请求，核对进行中显示、折叠后可见、历史读回、表单草稿、页签、媒体和弹窗交互。[组件渲染](../../src/features/ai-chat/AgentBasicSurface.tsx) · [测试夹具](../../test/fixtures/agent-ui/catalog.json) · [设计规范](../../DESIGN.md#713-ai-对话) |

真实模型使用授权的隔离配置，模型输入仅含示例任务和公开媒体地址。Windows 验收、构建和资源释放与 §七采用同一口径，图表和基础组件的按需分块按后端标准 §16.1 核对。历史 AI 对话基线沿用 2026-11-06 的报告。[历史验收基线](../2026-11-06代码提交前验证.md#windows-性能对照)

### 2026-12-10 验收结果

| 验收项 | 实际结果 |
| --- | --- |
| Windows WebView2 和本地模型协议 | 真实桌面 Agent 收到工具定义，回执确认全部 18 种组件。界面在生成尚未结束时直接显示在回复里，执行过程默认折叠后可见，重开会话后恢复。 |
| 组件交互和主题 | 标签页正常切换，弹窗可打开和关闭，图片成功加载，内联视频和音频成功解码。修改文本、复选框、选项、滑块和日期后点击按钮，更新后的值均写入当前会话草稿。显式浅色、显式深色和跟随系统的深浅切换已核对。会话恢复使用初始数据，未发送的字段编辑保留在当前界面的局部状态。 |
| CSV 图表回归 | 对同一份四个月、两个系列的 CSV，折线图和并列柱状图均验证了生成中渲染、手动展开和折叠、重开会话、工具回执及 SQLite 的八个数据值。 |
| 自动检查 | 前端 969 项通过，运行时 174 项通过、2 项按环境跳过。Rust 基础目录准入、CSV 集成共 2 项通过，绑定和受影响 Rust 文件的格式检查通过。Windows 前端构建通过，产物包含独立的基础组件和图表模块。正在运行的桌面进程占用常规 Cargo 输出文件，隔离桌面验收使用同次构建已经链接完成的产物。 |
| 真实模型 | 通过 Windows 隔离会话请求已配置的外部模型，服务商返回 HTTP 403 `insufficient_user_quota`。这次没有得到实际模型的工具调用。 |

执行了 `pnpm typecheck`、`pnpm test`、`pnpm --filter @tools-desktop/agent-runtime test`、两项范围内的 Cargo 测试、`export-bindings --check`、`rustfmt --check`、Windows 的 `pnpm build --mode desktop` 及 `git diff --check`。隔离进程和本地监听端口已释放，原桌面进程继续运行。
