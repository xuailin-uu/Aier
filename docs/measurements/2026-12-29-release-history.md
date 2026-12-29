# 当前版本更新日志离线读取

基线为 0.1.3 正式版 3f1a236。用户观察到更新日志提示 GitHub 限流。历史页直接通过 list_release_history 读取 /releases?page=1，首个请求失败时没有任何本地条目。此前修复的检查更新走另一条公开附件路径。未抓取用户当时的 HTTP 响应，具体 403 或 429 类型未知。隔离 IPC 注入相同的错误码和文案，复现只有重试而无正文的界面。

## 约束和实现

按[技术参考 §6](../ts-agent/typescript版本DeepAgent与Langchain框架开发技术参考文档.md)、[生产实践 §4](../ts-agent/typescript版本DeepAgent框架开发常见生产实践.md)及[异常处理 §4、§9](../ts-agent/智能体异常处理.md)区分本地数据与远程请求，保留错误和用户重试。无模型、工具或 Agent SDK 调用。沿用 Rust 宿主版本、更新通道、分页和授权边界，未修改安装流程或自动检查。按[逐页表关于页](../WebView2资源释放与后台任务优化实施计划表.md)维持页面无独立订阅、定时器。复用现有 ElementButton、ResponsiveTabs 和 XMarkdown 安全设置，沿用 DESIGN.md §7.2 与原弹窗令牌。

关于页直接打开日志时不检查更新。ReleaseUpdateDialog 懒加载 CHANGELOG.md 的构建快照，release-history.ts 严格匹配宿主版本。标题不匹配或无正文时不展示错误版本，允许从已配置的更新源读取。对应单测校验打包说明与项目版本、换行、测试版、去重和本地优先。其他版本由原 TanStack Query 在用户点击后分页，不自动重试。原来的“检查更新”按钮仍执行手动检查。当前版本日志和已回读的正式版 latest.json.notes 逐行相同。

## 验证

按[后端规范 §16.1–16.3](../03-backend-standards.md)对照。WSL Ubuntu 22.04、Node 24.18.0、pnpm 11.14.0，无头 Chromium，原始数据在 /tmp/aier-log。旧前端为 /tmp/aier013/dist-admin，新前端为 /tmp/aier-log/dist。入口 HTML SHA256 前缀分别为 34da4fd1ec67 与 89a826a01830。前次关于页历史记录未覆盖限流和当前正文。三轮统一顺序为浅色、深色、跟随系统。

| 场景 | 旧版 | 修复后 | 判定 |
| --- | --- | --- | --- |
| “检查更新”后点击日志，模拟历史 API 限流 | 正文 0/3，历史请求 3 次 | 正文 3/3，历史请求 0 次 | 通过，before.log、after.log |
| 同上，指针按下至观察到结果，毫秒 | 30.9、27.0、51.5，中位 30.9，最差 51.5，仅显示错误 | 20.3、14.9、25.3，中位 20.3，最差 25.3，显示正文 | 旧版无成功数据，不对比提速。无头时间不代表窗口实际绘制 |
| 关于页直接读取，网络离线且未配置更新源 | 无直达入口 | 3/3，零次检查与历史查询 | 通过，offline.log |
| 其他版本首次请求限流、重试、下一页 | 失败时丢失当前版本 | 3/3，页码 1、1、2，本地置顶且去重，关闭后焦点恢复 | 通过，verify.mjs |
| 样式和交互 | 原有设置按钮 | 覆盖三主题、键盘焦点、悬停、按压、选中页签、未配置时检查禁用 | 无头检查通过，light.png、dark.png、system.png |

pnpm lint、pnpm build、pnpm check:tabs、pnpm check:selectors 通过。pnpm test 中 Node 10 项、Vitest 1850 项通过，0 项失败。见 lint.log、build.log、tabs.log、selectors.log、all.log。未新增后台任务、长驻缓存、阻塞 I/O 或 IPC，按需加载弹窗包含当前版本说明，现有查询生命周期不变。无头脚本在 finally 关闭页面和浏览器，测试进程已结束。未启动或替换用户安装程序。实际 Windows 前台就绪、分屏、最小化、托盘休眠重建、宿主退出、进程树私有工作集、提交量、CPU、线程及句柄回收未验证，无法认定完整桌面性能门禁通过。
