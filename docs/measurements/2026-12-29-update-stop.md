# 2026-12-29 安装更新、自动保存与恢复

基线为 Aier v0.1.4（bbd7685f），复测为 develop 上本次改动。对应 [Windows 安装与更新 W06、A16](../Windows安装与更新-实施计划表.md#W06-自动检查与覆盖更新)。旧版在下载前、请求退出和交接前均检查活动任务，空闲的 memory-session 也能命中。缺少用户点击那一刻的任务快照，无法认定当时是哪项任务。

## 设计依据与验收

- [框架技术参考 §6](../ts-agent/typescript版本DeepAgent与Langchain框架开发技术参考文档.md#6-重试异常与副作用)与[生产实践 §4](../ts-agent/typescript版本DeepAgent框架开发常见生产实践.md#4-异步执行检查点与重试)要求区分中断、终态与有副作用的重试。仅沿用既有 Agent 的持久化检查点、任务归属校验及操作日志，不改 SDK 接口。chat.rs 在更新退出时保留正在运行的前台 Agent 的检查点，用户取消的任务不恢复。定时、团队、临时聊天不走这条续跑路径。用隔离宿主重启验证同一任务和工具执行次数。
- [智能体异常处理 §10](../ts-agent/智能体异常处理.md#10-断点恢复与幂等)要求按实际结果判断成功。Windows 进程、签名和独占锁由 Rust 管理。release_updates/windows.rs、app_lifecycle.rs 去除三处活动任务拦截。release_updates/handoff.rs 先校验并确认助手就绪，再退出。app.rs 和 tasks/mod.rs 共用原有 3 秒退出期限，晚到的注册立即取消，任务完成通知唤醒等待方。memory_worker.rs 区分后台服务与实际处理。超时记录剩余任务。助手仍须等旧进程句柄结束，独占数据目录并生成和校验最终快照后才调用安装器。实际耗时包含下载、校验、备份和安装。
- WorkspaceProtection.tsx 仅在有效更新退出请求中跳过确认。云文档最后一次写入失败时保留编辑内容并阻止退出。其他草稿调用已有保存回调，不等待结果，不调用可能执行排队操作的丢弃回调。workspace-resources.ts 和 workspace-resume.ts 只传递布局、设置定位及云文档引用，不存草稿正文。更新交接失败撤回本次恢复记录。普通关闭与托盘保留自身规则。
- CloudDocumentPage.tsx、save-session.ts 与 WangMarkdownEditor.tsx 复用单文档写入队列。首次修改启动一个 3 秒定时器，连续输入不推迟到期，切换和卸载清理，无修改不轮询。自动保存到本地，远程同步设置保持原样。表格仅按已提交修改定时保存，退出时提交当前编辑。没有新页面或自绘组件。

## 复测记录

依据[后端规范 §16.1–16.3](../03-backend-standards.md#161-启动与页面耗时)、[逐页计划 §3](../WebView2资源释放与后台任务优化实施计划表.md)、[旧版更新页记录](./2026-12-29-release-history.md)。验证已有入口的更新动作、云文档编辑和后台任务注册表。如下数据不代表可见页面就绪或完整安装耗时。

### WSL Ubuntu 22.04

- pnpm lint、pnpm build --outDir /tmp/aier-stop/dist、pnpm check:tabs、TEAM_UI_DIST=/tmp/aier-stop/dist pnpm check:selectors 均通过。Vite 构建 15.24 秒，保留大包警告。pnpm test 中 Node 10 项、Vitest 261 文件 1855 项通过，0 失败。证据为 /tmp/aier-stop 下的 lintfinal、buildfinal、tabsfinal、selectorsfinal、allfinal 日志。
- 无头 Chromium 加模拟 IPC。相同设置页从点击到旧版显示占用错误或新版发出关闭请求。三主题均未弹出二次确认，新版每次只发一次请求，重载恢复原设置页并消费记录，签名失败不退出。见 /tmp/aier-stop/auto.log。终点不同，只用于核对交互响应。

| 毫秒 | 浅色 | 深色 | 跟随系统 | 中位数 | 最差 |
| --- | ---: | ---: | ---: | ---: | ---: |
| 旧版 | 34 | 54 | 29.8 | 34 | 54 |
| 本次 | 41.1 | 58.7 | 37.1 | 41.1 | 58.7 |

- 无头浏览器运行实际编辑器和模拟文档库，每轮连续输入 33 字符，间隔 200 毫秒。旧版三轮输入期间均无写入。新版首次写入为 3006、3008、3009 毫秒，中位 3008，最差 3009。第二次为 6212、6087、6191 毫秒，中位 6191，最差 6212。Markdown 持续输入也会写入。模拟写入失败后原文保留，重试成功。另三轮在计时到期前执行退出保存、准备恢复记录并刷新，均读到最后文字，记录不含正文，空闲超过 3 秒无重复写入。见 /tmp/aier-stop/cloud.log 和 cloud-restart.log。

### Windows 原生任务注册表

D:\DeveloperToolbox\Aier-stop 下的 probe-run.ps1 使用两个版本的 TaskRegistry，各 3 轮，每轮 10000 组模拟服务、终端和会话注册及结束，新版包含关闭和等待完成。旧版将空闲工作线程判定为占用，新版空闲不占用。两者每轮活动任务归零，进程均退出。见 bench.log、bench-old.csv、bench-new.csv。

| 版本 | 各轮毫秒 | 中位数 | 最差 | 工作集峰值 B | 私有提交峰值 B | 累计 CPU 毫秒 | 线程峰值 | 句柄峰值 |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 旧版 | 146.2795、139.8449、245.7167 | 146.2795 | 245.7167 | 4734976 | 737280 | 546.875 | 4 | 61 |
| 本次 | 287.343、446.5389、356.4711 | 356.4711 | 446.5389 | 4063232 | 688128 | 1093.75 | 4 | 55 |

新增等待路径后每组中位多约 21 微秒，CPU 增加。探针数据不推算实际应用开销或私有工作集。

## 宿主测试与限制

- Windows 在 D:\DeveloperToolbox\Aier-stop 使用项目 build-environment.ps1 和 cargo test --offline --locked --manifest-path src-tauri\Cargo.toml --lib --no-run，编译耗时 9 分 39 秒。首次隔离副本缺少资源，补齐后原始测试程序因缺少 Common Controls 清单而启动失败。仅对测试副本用 Windows SDK 的 mt.exe 附加 v6 清单后执行。更新来源、签名、任务退出、窗口生命周期、连接、记忆领取及停机快照等 35 项通过，0 失败，10.69 秒。证据为 winfinal.log、results.log。另用 v0.1.4 同源 Windows Agent 运行时和回环模型，两个显式启用的测试通过，0 失败，24.79 秒，见 agent-results.log。
- WSL 使用 cargo test --locked --no-default-features --features binding-export --lib 的受影响用例，25 项通过，0 失败，10.74 秒。再用 --ignored --test-threads=1 启用两个运行时用例，均通过，8.27 秒。见 /tmp/aier-stop/rustfinal.log 和 agentfinal.log。
- 两端均验证 agent_runtime_cancel_terminate_and_shutdown_release_tasks 和 update_restart_resumes_journal_without_repeating_completed_work。后者在真实取消和退出后复制隔离数据库，重建宿主并核对待办和既有工具回执。Windows 完成 NTFS 项目写回，WSL 按预期进入不支持本地 NTFS 写回的分支。没有调用生产模型。git diff --check 通过，rustfmt 全文件检查存在既有排版差异，按修改行核对无新增差异。已核对探针、测试进程退出和临时端口释放。
- **未验证** Windows 安装器真实覆盖、更新助手等待超时、故障注入及新版首次可操作时间。未启动可见桌面或触碰用户运行中的应用。无同负载前台首屏与页面就绪样本，无法判断 1000/500 毫秒目标与容差。未测真实进程树私有工作集、全量 CPU/线程/句柄、完整队列与缓存回收、分屏切换、最小化、托盘休眠重建及全应用长期负载。未做新一轮可见桌面按钮状态、远程云同步或实际外部服务验收。没有新增样式、选择器或共享依赖。以上结果为局部验证，不代表完整性能门禁通过。
