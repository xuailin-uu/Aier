# 群组工作区无头复测

这组脚本由实施人员在 WSL 仓库根目录运行。目标是对照[网页交互基线](../../docs/智能体团队群组-网页交互基线.md)的可观察行为。正式端读取完整 Vite 桌面构建，通过应用原有的工作区恢复入口进入 AI 对话。Playwright 使用本地静态资源和 Tauri 2.11.1 的 mockIPC。所有未知命令与域外请求都记为错误。原型直接打开本机 Team.html，每次使用新浏览器。

## 复测流程

沿用当前 WSL 的 Node、pnpm、Playwright 1.62.1 和 Chromium。先确认开发分支、工作区和输出目录。改动前的产物始终只读。实际运行参数如下，R 指向从未使用过的新目录。

```bash
export PATH=/root/.nvm/versions/node/v24.18.0/bin:$PATH
export P=$(echo /root/.local/share/pnpm/store/v11/links/@/playwright/1.62.1/*/node_modules/playwright)
G=/mnt/d/DeveloperToolbox/GroupChat-1228
export FONTCONFIG_FILE="$G/checks/font.conf"
H=/mnt/d/DeveloperToolbox/Team-Implementation-1228/harness
export TEAM_HERO="$H/hero.png"
R=$(mktemp -d "$H/candidate-XXXXXXXX")
TOOLBOX_RELEASE_BUILD=1 pnpm exec vite build --mode desktop --outDir "$R/dist" > "$R/build.log" 2>&1
node scripts/team-acceptance/run.mjs "$R/dist" "$G/Team.html" "$R/results" "$(git describe --always --dirty)"
node scripts/team-acceptance/check.mjs "$R/results" "$H/before-v1" > "$R/check.json"
node scripts/team-acceptance/interactions.mjs "$R/dist" "$R/flows"
node scripts/team-acceptance/companion.mjs "$R/dist" "$R/companion"
node scripts/team-acceptance/session-entry.mjs "$R/dist" "$R/session-entry"
node scripts/team-acceptance/group-load.mjs "$R/dist" "$R/group-load.json"
node scripts/team-acceptance/history.mjs "$R/dist" "$R/anchors.json"
```

run.mjs 创建新目录。对每一侧各测五次，交替先后顺序，再单独拍摄两组操作。它遇到执行错误、未知命令或未释放的测量进程时以非零状态退出。check.mjs 只读取证据。第二个参数可省略，提供时会计算同状态正式页像素差和中位数、最差值相差的毫秒数。只比较环境、输入和测量口径相符的结果。行为断言失败时检查脚本退出码为 1。改动前的正式页已知有八项失败。全屏逐像素比较包含窗口框架、文案、示例数据和浏览器绘制差异，只能用于定位变化。

## 数据和边界

