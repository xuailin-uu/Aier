# AI 模型供应商与 `extra_body` 配置

## 1. 调用边界

- 模型池记录是 AI 调用的唯一解析入口。调用方可指定模型池记录 ID；未指定时按使用场景选择默认模型，没有默认项则回退到排序首项。
- 供应商表单以 Rust 的 `AiApiFormat` 为准，支持 `chatCompletions`、`responses`、`anthropicMessages` 和 `gemini`。填写根地址，宿主拼接目录及对应的生成端点。
- `/chat/completions`、`/responses` 与 `/messages` 的所有文本生成（普通对话、供应商测试、自动标题）必须强制 `stream: true` 并只接受 `text/event-stream`；HTTP 2xx 的同步 JSON 响应返回稳定错误，禁止聚合后伪装成流。`/models` 是非生成型元数据查询，不适用 SSE。
- `anthropicMessages` 使用原生 Anthropic Messages API：通过 `x-api-key` 和 `anthropic-version: 2023-06-01` 鉴权，并同时携带 `Authorization: Bearer`，以兼容要求 Bearer 鉴权的 Anthropic 兼容网关；消息端点为 `/messages`，Anthropic 要求的 `max_tokens` 未配置时默认使用 4,096（受模型上下文窗口限制）。
- Anthropic 兼容网关的消息根地址若以 `/anthropic` 或 `/anthropic/v1` 结尾，模型目录请求在该端点返回 4xx 时，会用 Bearer 鉴权重试网关 API 根的 `/models`；消息请求仍使用配置的 Anthropic 根地址。
- `model`、`messages` / `input`、Token、温度、`top_p`、频率/存在惩罚等标准字段由协议序列化器生成，`extra_body` 不得覆盖；Anthropic Messages 不发送 OpenAI 专用的频率/存在惩罚字段。
- 所有非标准参数只来自模型配置的通用 `extra_body` 参数列表，不创建厂商专用请求入口。SDK 语义中的 `extra_body` 在最终 HTTP 请求中合并为扩展顶层键。

普通 Agent 使用 Responses 协议时，会把模型配置中声明的 `WebSearch` 作为原生搜索请求选项。该轮显式选择的 `extra_body.tools` 仍有优先级；其中的 `image_generation`、`web_search` 和 `web_search_preview` 可以与桌面函数工具一起发送。未声明原生搜索的配置不自动添加供应商工具。生图结果作为当前助手回复的图片附件保存。计划模式、安全审查、上下文摘要及只读子代理各自使用限定的工具清单。

### 新增供应商与批量导入

- 参考 [技术参考第 1 节「Deep Agents 模型选择」](ts-agent/typescript版本DeepAgent与Langchain框架开发技术参考文档.md) 和 [生产实践第 1 节「确定运行位置和数据归属」](ts-agent/typescript版本DeepAgent框架开发常见生产实践.md)。选择平台只预填名称、图标、协议和地址，协议可手动修改。目录读取由 Rust 复用已有 HTTP 客户端、鉴权、限流与超时，不创建 Agent，也不调用生成接口。
- API Key 模式下，`probe_ai_provider` 用当前地址、协议和临时密钥获取模型目录，不写入数据库。成功表示目录可读取，具体模型的调用权限和工具能力须在模型池另测。切换平台或认证方式清空密钥；连接参数变化使旧请求结果和勾选失效。OAuth 继续在浏览器授权后保存并打开原远端目录。
- `create_ai_provider` 接收可选的 `modelIds`，空选只保存供应商。宿主校验并按首次选中顺序去重，在同一事务中写入供应商和所选模型，按原模型池排序追加。显示名称过长时以省略号标记，调用保留完整 ID。校验、容量或写入失败时不保留部分数据，弹窗保留草稿供重试。成功后同时刷新供应商和模型池。
- 手动新建、远端目录添加和供应商批量导入均默认使用多模态分类，启用视觉、结构化输出和工具调用。上下文窗口预填 1M，即 1,000,000 Tokens。生成参数保持未设置，模型不自动成为场景默认项。编辑已有配置时保留已保存的类别、能力、图标及窗口值。
- 未保存图标时，界面按真实模型 ID 匹配 LobeHub 品牌。匹配结果只用于显示。模型池、对话、生图、定时任务、团队与知识库的选择均保留模型池配置 ID，同名模型可按供应商区分。

