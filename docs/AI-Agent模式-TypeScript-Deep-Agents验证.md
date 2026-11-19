# AI 对话 Agent 模式迁移验证

2026-11-19。源码基线为 `develop@897308931ef8`。Windows 桌面开发和发行配置均已切换到 TypeScript Deep Agents。切换作用于后续生成任务，已有会话和工具记录继续由原来的 Rust 服务和 SQLite 格式读取。[改造计划](./AI-Agent模式-TypeScript-Deep-Agents改造计划.md) · [运行时与安装说明](./06-ai-agent-mode.md)

Windows 本地夹具上，真实 Rust 发送入口的无工具首字中位数由 3622 ms 降到 394 ms。带两个真实 MCP 服务的整轮由 3811 ms 降到 781 ms。时间工具在两批共六次 TS 运行中有两次超过 4 秒。发行运行时增加 35.9 MiB。

## 实现范围

- 每个 Agent 任务使用一个 Windows 原生 Node 24.18.0 进程运行 `deepagents@1.17.0`。模型只收到当轮注册的 `current_datetime` 和所选 MCP 工具。每项工具执行前再次检查名称、参数及预算。图可接收至多 32 个待执行工具，真正的工具操作按顺序执行。[图和工具策略](../agent-runtime/src/agent.ts) · [模型适配](../agent-runtime/src/model.ts)
- Rust 继续管理模型池、MCP 连接、会话、取消、Job、Channel 与数据库。普通对话继续直接使用 Rust HTTP。客户端沿用原有的工具定位、执行链、重新生成和失败 Toast。此次没有数据库 migration 或公共 IPC 契约变更。[Rust 启动和收尾](../src-tauri/src/modules/ai/agent.rs)
- 开发脚本根据源码和锁文件指纹准备 D 盘的 Windows 资源。发行资源为受校验的 Node、JS bundle 和许可证。最终安装以主程序同级目录寻址。旧 Python 和锁文件只供复现与版本回退，单轮失败时直接返回原错误，避免重放副作用。[准备脚本](../scripts/windows/prepare-agent.ps1) · [Tauri 资源映射](../src-tauri/tauri.agent.conf.json)

## 冒烟与回归

| 范围 | 验证内容 |
| --- | --- |
| S1 会话 | Rust 测同会话普通 → Agent → 普通、历史工具回读、活动任务禁止切换、模型与温度调整。既有测试覆盖重新生成、摘要、草稿和附件。另在三个协议的真实 HTTP 请求体核对图片、文本、模型、参数与输出预算。 |
| S2 模型协议 | Chat Completions、Responses、Anthropic Messages 均跑纯文本与 MCP 往返。核对有前缀的网关地址、鉴权、usage、中文和 emoji。注入显式截断、Chat Completions 缺结束帧、空输出、HTTP 400/401/403/429/500 和重定向。 |
| S3 工具与权限 | 核对默认、UTC、夏令时、非法时区，检查单次多工具的运行顺序。主动请求 SDK 文件、执行、待办、子代理和未选 MCP 名称，验证实际工具调用次数为零。 |
| S4 MCP | 多工具往返、模型消费结果、失败结果、改参数重试、16 KiB 参数与 10 MiB 结果边界、31 个 MCP 工具、重复或迟到响应。2/3 个真实本地 stdio 服务分别验证连接复用、关闭和 PID。 |
| S5 生命周期 | 初始暂停、执行边界暂停、重复暂停/恢复、旧 taskId、终止、宿主退出、暂停及在途 MCP 期间 EOF。核对连接、任务状态和进程退出。两个已暂停任务占满槽位时第三个收到 `ai.agent_busy`。Channel 断开后任务取消，后续发送完成。另用注入超时原因验证暂停等待的收敛，未做 10 分钟墙钟等待。 |
| S6 历史、协议与展示 | 验证 UTF-8 拆包与粘包、无换行上限、2 MiB 正文限制、大结果保留记录但缩小模型输入、UTF-16 定位与旧数据恢复。前端测试覆盖失败 Toast、工具分组与状态。 |
| S7 启动与分发 | Windows 从 WSL 源准备开发产物、命中缓存、构建发行资源。从空工作目录和空 `PATH` 发起本地轮次，验证缺失资源的稳定错误与修复提示。普通模式另经 Rust HTTP 完成。 |

