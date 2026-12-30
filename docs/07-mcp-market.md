# MCP 市场、安装与插件管理

## 范围与来源

入口为「设置 → AI → MCP 市场」，路由 `/settings/ai/mcp-market`。进入页面后立即按页获取，支持关键词搜索、实际分类筛选和按 identifier 查看详情；页面不再提供“重试认证”“获取服务”或“获取全部”按钮。市场用于服务发现；详情页通过有界、只读的 IPC 契约预览市场返回的 versions、tools、prompts、resources 及 Schema，但这些发现数据不用于执行工具。详情中的“安装服务”会进入安全安装向导；已安装服务显示“管理插件”并跳转到「设置 → AI → 插件」(`/settings/ai/plugins`)。

MCP 市场依赖 Windows Tauri/Rust 后端。单独打开前端预览时，页面会立即提示通过桌面上的 `DeveloperToolbox-Dev.cmd` 启动完整应用，不会把缺少 IPC 后端显示成持续加载。

2026-09-08 核对的市场入口和官方客户端实现：

- 市场入口：<https://lobehub.com/zh/mcp>
- 市场 API：<https://market.lobehub.com>
- 用于核对协议的官方 CLI 版本：`@lobehub/market-cli@0.0.41`。

桌面端不再为每次操作启动 Node、pnpm 或市场 CLI。Rust 使用一个应用级 `reqwest::Client` 直接调用与官方 SDK 相同的注册、OAuth M2M 和市场查询协议；连接池、TLS 会话、加密凭据和有效 access token 在页面重新进入及后续分页之间复用。查询参数由 URL 编码器生成，不拼接命令或 Shell 字符串。

## 认证与进程边界

Rust 复用 `UserDataProtector`，只在内存中保存当前 Windows 用户 DPAPI 加密后的 M2M 凭据；明文凭据、生成后的 JWT、access token 和收集的响应缓冲在使用结束时清零。凭据和 token 不进入前端、普通配置、数据库或日志。应用进程首次访问时注册设备并获取 token；同一进程内后续请求直接复用，临近过期才刷新。

查询收到 401 时清除旧 token，单航班重新获取一次并重试；再次失败返回稳定的 `mcp_market.auth_required`，不会作为空列表成功。其他常见错误映射为 `forbidden`、`not_found`、`rate_limited`、`unavailable`、`timeout`、`response_too_large`、`invalid_response` 等稳定错误码；IPC 继续包含 requestId 和脱敏消息。HTTP 客户端禁用重定向，限制连接/请求超时和最大响应体，取消时直接终止对应异步请求。

后端只允许主窗口调用相关命令，并通过已有 main WebView capability 授权。市场访问不创建额外进程、线程池或无界队列；原有终端/Agent 的进程 Job 行为不受影响。

### 分类计数与限流

打开筛选后，界面使用列表返回的原始分类和总数请求分类计数。Rust 先读取进程内结果或版本化磁盘快照。缺少快照时，由同一个任务按分类读取每页一项的总数。同批中途失败或取消时，已完成的分类留在进程内供重试，整批完成后才发布并保存快照。磁盘读写失败记录具体阶段，完整统计仍可在当前进程使用。

HTTP 429 直接返回限流错误。查询、详情和认证共享当前客户端的冷却时间，优先使用服务端 Retry-After，缺少有效响应头时沿用原先两次退避的合计时长。分类统计错误显示在筛选面板中，列表继续使用已有结果。日志记录请求关联 ID、统计进度和错误码，省略分类文本、查询关键字和凭据。

实现依据见《Deep Agents 与 LangChain 技术参考》第 6 节和《Deep Agents 常见生产实践》第 4、5 节。市场读取经 Rust HTTP 客户端和 TaskRegistry 完成，复用现有请求预算和取消链；此入口无需 Agent 图或模型重试中间件。

## 安装与插件管理

「插件」页提供 MCP 的安装、配置、授权、连通性测试、启停和卸载。对话里的 Agent 可以管理同一批记录并按需调用工具。连接测试仅读取能力。市场浏览页使用 LobeHub，可执行安装方案按 Official Registry → 应用兼容修正 → 经过净化的 LobeHub `deploymentOptions` 顺序解析。只有能转换为内部结构化 `InstallPlan` 的固定版本、固定哈希或固定 digest 方案才能执行，原始 Shell 字符串和 `latest` 不会进入进程启动路径。

首版支持以下方案：

- 远程 Streamable HTTP，作为首选；旧版两端点 SSE 仅作为显式兼容方案。
- Windows Node 类型 MCPB，以及固定版本 npm 包；MCPB 会校验包内 `manifest.json`、Windows 兼容声明、`mcp_config`/`win32` 覆盖和 `user_config` 引用，下载后不得新增安装向导未展示的必填字段。安装前最多检测 PATH 中 64 个目录和一组本机 Node.js/npm（Node.js ≥22、npm ≥10，各探测最多 5 秒）；可用时以绝对路径调用该 npm CLI 自动安装。没有可用环境时，自动下载并校验隔离的 Node 24.20.0，使用其自带 npm。安装固定包版本到应用数据目录的独占插件目录，禁用生命周期脚本、审计与用户/全局 npm 配置，启用引擎检查；不执行全局安装、不读写仓库 `node_modules`。
- 已安装 Docker Desktop 时可选择 digest 固定的 OCI/Docker 方案；未检测到 Docker 时不展示该选项。
- 远程服务支持 OAuth 浏览器登录、Bearer/API Key 及清单声明的自定义机密请求头。已保存的密钥和 OAuth 令牌使用 DPAPI 保护。普通详情只含凭据配置状态和允许显示的掩码。OAuth 授权码、令牌和 PKCE 校验值由宿主处理。

