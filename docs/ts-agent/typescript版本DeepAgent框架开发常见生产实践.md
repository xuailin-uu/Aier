# TypeScript 版 Deep Agents 框架开发常见生产实践

用户在项目 A 中让桌面编程智能体读取代码、查询自己的 GitHub 资料，再批准修改配置文件。这三步分别需要项目读取权限、第三方 OAuth 授权和一次文件写入批准。运行 `createDeepAgent` 的宿主需要知道每一步由谁授权、结果保存在哪里，以及任务中断后能否安全地再做一次。[投入生产（中文）](https://langchain-zh.cn/oss/javascript/deepagents/going-to-production) · [TypeScript 官方指南](https://docs.langchain.com/oss/javascript/deepagents/going-to-production)

## 1. 确定运行位置和数据归属

本项目由 Rust 管理桌面任务，每轮启动独立 Node 进程运行 TypeScript 图。需要跨进程恢复的状态，应由宿主或持久化服务保管。若采用 LangSmith Agent Server 部署，可将图导出注册到 `langgraph.json`，使用服务提供的 thread、run、checkpointer 和 store，并在服务端配置身份验证与资源授权。下文的 Agent Auth、持久化图和沙盒均为接入建议。[桌面 Agent 运行约定](../06-ai-agent-mode.md) · [现有框架技术参考](./typescript版本DeepAgent与Langchain框架开发技术参考文档.md)

| 数据或资源 | 建议作用域 | 实现要点 |
| --- | --- | --- |
| 对话、图检查点、草稿文件 | 单个 thread | 新对话分配新的 `thread_id`，后续轮次和中断恢复复用原值。每次读取、继续或取消任务前核对归属。 |
| 跨对话记忆 | 用户，或用户与项目的组合 | 用户偏好可按用户保存。项目约定使用如 `["projects", userId, projectId]` 的 store 命名空间，由宿主根据已验证身份和项目选择生成。 |
| 助手配置 | 同一 assistant 的使用者 | 共享指令由维护者更新。用户私有笔记和项目文件分别存入自己的命名空间。 |
| 外部账号授权 | 用户、provider、所需 scope，必要时再限定 assistant | 服务端确定 `userId` 和工具所需权限。团队管理员、部署者等 LangSmith 角色只决定运维权限，调用用户资源还需检查用户授权。 |

两个会话需要共享项目约定、又要独立保留工作进度时，可以用 `CompositeBackend` 将草稿交给 `StateBackend`，把约定目录路由到具有项目命名空间的 `StoreBackend`。checkpointer 用于恢复图的执行位置，store 用于跨会话读取明确保存的数据。进程重启后还要恢复时，两者都应为各自需要保留的数据配置持久化存储。[生产指南的记忆与执行环境](https://langchain-zh.cn/oss/javascript/deepagents/going-to-production)

## 2. 通过 Agent Auth 使用 OAuth 2.0

Agent Auth 提供托管式 OAuth 2.0 流程。首次调用需要授权的工具时，用户在提供商页面同意所请求的权限。Agent Auth 接收回调、保存令牌，并在提供商支持且授权有效时刷新令牌。后续调用可以复用授权。该功能处于 Beta，接入前应确认目标 LangSmith 实例已开通。[设置 Agent Auth（中文）](https://langchain-zh.cn/langsmith/agent-auth) · [官方配置指南](https://docs.langchain.com/langsmith/agent-auth)

**部署时注册提供商。** 在提供商控制台创建 OAuth 应用，为开发和生产分别分配 `providerId`。将下表中的回调地址登记为 redirect URI，再从受信管理端调用客户端实例的 `createOAuthProvider` 方法，提交 `providerId`、`name`、`clientId`、`clientSecret`、`authUrl` 和 `tokenUrl`。LangSmith API key 与 OAuth client secret 由受信服务保管，随桌面应用分发的资源中只放公开配置。[提供商与回调配置](https://docs.langchain.com/langsmith/agent-auth)

| 部署 | 提供商登记的回调地址 | Auth SDK 配置 |
| --- | --- | --- |
| LangSmith Cloud | `https://smith.langchain.com/host-oauth-callback/{provider_id}` | 使用 Cloud 默认 API 地址 |
| 自托管 LangSmith | `https://{实例域名}/host-oauth-callback/{provider_id}` | `apiUrl` 指向 `https://{实例域名}/api-host` |

**运行时按用户请求令牌。** 下面是受信 TypeScript 服务中只读 GitHub 工具的授权片段。调用方已验证用户身份，`auth` 是用服务端凭据初始化的客户端，`github-prod` 是部署时注册的标识。授权链接只交给发起任务的用户，令牌只在执行工具的进程内使用。[Agent Auth JavaScript API](https://docs.langchain.com/langsmith/agent-auth) · [核对版本 @langchain/auth 0.1.0](https://www.npmjs.com/package/@langchain/auth/v/0.1.0)

```ts
import type { Client } from "@langchain/auth";

async function authorizeProfileRead(auth: Client, verifiedUserId: string) {
  const result = await auth.authenticate({
    provider: "github-prod",
    scopes: ["read:user"],
    userId: verifiedUserId,
  });

  if (result.status === "pending" && result.authId && result.authUrl) {
    return { kind: "awaitingConsent", authId: result.authId, url: result.authUrl } as const;
  }
  if (result.status === "completed" && result.token) {
    return { kind: "authorized", token: result.token } as const;
  }
  throw new Error("授权服务返回的结果不完整");
}
```

**等待与恢复。** 上述函数的结果仅供服务内部调度。返回 `awaitingConsent` 时，宿主保存授权请求与用户、任务、thread 的关联，仅把授权链接发给对应界面。图外调用可用 `auth.waitForCompletion(authId, timeoutSeconds)` 有界等待，取得完成结果后检查令牌再执行工具。图内可把待授权状态转换为 LangGraph `interrupt`，由持久化检查点暂停，授权完成后核对任务归属并恢复原 thread。已核对的 JS SDK 返回状态，调用方需显式接入图的中断机制。[Agent Auth 授权流程](https://docs.langchain.com/langsmith/agent-auth) · [LangGraph 中断](https://docs.langchain.com/oss/javascript/langgraph/interrupts)

用户拒绝、取消任务或等待超时时，结束本次工具调用并释放等待资源。回调晚于任务取消时，保留任务终态。已有授权被撤销时，按需向当前用户重新申请。令牌只用于受信工具向配置的提供商发请求，返回给模型的是所需业务字段。前端只临时展示授权链接。日志、trace、聊天记录和图检查点均应排除令牌与授权链接，可通过任务 ID 关联排查。

## 3. 隔离代码执行，控制文件写回

桌面编程图的实现采用本节的任务隔离和宿主接管方案。Node 复用 Deep Agents 的文件系统中间件与 BaseSandbox 接口。Rust 负责 SDK 未提供的本地目录授权、快照、事务写回和读回对账，并回收 WSL 执行进程。用户选定目录后，成功的沙盒命令可以直接提交目录内普通文件和目录的净变化。项目文件的新建和编辑由 Rust 在本次工具调用中直接提交并读回，核对目标和基线后返回回执。运行命令或通过 Python、Node.js 执行脚本时才启动沙盒，临时依赖安装与启动探测在同一次调用中完成。远程 Agent Server、Agent Auth、跨会话 store 与子 Agent 保持各自的接入阶段。[桌面宿主实现](../../src-tauri/src/modules/ai/sandbox.rs) · [接口与预算](../06-ai-agent-mode.md#工具接口与预算)

Windows 磁盘读取复用锁定的 Deep Agents 1.17.0 文件系统中间件、`BaseSandbox.read` 和 `downloadFiles`。宿主负责 SDK 未提供的盘符转换、WSL 挂载和跨磁盘文件名查询。绝对路径直达目标；默认文件名查询先匹配任务文件，项目快照未收录的内容可通过项目清单或磁盘视图读取。查询复用现有的 `glob` 工具，PDF 使用 SDK 的文件内容块返回。[文件后端](../../agent-runtime/src/sandbox.ts) · [Windows 盘符与只读磁盘工具](../../src-tauri/src/modules/ai/task_shell/drive_files.py)

读取代码只需将用户选定项目的已批准文件交给工具。需要运行测试或生成文件时，再按 thread 分配沙盒，设置运行时限、磁盘配额和出站目标。使用按 assistant 复用的沙盒意味着多个对话会看到同一份文件和已安装依赖，只有这些对话本就允许共享数据时才适用。[执行环境与沙盒](https://langchain-zh.cn/oss/javascript/deepagents/going-to-production)

沙盒产出配置修改后，先将候选差异传回宿主。桌面宿主将选择目录作为该目录的默认授权。Rust 在事务中核对项目范围、规范化路径、重解析点和原文件版本，避免把旧差异覆盖到用户刚改过的文件上。沙盒需要外部 API 时，由限制目标主机的凭据代理注入请求头，或由受信工具代为请求。任务取消、超时或窗口关闭时，由资源所有者终止执行、回收沙盒并确认终态。[沙盒的文件传输与凭据处理](https://docs.langchain.com/oss/javascript/deepagents/going-to-production)

## 4. 异步执行、检查点与重试

TypeScript 工具使用异步 I/O。单轮调用可用 `await agent.invoke(...)` 获取最终状态，也可用 `await agent.stream(...)` 获取流并通过 `for await` 消费增量。把任务的 `AbortSignal` 传给支持取消的模型和工具。桌面运行时向 LangGraph 传入 `recursionLimit: Infinity`，Rust 宿主持久化模型与工具调用计数。任务可跨小时运行，取消信号、单次请求超时和检查点存储配额继续生效。[生产实践指南](https://langchain-zh.cn/oss/javascript/deepagents/going-to-production) · [桌面资源预算](../06-ai-agent-mode.md)

| 故障或中断 | 处理方式 |
| --- | --- |
| 只读查询超时、供应商返回 429 或暂时性 5xx | 在剩余时间和调用预算内有限重试，按退避策略等待，尊重服务端的 `Retry-After`。模型回退前核对工具能力和数据发送范围。 |
| 文件越界、参数非法、权限不足 | 返回稳定错误码，让调用方修改输入或重新取得授权。 |
| 写操作已提交，但回执丢失 | 使用提交前生成并持久化的操作 ID 查询执行结果。下游支持幂等键时复用同一键。如果下游缺少此能力，先核对目标状态，无法判定时交回用户处理。 |
| 进程在审批或工具调用中退出 | 从最近持久化的图检查点恢复。中断所在节点可能从头执行，因此将批准放在副作用之前，并对写入单独去重。聊天消息的增量落盘只足以恢复展示。 |

## 5. 流式展示、隐私与上线验证

部署到 Agent Server 的 React 客户端可用 `useStream` 接收消息、工具和中断状态。桌面沿用 Rust 到 WebView 的有界 Channel，用任务 ID 关联增量和终态。界面重连时先读取已有任务和消息，再继续订阅，避免重新提交同一轮。诊断日志记录请求 ID、步骤、耗时、错误码与是否可重试。模型输入、工具结果和 trace 在各自出口按字段筛选，原始源码、个人信息及凭据按数据策略处理。[生产指南的前端与数据隐私](https://langchain-zh.cn/oss/javascript/deepagents/going-to-production) · [桌面诊断约定](../06-ai-agent-mode.md)

可用两个测试项目、一个模拟 OAuth 提供商和一个记录调用次数的写入工具验证以下行为。

| 场景 | 可观察结果 |
| --- | --- |
| 项目 A 写入约定后从 B 搜索，另一个用户尝试继续 A 的 thread | B 无法读到 A 的约定，越权恢复请求被拒绝。 |
| 首次授权、同用户再次调用、提供商撤销授权 | 首次只出现一次同意请求，再次调用可复用有效授权，撤销后工具提示重新授权。 |
| 用户取消后授权回调才到达 | 已取消的任务保持终态，下游 API 调用次数为零。 |
| 写入已成功，故意丢弃回执并重启 | 能凭原操作记录确认结果，目标文件只发生一次预期修改。 |
| 流中断后重连，任务结束后检查资源和日志 | 同一结果只显示一次，任务持有的进程和连接已释放，诊断记录中没有令牌、授权 URL 或源码正文。 |
