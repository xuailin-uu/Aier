# AI 侧栏搜索比例调整验证

日期：2026-11-04。分支：develop；基于 `5b73787` 及原有未提交工作区。未提交、未推送；无远端。仅修改 `AiChatSidebar.tsx` 的展开搜索图标、`app.css` 中 AI 搜索框边界规则、`tokens.css` 中两项尺寸别名、`DESIGN.md` 对应规范及本文。保留其他工作区改动。

## 原因与调整

搜索属于会话列表筛选层级，与 13px 会话名称保持一致。此前输入和 placeholder 继承正文 14px，标称 14px 放大镜参与 flex 收缩，原生测量宽度仅 11.75px、高度 14px。

现在文字和 placeholder 使用 `--ai-chat-search-font-size: var(--text-sm)`（13px），放大镜使用 `--ai-chat-search-icon-size: var(--space-4)`（16px）且 `flex: 0 0 auto`。保留 Lucide 图标与现有搜索组件，搜索入口图标本来即为 16px。样式仅作用于 `.ai-chat-sidebar .ai-chat-search`；正文实测仍为 14px，会话名称仍为 13px。未修改全局字号数值、搜索状态机、查询、路由、IPC 或资源预算。

## 检查与限制

Windows CMD 使用同一 `C:\Program Files\nodejs\node.exe` v24.12.0、同目录 pnpm 11.14.0、`D:\.pnpm-store\v11`；已有验证目录 `D:\DeveloperToolbox\env-validation` 使用独立 Windows node_modules。命令入口加载 `scripts/windows/build-environment.cmd`。结果来自包含其他既有改动的工作区，不是干净检出的独立验收。

- `pnpm.CMD desktop:prepare`：严格 TypeScript 与构建通过，0 错误；准备 10926ms 单列，不计入原生启动。保留既有大分块提示。
- `pnpm.CMD test src/features/ai-chat/sidebar-style.test.ts --maxWorkers=2`：1 文件、10 项通过、0 失败。未新增镜像样式实现的单元测试，未重跑无关全量测试。
- `impeccable detect --json src/features/ai-chat/AiChatSidebar.tsx src/styles/app.css`：exit 2，7 条既有边条或渐变提示，均不在新增搜索规则内；原始结果保留。
- 原生界面最终辅助检查 6 项：4 项视觉检查通过，2 项关闭后焦点恢复检查失败。此前另有两次相同焦点断言失败，记录均保留。
- 已查看实际截图。Light/Dark/System 搜索输入、placeholder 均为 13px，图标均为 16×16px，flexShrink 为 0；图标与输入框垂直中心差约 0.005px。检查了进入搜索后的输入焦点、单边框、窄窗及 hover；关闭、Escape 和输入清空正常。显式 Light/Dark 以根主题属性验证样式，System 通过媒体变化验证跟随，未验证设置持久化。
- **关闭后的焦点恢复未通过**：Escape 或点击关闭后，搜索框关闭并清空，焦点落在 body，未回到入口按钮。本次 diff 不改变焦点逻辑，也未独立重建旧版验证该问题的起始版本，因此不将其断言为本次新增或已证明的旧问题；保留为单独问题，不宣称全部交互验收通过。
- disabled 没有本次新增使用场景；未验证搜索加载动画、长输入、大量会话、屏幕阅读器、200% 缩放、在线模型或正文搜索接口。测试输入为单个字符，只触发本地筛选，不发送外部 AI 请求。
- `git diff --check`：通过。全部进程与端口审计为空；保留进程 0，没有停止共享服务或用户实例。

## 性能对照

使用相同 Windows 独立 identifier fixture、1280×640 视口、每轮新 WebView 目录；变更前后各 9 轮，分别为全部 11 个入口三轮、立即进入 AI 三轮、立即进入端口三轮。构建/单测全部结束后才进行变更后测量，沿用原生与页面真实可见计时，不改变阈值。

任务目录的 `run.cmd before`、`run.cmd after` 为智能体执行入口。下表为中位数 / 最差值，单位 ms，保留失败样本。

| 场景 | 变更前 | 变更后 |
| --- | ---: | ---: |
| 原生启动至首页（各九轮） | 675 / 730 | 679 / 711 |
| 接口 | 426 / 427 | 415 / 428 |
| 数据库 | 385 / 389 | 377 / 397 |
| AI 对话 | 437 / 444 | 451 / 456 |
| 知识库 | 440 / 453 | 438 / 442 |
| 提示词 | 386 / 388 | 369 / 379 |
| 云文档 | 393 / 398 | 378 / 395 |
| 文件管理 | 400 / 458 | 396 / 435 |
| 终端 | 413 / 459 | 402 / 421 |
| 端口与进程 | 441 / 466 | 465 / 478 |
| 环境变量 | 389 / 392 | 416 / 440 |
| 网络 | 441 / 441 | 404 / 412 |
| 立即进入 AI 对话 | 487 / 515 | 485 / 486 |
| 立即进入端口 | 439 / 468 | 389 / 409 |

变更后 9 轮全部通过脚本绝对预算及正常退出断言，立即进入 AI 为 486、485、467ms。变更前 8 轮通过、1 轮失败：`before-ai-search-search-ai-first-1` 的 AI 实际可见 515ms，超过 500ms；该失败样本保留，未被后续有效样本替换。前后共 18 轮：17 通过、1 失败，所有实例正常退出。

**整体性能未最终验收**：虽然变更后组通过绝对门槛，变更前存在 515ms 失败，未完成全部跨场景差异的系统噪声和回退归因，不宣称整体无回退或自动豁免失败。

证据目录为 `D:\DeveloperToolbox\ai-search-20261104`，包含原始 JSON/native.log、构建与测试日志、源码 SHA-256、仅本任务的 `task-source.patch`、扫描记录和 `cleanup.json`。最终 UI 记录与截图在 `results/startup-perf-search-startup-only-ui-1793782552909`。调整前的搜索尺寸证据位于 `D:\DeveloperToolbox\api-navigation-20261104\results\startup-perf-font-startup-only-1793782359692\font-results.json`。
