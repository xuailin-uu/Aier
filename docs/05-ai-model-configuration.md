# AI 模型供应商与 `extra_body` 配置

## 1. 调用边界

- 模型池记录是 AI 调用的唯一解析入口。调用方可指定模型池记录 ID；未指定时按使用场景选择默认模型，没有默认项则回退到排序首项。
- 仅存在 `chatCompletions` 和 `responses` 两种协议序列化器。供应商根地址固定拼接 `/models`、`/chat/completions` 或 `/responses`。
- `model`、`messages` / `input`、`tools`、Token、温度、`top_p`、频率/存在惩罚等标准字段由协议序列化器生成，`extra_body` 不得覆盖。
- 所有非标准参数只来自模型配置的通用 `extra_body` 参数列表，不创建厂商专用请求入口。SDK 语义中的 `extra_body` 在最终 HTTP 请求中合并为扩展顶层键。

## 2. 通用参数定义

每个参数包含：

- `key`：最终写入 `extra_body` 的顶层键，模型内必须唯一。
- `description`：参数用途和取值说明，仅用于配置界面，不进入请求。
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

## 3. 校验与兼容

- 拒绝空键、重复键、控制字符和超过长度限制的内容。
- 拒绝 `model`、`messages`、`input`、`tools`、Token、温度、`top_p` 等标准请求键。
- 默认值必须匹配声明类型；单选值必须属于候选项，多选数组中的每项都必须属于候选项，候选项不得为空或重复。
- JSON 默认值受 32 KiB 配置总大小和最大 8 层嵌套限制。
- 每个模型最多配置 32 个 `extra_body` 参数。
- 旧版思考默认值、内置工具、静态 JSON 和语义适配规则继续由后端兼容读取；模型在新版界面再次保存后会清空这些旧字段，只保留通用参数列表。

## 4. 安全与资源限制

- API Key 使用 Windows DPAPI 当前用户作用域保护；响应 DTO 只返回 `hasApiKey`。
- 根地址只允许 HTTPS；localhost 与回环地址可使用 HTTP。禁止 userinfo、query、fragment 和 HTTP 重定向。
- 最多 128 个供应商、1,000 个模型和 64 个向量维度；模型 JSON 配置最大 32 KiB。
- 全应用共享一个 HTTP Client 和 4 个网络并发槽；连接超时 10 秒、操作超时 30 秒。
- 一键测试通过统一构建器发送“请仅回复：OK”；HTTP 2xx 且能解析非空文本即视为成功。

协议字段差异参考 [OpenAI 从 Chat Completions 迁移到 Responses](https://developers.openai.com/api/docs/guides/migrate-to-responses)。