自动识别失败时，详情弹窗右侧的安装面板提供“手动配置安装”；没有支持方案时直接展开配置表单。安装期间左侧市场详情、仓库说明和版本信息保持可见并可切换，便于对照文档填写。用户可填写 npm 包名、固定版本、可选的包内启动入口、参数数组和环境变量名称，或 HTTPS Streamable HTTP/SSE 地址与请求头名称；下一步继续复用原安装、加密凭据与连接测试流程，不要求用户手动执行终端命令。npm 启动入口留空时依次读取 `package.json` 的 `bin` 和 `main`；存在多个 `bin` 时优先选择与包名一致的命令，仍无法识别时才要求填写包内相对文件路径。手动配置不依赖市场清单请求成功，不执行 Shell 字符串；参数/URL 中的变量和请求头值均在下一步作为机密字段填写。市场仍作为发现来源保存为 `lobeHub`，`manual/` 标识和安装向导区分手动配置，不修改既有数据库结构。

Firecrawl 的旧仓库 `mendableai/firecrawl-mcp-server` 精确映射到官方 `io.github.firecrawl/firecrawl-mcp-server`，避免仓库组织迁移导致无法匹配固定版本 npm 清单；注册表不可用时，使用发布者 `server.json` 已核对的 `firecrawl-mcp@3.24.0` 兼容清单。npm 下载缓存随本次临时安装目录回收。npm 安装失败按包/版本不存在、引擎不兼容、文件权限或网络错误返回稳定错误码；不把 npm 原始输出或凭据返回界面。

安装向导主区只显示必填字段并自动填入可信默认值，可选项收在“高级配置”；文件和目录参数使用系统选择器。远程“安装”只保存配置并做一次临时连接，npm/MCPB 会先下载并校验再创建独占插件目录。连接成功后自动启用；最终测试失败时保留已经保存的配置或本地文件，但保持停用，便于编辑后重试。一个市场 identifier 首版只允许一个已安装实例。

进入 AI 对话时，宿主跳过已停用或已卸载的服务。某个服务自动连接失败时，只记录诊断信息，不弹出连接失败提示，其他已连接的工具仍可使用。需要排查时，可在设置页手动测试连接。Windows 宿主在后台启动本地 stdio 服务和安装辅助进程，保留通信管道，不打开终端窗口。

启用是持久选择，不等于常驻连接。启用前会创建一次临时连接，完成 MCP 初始化、兼容 ping、`tools/list`、`prompts/list`、`resources/list` 后立即关闭；停用不再发起连接。显式“测试连接”更新测试结果但不擅自改变启用选择；编辑使用候选配置先测试，失败时旧配置和凭据不变。卸载需一次性确认令牌，先取消并有界等待同插件操作，再删除数据库记录、DPAPI 凭据和独占安装目录。

安装方案最多缓存 16 份并在 10 分钟后过期；最多同时执行 2 个安装/测试/授权/卸载生命周期操作。单次连接测试 30 秒，本地安装 10 分钟，OAuth 5 分钟；单进程内存上限 512 MiB，能力快照最多 512 项和 2 MiB，响应、stderr、参数、环境变量及配置字段均有硬上限。远程连接仅接受 HTTPS，禁用代理和重定向，并在连接前后拒绝私网、环回及保留地址；本地子进程清空环境后只注入 Windows 最小环境和清单声明字段，并纳入 Job Object 回收。

### 安装后怎样继续连接

| 场景 | 设置页操作 | 连接成功的依据 |
| --- | --- | --- |
| 本地 Node、MCPB 或容器 | 选择可用的安装方式，按清单填写必填项。手动添加 npm 包时先指定固定版本、环境变量名和启动参数，再填写变量值 | 本地进程通过 stdio 完成初始化并读取能力，不走远程 OAuth |
| 公开远程服务 | 选择 Streamable HTTP 或旧版 SSE，访问方式选自动检测 | 服务在未携带凭据时完成握手 |
| API Key 或自定义请求头 | 按提供商约定选择 X-API-Key、Bearer Token 或自定义请求头，下一步填写值。手动配置的 Authorization 自动补 Bearer，发布者声明原始 Authorization 字段时按说明填写完整值 | 使用实际请求头测试，失败保留插件，打开配置页修正。可选字段在高级配置内 |
| 需要服务商网站 | 安装页点击带域名的“打开服务商说明”，从系统浏览器完成注册或申请密钥，再回到设置填写 | 只在清单有可用的 HTTPS 网站或仓库链接时提供。打开网页本身不算连接成功 |
| 远程服务拒绝访问 | 安装记录先保持停用。支持 OAuth 时点击“登录并授权”，否则检查密钥、请求头及账号权限。没有声明 Authorization 的服务可补填 Bearer Token | 服务拒绝访问并不能证明支持 OAuth。授权发现、注册、回调、令牌交换、MCP 复测分别处理。复测通过后可在配置页点“启用服务” |

若凭据放在 URL 中，请用占位符填写，例如 `https://example.com/mcp?api_key={API_KEY}`。下一步在密钥框中输入真实值。对于 api_key、access_token、client_secret 等常见凭据参数，解析器要求使用占位符，即使清单没有标注 isSecret，相关字段也按密钥处理。带机密变量的地址不作为 OAuth 浏览器登录入口。

