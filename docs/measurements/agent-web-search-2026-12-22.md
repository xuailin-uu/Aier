# Agent 网页检索与 MCP 建连回归

普通 Agent 的网页检索优先顺序为已配置的模型原生搜索、已选且适用的 MCP、应用默认搜索、WSL 脚本。模型通过首轮工具声明取得已选 MCP 的实际参数定义。脚本回退由本轮是否需要公网检索及可用工具回执决定。

《Deep Agents 与 LangChain 技术参考》第 4、5、16 节用于核对锁定的 Deep Agents 1.17.0 和 LangChain 1.6.4 的实际模型请求。Node 负责工具声明与检索顺序，Rust 继续管理 MCP 连接、凭据、校验及应用检索。《常见生产实践》第 4、5 节和《智能体异常处理》第 2 节用于区分排队、实际握手、工具清单与失败回执。隔离测试核对 Responses 原生工具与函数工具同轮提交，旧 MCP 调用和证据仍可读取。 [技术参考](../ts-agent/typescript版本DeepAgent与Langchain框架开发技术参考文档.md#4-内置工具与-function-calling) · [常见生产实践](../ts-agent/typescript版本DeepAgent框架开发常见生产实践.md#4-异步执行检查点与重试) · [MCP 异常处理](../ts-agent/智能体异常处理.md#2-mcp-连接协议与工具结果)

## MCP 建连

本机历史回执确认，Codebase Memory、Context7 和 Tavily 都曾进入同一轮工具目录。新会话原有提示未持久化服务名及失败码，无法从这份历史记录还原当时单个弹窗的服务。隔离 MCP 夹具通过暂停已经开始的设置页连接测试，重现聊天页抢占同一服务的情况。修复后，聊天页等待测试所有者退出，保留宿主握手并发预算，并继续取得工具列表。夹具还将一个已移除的服务加到选择中，断言错误包含该服务标识、原因及错误码，同时保留同时选中的健康服务连接。现有日志记录具体服务标识、事务阶段、用时和稳定错误码。 [聊天页连接实现](../../src-tauri/src/modules/mcp_plugins/service/agent.rs) · [隔离 TLS 夹具](../../src-tauri/src/modules/mcp_plugins/install_matrix.rs)

## 查询速率与完成度

WSL 上使用同一个回环服务，4 个独立查询各有 2 篇文章。夹具搜索和正文阶段各增加 25 ms。每条路线执行三轮，轮换顺序。Python 路线包括解释器启动，使用 2 路搜索和并行正文请求。MCP 路线通过 rmcp 的 Streamable HTTP 客户端复用已握手连接，同一服务串行调用以对应宿主连接。应用路线调用实际 `search_with_sources`，经隔离配置加载 Tavily 与 Firecrawl 适配器，以 2 路查询执行。正文和来源 URL 必须逐条匹配夹具。

| 路线 | 各轮耗时（ms） | 中位数（ms） | 最慢（ms） | 查询/秒（按中位数） | 每轮查询 | 每轮完整正文 |
| --- | --- | ---: | ---: | ---: | ---: | ---: |
| 应用搜索与正文提取 | 118.212 / 127.756 / 128.108 | 127.756 | 128.108 | 31.31 | 4/4 | 8/8 |
| Python 并发执行 | 159.754 / 180.714 / 151.729 | 159.754 | 180.714 | 25.04 | 4/4 | 8/8 |
| 已连接的单个 MCP | 216.442 / 216.725 / 215.998 | 216.442 | 216.725 | 18.48 | 4/4 | 8/8 |

结果测量受控请求链路，MCP 不含冷启动，Python 不含桌面任务沙盒启动，三条路线均不含模型生成。未消费正式供应商配额，未用真实搜索结果评估排序和长正文完整性，也未验收运行中的 Windows WebView。夹具主动关闭 MCP 连接、回收 HTTP 服务，并核对应用搜索和正文并发槽全部释放。 [基准测试实现](../../src-tauri/src/modules/web_search/service/tests/search_paths_benchmark.rs)

## 回归结果

- WSL 的 `pnpm --dir agent-runtime test` 共 354 项，352 通过、2 跳过。旧精简检查点最初出现工具清单变化，加入新检查点协议版本后复测通过，旧精简、旧完整和新协议均未重复派发已有回执。
- Rust 的 `cargo test --manifest-path src-tauri/Cargo.toml --locked --no-default-features --features binding-export --lib` 按相关过滤器执行。WSL 的 MCP TLS 配置矩阵、9 项 MCP 运行时回归、17 项搜索回归与上述独立基准均通过。Windows 的 `mcp_agent_windows_page_` 两项隔离原生测试通过，覆盖重开、设置测试后恢复、进程复用和退出释放。
