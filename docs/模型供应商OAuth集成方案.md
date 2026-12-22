# 模型供应商 OAuth 集成方案

2026-12-17 · 首期实现说明与原始设计

## 0. 原生实现与接入条件

第 1–8 节保留原始设计和验收目标。以下是当前实现。CLIProxyAPI 仅作源码参考，安装和使用均不需要运行代理、配置管理密钥或指定端口。

在「设置 → AI → 模型供应商 → 新增供应商」选择 API Key 或 OAuth。选定授权服务后点击「在浏览器授权并保存」。Rust 负责打开系统浏览器、校验回调并保存授权。保存成功自动获取模型，选择模型加入模型池后即可测试。目录读取失败可单独重试。供应商菜单支持重新授权。原本机代理记录须重新授权才能走原生路径，转换时移除旧模型路由前缀。删除本地记录不会撤销远端授权。

| 服务 | 当前构建 | 认证和模型协议 |
| --- | --- | --- |
| Codex / ChatGPT | 开放登录 | 按 [Sign in with ChatGPT](https://developers.openai.com/siwc/token-sharing-open-source/sign-in) 动态注册，校验 scope、签名、issuer、audience、nonce、过期时间与重授权身份。按 [推理文档](https://developers.openai.com/siwc/token-sharing-open-source/models-and-inference) 获取可见模型并使用 Responses |
| OpenRouter | 开放登录 | 浏览器 PKCE 换取用户 Key，读取 /api/v1/models/user，使用 Chat Completions。Key 失效需重新授权 |
| Gemini | API Key 或 Antigravity OAuth | API Key 沿用 Gemini 原生协议。OAuth 使用本机 Google 桌面客户端，支持浏览器登录和重新授权。 |
| xAI | 开放登录 | 使用 Grok CLI 公开客户端进行浏览器设备授权，用户核对设备码后确认，读取 /v1/models，使用流式 Chat Completions |
| Claude | 非必需，禁用登录 | 保留 PKCE 和 Messages 适配。须先取得符合 [Anthropic 使用规定](https://code.claude.com/docs/en/legal-and-compliance) 的许可并核实接口。可继续使用 API Key |

### 客户端归属

参考版本中 [xAI](https://github.com/router-for-me/CLIProxyAPI/blob/b2b8f863e3a867de90e219f162b455b4d41f7bae/internal/auth/xai/types.go#L18-L19) 注明使用 Grok CLI 公开客户端 ID。[Claude](https://github.com/router-for-me/CLIProxyAPI/blob/b2b8f863e3a867de90e219f162b455b4d41f7bae/internal/auth/claude/anthropic_auth.go#L34) 和 [Antigravity](https://github.com/router-for-me/CLIProxyAPI/blob/b2b8f863e3a867de90e219f162b455b4d41f7bae/internal/auth/antigravity/constants.go#L8) 使用固定 ID，无法据此确认注册归属。本次仅使用 Grok CLI 公开客户端 ID。浏览器同意页面可能显示 Grok CLI。该 ID 不代表工具箱已获独立应用注册，也不授予账户权限。Claude 默认不启用。已有 Antigravity 记录自带客户端 ID，构建时保留旧客户端 ID 与密钥的配对，仅用于匹配原客户端的刷新。

### 平台绑定与浏览器回调

新增时平台决定授权服务：OpenAI 对应 Codex，Claude 对应 Claude，Gemini 对应 Antigravity，Grok 对应 xAI，OpenRouter 对应 OpenRouter。无需再次选择服务；重新授权沿用原记录的服务。

- Antigravity、Codex、Claude 和 OpenRouter 共用 `/callback` 校验。Grok 使用设备授权。Gemini 的 API Key 模式不启动浏览器回调。
- mcp_plugins/oauth.rs 对单次会话只接受预期路径、Host 和唯一 state，code 与 error 必须恰有一个。无效请求不会消耗本次授权。合法回调后先释放监听，再处理结果。用户拒绝时不交换令牌。等待沿用五分钟超时，支持取消和退出清理。CLI 的手动粘贴回调选项不进入桌面 WebView。
- 沿用《常见生产实践》外部账号授权和《技术参考》桌面接入位置的职责划分。回调属于 Rust 宿主，Agent SDK 不接触授权码和 verifier。隔离测试核对固定 URI，在系统分配的回环端口发送成功、拒绝、错误路径、伪造 Host、状态不符和重复字段请求。隔离测试不验证真实账号资格。是否可发起授权由平台映射和宿主上报的可用服务共同决定。

### Antigravity 桌面授权

- 依据 [Google 桌面 OAuth](https://developers.google.com/identity/protocols/oauth2/native-app?hl=zh-cn#creatingcred)，Rust 在系统浏览器发起 S256 PKCE，回调使用 `http://127.0.0.1:<动态端口>/callback`。仅向固定 Google 令牌端点提交客户端密钥。请求 `cloud-platform` 和离线访问，需核对同意页上的 Google Cloud 管理权限。
- 当前用户的 `%APPDATA%\com.toolsdesktop.app\antigravity-client-v1.dpapi` 是 Windows CurrentUser DPAPI 加密的 UTF-8 JSON，仅含 Google Desktop 导出的 `installed.client_id`、`installed.client_secret` 两个字段，存储时去掉外层 installed。客户端注册文件不随应用分发。重新授权使用当前注册，保存成功后替换原授权。
- 《技术参考》第 1 节与《常见生产实践》第 1、2 节要求由受信宿主管理凭据。本地回调复用 Rust 监听器与加密存储，无需 LangSmith 托管回调或修改模型 SDK。隔离测试用模拟客户端核对授权 URL、错误 state、实际回环、PKCE 与换码表单。
- 按《智能体异常处理》第 4 节，授权和项目访问分开验证。获取模型时由 loadCodeAssist 发现项目，不把 OAuth 注册项目当成 Antigravity 项目。403 保留诊断并停止，修正权限后可重新获取模型。

### xAI 授权与推理

- 对照 [xAI OIDC 发现文档](https://auth.x.ai/.well-known/openid-configuration)，Rust 请求设备码并打开验证页，优先使用完整验证链接。仅将用户核对码发送给当前弹窗。设备授权采用轮询，按照服务端间隔等待，遇到 slow_down 延长间隔，拒绝、过期或取消后结束，不需要监听回调端口。
- 对照 [Grok 官方说明](https://github.com/xai-org/grok-build/blob/main/crates/codegen/xai-grok-shell/README.md#using-authjson-for-api-access)，OAuth 使用 https://cli-chat-proxy.grok.com/v1 作为远端目录及推理根地址。目录携带 X-XAI-Token-Auth，流式调用还要将最终模型 ID 写入 x-grok-model-override，防止路由到默认模型。原 API Key 连接不受影响。
- 依照《常见生产实践》运行时按用户请求令牌和《技术参考》桌面接入位置，沿用 Rust 刷新、私有管道按需解析、SDK 自定义 fetch。验证时分别断言目录请求头、普通对话和 SDK 请求的模型路由。真实账号的授权资格、可见模型和调用额度仍由 xAI 决定。

### 实现与验收

- Rust 的 provider_oauth.rs 和 native_oauth.rs 管理短期回环监听、取消、交换与刷新。0048 保存独立安装标识。ai_repository.rs 使用现有保护器加密凭据，刷新前复查版本，更新时防止覆盖并发重授权。过期前按需刷新，撤销后需重新登录。
- 对照第 8 节和《智能体异常处理》第 3–4 节，保留锁定 SDK 的模型和工具编排。agent.rs 与 agent-runtime/src/model.ts 通过私有管道为四种原生令牌适配按请求解析访问令牌，刷新令牌留在 Rust。OpenRouter 沿用 Key 调用链。antigravity.ts 转换流式协议。
- OpenRouter 目录、生成和重试分别判断。protocol.ts 仅映射已知的嵌套错误信号，不记录原始正文。明确限流且满足安全重试条件时沿用既有重试策略。通用 HTTP 400 不自动删参数、换模型或重发。此次 GLM 日志仅证实 429 后返回 400，缺少上游具体原因。
- WSL 隔离验证覆盖模拟回调、令牌轮换、旧记录、四种 SDK 请求、嵌套错误、设置弹窗取消与自动获取模型。未用真实账号验证浏览器同意、厂商发放令牌、真实目录与计费推理，未验收 Windows 实机。

## 1. 用户路径与推荐架构

进入「设置 → AI → 模型供应商 → 新建」，在同一弹窗水平切换 **API Key | OAuth**。选择 OAuth 后选授权服务，点击「在浏览器授权并保存」。默认浏览器完成登录并同意后，Windows 宿主核验回调、交换凭据、加密保存，再自动打开现有模型目录。用户选择要加入模型池的模型，沿用现有测试入口。无需复制回调地址、粘贴令牌或另启代理。

建议用 Rust 统一管理授权会话、凭据和更新，各服务分别声明登录协议、目录来源、请求协议与准许的目标地址。先用具备公开桌面授权契约的 OpenRouter 验证全流程。具体上线服务清单待产品确认，以下也覆盖参考项目的 Codex、Claude 等接入差异。授权方式、授权服务、推理协议是三个独立概念。不能根据用户填写的任意 API 根地址推断登录站点。

## 2. 参考项目与可迁移边界

| GitHub 项目（按 Star 降序） | Star（查询快照） | 本次核对版本 |
| --- | ---: | --- |
| [router-for-me/CLIProxyAPI](https://github.com/router-for-me/CLIProxyAPI) | 60,842 | [b2b8f86](https://github.com/router-for-me/CLIProxyAPI/tree/b2b8f863e3a867de90e219f162b455b4d41f7bae) |

| 上游实现 | 工具箱取舍 |
| --- | --- |
| [管理路由](https://github.com/router-for-me/CLIProxyAPI/blob/b2b8f863e3a867de90e219f162b455b4d41f7bae/internal/api/server_management.go) 将 codex-auth-url、anthropic-auth-url 等入口与 oauth-callback、get-auth-status、auth-files/models 分开 | 统一入口按注册服务分派。用 Tauri 类型化命令与任务状态代替常驻管理 HTTP 端口，只有浏览器回调临时监听 |
| [会话管理](https://github.com/router-for-me/CLIProxyAPI/blob/b2b8f863e3a867de90e219f162b455b4d41f7bae/internal/api/handlers/management/oauth_sessions.go)和[回调处理](https://github.com/router-for-me/CLIProxyAPI/blob/b2b8f863e3a867de90e219f162b455b4d41f7bae/internal/api/handlers/management/oauth_callback.go) 分离等待、提交和完成 | 按会话隔离，多窗口禁止串号，保存成功才通知前端。无需落盘回调文件 |
| [认证管理器](https://github.com/router-for-me/CLIProxyAPI/blob/b2b8f863e3a867de90e219f162b455b4d41f7bae/sdk/auth/manager.go) 按服务选认证实现并保存结果 | 复用分派思想，凭据归本机 DataProtector 与 Repository 管理，不导入上游明文认证文件 |
| [模型注册](https://github.com/router-for-me/CLIProxyAPI/blob/b2b8f863e3a867de90e219f162b455b4d41f7bae/sdk/cliproxy/service_models.go) 中 Codex 可按 plan_type 选目录，Claude 等可用注册表 | 区分用户过滤结果、通用候选和测试结果。不能把代理聚合的 /v1/models 当作刚登录账户的权限清单 |

直接捆绑 Go 代理虽能复用更多协议转换，却引入常驻进程、管理密钥、认证文件、端口和账号路由。模型池按 providerId 绑定，聚合路由还需额外保证同名模型不串账户。本方案不引入该依赖。已有自管网关仍可走原 API Key 入口。

### 2.1 服务接入矩阵

| 服务 | 授权与目录 | 开放条件 |
| --- | --- | --- |
| OpenRouter（建议首个验证，独立于上游服务列表） | [官方 OAuth PKCE](https://openrouter.ai/docs/guides/overview/auth/oauth) 支持 localhost 动态端口，返回用户可管理的 Key。[OpenAPI](https://openrouter.ai/openapi.json) 的 GET /models/user 按用户偏好、隐私与策略筛选 | 用 chatCompletions 接入文本模型，验证流式和工具调用。无 refresh_token 时不得伪造刷新流程 |
| Codex / ChatGPT | [上游登录实现](https://github.com/router-for-me/CLIProxyAPI/blob/b2b8f863e3a867de90e219f162b455b4d41f7bae/internal/auth/codex/siwc_auth.go) 有独立交换参数。套餐目录只作候选 | 对照 [Codex 登录说明](https://developers.openai.com/codex/auth/)，需确认本应用可用的客户端注册、授权范围、推理端点、账号头和请求转换。未证实第三方登录令牌可直接调用公开 OpenAI API |
| Claude / Anthropic | 上游提供独立授权入口和模型注册表。当前项目 Anthropic API Key 兼容逻辑会发送两种凭据头 | 取得适用的第三方授权许可、注册和调用规范后，单独验证 Messages 鉴权头、版本与目录，禁止沿用双头发送令牌 |
| Antigravity、Kimi、xAI 等 | 管理入口存在不代表都支持本机授权码回调 | 逐一确认授权类型、租户或项目、刷新和模型来源。设备码有独立交互，不冒充浏览器回调。条件不全时不展示为可登录 |

上线前每个服务须有独立的授权和推理验证记录。禁止借用其他客户端身份、内置机密客户端密钥或读取第三方 CLI 登录缓存。要求保密客户端的服务需另行评审可信后端。

## 3. 现有代码与修改位置

| 位置 | 现状与拟改动 |
| --- | --- |
| [AiProvidersPage.tsx](../src/features/ai-settings/AiProvidersPage.tsx) 的 ProviderDialog、saveProvider、copyProviderKey 与 [provider-form.ts](../src/features/ai-settings/provider-form.ts) | 当前创建传 apiKey，编辑区分 unchanged/replace。提取创建成功后的刷新列表、保存 Toast 和 fetchModels(created) 为共享步骤。OAuth 完成回执直接进入此步骤，禁止二次 createAiProvider |
| [AiModelsPage.tsx](../src/features/ai-settings/AiModelsPage.tsx) 与供应商页共用的 RemoteModelDialog | 两入口都调用 fetchAiProviderModels。统一传递目录来源、分页与不完整原因，保留添加、移除、跳转模型池 |
| [domain.rs](../src-tauri/src/modules/ai/domain.rs)、[service.rs](../src-tauri/src/modules/ai/service.rs) | 拆开名称校验、手填地址和密钥校验。create/update/reveal 按方式校验。fetch、测试、标题、对话、Agent 主子模型等从统一凭据解析器取当前授权 |
| [ai_repository.rs](../src-tauri/src/infrastructure/ai_repository.rs) | 现有 provider_credentials 将密文解成字符串，行映射固定 has_api_key=true。改成按类型解密与派生能力，普通查询不解密 |
| [document_index.rs](../src-tauri/src/modules/knowledge/document_index.rs)、[model.ts](../agent-runtime/src/model.ts) | 前者也读供应商凭据，后者 createModel 在构造时接收 apiKey 并自定义 fetch。核查嵌入、重排、图片和 Agent 的协议能力，未支持的组合在选模及宿主执行时明确拒绝 |
| [模型配置 §1](05-ai-model-configuration.md) | 原约定根地址拼 /models。实现时补充 OAuth 目录适配例外，保持三类推理序列化与文本 SSE 约束，不用 extra_body 注入认证信息 |

## 4. 弹窗和统一管理

- 沿用 [DESIGN.md](../DESIGN.md)、[设置样式](../src/styles/settings.css) 和 [令牌](../src/styles/tokens.css)。在名称与图标下方放一行水平 Tab，默认 API Key。名称与图标共享，API Key 下保留现有地址、协议和密钥。切走清空未提交密钥，隐藏字段不参与校验或提交。OAuth 下仅显示服务选择、授权状态及只读协议和目标域名。切换本身不打开浏览器。
- 授权前说明将保存什么、可能产生的服务费用及如何解除。等待时显示「等待浏览器授权」和取消操作，防重复点击。浏览器仅显示可关闭页面的提示，应用以宿主最终结果为准。切服务、切 Tab、关闭弹窗时取消等待，提交中等待最终回执。
- 授权成功关闭弹窗，刷新供应商列表并只显示一次保存成功 Toast。目录错误单独提示「供应商已保存，读取模型失败」，提供重试。用户离开页面后不强制跳转，返回可查状态。
- 原列表增加方式、脱敏账号（有可信资料时）和状态。更多菜单与右键菜单同步提供读取模型、重新授权、解除授权。OAuth 隐藏复制和查看 Key，后端同样拒绝。编辑保留当前方式，重授权不改 providerId。变更账号先确认关联模型和默认项影响，失败保留旧绑定。解除仅清本地凭据并保留模型配置，明确提示远端撤销结果或管理入口。删除沿用关联预览和确认。
- 按设置控件规范优先核对 Element React 兼容性，再评估现有控件与指定组件库。沿用 settings-form-grid、统一底部按钮、--settings-primary 和焦点令牌。键盘左右切换、焦点可见、读屏播报状态。实施时验证浅色、深色、跟随系统以及悬停、按下、选中、禁用、浮层遮挡。本稿不新增组件或样式。

## 5. 授权时序和 IPC 契约

以下为拟议命令，Rust Serde + Specta 为唯一契约源。薄命令只转发，注册权限限定设置所在受信窗口，同步生成 bindings、更新 Mock 和权限清单。WebView 不提供 URL、回调内容、scope 或凭据。

| 命令 | 输入与返回 |
| --- | --- |
| list_ai_oauth_services | 返回已启用服务的 ID、名称、协议、能力与域名 |
| start_ai_provider_oauth | 创建草稿（名称、图标、服务）或重授权目标（ID、预期版本），附操作 ID 和有界 Channel。返回 sessionId，进度只含阶段、脱敏错误、最终 providerId |
| get_ai_provider_oauth_status / cancel_ai_provider_oauth | 校验窗口所有权和 sessionId，重连取快照，取消幂等，终态不逆转 |
| disconnect_ai_provider_oauth | 供应商 ID、预期版本和明确确认。返回本地解除与远端撤销的独立结果 |
| fetch_ai_provider_models | 原 providerId 加可选游标，返回模型、来源、完整性、下一游标。游标绑定供应商与授权版本 |

1. Rust 在 TaskRegistry 注册会话，校验草稿、服务和目标版本。按窗口与操作 ID 去重，同一目标串行更新。先绑定本机回环，再打开系统默认浏览器。Windows 宿主负责监听，不能把用户浏览器重定向到 WSL 内的开发服务。
2. 为本次请求生成独立高熵 state 和 PKCE verifier，仅内存保存。S256 为 SHA-256 后无填充 base64url。标准流程固定 issuer、client_id、redirect_uri、scope 和授权码模式。服务支持时优先回环 IP 与动态端口，固定端口冲突提前报错。OIDC 另验签名、issuer、audience、有效期及 nonce。依据 [RFC 8252 §7.3、§8](https://www.rfc-editor.org/rfc/rfc8252.html#section-7.3) 与 [RFC 9700 §2、§4](https://www.rfc-editor.org/rfc/rfc9700.html#section-2)。
3. 只接收预期 GET、Host、端口和回调路径，校验来源为回环、参数唯一、state 匹配、会话未过期且未消费。错误 state 或杂项请求不终止合法等待。匹配的拒绝正常结束。原子领取回调后只交换一次，禁止重复提交。页面无外链、无回显，设置 no-store 和 no-referrer。
4. 后端仅向注册的 HTTPS 端点交换，拒绝跨域重定向。验证返回类型、授权范围与账户绑定。取消和提交使用同一状态锁，取消先到则不写库，提交先到则返回实际保存结果。交换结果不确定时不重放已消费授权码，提示检查服务端授权后重试。
5. Repository 短事务提交供应商和密文，提交成功才返回 ID。释放监听、清空临时秘密。目录请求独立执行，刷新与目录失败都不能新建重复记录。

状态依次为准备、等待、交换、保存、已保存。失败、取消、过期均为独立终态。任务所有者负责浏览器启动失败、Channel 断开、窗口销毁、退出和超时清理。回调期限依据服务授权有效期及宿主任务策略，实施前登记并显示截止时间。使用有界连接、请求头大小与读取超时，按现有宿主资源预算控制并发，禁止轮询常驻端口或无限缓存。终态记录按任务保留策略回收。

### 5.1 OpenRouter 实例

- 使用官方支持的 localhost 动态端口，检查解析仅为回环，确保浏览器选择的 IPv4/IPv6 可达。回调形如 `http://localhost:{port}/callback`。向 `https://openrouter.ai/auth` 传 URL 编码后的 callback_url、state、code_challenge、code_challenge_method=S256。
- 回调后 POST `https://openrouter.ai/api/v1/auth/keys`，JSON 传 code、code_verifier、code_challenge_method。校验返回的 key，按 OAuth 来源保存，禁止通过复制 Key 命令导出。不要套用标准 access_token 解析或擅自指定额度、到期时间。
- 用 Bearer 请求 `https://openrouter.ai/api/v1/models/user`，保留完整模型 ID。用户选择兼容模型后，经 `/api/v1/chat/completions` 测试 SSE。目录失败不得静默改读全站目录。Key 被撤销时引导重新授权。

## 6. 保存、刷新与请求安全

[0008 迁移](../src-tauri/migrations/0008_anthropic_messages_protocol.sql) 中 protected_api_key 为非空列。建议追加迁移，将其重命名为 protected_credential，保留既有 BLOB，新增 auth_method（旧行默认 apiKey）、service_id、credential_version、credential_revision、连接状态及可空过期时间。旧版按原字符串解密，OAuth 新版密文含类型、服务、供应商 ID、账号标识、凭据及可选刷新资料。用 DataProtector 在 Windows 当前用户范围保护。解除时以受保护的无凭据状态记录替换密文，禁止空 Key 占位。明文不进 SQLite、WebView、日志、命令行、环境变量或聊天记录。

- 迁移前验证现有外键、索引与回滚备份。读写检查方式和密文类型一致，未知版本报错。创建预分配 ID，保存冲突整笔回滚。回滚旧客户端需使用迁移前一致备份，禁止把新版密文解释为 Key。检查旧行编辑、删除级联、模型默认项和重启解密。
- 凭据解析按 providerId、用途和协议选择授权头，固定目标 origin 与路径。模型、扩展参数和重定向均不能改写凭据目标。对 service.rs 的请求与错误正文日志逐出口脱敏，交换接口禁止记录查询串、请求体、响应体和头。
- 有 refresh_token 的服务按有效期按需刷新。同一供应商并发只刷新一次，网络操作放事务外，写回按 revision 比较，防止解除或换号后旧结果覆盖。轮换时原子替换，未返回新值时按服务约定处理。invalid_grant 标记需要重授权，临时故障保留绑定。刷新成功但落盘失败要提示可能需重新登录。
- 401 仅在能安全重放的目录读取上刷新后重试一次以防循环。403 区分权限和策略，429 尊重 Retry-After。已发起生成、已收到流或可能计费的请求不自动重放。禁止自动换账号、换模型或回退 API Key。
- Agent 当前通过私有管道给主模型和子模型传 apiKey。建议 OAuth 由 Rust 为每轮每个已选模型签发不透明引用，Node 的自定义 fetch 在每次请求前通过私有管道取当前可用访问凭据。宿主校验运行、模型、用途及授权版本，Node 传输层仅向已批准目标注入，禁用重定向，SDK 不自动读取环境凭据。刷新令牌始终留在 Rust。OpenRouter 返回长期 Key，优先由 Rust 代发并通过有界管道转发 SSE，Node 只持引用。需验证 SDK 构造、取消、流背压、错误映射与工具调用，不能仅替换配置字段。若统一采用宿主代发，可省去访问凭据下发。

## 7. 目录和失败恢复

原 parse_model_list 接受 data、models 或顶层数组，按 ID 去重。现有响应预算 2 MiB、最多收录 2,000 项、ID 超过 256 字节或含控制符会被跳过。OAuth 不得把这些边界当作服务商的完整目录。优先服务端分页，超大单响应按流增量解析并有界分批交付，游标循环或无继续途径时显式标记部分结果、遗漏原因和重试方式。保留已有 API Key 行为并单独回归边界。

| 可观察结果 | 界面处理 |
| --- | --- |
| 用户过滤目录 / 注册表候选 / 模型测试成功 | 分别标记来源和验证时间，目录能见不保证余额、地域、工具或具体请求可用 |
| 空目录、部分失败、权限不足 | 分别说明，保留已加入模型和默认项，不自动清理或切换 |
| ai.oauth_browser_failed / ai.oauth_callback_bind_failed | 回收监听，提示检查浏览器或端口并重新发起 |
| ai.oauth_denied / ai.oauth_expired / ai.oauth_exchange_failed | 明确拒绝、过期或交换失败，重新生成会话。用户主动取消不报严重错误 |
| ai.oauth_save_failed / ai.oauth_reauth_required | 保存失败无半条记录；若已签发远端凭据，提示检查撤销。失效时定位现有供应商重新授权 |

错误码为拟议名称，均需携带 requestId、可重试性和脱敏说明。生成期间失败沿用全局 Toast，不在输入区重复显示。

## 8. Agent 技术依据和验收

- [技术参考「桌面接入位置」、§1、§3](ts-agent/typescript版本DeepAgent与Langchain框架开发技术参考文档.md) 要求宿主管理凭据、每轮确定模型和协议，外置网关需要独立所有者。保留 createModel 和协议选择，新增授权解析与传输适配。当前锁定 deepagents 1.17.0、@langchain/openai 1.6.3，本地 openai 7.59.0 声明支持自定义 fetch。尚未验证通过管道代理 SDK 流式响应。
- [生产实践 §1–2、§4–5](ts-agent/typescript版本DeepAgent框架开发常见生产实践.md) 的 Agent Auth 示例面向已验证用户的服务端工具。桌面无该服务端前提，采用按用途取凭据、任务恢复与隐私隔离原则，授权不进入 Agent 图、工具和 checkpoint。
- [配置与对话偏好「每次运行的配置」「协作模型选择器」](ts-agent/智能体配置与对话偏好.md) 与[业务限制 §一、二](ts-agent/业务限制与配置语义审查.md) 要求核对实际请求。主、子模型分别按各自供应商解析，保留未设置、0、false、extra_body 和协议必填语义。
- [后端规范 §16.1–16.2](03-backend-standards.md) 与[历史记录](measurements/2026-12-15/index.html) 用于约束入口。打开设置只读本地状态，不在启动时刷新、监听或拉目录。专项性能检测仅按明确要求执行。

| 实施顺序 | 交付及可观察验收 |
| --- | --- |
| 1. 契约与存储 | 隔离数据库覆盖旧数据升级、失败回滚、重启、解密失败、并发替换和解除。旧 Key 可正常编辑复制，OAuth 直接调用 reveal 也被拒绝 |
| 2. 授权管理 | 本地模拟授权服务验证成功、拒绝、伪造 state、重复参数、错路径、双窗口交叉回调、过期、关窗、端口冲突、取消与提交竞态。每次最多保存一条，终态确认端口和任务释放 |
| 3. 创建与目录 | 验证两 Tab、键盘、主题和所有交互状态。一次回调一次保存一次自动拉取。两入口验证空目录、重复 ID、跨页、超过 2,000 项、响应边界、失败重试和重启后读取 |
| 4. 实际请求 | 隔离 HTTP/SSE 服务断言目标、头、模型 ID、参数省略与显式值。覆盖测试、聊天、标题、预测、主子模型、长任务续期、重试、取消、定时运行和不支持的模型类别。并发刷新仅一次，跨域零泄露，流中断不重复计费请求 |
| 5. Windows 验收 | 经授权使用隔离账号在默认浏览器完成登录、回调、保存、选择模型、测试、重启、撤销与重授权。检查日志、数据库明文、残留监听和进程。每个服务分别记录实测结果，再开放该入口 |

以上为原始验收清单。首期隔离测试见[授权测试](../src-tauri/src/modules/ai/provider_oauth_tests.rs)。真实服务授权、Windows 默认浏览器回跳和生产调用不在隔离测试覆盖范围内。
