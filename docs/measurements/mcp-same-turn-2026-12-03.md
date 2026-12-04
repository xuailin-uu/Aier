# Windows Agent 同轮安装和调用 MCP

## 范围与验收条件

从空插件库和空勾选开始，只发送一条用户消息。Windows Rust 宿主使用隔离 SQLite、插件目录和真实网络。锁定版 Deep Agents 运行时通过本地 Chat Completions 夹具接收预定的工具选择。夹具必须从上一条真实回执读取计划 ID、插件 ID、工具别名和参数定义。没有外部推理模型、日常对话数据或预置插件。

每个服务先搜索，再依次准备、安装、检查启用状态和凭证状态、保存默认配置、复测、连接、按当前定义调用并检查内容。最后切回第一个服务，再连接并调用一次。只有整轮完成且所有工具回执成功才通过。远程安装只登记 HTTPS 配置，本地安装下载固定版本 npm 包。测试退出时回收隔离目录，不会向日常插件库写入记录。LobeHub 市场由宿主自动完成设备认证，用户无需为这十个服务填写密钥。

## 2026-12-03 实测结果

最终在同一条用户消息内验证 10 个不同发布方，1 个本地 stdio、9 个远程 Streamable HTTP。10 个插件共发现 48 个工具，每个插件实际验证一个工具。最后再次连接 Microsoft Learn 并成功调用。共 101 条成功回执，失败 0 条。

| 操作 | 次数 |
| --- | ---: |
| 搜索（官方注册表 2 次、LobeHub 8 次）、准备、安装、检查、保存默认配置、测试 | 各 10 |
| 连接、业务调用 | 各 11 |
| 读取单个工具定义 | 7 |
| 分页读回归档证据 | 12 |

独立复测修复前失败的 11 个 LobeHub 搜索词，11 次均成功。Windows 通过 `cargo test --locked --no-default-features --features binding-export --lib --no-run` 构建测试程序，按模块运行市场和插件测试，91 项通过、0 失败、10 项默认忽略。其中单独执行的生命周期、页面重用和关闭测试 3 项均通过。在线同轮用例单独执行并通过，隔离目录关闭成功。WSL 的 `pnpm --dir agent-runtime build` 和 Windows 的 `prepare-agent.ps1 -Mode dev` 均通过，`node --test agent-runtime/test/mcp-management.smoke.mjs` 通过 5 项。未执行专项性能检测（用户未要求）。

## 技术依据和修复

- [框架参考第 16、17 节](../ts-agent/typescript版本DeepAgent与Langchain框架开发技术参考文档.md)要求在模型可见工具和实际派发两处校验。核对 Deep Agents 1.17.0、LangChain 1.6.4 及运行时实际请求后，沿用固定的 `manage_mcp`。它在未勾选插件时也可用，不需要重建图。Rust 保留安装计划归属、连接许可、别名映射和实时参数校验。
- [生产实践第 4、5 节](../ts-agent/typescript版本DeepAgent框架开发常见生产实践.md)和[异常处理第 1 节](../ts-agent/智能体异常处理.md)要求按回执定位失败并核对回收。初次搜索的 11 个 LobeHub 请求全部被本地所有者校验拒绝。管理操作改用市场和插件均接受的 UUID。单测同时检查两种校验器。
- 首轮在线安装调用有 9 项通过。Memory 源码清单没有版本，继续拒绝安装并给出核对注册表发布版的提示。最终用官方固定版本安装 Memory，用有版本的 Svelte 清单覆盖 GitHub 来源。首轮额外验证过 Sequential Thinking 2.2.0，最终用另一发布者的 Context7 覆盖市场入口。
- Microsoft Learn、Svelte 等服务的连接清单超过 4096 字节，原先模型只能看到开头和归档指针。现在大清单保留全部别名，`describe` 只读取当前连接中指定工具的实时定义。小清单保留原格式。未知别名被拒绝，实际调用仍经过原授权和 Schema 校验。没有提高并发或工具数量上限。

