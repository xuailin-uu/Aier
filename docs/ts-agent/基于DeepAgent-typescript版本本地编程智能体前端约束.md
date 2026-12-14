# 基于 Deep Agents TypeScript 的本地编程智能体前端约束

本规范适用于桌面工具箱 AI 对话中的 Agent 模式。React 使用 TypeScript strict，从同一轮运行中展示回答、工具执行记录和待办计划。**计划进度由智能体写入，运行结果由宿主确认。** 即使所有待办都已完成，界面仍要等宿主发出本轮终态，再结束生成状态。

## 1. React 怎样接入 Deep Agents

| 场景 | 数据如何到达 React | 接入约束 |
| --- | --- | --- |
| LangChain 官方 Agent Server 示例 | 服务端用 `createDeepAgent` 建图。React 从 `@langchain/react` 导入 `useStream`，传入服务地址 `apiUrl` 和已部署的 `assistantId`。 | 一个会话视图共享一个流。主对话读取 `stream.messages`，计划读取 `stream.values?.todos`，启用委派时从 `stream.subagents` 读取子任务。 |
| 本项目 Windows 桌面端 | React 通过类型化 IPC 提交请求。Rust 管理本轮 Node 进程，接收 TypeScript 运行时的私有协议帧，再通过有界 Tauri Channel 将有序事件交给 React。 | 在现有 AI 对话订阅上扩展计划数据。保留宿主对任务、凭据、项目访问和取消的控制，组件不直接调用 `invoke()`，也不为待办面板启动本地 HTTP 服务。 |