- fixture.mjs 生成脱敏旧版群快照，包含同项目双群、另一个项目的群、重名和同岗成员、空能力选择、指定成员、手动等待、失败、附件、部分完成、澄清和固定工具回执。它与原型共用主群名称、五名成员和对照片段。原型保留自带六群和图片。旧版使用三群和 UTF-8 文本附件。权限、工具离线与写入次数仍须由隔离宿主证明。
- page.mjs 仅处理命令回执。change_ai_team 保存合成输入并回送未变的快照，未模拟模型、执行或持久化。首次普通会话的无活动任务响应是 ai.chat_task_not_found。正式契约升级时按生成绑定更新 fixture.mjs 和 page.mjs，保留旧输入与旧输出。脚本不连接数据库、不设置宿主密钥、不发起真实外部模型请求。
- scenarios.mjs 记录每个状态的矩形、中心点击命中、主题、溢出、订阅数与截图。输入框添加 PNG 使用隔离文件输入操作，未走 Windows 选择器。A01 的肯定和补充说明记录在 ipc.json。快照里的肯定项作为历史样本，不能证明本次发送调用过模型或创建过任务。
- measure.mjs 使用 Chromium 单调时钟。首次导航从文档时间原点起算。正式页到普通对话可编辑，原型到初始群聊可编辑。其余各项单独从真实点击事件起算。群组列表、首次选甲、切乙、回甲和打开任务分别等待目标连续三次绘制检查命中。进群还要求输入框可编辑、目标消息可见且未被遮挡。首次选甲前先加载群组列表，原型打开群组时可能已选甲。各阶段不能合并宣称一次端到端交互耗时。
- 每次测量使用独立浏览器进程，暖返回指同页切乙再回甲。未清操作系统文件缓存。资源按普通会话、群聊、任务和返回普通会话四个时点采样。私有驻留为 CDP 列出的进程在 Linux smaps_rollup 中 Private_Clean 与 Private_Dirty 的 KiB 之和，CPU 为累计秒数，文件描述符和线程是即时计数。渲染器 JS 堆为字节，脚本、布局及任务耗时为累计秒数。时点最大值不代表运行全程峰值。
- [技术参考 §15](../../docs/ts-agent/typescript版本DeepAgent与Langchain框架开发技术参考文档.md)、[生产实践 §5](../../docs/ts-agent/typescript版本DeepAgent框架开发常见生产实践.md)与[前端约束 §2 至 §5](../../docs/ts-agent/基于DeepAgent-typescript版本本地编程智能体前端约束.md)要求区分界面订阅、运行身份和终态。脚本复用 team-api.ts 的现有订阅路径，仅验证前端命令与展示。宿主有界 Channel、断线重连、权限、任务继续和最终模型请求均未在本脚本中验证。
- [A26](../../docs/智能体团队群组-验收标准.md) 的 Windows 可见窗口、WebView2、原生启动、Rust 私有提交、吞吐、后台队列、文件访问、分屏、最小化、托盘重建和退出仍需相应证据。这里的 document.visibilityState 仅代表无头文档状态。不得据此判定桌面门禁。

## 正式交互和验收报告

- `TEAM_HERO` 指向本次本地原型中图片卡片的截图。该图片仅用于对照。正式应用通过受保护文件版本取得内容，不内嵌测试素材。
- `session-entry.mjs` 向普通会话注入 4 页共 96 条消息，第 2 条附带一个文件。回到群组前后只请求最新页。用户打开会话摘要后才补齐历史，主动上翻仍加载之前的一页。再次切群后检查阅读位置和订阅数。打开摘要的时长从点击记录到最早一页的附件可见。这个用例单独验证读取次数，不能替代 Windows 原生耗时。
- `interactions.mjs` 校验消息菜单、正文与引用、文件浏览、权限、失效恢复及右栏。`companion.mjs` 用真实编辑器打开两份隔离文本，模拟普通会话的一个运行，检查全屏切群、475 与 665 像素的面板变化、返回和草稿。它核查前端订阅使用的运行 ID。宿主是否继续派工需另查原生回执。
- `group-load.mjs` 在每个新页面从点击群组开始，记录加载反馈、订阅、第一条可用记录及其后两个动画帧。另将动态模块延迟到用户离开群组后才放行。它检查没有迟到挂载或额外发言。此测量不包含原生窗口、真实 IPC 和 Windows 绘制，不能替代 G0 或 G1。
- `history.mjs` 在限定视区内比对同一消息的 ID、相对位置及侧栏可点击性。第一项和最后一项允许浏览器的合法滚动边界。切页后要等虚拟列表完成测量。
- `reconcile-legacy.mjs` 将宿主输出的隔离旧版映射和基准样本逐条对账。生产库、真实密钥、非公开推理与用户文件均不能用作回放输入。

报告入口是 `report.mjs`，接收本地证据根目录。目录内需要同次验收的 `review.json`、`phases.jsonl`、基线、主机测试输出和截图。阶段最新记录与 Markdown 计划表的勾选不符，或任一证据文件缺失时停止生成。`report-evidence.mjs` 按已核对的来源和版本组织明细。`report-test.mjs` 依次接收证据根目录与新预览子目录名，打开本地 HTML，核对用例、主题、原始值、现状与原型切换、截图解码和相对链接。网页不需要网络或常驻服务。

实机结果用相同输入分别复核。`before` 是开工快照，`dist-recover` 对应并发、重连和滚动修复，`dist-early` 只改变群组件的加载时机。内嵌资源的独立副本以宿主日志和 UI Automation 填补页面协议差异，单列计时。Windows 运行日志与探针保存在本次隔离输出目录，不能因其他阶段通过而覆盖失败样本。