## 2. 通用参数定义

每个参数包含：

- `key`：最终写入 `extra_body` 的顶层键，模型内必须唯一。
- `description`：可选的参数用途和取值说明。参数、Object 键和 Array 元素的描述均可留空，不进入请求。对话中的选择控件依次沿用已有描述、参数键、选项值或元素序号。
- `valueType`：`text`、`number`、`boolean`、`json`、`singleSelect` 或 `multiSelect`。
- `options`：单选和多选的候选值；其他类型必须为空。
- `defaultValue`：按 `valueType` 校验并直接写入请求的默认值。

配置界面按类型提供不同输入控件：文本框、数字框、布尔开关、JSON 编辑区、单选下拉框或多选复选框。单选和多选候选项按行录入，最多 64 项。

嵌套扩展结构使用 `json` 类型表达。例如以下参数定义：

```json
[
  {
    "key": "enable_thinking",
    "description": "是否启用思考",
    "valueType": "boolean",
    "options": [],
    "defaultValue": true
  },
  {
    "key": "thinking",
    "description": "嵌套思考配置",
    "valueType": "json",
    "options": [],
    "defaultValue": { "type": "enabled", "budget_tokens": 4096 }
  },
  {
    "key": "reasoning_effort",
    "description": "推理强度",
    "valueType": "singleSelect",
    "options": ["low", "high", "max"],
    "defaultValue": "high"
  }
]
```

会生成：

```json
{
  "enable_thinking": true,
  "thinking": { "type": "enabled", "budget_tokens": 4096 },
  "reasoning_effort": "high"
}
```

多选默认值以字符串数组写入；数字保持 JSON 数字，布尔值保持 `true` / `false`，不会转换为文本。

模型编辑器的「复制配置」与「粘贴配置」可在模型之间克隆整个 `extra_body` 参数树，保留类型、子项、描述及默认选项。粘贴会在编辑器中更新参数，已有参数时需确认替换，再通过「保存模型」生效。

## 3. 校验与兼容

- 拒绝空键、重复键、控制字符和超过长度限制的内容。
- 拒绝 `model`、`messages`、`input`、Token、温度、`top_p` 等标准请求键。
- 默认值必须匹配声明类型；单选值必须属于候选项，多选数组中的每项都必须属于候选项，候选项不得为空或重复。
- JSON 默认值受 32 KiB 配置总大小和最大 8 层嵌套限制。
- 每个模型最多配置 32 个 `extra_body` 参数。
- 旧版思考默认值、内置工具、静态 JSON 和语义适配规则继续由后端兼容读取；模型在新版界面再次保存后会清空这些旧字段，只保留通用参数列表。

## 4. 安全与资源限制