10 MiB 工具结果使用每字节均需 JSON 转义的内容。在额外的 Windows Job 测试中先约束为单进程、512 MiB，再发送配置。记录完整保留、模型读取缩小查询的提示、任务完成。Job 峰值提交量为 399,831,040 字节（381.3 MiB），子进程已回收。该数值对应这一条边界用例。

## 与旧版 29 项用例的对应关系

旧 `test_runtime.py` 的 22 项和 `test_mcp_bridge.py` 的 7 项在 Windows Python 3.12 和 WSL 分别通过。下表按两个文件中测试定义的顺序编号。黑盒用例从编译产物执行真实 SDK 图，纯协议和时区边界另以单元测试检查。[原运行时测试](../agent-runtime/test_runtime.py) · [原 MCP 测试](../agent-runtime/test_mcp_bridge.py)

| 原测试序号 | 本轮对应的验证 |
| --- | --- |
| 运行时 1–3、8 | HTTP 状态分类、步骤失败事件、异常名白名单、脱敏和禁重试。[错误回归](../agent-runtime/test/boundaries.smoke.mjs) · [诊断单测](../agent-runtime/test/protocol.smoke.mjs) |
| 运行时 4、12、22 | 三协议真实请求与响应、工具结果由模型消费、模型与参数切换和双鉴权。[协议冒烟](../agent-runtime/test/runtime.smoke.mjs) · [会话联测](../src-tauri/src/modules/ai/agent_tests.rs) |
| 运行时 5–7、13–15 | 暂停时取消原因、截断后保留正文、串行多工具、恢复不重放、拒绝未注册名称。[运行边界](../agent-runtime/test/boundaries.smoke.mjs) · [暂停与超时](../agent-runtime/test/protocol.smoke.mjs) |
| 运行时 9–11 | 拆包、粘包、错误 UTF-8、无终止符、时区与重复注册。[协议单测](../agent-runtime/test/protocol.smoke.mjs) · [注册与时间工具](../agent-runtime/test/boundaries.smoke.mjs) |
| 运行时 16–17 | 黑盒验证非法参数、错误回包、错 ID 与脱敏。向 SDK 结果类型检查注入故障，断言先发 running/failed，再以 `ai.agent_tool_result_invalid` 停止。[工具结果故障测试](../agent-runtime/test/protocol.smoke.mjs) |
| 运行时 18–21 | 整轮历史裁剪、过大结果保留 ID、精确边界、工具纠正和步数上限。[大小与重试](../agent-runtime/test/boundaries.smoke.mjs) |
| MCP 1–3 | 已选工具往返、isError、挂起时取消、迟到与错 ID。[协议冒烟](../agent-runtime/test/runtime.smoke.mjs) · [MCP 回包验证](../agent-runtime/test/protocol.smoke.mjs) |
| MCP 4–7 | 10 MiB 可转义结果、超限后缩小查询、名称空间、注册和参数预算。[边界回归](../agent-runtime/test/boundaries.smoke.mjs) |

## 验证命令与结果

| 命令或入口 | 本轮结果 |
| --- | --- |
| Windows 锁定 pnpm，`--filter @tools-desktop/agent-runtime build / typecheck / test` | TS 运行时 50/50。WSL 独立工作区同组 50/50。 |
| `pnpm typecheck`、`pnpm test`、`pnpm build` | Windows 原生前端类型检查、构建通过。Vitest 142 个文件、852/852 通过。Vite 保留既有大分块提示。 |
| Windows Cargo，`test --locked --offline --no-default-features --features binding-export --lib` | 787 通过，0 失败，68 项默认忽略。下列需要原生运行环境的本地用例另行执行。 |
| 同一 Cargo 配置，`agent_runtime_ -- --ignored --test-threads=1` | TS 3/3，覆盖发送、切换、模型、暂停、取消、并发上限、Channel 断开和宿主退出。对照开始时旧 onedir 单独复跑当时已有 2 项，2/2 通过。 |
| `mcp_agent_windows_` 本地用例、`benchmark_agent_chat_entry` | MCP 生命周期和 2/3 服务资源回收 2/2。两个真实 MCP 服务经完整 Rust/模型/Agent 通路，两实现各 3/3。发送入口两实现各 3/3，每次都断言两条请求场景。真实供应商测试未启用。 |
| `export-bindings -- --check`、`cargo fmt -- --check`、`git diff --check` | 生成契约一致，格式与差异检查通过。 |
| Windows `cargo clippy --locked --offline --no-default-features --features binding-export --lib -- -D warnings` | 未通过。现有 5 条告警位于 `collection_files.rs`、`modules/api_collections/files.rs`、`cloud_document_repository.rs`，包括两个未使用函数、两处嵌套 if 和一处 manual_contains。 |
| `pnpm peers check` | Agent 依赖组合未报告冲突。工作区仍报告 `@lobehub/ui` 的 motion 与 `@emoji-mart/react` 的 React 两项既有 peer 不匹配。 |
| `uv sync --frozen` 后执行 `python -m unittest discover`，另跑 `scripts/windows/test-agent-wsl.ps1` | 锁定的 Python 对照在 WSL 与原生 Windows 各 29/29。旧 WSL 开发链启动断开、暂停断开、终止转发进程 3/3，均检查两端 PID 已退出。 |
| Windows 开发和发行 | Agent 目录包构建成功。开发准备的最后一次源码刷新耗时 8.03 秒，随后的缓存命中 1.43 秒。早期独立构建目录的首次锁定依赖安装为 36.2 秒。构建准备耗时与对话指标分别记录。 |