## 验收样本

GitHub 数字来自 2026-12-03 读取的关联项目页面。部分项目同时维护多个服务，星数属于仓库。仅使用发布者端点、未按仓库收集的服务单列在末尾。

| 服务与关联项目 | Stars | 安装依据 | 验证调用与预期 |
| --- | ---: | --- | --- |
| [Memory](https://github.com/modelcontextprotocol/servers) | 92,467 | 官方注册表 `io.github.modelcontextprotocol/server-memory`，npm 2.2.2 | `read_graph` 返回实体与关系 |
| [Context7](https://github.com/upstash/context7) | 65,805 | [LobeHub](https://lobehub.com/mcp/upstash-context7) 搜索并按市场标识准备，宿主匹配官方注册表后选远程方案，留空可选密钥 | `resolve-library-id` 返回 React 文档库 ID |
| [AWS Knowledge](https://github.com/awslabs/mcp) | 9,987 | [发布者端点](https://knowledge-mcp.global.api.aws) | `aws___list_regions` 包含 us-east-1 |
| [Cloudflare Docs](https://github.com/cloudflare/mcp-server-cloudflare) | 4,508 | [发布者端点](https://docs.mcp.cloudflare.com/mcp) | `search_cloudflare_documentation` 返回 Workers 文档链接 |
| [Microsoft Learn](https://github.com/MicrosoftDocs/mcp) | 2,030 | 官方注册表 `com.microsoft/microsoft-learn-mcp` | `microsoft_docs_search` 返回 Azure Functions 资料 |
| [TanStack](https://github.com/TanStack/tanstack.com) | 1,137 | [发布者端点](https://mcp.tanstack.com/mcp) | `tanstack_catalog` 包含 TanStack Start |
| [Nuxt](https://github.com/nuxt/nuxt.com) | 464 | [发布者端点](https://nuxt.com/mcp) | `get-module` 返回 @nuxt/image |
| [Svelte](https://github.com/sveltejs/ai-tools) | 350 | [GitHub 发布者清单](https://raw.githubusercontent.com/sveltejs/ai-tools/main/packages/mcp-stdio/server.json)，选远程方案 | `get-documentation` 返回框架介绍 |
| OpenAI Docs | — | [发布者端点](https://developers.openai.com/mcp) | `list_openai_docs` 返回文档 URL 字段 |
| DeepWiki | — | [发布者端点](https://mcp.deepwiki.com/mcp) | `read_wiki_structure` 返回公开仓库目录 |

## 在普通 Agent 对话中使用

可将上表所列来源和验证要求交给 Agent。对单个新服务，例如 Context7，可以直接发出以下请求。

> 在 LobeHub 搜索 Context7，核对发布者 Upstash 和标识 upstash-context7。选择免密钥的远程方案安装，保留默认配置，测试通过后在本轮连接。用真实工具查询 React 的文档库 ID，返回实际结果。如果已经安装则复用，保留原配置。

已存在但未被本轮选中的服务仍需连接授权。市场模糊搜索可能返回第三方封装，直连样本使用单独核对的发布者地址。夹具预先指定这些地址，未验证模型能从模糊结果独立找到全部官方地址。

## 复验入口

[Windows 宿主用例](../../src-tauri/src/modules/ai/mcp_live_tests.rs)显式标为忽略，避免普通测试联网安装。运行前用项目 Windows 构建环境准备当前 Agent 包，编译时将 `TOOLBOX_AGENT_DEV_DIR` 指向该包。用例名为 `live_mcp_install_and_call_same_turn`，配合 `--ignored --nocapture --test-threads=1`。测试模型、公开来源、固定版本和结果断言在[模型夹具](../../agent-runtime/test/mcp-live-model.mjs)。注册表版本变化时需重新核对来源和版本。

未覆盖真实模型自主搜索与选择、可见 WebView、OAuth 登录、非空用户配置、跨轮自动勾选或十个连接同时常驻。公开服务的版本、限流和可用性会变化。