仓库的运行时锁定为 `deepagents@1.17.0`、`langchain@1.6.4`。桌面流通过 `textDelta`、`toolCalls`、`agentState`、`todoSnapshot` 及宿主终态重建同轮回答和进度。[运行时依赖](../../agent-runtime/package.json) · [Rust 流事件契约](../../src-tauri/src/modules/ai/chat.rs) · [中文前端概述](https://langchain-zh.cn/oss/javascript/deepagents/frontend/overview) · [官方前端概述](https://docs.langchain.com/oss/javascript/deepagents/frontend/overview)

**Agent Server 的 React 示例**。假设服务端模块 `./agent` 导出了启用任务规划的 `agent`，页面只导入其类型。以下片段展示一个正在订阅的会话如何派生计划摘要，供对照桌面端的数据处理方式。

```tsx
import { useStream } from "@langchain/react";
import type { agent } from "./agent";

type Connection = { apiUrl: string; assistantId: string; threadId: string };

export function useAgentConversation(connection: Connection) {
  const stream = useStream<typeof agent>(connection);
  const todos = stream.values?.todos ?? [];
  const total = todos.length;
  const completed = todos.filter((item) => item.status === "completed").length;
  const percent = total === 0 ? 0 : Math.round((100 * completed) / total);

  return { stream, todos, total, completed, percent };
}
```

## 2. 桌面端的流与状态归属

1. **TypeScript 运行时产生计划。** 编程模式须在锁定版本下启用任务规划，让模型可见的工具和执行白名单都允许 `write_todos`。当主图实际写入 `todos` 后，运行时发送该轮完整的有序列表。工具参数、模型正文里的 Markdown 清单和子任务的私有计划都不能代替主图状态。现有运行时会重设模型工具清单并校验工具结果，接入时须验证一次真实的图状态更新能穿过这层策略。[当前图与工具策略](../../agent-runtime/src/agent.ts) · [官方待办模式](https://docs.langchain.com/oss/javascript/deepagents/frontend/todo-list)
2. **Rust 校验并发布快照。** 在私有协议和 `AiChatStreamPayload` 中增加对应的快照分支，沿用 `conversationId`、`taskId`；校验来源、条目数、文本字节数及状态枚举，拒绝非法快照并保留最近一次有效计划。Rust DTO、Specta 生成的 TypeScript 绑定和 Mock 同批更新。正文、工具和计划共用现有有界 Channel，避免独立轮询造成时序分歧。[生成的前端契约](../../src/lib/ipc/bindings.ts)
3. **React 按会话和轮次消费。** 正文按 `textDelta.snapshot` 区分替换和追加，工具按调用 ID 更新，计划快照整表替换。重复的计划快照不增加条目；增量事件未携带计划时保留现值，显式空列表才清空本轮计划。重新生成使用新的任务 ID，旧任务的迟到事件不得改变新轮次。
4. **组件只保留展示状态。** 展开哪条工具记录由视图管理；持久化的会话、消息和任务快照由 TanStack Query 读取。活动流由功能区的单一订阅者消费，正文和逐步计划不逐帧复制到 Zustand。组件卸载时清理其订阅和计时器；重挂载先读宿主状态，仅在同一任务仍活动且宿主支持时续订。消费者断开后由宿主继续执行。恢复视图或发现序号缺口时，通过原 task 的订阅重新取得快照。[桌面任务生命周期](../06-ai-agent-mode.md)

## 3. 待办事项列表怎样显示

列表是智能体计划的只读视图。每项读取 `content` 和 `status`，按快照顺序展示。用户可以展开或收起计划；勾选图标只表达状态，不提供手工改写进度的操作。[中文待办事项列表](https://langchain-zh.cn/oss/javascript/deepagents/frontend/todo-list)

| `status` | 可见标记 | 计入已完成 |
| --- | --- | --- |
| `pending` | 空心圆 | 否 |
| `in_progress` | 运行时转圈 | 否 |
| `completed` | 绿色对勾、文字删除线 | 是 |

- **出现时机。** Agent 输入面板上方左侧选择工作范围，右侧展示当前轮次的计划。`write_todos` 仅更新计划，不生成可见工具行。首次快照到达前、能力未启用、收到空列表或读取缺少该字段的历史消息时，隐藏计划区域。生成中的消息继续显示已有运行状态，不能仅凭正在生成就宣称智能体正在规划。
- **进度口径。** 收起时显示一条事项和 1/3，向上展开后显示全表和进度条，分子只统计 `completed`。若智能体随后新增一项，摘要应更新为1/4。多个条目同时进行时保留各自状态。宿主报告暂停时保留最近一次有效快照。任务进入完成、失败或取消终态时，仍在进行中的事项按待处理显示，已验证事项继续计入完成数。折叠摘要优先显示一个待处理事项，回答旁仍标明本轮运行结果。
- **可读性。** 任务文字按纯文本显示，允许重复、换行和重排；不把正文或数组下标当作跨快照的业务标识。读屏可读出任务内容、状态和进度摘要，进度变化不抢输入焦点。若提供折叠控件，须可用键盘操作并暴露展开状态。主题、交互态及减少动态效果沿用项目规范。[项目设计规范](../../DESIGN.md)

## 4. 编程对话中的其他事件

| 事件 | React 的处理 |
| --- | --- |
| 主回答、工具调用、子智能体 | 主回答沿用现有消息流。工具参数和结果归入对应调用记录。启用子智能体后，按委派实例区分子任务并展示其进度，同一段输出只渲染一次。 |
| 项目文件、差异和写入审批 | 只展示宿主授权的数据。差异预览绑定本轮项目、目标文件和版本；用户确认后由宿主复核范围及版本，再执行写入。待办“已完成”不能作为文件已保存的凭据。 |
| 取消、失败 | 取消后等待宿主终态，保留已输出文字和计划。用户主动取消不弹失败提示；生成失败沿用全局 Toast，按稳定错误码显示标题，可重试用警告，严重失败用错误样式，脱敏消息作说明。同一失败只提示一次。 |

## 5. 实现验收

以下场景可通过本地运行时 fixture 和有序 Channel Mock 验证，使用同一组任务 ID 与计划快照核对两端。

| 输入或操作 | 应观察到的结果 |
| --- | --- |
| 旧会话无 `todos`；新会话只流出正文 | 两种情况下均能阅读回答；无空面板、无虚构进度。 |
| 同一轮依次收到三项计划、一项完成的快照、相同快照 | 三行保持原顺序，摘要只从 0/3 变为 1/3；重复投递不追加行。 |
| 计划重排、新增同名项、收到非法状态，随后收到有效空列表 | 重排顺序和同名项与快照一致；非法快照保留上次有效视图，有效空列表隐藏面板。 |
| 所有待办完成但运行仍在继续；另一轮只完成一项便被取消或失败 | 前者显示计划 100% 并继续接收回答；后者保留部分进度，取消和失败分别使用对应反馈。 |
| 重新生成、切换会话、断连后重开 | 迟到快照只属于原任务。恢复时以宿主记录为准，历史无计划时仍可阅读；不重复执行模型或工具。 |
| 键盘、读屏、Light／Dark／System | 可读出每项状态并操作折叠控件，更新期间焦点稳定，各主题下都能辨识状态。 |
