# 搜索、翻译草稿测试与默认向量引擎

基线为 develop 86dc647 及原工作区已有修改。WSL Ubuntu 22.04，Node 24.18.0、pnpm 11.14.0、Rust 1.97.1。没有使用用户凭据、真实外部 API 或生产数据库。

## 依据与验收范围

- 对照 docs/ts-agent/ 中《技术参考》第 6 节「重试、异常与副作用」、《常见生产实践》第 5 节「流式展示、隐私与上线验证」和《业务限制与配置语义审查》第一节。设置探测沿用 useSettingsOperation 和 Rust settings_operations，每次点击只发一次测试，保存不再调用供应商。这里不经过 Deep Agents 或模型 SDK。宿主负责合并凭据、判定成功、保护存储和核对保存内容，页面只消费返回状态。原有按任务读取回执的机制无法证明新保存的凭据通过了测试。
- TranslationSettingsPage 与 WebSearchSettingsPage 共用各自保存与测试的输入语义。翻译空白字段保留已保存内容。Rust translation_repository 复用同一校验和序列化，web_search_repository 核对规范化密钥，Firecrawl 同时核对超时。credential_tests 由宿主仓库持有，每种固定服务至多一条成功摘要，搜索 3、Firecrawl 1、翻译 4。只保留摘要、时间与耗时，重测清除，替换时核对并消费，退出释放。测试草稿不写入已保存配置。处理保存请求时同步写测试状态，仍需要用户决定是否开启。
- VectorDatabaseSettingsPage 将复选框放入名称输入行。vector_database_repository 在配置事务内更新默认引擎，保留首个引擎自动成为默认的规则。取消不写入，已默认时不提供取消唯一默认的操作。没有新增路由、定时器、任务队列或常驻进程。
- 修复前，Rust tests_unsaved 运行 3 项均失败，两个搜索保存结果为 Untested，翻译不接受 credentialChanges。隔离页面填齐腾讯翻译后按钮仍禁用，PostgreSQL 没有复选框。

## 性能与资源

依据 docs/03-backend-standards.md 第 16.1–16.3 节和 WebView2 逐页实施表第 5 节。历史 2026-12-26-webview2/samples.json 中设置切页样本与本次宿主环境不同，仅供参考。前端对照通过 Vite 内存加载修改前的三个页面和 app.css，其余使用相同工作区。无头 Chromium 1440×900，隔离 IPC，三轮交替打开新页面，从设置子页点击计至动画帧首次看到可点击且尺寸非零的服务条目，再打开并关闭编辑器。初测用自动化定位器等待，包含轮询退避，原始记录在 WSL /tmp/aier-draft-perf.log，改为页面内计时后见 /tmp/aier-draft-ready.log。单位为毫秒。

| 子页 | 前三轮 | 后三轮 | 中位数前后 | 最差前后 |
|---|---|---|---|---|
| 联网搜索 | 342.2、341.4、346.6 | 338.6、351.2、340.3 | 342.2 → 340.3 | 346.6 → 351.2 |
| 翻译 | 339.5、340.9、341.9 | 338.2、334.1、335.6 | 340.9 → 335.6 | 341.9 → 338.2 |
| 向量数据库 | 414.0、333.6、349.5 | 338.4、337.9、334.0 | 349.5 → 337.9 | 414.0 → 338.4 |

以上隔离页面均在 500 ms 设计目标以内。此环境未获可见桌面开窗授权，未找到同版 Windows 前后日志。Windows 真实启动及切页、分屏、最小化、托盘休眠和恢复、退出、宿主与进程树私有内存、CPU、线程、句柄、队列、缓存回收和真实供应商吞吐均未验证，不能判定桌面性能门禁通过。

## 最终验证

- WSL 运行 cargo test --locked --no-default-features --features binding-export --lib，筛选 credential_tests、web_search、translation、两类仓库、向量仓库与服务、settings_operations。67 通过、0 失败，1 项默认忽略的 Agent 搜索路径耗时基准未跑。三项原始失败全部转绿。额外验证部分替换、失败不覆盖已启用配置、凭据不同不沿用、回执一次性、只改 Firecrawl 超时、保存时选择默认引擎。日志为 /tmp/aier-draft-red.log 和 /tmp/aier-draft-final.log。
- 单独运行 knowledge_rag_export_schema 导出 Specta 类型，1 项通过，两处请求与生成文件相同。工作区全量对比仍有无关 AiMemory 类型差异。rustfmt 核对本次变更，web_search/service.rs 全文件仍有与 HEAD 相同的 8 处原有格式差异。git diff --check 通过。
- pnpm exec vitest run 覆盖 ai-settings、Settings、settings-element-style、workspace-resources，31 个文件 214 项通过。pnpm lint、pnpm build、pnpm check:selectors、pnpm check:tabs 通过。构建有既有分块警告。见 /tmp/aier-draft-{vitest,build,selectors,tabs}.log。
- WSL /tmp/aier-draft-ui.mjs 以隔离 IPC 验证腾讯和 Tavily 测试与保存的输入一致，保存后直接启用。PostgreSQL 名称和勾选框中心差 0 px，检查浅色、深色、跟随系统、悬停按压、键盘焦点、选中、取消与保存后默认禁用。首次重开所用模拟响应缺少 testDetails，按 Rust 契约补齐后 3 项均通过，见 /tmp/aier-draft-ui2.log。测试没有保留后台进程。