- API Key 使用 Windows DPAPI 当前用户作用域保护；供应商列表 DTO 只返回 `hasApiKey`。编辑弹窗仅在用户点击显示按钮时通过最小权限专用命令按需读取明文，明文只进入该弹窗局部状态，隐藏未修改的回显值或关闭弹窗后清除，禁止进入 Query 缓存、全局状态、日志、Toast 或持久化存储。
- 根地址只允许 HTTPS；localhost 与回环地址可使用 HTTP。禁止 userinfo、query、fragment 和 HTTP 重定向。
- 最多 128 个供应商、1,000 个模型和 64 个向量维度；模型 JSON 配置最大 32 KiB。
- 全应用共享一个 HTTP Client 和 4 个网络并发槽；连接超时 10 秒。对话流没有总时长上限，但响应头/首个有效协议事件最多等待 60 秒，此后每两个有效协议事件之间最多空闲 30 秒；任一阶段取消都会丢弃在途 HTTP future 并释放并发槽。模型目录查询总时限 15 秒。
- 模型测试使用独立的最多 2 个并发槽，并受 4 秒总硬时限约束（包括模型解析、排队、响应头和首个证据事件）；超时后直接丢弃流并返回失败，不得继续占用后续测试或对话请求。
- 自动标题最多并发 1 个、总时限 20 秒，并在网络槽只剩 1 个时直接使用本地标题，不能排队抢占最后一个前台槽。
- 自动标题通过模型语义适配请求关闭思考；未配置或不支持适配时仍只累计最终输出文本，忽略独立思考字段。标题响应必须完整结束并通过单行、非空、最多 20 字符校验，截断、超时、无最终输出或格式无效时使用本地标题，禁止截取无效响应伪装成功。
- HTTP 读流回调只追加有界内存文本；IPC 每 50ms 合并推送，SQLite 检查点由每任务唯一 worker 每 500ms 串行保存，禁止在 token 回调中发送 IPC 或无限制派生数据库任务。
- AI 请求在等待并发槽之前生成 `requestId` 并立即输出已接受日志，派发、响应头、首个可用事件、完成、取消与失败继续复用该 ID。桌面宿主通过独立有界队列向 stderr 转发日志，后台线程逐条写入并刷新。队列最多保留 128 条，每条最多 64 KiB。队列已满或单条超限时跳过该条控制台副本。滚动文件日志沿用独立队列。认证头、API Key 和完整 URL 不写入日志。非 2xx 状态在收到响应头时立即记录，错误正文只在 250ms 内限长、脱敏读取，不能延迟任务失败。
- 一键测试只发送所选协议的最小请求，不合并模型生成默认值、工具或 `extra_body`：Chat Completions 使用 `messages + max_tokens: 16`，Responses 使用 `input + max_output_tokens: 16`，Anthropic Messages 使用 `messages + max_tokens: 16`。HTTP 2xx、SSE 内容类型且收到首个文本增量或推理/思考增量即视为协议可用，随后立即关闭流；结果明确返回协议及 `text` / `reasoning` 证据类型。
- Chat Completions 归一化 `content`、`reasoning_content` 与 `[DONE]`；Responses 归一化文本、推理、完成和失败事件；Anthropic Messages 归一化 `text_delta`、`thinking_delta`、`message_stop` 与错误事件。只有可见文本进入聊天正文，推理事件只用于活动计时和模型测试证据。
- 聊天错误先把任务置为终态并释放会话，再异步、有界持久化失败消息；前端生成态只由启动中/活动任务决定，不能由残留 `streaming` 消息推导。取消先等待 500ms 协作退出，仍未结束则中止 worker，并在 1 秒内让调用方得到终态。

协议字段差异参考 [OpenAI 从 Chat Completions 迁移到 Responses](https://developers.openai.com/api/docs/guides/migrate-to-responses) 与 [Anthropic Messages API](https://docs.anthropic.com/en/api/messages)。


### 上下文窗口用量弹窗

「设置 → AI → 通用 → 上下文窗口用量」中的显示偏好同时用于主聊天和侧聊。多彩弹窗的每个分段来自本次请求，数字是本地 Token 估算。供应商一般只返回总输入和总输出。已记录的输入、输出列在图下方，缺少计数时沿用聊天的估算回退。

| 分类 | 纳入统计的内容 |
| --- | --- |
| System 系统提示 | 最终请求的 system、developer、instructions，含已启用的技能指令 |
| Tools 工具定义 | 本次发送的工具名称、描述和参数 schema，包含最终筛选出的 MCP 工具 |
| Files 文件内容 | 本次携带的文本、图片附件，以及仍在上下文中的文件读取和内容搜索结果；媒体块使用本地预算估算 |
| Chat 对话 | 用户与助手消息、工具调用参数、其余工具回执，以及当前回复的输出 Token |
| Memory 记忆 | 实际注入的记忆投影、历史摘要及其确认消息；压缩后的保留窗口单独核算 |

普通聊天和侧聊在 Rust 完成协议组装后采集分类，在 SSE 用量更新时发布快照。Agent 在 SDK 发送主模型请求时采集，收到该次模型用量后更新，摘要请求和子代理消耗单独归属。应用只保存五个整数，重新生成时清除原快照；旧消息缺少明细时显示汇总。实现对应《Deep Agents 与 LangChain 技术参考》第 7、15 节与《Deep Agents 常见生产实践》第 5 节，前端订阅现有有序用量事件。
