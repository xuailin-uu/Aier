# 更新下载进度与日志分区验证

基线为 Aier v0.1.8（86dc647）。原 install_release_update 只返回最终结果，下载和校验共用一行文字，随更新说明一起滚出视区。在相同的长日志中，三次滚到底部均看不到该行。

## 依据与边界

- 按[安装计划 W06、A16](../Windows安装与更新-实施计划表.md)、[技术参考 §6](../ts-agent/typescript版本DeepAgent与Langchain框架开发技术参考文档.md)、[生产实践 §4](../ts-agent/typescript版本DeepAgent框架开发常见生产实践.md)和[异常处理 §10](../ts-agent/智能体异常处理.md)，保留同一次安装的实际回执、互斥和重试边界。没有调用 Agent 或模型 SDK，不引入自动重试。沿用[版本校验修复](2026-12-29-updater-stage.md)和[更新退出流程](2026-12-29-update-stop.md)。
- Rust private_github.rs 负责校验非零总长度，写入成功后按跨过的整百分比上报，含起点最多 101 条下载消息。文件同步并关闭写入器后上报校验。windows.rs 取得已验证安装包后才报告准备安装，命中已准备的包时直接进入该阶段。保留原任务注册、取消、验签、版本与产品检查，不推算 Windows 安装器进度。
- app_lifecycle.rs 与生成的 bindings.ts 使用按请求创建的 Tauri Channel。已检查锁定版 @tauri-apps/api/core 的 Channel 结束和释放逻辑。前端只保留最新帧，结束或卸载后忽略旧通道，通道断开不取消安装。没有新增全局订阅、定时器、任务或常驻缓存。
- 按 [DESIGN §7.7](../../DESIGN.md) 和[逐页表关于页](../WebView2资源释放与后台任务优化实施计划表.md)，ReleaseUpdateDialog 在页签外展示反馈，ReleaseInstallProgress 复用与文件管理相同的 Radix Progress。历史和当前说明按参数复用，进度不触发 Markdown 重排。检索了 [shadcn/ui Progress](https://ui.shadcn.com/docs/components/radix/progress)、Kibo UI、Chánh Đại 与 Element React，保留应用现有弹窗及控件依赖。

## Windows x64 下载

按[后端规范 §16.1–16.3](../03-backend-standards.md)复测受影响的更新路径。D:\DeveloperToolbox\Aier-progress 的 client 和 bench 为隔离验证程序。使用版本参数 0.1.7、GitHub 正式源、同一台机器和同一份 0.1.8 文件，运行版本查询、真实下载、验签、版本和身份检查及已是最新查询。各轮文件为 53,012,783 字节。client 实测 SHA-256 为 f02510535b670024934169bd3a247f0a7f17a74703ea0c1bdf1920f92f243155，与发布包一致。每轮新实现都收到 102 条消息，0 至 100% 单调递增，最后进入校验。准备安装由界面回放单独覆盖。

| 验证项目 | 旧版三轮 | 改后三轮 | 中位数 / 最差，旧 → 新 |
| --- | --- | --- | --- |
| 下载及验证，秒 | 4.228、3.726、4.294 | 4.447、4.220、3.527 | 4.228 / 4.294 → 4.220 / 4.447 |
| 验证程序总耗时，毫秒 | 7316、4773、5416 | 6087、5215、4493 | 5416 / 7316 → 5215 / 6087 |
| 私有工作集峰值，字节 | 4096000、4128768、4116480 | 4173824、4128768、4087808 | 4116480 / 4128768 → 4128768 / 4173824 |
| 私有提交峰值，字节 | 4796416、4763648、4796416 | 4915200、4800512、4747264 | 4796416 / 4796416 → 4800512 / 4915200 |
| CPU 累计采样值，毫秒 | 1359、1188、1500 | 1391、1328、1078 | 1359 / 1500 → 1328 / 1391 |
| 线程 / 句柄峰值 | 11/267、11/261、11/261 | 13/273、11/265、11/261 | 11/261、11/267 → 11/265、13/273 |

bench/client-runs.csv、aier-old-*.log、aier-progress-test-*.log 为原始数据，约 100 毫秒采样。初次比较的 aier-new.exe 复用了旧构建，哈希相同，已排除并以独立包名重编。新程序首轮与废弃对照有短时并发，Windows 测试编译也在运行。下载与校验最差增加约 153 毫秒，在 500 毫秒容差内。网络和负载有波动，数据不用于推断加速。程序均退出，临时下载目录已回收。client/live.log、frames.json 和单独校验的安装包保留。cargo test --offline --locked --release 在隔离下载模块 8 项通过。

Windows 宿主测试副本首次构建缺少 test/fixtures/api_collection_protocol.rs，补齐同一提交的测试文件后，cargo test --offline --locked --manifest-path src-tauri/Cargo.toml --lib --no-run 用时 9 分 06 秒。对测试程序副本嵌入 Common Controls 6 清单后运行 release_updates::，12 项通过，0 项失败，包含隔离模块中的 8 项。见 winfinal.log、win-retry.log 和 results.log。三个 Rust 源文件均与 WSL 工作区逐字节一致。rustfmt --edition 2024 --check 在两个下载模块通过，commands/app_lifecycle.rs 文件其余位置存在既有格式差异，仅核对本次变更行符合 rustfmt。git diff --check 通过。

## 前端与契约

WSL Ubuntu 22.04、Node 24.18.0、pnpm 11.14.0。/tmp/aier-progress/verify.mjs 使用无头 Chromium，模拟 Tauri IPC，回放 client/frames.json。对照为 /tmp/aier-stop/dist（0.1.5 以来 src 无差异），本次为 /tmp/aier-progress/dist。统一 1440 × 900、相同候选日志和 45 行追加内容，顺序为浅色、深色、跟随系统。

| 从指针按下到 DOM 出现下载状态 | 原始毫秒 | 中位数 / 最差 |
| --- | --- | --- |
| 原文本 | 35.3、44.7、57.2 | 44.7 / 57.2 |
| 独立进度条 | 24.9、19.8、31.1 | 24.9 / 31.1 |

三种主题均验证准备阶段无百分比、减少动态时等待动画关闭、已下载与总量、滚动不遮挡、切页签显示进度、校验失败时在历史页仍提示、重试丢弃旧消息、准备重启和结束关闭。42% 时填充 281.39 / 670 px。0% 到 80% 期间说明内容无 DOM 变更，滚动位置保留。检查了键盘焦点、悬停、按压、选中和禁用态。证据见 ui.log、light.png、dark.png、system.png。preview.mjs 另用未加长的日志生成 D:\DeveloperToolbox\Aier-progress\preview-light.png 和 preview-dark.png。

pnpm bindings:generate、export-bindings --check、pnpm build（含 pnpm lint 和 tsc）、pnpm check:tabs、TEAM_UI_DIST=/tmp/aier-progress/dist pnpm check:selectors、pnpm test 均通过。Node 10 项、Vitest 1858 项，含 3 项新进度测试。见 generate.log、build2.log、tabs2.log、sel2.log、test2.log。Vite 构建 8.09 秒，保留原有样式和大包等警告。无头浏览器已关闭。

本次未替换已安装程序，未启动可见窗口。用户已确认的 0.1.7 至 0.1.8 更新不含此次改动。新版 Windows 桌面端完整 IPC、前台绘制、分屏、最小化、托盘休眠重建、实际覆盖安装重启和宿主进程树资源未验证，完整桌面性能门禁尚无结论。