OAuth 默认尝试动态注册。提供商仅允许预注册时，需由其提供支持桌面环回地址和动态端口的公开客户端 ID。不要把 client secret、API Key 填进客户端 ID。若浏览器没有打开，在同一轮授权中点“重新打开浏览器”或“复制登录链接”，在本机浏览器完成同意。保持窗口打开，链接只供本人本次使用。取消、超时或关闭后需要重新发起。仅支持托管回调、固定地址、保密客户端或不支持 PKCE S256 的供应商可能需要其他接入方式。

### 2026-12-15 实现和验证依据

- [生产实践](ts-agent/typescript版本DeepAgent框架开发常见生产实践.md) 第 1、2、4 节要求用户同意、凭据隔离、取消及重试有边界。文档的托管 Agent Auth 依赖已部署的回调端。桌面沿用 Rust 的 TaskRegistry、主窗口 IPC、凭据仓库和环回监听，登录会话独占插件操作。前端复用设置页 Select、ElementButton、SecretField、McpConfigFields 和现有主窗口外链命令。
- [框架技术参考](ts-agent/typescript版本DeepAgent与Langchain框架开发技术参考文档.md) 第 4、6 节及[智能体异常处理](ts-agent/智能体异常处理.md) 第 2、7 节要求区分调用失败、连接失败和需要人介入。之前仅凭安装前的推荐标记决定是否自动授权，手动安装拿到 401 后没有继续入口，首次空连接也可结束回调。现在以保存后的实际测试结果引导配置，授权操作不重复安装。模型侧只收操作结果，不接收登录链接。
- 对照 [MCP 授权规范](https://modelcontextprotocol.io/specification/2025-11-25/basic/authorization) 与 [RFC 8252 第 7.3 节](https://datatracker.ietf.org/doc/html/rfc8252#section-7.3)，使用锁定的 rmcp 3.2.0 的 with_challenge、with_preregistered_client、handle_callback_url 和 PKCE。Streamable HTTP 保留本次测试的 Bearer challenge，用于资源元数据发现。SDK 的默认 HTTP 适配器会为部分请求单独建客户端，因此使用 new_with_oauth_http_client 让发现、注册、换令牌和刷新统一走禁用重定向和代理、校验目标、限制响应体的客户端。
- Rust 只监听 127.0.0.1 临时端口，校验请求路径、Host、唯一 state 和结果参数。无关连接、错误 state、预连接断开不消耗授权机会。设置页通过一次性 Channel 接收登录链接与打开结果。新凭据复测通过后与能力快照一起写入。手填新 Authorization 时先在候选配置里移除旧 OAuth，避免旧令牌覆盖新值。安装限制与功能入口不变，见[后端规范](03-backend-standards.md)第 16.1、16.2 节。

[逐项隔离测试结果](measurements/mcp-install-2026-12-15.csv)对应[注册表样本](../test/fixtures/mcp-registry-remotes.jsonl)和[自动化矩阵](../src-tauri/src/modules/mcp_plugins/install_matrix.rs)。从 [Official Registry](https://registry.modelcontextprotocol.io/v0.1/servers?limit=100&version=latest) 连续五页的 500 条记录中选取 120 个不同主机、不同服务名的 active 条目。优先覆盖 SSE 和请求头，保留名称、版本、单个 HTTPS 远程选项和相关请求头定义，不含账户数据。每个样本通过注册表和直接手动配置各安装一次，使用临时 SQLite、测试凭据保护器和本机 TLS 对端。验证初始化、ping、工具列表、启停状态、重复识别及卸载。27 个无声明请求头的 HTTP 样本由测试端注入 401，覆盖授权凭据拒绝、通过、手填错误令牌回滚及重新启用。另用模拟身份服务和真实环回端口验证登录。这些结果只证明客户端在隔离环境下的行为，不能推断各供应商线上可用性、特定账号权限或其实际授权方式。

#### 复验范围

- [手动安装界面验证脚本](../scripts/verify-mcp-manual-install.mjs)使用构建后的前端和隔离的 Chromium。所有请求由本机测试拦截，Tauri 接口由测试替身响应。120 个样本逐一选传输、填地址、选访问方式、验证密钥字段和最终请求。最后一项模拟浏览器未打开、重新打开、取消、重试、授权成功、启用。另在独立界面测试中检查复制登录链接、缺少必填值、禁用状态、键盘焦点、悬停、按下、选中与跟随系统切换明暗主题。
- Rust 的 `registry_and_manual_install_matrix` 逐一执行安装，每个样本在单个环境下产生两次独立安装。临时 TLS 服务端只实现测试所需的 MCP 协议行为，响应中包含各自的服务名。测试校验服务身份和工具数量。仅测试构建使用任务局部的注册表响应和 TLS 对端，正式构建没有任何环回网络例外。
- Windows 的 `offline_windows_manual_stdio_install` 使用临时目录内的离线测试包与真实 Node 运行时。缺少必填字段时检查数据库无新增记录。填写后执行安装、禁止生命周期脚本、注入指定环境变量、握手、读取工具、卸载，再检查数据库和独占目录。额外三个 Windows 用例检查服务选择、连接重用、停用、页面重开与进程清理。
- 账号授权由隔离身份服务模拟。测试使用真实 TCP 环回端口，验证自动注册、预注册、PKCE、错误 state 后再收到正确回调、提前断开、拒绝、取消、端口回收和凭据切换。没有请求第三方生产服务、真实用户密钥或外部 AI，也没有在用户的默认浏览器里完成真实账号登录。

## 在 Agent 对话中管理 MCP

在普通 Agent 对话中输入“找一个日历 MCP”“安装注册表里的某个完整名称”，或提供发布者的公开 `server.json`、固定版本 npm 包、公共 HTTPS MCP 端点。也可以在「设置 → AI → 插件 → 添加 MCP 服务」输入上述来源。已经通过市场安装的插件仍然出现在同一列表。

- **搜索和选择。** `manage_mcp` 的 `search` 查询 Official Registry 或 LobeHub，每次最多返回 12 个候选。模糊结果展示可区分的名称和描述，有歧义时向用户核对。官方完整名称按 URL 路径段编码后精确读取最新有效清单。发布者清单单独记录为直接配置。它无法凭借声明一个官方名称获得官方兼容修正或 OAuth 标记。
- **安装和配置。** `prepare` 生成十分钟有效的安装方案。`install` 使用本任务的方案和选项，向聊天返回实际启用与测试状态。已验证的同一官方名称可识别从市场安装的旧实例。Agent 可在插件离线时通过 `inspect` 查看字段、普通配置值、凭据填写状态及最近一次测试错误；`configure` 测试成功后写回普通配置，`test` 可独立复测。需要密钥或目录时使用插件页的凭据表单或系统选择器。远程服务声明 OAuth 或返回认证错误时，Agent 可用 `authorize` 启动宿主的 OAuth 发现与登录流程，由用户在提供商页面完成登录。
- **连接失败的恢复。** 允许管理 MCP 的 Agent 收到本轮无法连接的插件 ID 和错误码，同时可调用其他已连接服务。codebase-memory-mcp 的固定版本 npm 包首次运行会向标准输出写下载进度。安装和旧记录复测时，Rust 先在受限 Job 中运行包入口的 `--version`，由包完成 Windows 二进制下载和校验，再用独立 stdio 连接执行握手。索引项目由工具调用时指定。
- **执行环境。** 本地 npm 固定版本并使用独占依赖目录，Node 进程以当前用户权限运行。要求容器隔离时，须选择清单中固定 digest 的 Docker 选项。缺少匹配选项或 Docker 时，向用户说明条件。远程 HTTPS、旧 SSE、Windows MCPB 继续使用宿主现有的传输与校验。
- **连接和调用。** `list`、`inspect`、`test` 和 `setEnabled` 操作设置页使用的记录。已选 MCP 使用对话页持有的连接。本轮新安装的服务可以立即 `connect`。对其他已启用服务，宿主展示一次本轮连接选择，只有实际点击“仅本次允许”才能使用。管理连接一次保留一个服务。连接其他服务或执行配置、测试、启停和授权会关闭当前管理连接，切回时再次 `connect`。小清单直接返回工具别名和参数定义。清单超过 4096 字节时返回完整别名列表，使用 `describe` 按别名读取当前连接的单个定义，再用相同别名和符合定义的参数执行 `call`。单个定义仍过长时可按回执用 `read_evidence` 分页读取。轮次结束或取消时，宿主关闭本轮专用会话。安全审查、只读项目和只读子 Agent 均维持其工具范围。

发布者仓库中的 `server.json` 可能是发布前模板。缺少版本时，先在官方注册表按完整名称查找，核对发布者和包名，再选择固定版本。市场和插件操作共用标准 UUID 请求标识，满足 LobeHub 市场入口的校验。

[十个免凭证服务的同轮安装与调用验收](measurements/mcp-same-turn-2026-12-03.md)

### 框架边界和验收依据

[核心功能设计](ts-agent/本地编程智能体的首期核心功能设计.md) 第 2、3、8 项要求先发现候选、按实际能力调用工具，并复用稳定接口。[框架技术参考](ts-agent/typescript版本DeepAgent与Langchain框架开发技术参考文档.md) 第 4、11 节和[生产实践](ts-agent/typescript版本DeepAgent框架开发常见生产实践.md) 第 1–4 节分别适用于工具注册、交互授权、凭据归属、进程隔离和回执恢复。实现复用锁定的 LangChain 1.6.4 `tool`、Deep Agents 1.17.0 工具循环、现有有界私有 RPC 和 Rust 操作日志。Rust 持有发布源解析器、安装计划、DPAPI、任务注册表与 rmcp 连接，Node 只接收工具结果。这里沿用 Rust 客户端以复用手动管理和连接所有者。

验收覆盖空选择下发起管理、手动与 Agent 的安装请求兼容、跨任务计划拒绝、机密与目录字段边界、已有服务显式授权、本地工具调用、手动列表读回和进程终态。用隔离数据库和协议 fixture 验证。迁移 `0039_mcp_direct_source.sql` 放宽安装来源枚举并保留原记录、约束、索引及数量上限。

2026-11-27 在 Windows 隔离副本运行 MCP 宿主测试，58 项通过，8 项按原有标记跳过。新增用例实际启动本地 Node MCP，完成握手、工具调用和进程退出检查。本地模拟模型的 Agent 往返测试 1 项通过，设置页 Vitest 24 项通过，TypeScript 检查和前端生产构建通过。无头 Edge 在浅色、深色和跟随系统三种模式下验证安装入口、来源选择、注册表表单、提交等待时的禁用状态、键盘焦点和弹窗关闭。迁移单独在含三种旧来源的 SQLite 副本中验证，记录和凭据字节均保留。本轮未使用生产数据库、真实模型或第三方账号，未实测在线下载安装和 Docker 运行。

2026-11-28，Windows 隔离数据库中验证了 Agent 离线读取普通配置、测试后写回、重新启用，以及一个选择失败时调用另一服务并读回新值。MCP 模块测试 59 项通过、8 项默认跳过，另行执行的页面连接与本地模拟模型往返共 3 项通过。Agent 运行时管理测试 3 项通过。Windows 宿主经 stdio 调用使用 WSL 私有缓存的真实 codebase-memory-mcp 0.12.1，在隔离项目建立 5 个节点、4 条边，并用 `search_graph` 查回目标函数。Windows 原生 npm 包完成下载、校验和版本探测；其 D 盘测试缓存因上级目录 ACL 被服务拒绝，原生索引及第三方 OAuth 账号登录未验证。

## 查询和资源预算

- `category`、`q` 可选，每项最多 256 UTF-8 字节；分类按市场原始标识传递，“全部”完全省略 category。
- `page >= 1`，`page-size` 为 1–40。Windows 原生请求实测服务端对 50、51、100 均返回 `maximum: 40` 校验错误；页面与 Rust 使用同一上限。普通分页按响应的 `currentPage`、`totalPages`、`totalCount` 驱动；包括每页 1 项时的大页数。响应的页码、每页数量、总页数、分类匹配及必要字段均在 Rust 校验。
- 市场当前返回 `categories: string[]`，没有独立中文显示名，因此分类文字与标识使用同一原值，保持大小写、空格和连字符；不硬编码 65 个分类，也不合并相似名字。分类响应最多接受 512 项。
- 保留 identifier、name、description、category、connectionType、ratingAverage、installCount。缺失评分/安装量不伪造为零；连接类型保留市场原值，如 local、hybrid。
- 单个详情最多接纳 512 个 Skill、512 个提示词和 512 个资源；名称、说明、URI、MIME 类型均有长度上限，名称和 URI 在各自列表内必须唯一。单份输入/输出 Schema 序列化后最多 1 MiB、嵌套深度最多 32；市场声明的能力数量与实际详情数组不一致时拒绝响应。
- 版本历史最多接纳 512 项，版本号必须唯一，并且非空历史必须且只能标记一个与详情当前版本一致的最新版本；未知版本元数据不进入 IPC。详情页以版本、验证状态、发布时间三列表格展示，最新项使用语义标记。
- 最多接纳 4 个市场操作，普通 HTTP 查询可以并发；重复 ownerId 拒绝。注册和 token 刷新使用单航班锁，最多排队 30 秒；DPAPI 操作复用全应用已有 4 个阻塞槽位。
- 应用级客户端每个主机最多保留 2 个空闲连接，空闲连接保留 90 秒，TCP keepalive 为 30 秒；连接超时 5 秒，单个 HTTP 请求超时 15 秒，响应体最多 16 MiB（认证响应最多 1 MiB）。
- 首屏分类和服务列表复用同一次市场响应。页面保留 5 分钟新鲜缓存、10 分钟闲置缓存（仍限制 8 项闲置数据），并在当前页成功后预取下一页；切换筛选时取消不再使用的预取，翻页已激活的请求继续复用。缓存数据后台刷新时保持可见，不重复展示整块加载提示。公网请求自身受 DNS、TLS、服务端和链路影响，不能硬性保证 0.5 秒。
- 临时失败最多尝试 3 次查询，退避 500 ms、1000 ms；401 只刷新一次 token。普通列表和详情网络任务总计最多 20 秒，超时取消请求并返回明确错误。
- 保留的兼容全量命令固定每页 40 项，按响应逐页串行读取，以 identifier 保留首次结果；最多 200000 项、10000 页、128 MiB 序列化条目数据，整个操作限时 30 分钟。响应总量/总页数中途变化、失败、取消或超限时丢弃未完成集合，不作为成功结果交付。当前页面没有调用该命令。
- 页面不再暴露全量获取入口；保留的后端兼容命令仍受上述 200000 项、10000 页和 128 MiB 上限约束。普通分页与详情最多保留 8 项已完成的闲置查询缓存，进行中的请求受后端 4 项并发预算约束；服务卡片列表使用 TanStack Virtual。
- 每个操作登记 TaskRegistry，结束移除。每个全量操作最多一个截止定时器，结束即取消；取消早于查询到达时使用最多 64 项、120 秒的取消记录拒绝迟到请求。取消接口最多等待 5 秒，未确认操作完成不返回取消成功。
- 页面离开会取消所有当前页及预取请求；用户取消后普通查询暂停，切换分类、搜索或页码即可重新读取。应用退出先拒绝新请求并取消全部市场任务，然后纳入既有全局退出等待。

这些是保护性预算，不是实机性能结论。Windows 线程/句柄峰值、实际提交内存、关闭延迟与回收情况尚未完成实机基线测量。

## 组件复用

沿用模型池的标题、左右分栏、筛选面板和结果区样式。按钮、卡片、分页复用项目 Element 组件；分类和详情内的“文档 / JSON”切换使用现有 Radix ToggleGroup，详情卡片使用 Radix Collapsible，版本历史复用已有 shadcn Table，滚动区使用 Radix ScrollArea，弹窗使用 Radix Dialog 与统一底部操作区，Markdown 复用已有预览组件，图标来自 Lucide。详情主体固定为“概览 / 服务器特性 / 版本信息”三个标签；服务器特性按 Skill、提示词、资源从上到下展示，并为无数据列表提供统一空状态。

已检索 Element React、shadcn/ui、Kibo UI、Chánh Đại Components 和 AI SDK Elements。Element React 1.4.34 的 Input 仍使用 string refs，不兼容当前 React 19；文本搜索和每页数量使用项目已安装的 Ant Design Input/InputNumber，没有自制输入、分页、卡片或弹窗基础控件，也未新增项目依赖。新增样式限定于 MCP 市场及详情弹窗边界，并映射现有语义令牌。

## 2026-09-08 真实市场验证

原始摘要见 [mcp-market-verification.json](./mcp-market-verification.json)，时间为 15:20:30（Asia/Shanghai）。认证使用官方注册流程，凭据只留在验证进程内存；检查确认未产生明文 credentials.json。随后对官方 SDK 的同一连接连续读取 4 页，耗时分别为 1458、734、385、1499 ms，证明公网原始响应存在明显波动，0.5 秒只能作为预取命中的交互目标，不能作为每次网络请求的硬承诺。

| 检查 | 结果 |
| --- | --- |
| 全部分类，第 1 页，每页 20 | 成功；65 个实际分类，96038 项，4802 页，返回 20 项 |
| 连续第 2 页，每页 20 | 成功；页码为 2，同一总量；返回 20 项，与第 1 页 identifier 交集为 0 |
| 指定实际分类 developer | 成功；47444 项，2373 页，返回 20 项且分类均匹配 |
| 关键词 playwright，每页 1 | 成功；500 项，500 页，返回 1 项 |
| microsoft-playwright-mcp 详情 | 未通过；返回 invalid_token，执行官方 auth refresh 后重试仍被拒绝；适配层报告 auth_required |

上述为早期接入记录。21:04 的复测已定位并修复详情认证问题：列表端点要求 M2M bearer token，公开详情端点不要求认证且拒绝该 token；现在详情请求不带 Authorization，不注册设备或刷新列表令牌。详情成功分支已通过真实接口验证；当前只将经过数量、长度、大小、深度和唯一性校验的能力预览映射进 IPC，不传递部署选项或未知市场元数据，也未连接或运行任何市场 MCP 工具。

重复直接请求验证（脚本仅输出脱敏 JSON 摘要，任一检查失败时退出码为 1）：

```bash
node scripts/verify-mcp-market-http.mjs
node scripts/verify-mcp-market-http.mjs --profile
```

2026-09-08 20:55:55（Asia/Shanghai）直接 HTTP 复测：注册 585 ms、获取 token 312 ms；随后第 1 页 205 ms、第 2 页 213 ms、分类查询 2017 ms、关键词查询 603 ms。四项列表检查通过，详情仍为 `auth_required`。这些是本机 Node HTTP 协议验证的单次数据，不能替代 Windows Rust 桌面端端到端延迟验收。旧 CLI 桥接文件和旧验证脚本保留，但已不在应用运行路径中。

## 自动检查与环境

### 桌面开发入口与卡住诊断

21:19 的真实桌面日志进一步确认：同一页面在 HTTP 200（约 200–260 ms）返回后约 15 ms 又请求第 1 页，循环重复。根因是前端缓存裁剪把刚创建、尚未附加 observer、状态为 pending/idle 的查询误当作可回收缓存。在已有 8 项缓存时，新查询从 QueryCache 脱离，后端成功结果无法被页面下次渲染读取。对应回归在旧实现下返回 `undefined` 并失败；修复后只回收没有 observer 且已完成、未执行中的查询，并避开 added 事件裁剪。6 项前端请求/缓存测试全部通过，其中包括此复现、8 项容量上限、预取保护和 WebView 离线状态。

### 与 Windows 桌面一致的接口检测

使用同一 Windows 用户、Windows 原生 Rust、生产 `McpMarketService`、`reqwest::Client`、DPAPI 和 Rust DTO；不使用 Node/WSL 网络栈或 Mock HTTP。`--no-default-features --features binding-export` 只移除测试进程的 GUI 运行时，市场请求实现不变。直接测量的是 Command 调用的服务边界，不包含 WebView IPC 往返、React 渲染和前端缓存命中的耗时；真实桌面日志另外验证前端请求行为。

Windows CMD 复测入口（无需安装依赖或重启现有桌面进程）：

```cmd
call "\\wsl.localhost\Ubuntu-22.04\home\xuailin\projects\tools_dektop\scripts\windows\verify-mcp-market.cmd"
```

覆盖首次进入及注册/取令牌、分页与下一页预取、实际大小分类和带空格分类、完整名称/英文/中文/带空格关键词、分类加关键词、页面允许的每页数量、3 个服务详情及重复详情、取消旧预取后的搜索。全部请求参数和耗时输出为 `MCP_MATRIX_REPORT`，网络阶段输出为 `mcp_market::performance`；不遍历近十万个服务，不执行安装或 `tools/list`。

首轮 Windows 报告见 [mcp-market-windows-before.json](./mcp-market-windows-before.json)：2026-09-08 21:21:35–21:21:52，40 项中 39 通过、1 失败。含认证首屏 1654 ms，分类 190–262 ms，首次名称/关键词搜索 258–1083 ms，重复搜索 255–266 ms，详情 204–645 ms。失败项为关键词查询 `pageSize=100` 返回 HTTP 400，单列保留，不把编译成功或其他请求成功当作该项通过。

修正每页上限后，以每页 20 条复测 42 项全部通过，记录见 [mcp-market-windows-after.json](./mcp-market-windows-after.json)。随后按实际窗口使用的每页 21 条再次执行相同矩阵，42 项全部通过，记录见 [mcp-market-windows-current.json](./mcp-market-windows-current.json)，同时保留各个 HTTP 请求的响应头/总耗时、状态和错误码。

| Windows 每页 21 条场景 | 本轮首次 | 重复请求 |
| --- | ---: | ---: |
| 首屏（首次含注册及取令牌） | 1898 ms | 261 ms |
| developer 分类 | 254 ms | 258 ms |
| accessibility 分类 | 579 ms | 245 ms |
| Health & Wellness 分类 | 488 ms | 249 ms |
| microsoft-playwright-mcp | 664 ms | 243 ms |
| Playwright MCP | 701 ms | 222 ms |
| playwright | 269 ms | 250 ms |
| github | 531 ms | 261 ms |
| 数据库 | 583 ms | 215 ms |
| google maps | 566 ms | 219 ms |
| developer + github | 517 ms | 233 ms |
| Playwright 详情 | 259 ms | 266 ms |
| Context7 详情 | 242 ms | 254 ms |
| Desktop Commander 详情 | 284 ms | 264 ms |
| 令牌到期后查询（首次含刷新） | 526 ms | 244 ms |

每页 1/40 条分别为 206/229 ms；关键词下一页预取为 241–671 ms。注册 1174 ms、首个 token 467 ms、到期刷新 token 312 ms；这些认证阶段已包含在对应服务总耗时中，不能重复相加。该矩阵的“首次”仅表示测试进程本轮首次访问该参数，不能保证市场服务端缓存为空。

实际桌面观测见 [mcp-market-desktop-observations.json](./mcp-market-desktop-observations.json)：21:24–21:27 记录 28 项已结束请求，其中 24 项成功、4 项因切换操作取消。每页 21 条的关键词首屏为 1005 ms，下一页为 865 ms；深页 `page=4806&pageSize=20` 为 3285 ms。页面修复后，用户确认搜索能显示结果。该记录来自真实 WebView 发起的 Command，但仅测到 Rust 服务结束，不包含 React 绘制完成时间，也不记录用户关键词/分类正文。

按不同页面设置复测（Windows CMD）：

```cmd
set "MCP_MARKET_MATRIX_PAGE_SIZE=21"
call "\\wsl.localhost\Ubuntu-22.04\home\xuailin\projects\tools_dektop\scripts\windows\verify-mcp-market.cmd"
```

未设置该变量时使用页面默认值 20。测试覆盖用户可见功能接口及代表性参数，不意味着对所有分类、所有页码或近十万个服务详情做穷举；已取消 UI 入口的全量抓取不在线执行。前端已测类型检查、6 项请求/缓存测试和构建，Rust 市场 18 项普通测试通过、网络测试默认忽略；日志 3 项测试及 Windows 严格库 Clippy 通过。默认 desktop 特性的 Windows lib-test 首次因 GUI 入口依赖（0xc0000139）未能启动，后续服务测试使用 binding-export 运行时完成，未改变生产 HTTP/DPAPI 实现。

`C:\Users\Administrator\Desktop\DeveloperToolbox-Dev.cmd` 调用仓库内的 `scripts/windows/tauri-dev.cmd`，使用 `tauri dev --no-watch`。页面可热更新，但 Rust 后端不会随源码修改自动更新。后端修改后，需要正常退出应用、停止原开发终端，再重新运行桌面脚本。2026-09-08 21:15 排查时，仍运行的是 20:59:38 启动的 Windows 后端，未包含 21:04 的详情认证修复。

市场 Query 使用 `networkMode: always`，本地 IPC 不依赖 WebView 的联网判定。网络请求有 20 秒交互截止时间；`mcp_market::performance` 日志记录搜索进入/完成、HTTP 阶段开始/响应头/完成及稳定错误码，不记录关键词、URL、凭据或响应正文。日志进入既有有界轮转文件 `%APPDATA%\com.toolsdesktop.app\logs\web-search-performance.log`，也输出至开发终端。

显式运行 Rust 服务真实接口测试（普通测试默认跳过网络访问）：

```bash
cargo test --manifest-path src-tauri/Cargo.toml live_market_search_through_rust_service --lib -- --ignored --nocapture
```

该测试使用生产 HTTP 客户端、认证缓存和 DTO 校验；Windows 使用实际 DPAPI，非 Windows 才替换凭据保护器。本机 Linux 实测首屏（含认证）2488 ms、playwright 289 ms、github 562 ms、数据库 541 ms。此结果不能替代用户 Windows 窗口的表现。阻塞响应回归测试确认 20 秒返回 `mcp_market.request_timeout` 并释放请求所有权；前端离线回归确认 IPC 不被暂停。

2026-09-08 21:04:55 追加复测：9 项检查全部通过（4 项列表、4 项分类分页对比、1 项详情）。developer 分类约 47486 项，但 `pageSize=20` 仅返回 20 项、25454 字节。第 2 页每页 1 项首次耗时 775 ms，其中等待响应头 771 ms；每页 20 项首次 461 ms，其中响应头 448 ms；重复读取分别为 184 和 200 ms。详情 245 ms。证据表明等待主要发生在远端响应阶段，而非全量下载或本地渲染；具体是否由数据库总数统计、缓存或链路导致，客户端无法单独判定。测试与 Windows Clippy 重新通过，Windows 实机端到端耗时仍待验证。

本次前端使用现有 WSL Node v24.18.0、pnpm 11.14.0 和 `/root/.local/share/pnpm/store/v11`；未交替使用 Windows node_modules，未重新安装项目依赖。前端构建仅为 WSL 验证产物。Windows Rust 目标为 `x86_64-pc-windows-gnu`，交叉编译不替代 Windows CMD 桌面构建或实机视觉/资源验收。

```bash
pnpm test
pnpm exec vitest run src/features/ai-settings/mcp-market-query.test.ts
pnpm typecheck
pnpm build
cargo fmt --manifest-path src-tauri/Cargo.toml --all -- --check
cargo test --manifest-path src-tauri/Cargo.toml --no-default-features --features binding-export mcp_market --lib
cargo check --manifest-path src-tauri/Cargo.toml --target x86_64-pc-windows-gnu --lib
cargo clippy --manifest-path src-tauri/Cargo.toml --target x86_64-pc-windows-gnu --lib -- -D warnings
cargo run --manifest-path src-tauri/Cargo.toml --no-default-features --features binding-export --bin export-bindings -- --check
```

- 先前 CLI 接入阶段的前端全量回归：392 通过，0 失败；本次直接 HTTP 修改后，市场取消逻辑 3 项和 TypeScript 检查重新通过。
- Rust 市场测试覆盖 API URL 编码、JWT 签名、注册响应契约、分类/分页边界、全量去重、连接/token 复用、有限重试、持续认证失败、半途失败、取消与迟到请求、容量和退出门禁，以及详情能力导出、计数一致性、唯一性和 Schema 深度边界。
- TypeScript、前端构建、Windows 目标编译及 Windows 目标 Clippy 通过。Vite 有大于 500 kB 的分块提示，不是构建错误。
- 先前接入阶段的 Windows `cargo check --all-targets` 通过；`cargo clippy --all-targets -D warnings` 被未修改的 AI 测试代码中 3 个已有告警阻断（`agent.rs` 1 个、`chat.rs` 2 个）。
- Linux Clippy 曾报告已有 `src-tauri/src/modules/port_processes/service.rs:106` 的 `default_constructed_unit_structs`，未修改无关模块；本任务新增的 Clippy 问题已修复，Windows 目标 `-D warnings` 通过。
- 最新真实市场检查：9 项通过，0 失败，包括公开详情；此前 401 已通过按接口区分认证修复。未完成 Windows 实机启动、主题视觉、内存峰值验证；未运行外部 AI 或 MCP 工具。

未创建分支或提交/推送；当前为 develop，无 Git 远端，无法核对 origin/develop 同步。未启动开发服务器或浏览器，验证子进程均已退出。


## 2026-09-09 安装问题回归记录

本次先将既有 MCP 插件功能提交为 `1b607b5`，再修复安装流程。复现发现图表原安装命令被 pnpm 11 拒绝（`Unknown option: userconfig`）；Firecrawl 市场记录仍使用旧仓库且 npm artifact 缺少版本。固定备用版本依据 [Firecrawl 发布者清单](https://github.com/firecrawl/firecrawl-mcp-server/blob/main/server.json)。

验证环境：Windows 10 19045，检测到本机 Node.js 24.12.0 / npm 11.6.2；Rust 1.97.1 的 Windows CMD 进程使用既有 `DeveloperToolbox/cargo-target`。前端继续使用已有 WSL Node.js 24.18.0 / pnpm 11.14.0 和 `/root/.local/share/pnpm/store/v11`，未混用 Windows `node_modules`。

| 已执行验证 | 结果 |
| --- | --- |
| Windows `cargo test --locked --no-default-features --features binding-export --manifest-path src-tauri/Cargo.toml modules::mcp_plugins --lib -- --include-ignored --nocapture` | 42 通过，0 失败，0 忽略 |
| 上述真实安装矩阵 | 图表 `@antv/mcp-server-chart@0.9.0-beta.1` 自动安装、MCP 握手及 25 项工具列表通过；`firecrawl-mcp@3.24.0` 自动解析和安装通过；Context7 实际方案解析通过 |
| `pnpm test -- src/features/ai-settings/mcp-manual-install.test.ts src/features/ai-settings/mcp-plugins-integration.test.ts` | 该脚本实际运行全部前端测试，83 文件 / 435 项通过 |
| `pnpm exec vitest run src/features/ai-settings/mcp-manual-install.test.ts src/features/ai-settings/mcp-plugins-integration.test.ts` | 定向 2 文件 / 13 项通过 |
| `pnpm typecheck`、Windows `export-bindings.exe --check`、`cargo fmt --manifest-path src-tauri/Cargo.toml --check`、`git diff --check` | 均通过 |
| Windows `cargo clippy --locked --manifest-path src-tauri/Cargo.toml --lib --bins -- -D warnings`（desktop 默认功能） | 通过 |

额外尝试的 binding-export `--lib --tests` Clippy 未通过：AI 模块测试已有 3 条 lint（测试模块位置、克隆构建切片、无效类型转换），且该组合包含需要 desktop 功能的主二进制；未修改这些无关模块。Windows MCPB 单测中的路径分隔符断言改为使用平台 Path 拼接，行为断言在 Windows 通过。

真实包测试使用独立临时应用目录，成功后显式卸载并关闭临时目录，检查未遗留测试 Node 或 Rust 测试进程；未启动桌面服务或接管既有共享服务。Firecrawl 的真实 API Key 认证、实际爬取、无本机 npm 时首次下载运行时，以及 Light/Dark/System 的人工界面复核未执行；没有调用 Firecrawl 工具或外部 AI，也没有改写实际应用数据库。