开发缓存目录与 Tauri 实际生成的发行资源目录分别再跑 10 项协议冒烟，均通过。桌面构建入口显式执行前端构建，确保 Windows 配置关闭默认 beforeBuildCommand 时仍会将当前 UI 纳入发行。

Windows `pnpm tauri:build` 已生成 x64 发行 EXE。首次冷 release 的 Cargo 阶段为 19 分 12 秒。最终完整命令耗时 960.6 秒，包含前端、Agent 和 Rust 构建。在 D 盘仅放置主程序及四件运行时资源，再从该目录跑 10 项协议冒烟，10/10 通过。开发缓存、构建目录和 Tauri 发行目录中的四个资源摘要逐一相同。

## Windows 性能对照

同机 Windows 10 x64（19045），i9-13900H，系统可见内存 31.7 GiB。Rust 入口使用同一 x64 MSVC 测试构建（Cargo 1.97.1），基线为原生 Python 3.12.3 的 PyInstaller 目录包。被测进程每轮新建，磁盘采用自然缓存，未清空系统文件缓存。每个场景交错三轮，先后顺序为 Python/TS、TS/Python、Python/TS。所有模型回复由本地夹具确定。表中耗时单位为毫秒，每格为中位数 / 最差值，差值为 TS 中位数减 Python 中位数。所有样本、指纹、资源和早期失败见[原始记录](./measurements/agent-runtime-2026-11-19/results.json)。

### 真实 Rust 入口

| 计时范围 | Python | TS | 中位数差 |
| --- | ---: | ---: | ---: |
| 无工具短回复，发送到首个正文 | 3622 / 3741 | 394 / 401 | -3228 |
| 短回复，发送到完成事件 | 3630 / 3749 | 652 / 775 | -2978 |
| 时间工具，发送到首个正文 | 3374 / 3614 | 714 / 4413 | -2660 |
| 时间工具，发送到完成事件 | 3382 / 3626 | 726 / 4424 | -2656 |
| 两个真实 MCP 服务，从打开连接到全部回收 | 3811 / 3814 | 781 / 789 | -3030 |

发送计时从调用 Rust 的 `start_generation` 开始，经过任务注册、真实本地 SQLite、Windows Job 和 Tauri Channel。每次先测该测试宿主的首个纯文本请求，再测后续的时间工具请求。两者分别发出 1 和 2 个模型请求。两服务一行另由 `open_agent_session` 开始计时，包含实际 stdio 握手、工具执行、模型消费工具独有的标记及连接回收。它没有包含界面绘制。

### 子进程分项

| 场景 | Python | TS | 中位数差 |
| --- | ---: | ---: | ---: |
| 启动到首个运行时诊断 | 2771 / 2791 | 237 / 243 | -2535 |
| 启动到首个模型步骤 | 4108 / 4245 | 264 / 268 | -3844 |
| 短回复到首字 | 4228 / 4298 | 287 / 292 | -3940 |
| 短回复到终态 | 4229 / 4301 | 605 / 606 | -3624 |
| 时间工具到终态 | 4022 / 4176 | 647 / 650 | -3375 |
| 两个 MCP 回包到终态 | 3973 / 3980 | 614 / 637 | -3359 |
| 128 KiB 工具结果到终态 | 3843 / 3874 | 639 / 652 | -3204 |
| 并发两轮，较慢子进程到终态 | 4472 / 4551 | 611 / 814 | -3861 |
| 已暂停，取消到进程退出 | 454 / 468 | 17 / 25 | -437 |
| 工具等待中，取消到进程退出 | 485 / 771 | 21 / 23 | -463 |

