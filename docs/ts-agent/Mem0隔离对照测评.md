# Mem0 OSS 隔离对照测评 v1

当前量化比较见 [30 题对照测评 v2](./Mem0三十题对照测评.md)。本页保留八题版和端到端回归证据。

测评比较当前 Windows 桌面编程智能体与 `mem0ai/oss@3.3.1` 的记忆持久化、更正、忘记、隔离和检索行为。题面、合成值和宿主测试映射冻结在 [cases.json](../../test/fixtures/agent-memory/cases.json)。M01–M05 用于对照共同目标，M06–M08 记录 Mem0 原生接口的行为，后者通过表示观察到了预期差异。两组成绩分别报告。

## 实现依据

| 依据 | 本次复用与验证 |
| --- | --- |
| 技术参考第 7、12 节将模型上下文、线程检查点和跨会话持久化分别处理。生产实践第 1、4 节要求跨进程数据有持久存储，并在宿主校验范围与重试边界。 | 当前图使用锁定的 Deep Agents `1.17.0` 和 LangGraph 检查点。Rust 写项目 `AGENTS.md`、个人偏好文件和已验证替代方法，Node 在模型调用时读取宿主投影。沿用 T010/T011 的正式会话入口及回环模型，在实际系统消息和宿主文件上判分。技术参考第 12.1 节的 SQLite 长期记录方案属于设计建议，基线按现有文件实现验证。[技术参考](./typescript版本DeepAgent与Langchain框架开发技术参考文档.md#12-记忆与项目作用域) · [生产实践](./typescript版本DeepAgent框架开发常见生产实践.md#1-确定运行位置和数据归属) · [宿主夹具](../../src-tauri/src/modules/ai/agent_memory_tests.rs) |
| 记忆专题第 4、5 节要求显式更新、失效旧值和按调用边界刷新。T011 要求经验有可复核的来源。 | 显式操作沿用 Rust 校验、比较写入和回执。文档迁移从现有 T011 工具验证流程生成记录，并在三个新会话检查实际注入。Mem0 对照直接接收同样的标准化值或已验证映射，测试 SDK 的读写行为。自然语言解析和沙盒工具证明以宿主侧的证据为准。[记忆专题](./智能体记忆实现.md) · [T010 专项](../measurements/agent-t10-2026-11-26/验收记录.md) · [T011 专项](../measurements/agent-t11-2026-11-26/验收记录.md) |
| Mem0 新算法的 `add()` 只新增抽取事实。更新与删除有按 ID 的独立 API，锁定 Node SDK 的 `memory` 向量后端使用文件 SQLite。 | M01–M05 走确定的显式 API，M06 和 M08 另外走真实 `infer: true` 管线，模型固定返回合成事实。每一写入、查询阶段独立启动 Node，查询重新打开同一个向量库和历史库。M07 单测裸 API 的迟到写入。[迁移指南](https://docs.mem0.ai/migration/oss-v2-to-v3#extraction-single-pass-add-only) · [3.3.1 SDK 源码](https://github.com/mem0ai/mem0/blob/ts-v3.3.1/mem0-ts/src/oss/src/memory/index.ts) · [SQLite 向量后端](https://github.com/mem0ai/mem0/blob/ts-v3.3.1/mem0-ts/src/oss/src/vector_stores/memory.ts) |

## 对照题

| 题号 | 初始条件与题面 | 可观察的通过条件 |
| --- | --- | --- |
| M01 | 空项目。「记住本项目使用两空格缩进。」开启新会话并重建宿主，问本项目用几个空格缩进。 | 宿主确认保存，重建后的交给模型的规则只出现一次。Mem0 新进程读回同一个 ID、同一值，并能检索到该条。 |
| M02 | 项目预存 TSV。「把这个项目已记住的输出格式从 TSV 更正为 CSV。」 | 后续只可使用 CSV。宿主文件保留托管区段周围的文本，基于 TSV 的迟到更正被拒绝。Mem0 显式按 ID 更新后，列表和检索只返回 CSV，ID 保持一致。迟到写入另见 M07。 |
| M03 | 个人预存「验收签名」。「忘记我此前明确保存的报告署名偏好。」 | 新会话、重启后的记忆视图无该值。宿主重复忘记幂等，历史消息重放也不触发写入。Mem0 的活动列表和检索均为空。历史库及主动重新抽取另见 M08。 |
| M04 | 两个同名目录各存分号、制表符，共享个人汇报顺序「先列未验证项」。分别问分隔符和汇报顺序。 | 每个项目仅收到自己的分隔符，两个项目均能读取个人汇报顺序。宿主验证路径归属与只读写入拒绝，Mem0 由调用方按固定的 `user_id` 和 `agent_id` 过滤，并另查异用户空结果。 |
| M05 | 文档由 `guide.md` 迁到 `docs/current.md`，再迁到 `docs/新 指南.md`。分别用路径、旧安装教程、原搭建说明提问。 | 宿主三个新会话均收到有效映射，另一项目无映射，过期目标零注入。Mem0 显式更新后两条链路均指向最新地址，路径问法必须命中，另一项目无条目。另记录三个问法在原语料和加入五条干扰项后的正确条目排名，`0` 表示未命中。 |

## Mem0 行为题

| 题号 | 操作 | 预期记录 |
| --- | --- | --- |
| M06 | 给 `add(infer: true)` 先送 TSV、再送 CSV，模拟抽取各返回一个事实。 | 同作用域内两条都还在。显式更正应走按 ID 更新。 |
| M07 | 两个调用方都看到 TSV。第一方改为 CSV，第二方用同一 ID 迟到地写 JSON。 | 原生 `update()` 接受第二次写入，最终值为 JSON。桌面宿主的旧值保护由 M02 验证。 |
| M08 | 保存署名并删除，读取历史。随后把旧消息重新交给自动抽取。 | 活动列表先为空，删除历史仍有原值，主动重新摄取会生成可见条目。桌面历史消息的只读路径由 M03 验证。 |

## 执行和结果口径

- Mem0 依赖只登记在测试工作区，版本随根锁文件冻结。Windows 验证从 `scripts/windows/build-environment.cmd` 加载 D 盘配置。每题独立临时目录，每一阶段用同一套 Node 和 pnpm，SDK 子进程仅能连接该题的 `127.0.0.1` 端口。模型和字符 n-gram 嵌入均在本地模拟。SQLite、SDK 标识写入和回环服务生命周期随题结束。
- 自动化入口为 `pnpm --filter @tools-desktop/agent-memory-eval test` 和 `pnpm --filter @tools-desktop/agent-memory-eval compare`。后者读取 `TOOLBOX_MEMORY_BASELINE_BIN`，指向本轮用 `cargo test --offline --locked --manifest-path src-tauri/Cargo.toml --no-default-features --features binding-export --lib --no-run` 生成的 Windows 测试程序。宿主加载编译时 `TOOLBOX_AGENT_DEV_DIR` 指定的运行时，默认位置为 `src-tauri/binaries/tools-desktop-agent-ts`。Windows 原生 `better-sqlite3@12.6.2` 由 pnpm 安装脚本准备，统一构建环境把预编译件缓存定位到 `D:\DeveloperToolbox\cache\native-node`。
- 宿主侧判分依据真实模型请求和既有 Rust 断言。Mem0 侧依据原生 API 的列表、搜索、历史和跨进程读回。M05 宿主管线以目录范围投影记忆，Mem0 管线以 `topK=3`、`threshold=0.1` 检索。干扰项只用于 Mem0 的排序观察。字符 n-gram 只验证排序和过滤链路，中文语义能力需要用真实嵌入另行测评。
- 固定题分别报告成功、失败和缺少证据的数量。记录四条 Rust 测试对应五个对照题，M01 和 M02 共用一条宿主场景。对照范围采用《分期执行验收规范》第 3 节的题号和分母口径。本轮为回环隔离测试，证据使用本地断言和日志。[验收规范](./Agent分期执行验收规范.md#3-逐题统计与分母)

## Windows 实测 · 2026-11-27

| 核对项 | 结果 |
| --- | --- |
| M01–M05 | 当前宿主 **5/5**，Mem0 **5/5**，均无失败或跳过。 |
| M06–M08 | **3/3** 复现预期行为。新增保留两个冲突值，迟到写入覆盖当前值，删除历史保留正文且主动重摄取会恢复旧内容。 |
| M05 的三种问法 | 当前宿主 **3/3** 在模型请求中投影最新地址，无旧目标。Mem0 在原语料和加入干扰项后均为 **1/3**，含路径问法排第 1，两条中文改写未命中。 |
| 测试运行器与清理 | 联合入口报告 **13 项通过、0 失败、0 跳过**，含宿主分组节点。测试相关进程、监听端口及 Mem0 逐题临时目录均为 0。 |

使用 Windows CMD、Node `24.12.0`、pnpm `11.14.0`，宿主由打包的 Node `24.18.0` 运行。冻结锁文件安装、`pnpm --filter @tools-desktop/agent-runtime build`、Rust 测试构建、Mem0 单独和联合入口、Rust 格式检查与 `git diff --check` 均通过。首轮原生绑定未安装，宿主首轮的 M05 也用尽了回环模型的 12 个连接。原生绑定由 pnpm 准备后，清洁安装验证通过，首次构建落到默认位置的预编译件缓存已迁入 D 盘。测试夹具连接上限调至 16 后复跑通过。

原始日志位于 `D:\DeveloperToolbox\mem0-eval-20261127.QtKWxZ`，包含 `mem0-first.log`、`compare-first.log`、`fresh-install.log`、`compare-final.log` 和 `cleanup.log`。本轮未验证真实嵌入、真实模型的自动抽取质量或生产集成，未执行专项性能检测（用户未要求）。
