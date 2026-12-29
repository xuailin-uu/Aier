# 2026-12-27 工作区切页缓存验证

基于 develop 3126ec8 的前端工作区，WSL Ubuntu 22.04、Node 24.18.0、pnpm 11.14.0、TanStack React Query 5.101.4。未生成发行包。测试使用项目 React 提交测试环境和隔离的宿主命令替身，未调用外部模型或业务库。工作区同时有其他界面改动，以下只记录切页任务。原始记录位于 WSL 的 `/tmp/toolbox-page-return-3126ec8/`，源码指纹见该目录的 `sha256.txt`。

## 采用的约束

- `docs/ts-agent/基于DeepAgent-typescript版本本地编程智能体前端约束.md` 第 2 节、`typescript版本DeepAgent与Langchain框架开发技术参考文档.md` 第 15 节及 `typescript版本DeepAgent框架开发常见生产实践.md` 第 5 节要求由宿主确认任务并按原任务重接。核对 Rust 的 `chat_view.rs::read_view` 后保留队列收回和会话首批任务查询。缓存只用于展示，不能以缓存重新提交任务或恢复审批权限。未改动模型请求、SDK、Rust 和 Channel。
- 按 `docs/03-backend-standards.md` 第 16.1 至 16.3 节及 `docs/WebView2资源释放与后台任务优化实施计划表.md` 第 4 节，主窗和分屏按现有租约释放视图。比对过 `docs/measurements/2026-12-26-webview2/overview.json`，该记录的原生版本、工作负载和本次隔离试验不同，未混合计算。
- 核对锁定 Query Core 的 `queryObserver.ts`、`infiniteQueryBehavior.ts` 和 `query.ts`。强制挂载刷新会绕过新鲜期，分页重查默认从最早保存的游标开始，常规数据写入会清除失效状态。对应回归覆盖无变化返回、离页期间更新、历史页失效以及裁剪。

## 页面与边界

| 范围 | 处理和回收 |
| --- | --- |
| 概览、设置中的使用分析 | `analytics-data.ts` 和 `usage-cache.ts` 按完整查询复用，今日按本地日期隔离。沿用 10 秒新鲜期，最后一个观察者离开后保留 60 秒。手动刷新仍有效，收到对话终态时标记统计和日志失效。搜索日志和详情离开即回收。两个页面刷新期间保留图表，图表仍会在离页时销毁。 |
| AI 对话和我的创作 | `AiChatPage.tsx`、`AiChatSidebar.tsx`、`message-cache.ts` 和 `GeneratedImageHistory.tsx` 复用分组、会话预览、消息和三张作品的列表信息。常规预览最多一页 50 项加选中项。聊天沿用 5 分钟新鲜期及 10 分钟回收，跨挂载保留最近 5 个会话的标识，交接时裁剪到最近 5 页，仍可向前取历史。宿主更新时间或数量改变时使相应缓存失效。已知任务消失或有未完成的流仍须核实。 |
| 知识库首页、已安装 Skill、MCP 插件 | 复用只读列表 60 秒。多查询列表由 `src/lib/page-query-cache.ts` 在新请求前只留最近两份已完成的闲置结果。保留观察中、渲染待挂载和在途查询。搜索插件、授权与安装详情、知识文档队列和预览延续原释放策略。 |
| 提示词、数据库、终端、系统进程与网络 | 既有预热、连接状态、终端所有权和可见轮询各有刷新策略，保留。系统环境变量和云同步设置可能含敏感信息，维持原释放策略。 |
| 日程、文件、云文档、接口 | 保留本地日程数据源读取、目录游标和文件范围验证、文档库及修订核对、抓包与请求所有者校验。未扩大正文或响应缓存。上述其他页面经代码核查，未逐个执行桌面切页。 |

## 结果

| 隔离负载 | 修复前 | 修复后三轮均为 | 证据 |
| --- | --- | --- | --- |
| 概览 → 使用分析 → 概览，统计 / 日志 IPC 次数 | 3 / 3 | 1 / 2，日志分别为 6 行和 20 行规格 | red2.log、usage-cache.test.tsx |
| 连续两次空闲会话挂载，任务列表 / 分组 / 消息 IPC 次数 | 2 / 2 / 4 | 2 / 1 / 1 | red2.log、chat-return.test.tsx |
| 已向前加载历史后使消息失效 | 错用游标 60 | 请求最新页，游标为空 | red-history.log |
| 裁剪历史后的更新时间和失效位 | 时间被重置、失效位清除 | 保持 123 和 true | red-history.log、message-cache.test.ts |
| 同尺寸观察通知产生的多余 resize | 1 次 | 0 次，真实尺寸变化仍触发 1 次 | red-resize.log、EChartBox.test.tsx |

- 以上修复前为单轮失败证据，修复后 3 轮各 20/20 通过。固定用例的次数中位数及最差值均等于表中次数。六个文件合计 Vitest 耗时 2.89、3.83、3.50 秒，中位数 3.50 秒，最大 3.83 秒，仅为测试运行时间。见 `round-1.log` 至 `round-3.log`。
- 初次用例缺离页保护提供者，补全后得到上述失败。中间一次侧栏骨架测试失败，已保留冷启动骨架并区分已有列表刷新。类型检查发现测试遗漏自定义日期类型，已修复。见 `red.log`、`suite.log`、`type-final.log`。
- `pnpm test` 中 1665 项断言通过，Vitest 收集已有的 Node 测试脚本时报无套件，详见 `all.log`。按各自运行器执行 `pnpm exec vitest run --exclude scripts/desktop-residency/b3-data.test.mjs` 通过 242 个文件、1665 项，`node --test scripts/desktop-residency/b3-data.test.mjs` 通过 3 项。另通过 `pnpm typecheck` 和 `git diff --check`。见 `verified.log`、`b3.log`、`types-ok.log`。
- 观察器释放、60 秒闲置回收、分屏保护、尺寸变化、零尺寸延后绘制与离页回调清理通过隔离检查。没有启动额外桌面窗口、端口或常驻服务。

## 未验证

首页可见目标 1000 ms、功能页 500 ms，各允许 500 ms 容差。无本次版本同负载的前台样本，未验证 Windows 可见延迟与吞吐、原生进程树私有工作集、宿主提交量、CPU、线程、句柄、最小化、托盘休眠重建、关闭和退出回收。未实测真实运行中任务、桌面分屏绘制或各主题交互，宿主交接仍可能短暂显示读取状态。不能认定桌面性能门禁通过。