本表从测试驱动直接 spawn 目录包开始计时，采样间隔 25 ms。上表的 Rust 路径另行验证宿主 Job。上述 48 个子进程样本均通过回复、调用次数或取消断言，并观察到 PID 退出。MCP 回包两项在父进程模拟 broker。独立的两服务 Rust 路径覆盖真实连接。在这组夹具中，短回复每轮 1 个模型请求，工具场景每轮 2 个。固定最终回复为 19 个 UTF-8 字节，usage 为最后一个模型步骤的 12 个输入、3 个输出 token。

| 纯文本子进程资源与开发链 | Python | TS |
| --- | ---: | ---: |
| CPU 时间（ms） | 4500.0 / 4703.1 | 546.9 / 625.0 |
| 工作集峰值（MiB） | 160.9 / 161.1 | 131.8 / 132.0 |
| 采样私有内存峰值（MiB） | 148.2 / 148.2 | 117.5 / 118.0 |
| 采样线程峰值 | 11.0 / 12.0 | 13.0 / 13.0 |
| 采样句柄峰值 | 245.0 / 249.0 | 226.0 / 226.0 |
| 开发链启动到暂停确认（ms） | 1635 / 1989 | 246 / 1011 |
| 开发链取消到退出（ms） | 10 / 11 | 26 / 27 |

发行运行时目录从 58.8 MiB 增至 94.7 MiB，增加 35.9 MiB。开发链单独比较 Windows → WSL Python 与新的原生 Windows TS，从暂停确认后断开管道，两侧都没有发出模型请求。CPU、线程、句柄和内存仅计被采样的 Agent 进程。独立采样中，2 个及 3 个 stdio 服务建立连接耗时 146 / 173 ms，两组回收均为 5 ms，剩余连接均为 0。逐 PID 的内存和句柄见原始记录。

时间工具第三轮 TS 的首字和终态分别耗时 4413 和 4424 ms。最差终态比 Python 的 3626 ms 慢 798 ms。该场景的中位数下降，尾部耗时没有显示稳定改善。纯文本场景的工作集和 CPU 时间下降，但 TS 的采样线程峰值增加，时间工具的采样私有内存最差值由 148.2 升至 162.8 MiB。

为复核长尾，发行构建结束后又交错复测了三轮。时间工具终态 Python 中位数 / 最差值为 3535 / 3611 ms，TS 为 681 / 4363 ms。两批各出现一次超过 4 秒的 TS 样本，具体原因尚未定位。首组三轮的 4424 ms 仍保留在主表和原始记录中。

## 首次失败与验收范围

- 旧版 Windows Python 虚拟环境经 Rust 暂停联测时有一次 15 秒确认超时，取消用例通过。改用同一锁文件构建的原生 PyInstaller 目录包复测，两个 Rust 联测均通过。性能对照使用这个目录包。
- 初测发现 SDK 在低并发设置下遗漏同一步的后续工具调用、兼容网关重复回复 ID 覆写图历史、Anthropic 截断原因出现在另一字段。已修正并用真实协议夹具重跑。额外检测还发现 Windows 正文超限返回错误后立即退出可能触发 libuv 断言，现先让管道和套接字完成关闭，并保留有界退出兜底。
- 开发准备曾遇到 UNC 路径规范化问题。构建中的不可变 Node 可执行文件被活动测试占用时也曾触发文件锁，现核对摘要并复用。两条准备入口均已复测。测试首次编译需显式指定 `rootDir`，已补齐。首轮 Rust 基准在数据库已终态而 Channel 尚未投递时提前读取计时器，保留该失败，修正后以订阅方收到完成事件为终点。
- 本轮使用回环地址、本地脚本与隔离数据库。真实外部供应商延迟、实际桌面绘制以及全新 Windows 系统上的部署体验未验收。未打开或重启用户桌面窗口。现有历史页面样本没有本候选版同条件的前台配对数据，不能据此判断首页、AI 页面或屏幕首字提升。

本次 D 盘证据目录为 `D:\DeveloperToolbox\agent-ts-NkmUCR`。构建日志、首次失败、Windows 验证副本、版本基线和完整原始样本均保留于该目录。

收尾核对了 55 个有记录的样本 PID，并检查了本任务启动路径和监听端口，残留进程 0，关联监听端口 0。
