# AI 对话 Agent 模式

## 范围与行为

AI 对话使用统一的输入面板。普通消息由独立的 Node.js 24.18.0 进程运行锁定版 `deepagents@1.17.0` 的 `createDeepAgent`。Rust 按任务识别快捷命令，生图、翻译、联网搜索和上下文压缩使用各自既有接口。提示词直接插入草稿，MCP 菜单直接管理服务选择。计划与代码审查通过选定的只读工具和专用提示词完成，使用固定的 LangChain 工具循环。旧会话在原 ID 上使用同一分流规则。

Rust 管理模型、历史、附件、任务与流式事件。历史工具回执作为数据进入同一会话的后续轮次。主输入面板在 Agent 执行期间支持继续输入，空输入时显示停止控件。消息共用 `AiChatMessage`、50ms 文本合并通路、500ms 检查点和 Markdown 渲染组件。工具回执保留调用 ID、参数、状态、正文位置及耗时，调用详情复用现有折叠控件。[技术参考第 4、15、16 节](./ts-agent/typescript版本DeepAgent与Langchain框架开发技术参考文档.md) · [生产实践第 4、5 节](./ts-agent/typescript版本DeepAgent框架开发常见生产实践.md)

Agent 消息明确分为任务执行和最终结果。接收消息后立即显示“已收到消息，正在准备回复…”。需要工具时，主 Agent 在首批调用前用用户的语言简述目的，后续在取得发现或转入下一步时继续说明。可见正文沿用模型增量回调。Rust 在同一任务的事件锁内先发送已收到的正文，再发布工具记录；React 将同一渲染帧内的正文与工具快照一起应用。可见调用按首次出现的位置排列，仅将连续且工具标识与操作均相同的调用合并。正文或其他可见操作会断开分组，MCP 按实际工具区分。分组标题显示一次动作名称，读取、创建和编辑摘要直接列出文件名，完成、失败和中断均在原行更新。单条 MCP 调用显示服务和工具名；合并项的外层显示服务名，展开后每行只显示工具名。模型直接发起调用时，执行行按实际活动显示“正在…”和对应图标；界面反馈由调用记录重建，仅模型正文进入回复文本。工具结束且尚无后续文本时，在末尾显示“正在思考”，下一段文本到达后替换。各调用行、过程文字和当前思考状态与上方“已处理”共用左边线，不使用树状缩进或横向内边距；工具名称保持灰色，悬停切换到主题主文本色，折叠箭头在悬停或键盘聚焦时显示，展开后向下，不显示成功或失败图标。每条记录使用 Radix Collapsible 展开详情，结果代码块右上角显示 approved 或 denied 图标、执行状态与真实耗时，等待结果时在参数块显示进度；参数与结果按 JSON 高亮，非 JSON 保留原文，代码块最大高度为 12rem，超出后滚动。模型侧 MCP 别名仍保留服务与工具各 4 位 SHA-256 摘要用于避免截断和同名冲突，界面展示时会隐藏这些内部后缀。暂停、重连、终止和任务失败各自在执行过程下方显示，工具行左侧从操作图标开始。桌面宿主在显式更新记忆、读到非空记忆快照及收到供应商的服务端工具事件时，通过原有调用快照发布活动。记忆活动省略记忆正文。网页搜索按调用 ID 记录供应商返回的查询参数、来源或错误；补全明细时沿用原调用的状态、位置和耗时。缺失的历史明细在展开时显示提示。 实现沿用《Deep Agents 与 LangChain 技术参考》第 5、15 节的服务端工具与流事件边界、《Deep Agents 常见生产实践》第 5 节的流式隐私要求，以及[桌面前端约束](ts-agent/基于DeepAgent-typescript版本本地编程智能体前端约束.md)第 2 至 4 节的宿主顺序、调用 ID 和待办快照。

活动精灵图至少播放一轮 1 秒，终态和耗时按真实回执立即显示。输入面板顶部附属栏居中显示本轮沙盒相对起始快照的净差异，候选编辑与 /work 产物均在范围内。宿主用有界阻塞任务计算行级差异，随调用投影传递文件数、增删行数和无法计行的文件数；大结果分页、重连及历史回放沿用同一摘要。依据《技术参考》第 8、15、16 节及《生产实践》第 3、5 节，工具读写隔离和调用回执归宿主，React 仅消费快照。验证覆盖双读同时发出、回执倒序、写入屏障、重复编辑及还原、正文边界、减少动态效果和结果分页。

回复完成、失败或取消且净差异大于零时，工具栏才提供文件差异入口。每批返回 5 个文件，单文件原文与改后内容在展开时单独读取。依据《Deep Agents 与 LangChain 技术参考》第 8、14、15 节与《常见生产实践》第 3、5 节，Rust 在会话和回复归属内按对应工具调用的已落库回执重建起始与变更快照，React 只展示分页元数据及选中文件的文本。回放范围止于选定调用，二进制和未留存文本的文件仍显示变更类型，分支消息在缺少归属该消息的任务日志时显示记录不可用。

本链路采用[技术参考第 15 节](./ts-agent/typescript版本DeepAgent与Langchain框架开发技术参考文档.md#15-流式传输与聊天展示)的单一正文增量来源、[生产实践第 5 节](./ts-agent/typescript版本DeepAgent框架开发常见生产实践.md#5-流式展示隐私与上线验证)的任务 Channel 和[前端约束第 2 节](./ts-agent/基于DeepAgent-typescript版本本地编程智能体前端约束.md#2-桌面端的流与状态归属)的快照语义。锁定的 Deep Agents 1.17.0 通过图的 values 流读取状态，模型回调是可见正文的唯一来源。三协议回环夹具在收到首段文字前暂缓发送模型结束帧；宿主测试检查工具前的待发正文和 UTF-16 位置，渲染测试对照运行中与历史快照的逐条顺序。

任务执行中在思考链路上方显示“已处理 {时长}”，结束后显示“用时 {时长}”；不足一分钟只显示秒数，耗时文字正下方通过 `--border-subtle` 显示浅灰分割线并随主题适配。耗时包含启动和暂停等待，按实际时间差每秒局部刷新，完成、失败、取消或组件卸载时清理定时器；重新生成从本轮重新计时。生成过程中，工具前后的过程文本与最新输出按 UTF-16 位置直接插入执行链路，唯一的“正在思考”始终位于所有已输出文本之后，不再把最新文本放到思考状态下方的独立结果区。失败、取消和暂停状态同样位于已输出文字之后；工具执行中不额外显示思考占位。React 依据宿主的成功终态收起完整执行链路，可从“用时 {时长}”重新展开回看。最终回复直接位于折叠入口下方。命令标题将完整命令的换行转为空格，由可用宽度裁切单行预览，展开单条调用可查看参数和结果。回复文本仍沿用现有流式通路。回复工具栏的代码差异入口使用消息终态，生成、暂停和终止请求处理中继续等待宿主更新。页面最多保留最近 60 轮的开始时间，并保护活动任务不被淘汰；离开页面或重启后历史工具链仍可展开；总耗时回退到持久化消息时间，旧消息或重新生成记录的时间精度受已有时间字段限制。单次调用优先显示持久化工具耗时，未记录时明确显示“未记录”。过程正文使用 `--agent-thought-foreground`：浅色为黑色，深色为主文本色，System 跟随解析后的主题；思考状态与执行中的工具、MCP 服务名称复用 Shimmer 闪光效果；“正在思考”的渐变基色为灰色 `--muted-foreground`，执行中的工具名称仍使用 `--agent-thought-foreground`，不再用移除背景的方式修改文字颜色。调用进入终态后恢复静态文字；系统要求减少动态效果时显示静态文本。不新增数据库字段或后端轮询。

统一输入面板支持显式 `/搜索`（`/search`）和 `/mcp`。输入 `/mcp` 后向上展开已启用服务面板，支持搜索、本地/远程部署分类和多选。面板只读查询已启用服务，不提供启用、停用或其他服务管理操作；服务管理统一在设置中完成。搜索框复用模型池搜索组件样式，分类和底部操作使用简约灰色样式；列表项增加圆角与分割线，名称同行右侧显示市场同款本地/远程图标与文字，能力胶囊显示工具/Skill、提示词、上下文资源及资源模板的图标与非零数量，Skill 沿用市场 tools 定义不重复计数；搜索框与分类框等高，移除范围与自动保存说明，弹层以整个输入表单为锚点保持 1px 间距；选中行不增加背景色，复选框选中使用蓝色填充与白色对勾，Light/Dark/System 使用语义令牌。勾选保存为跨会话共享的本地偏好，切换会话、离开页面和重启应用后继续沿用；清空与取消勾选同步保存。只存非敏感服务 ID，使用版本化校验与工具容量对应的最多 31 项存储上限，损坏数据恢复为空选择；全局停用或卸载的服务在面板加载后从选择中移除，执行前仍由 Rust 重新校验。MCP 选择用于 Agent 的普通消息及其重新生成。上下文面板中的压缩按钮仍然可用。模型选择和参数调整在轮次之间生效；运行或暂停中的任务保持当前配置。

## 执行期间的补充消息

AI 通用设置保存本机发送偏好，初始值为「默认排队」。主输入面板上方按会话展示待发文本，复用项目的表格、拖拽排序和键盘传感器。点正文或铅笔可直接编辑，Enter 保存，Shift+Enter 换行，Esc 撤销本次编辑。队首编辑期间等待确认。每个会话最多暂存 32 条，全窗口最多 128 条，每条最多 64 KiB。取消或失败后保留待发项，用户可手动发送。关闭应用会丢弃尚未发送的草稿。

「立即发送」及队列行的立即发送操作沿用当前 taskId。Rust 复核任务归属、文本和容量，在一个 SQLite 事务内标记已接收的引导消息，并将其存到正在生成的回复前方，供模型读取。接收时宿主记录当时正文的 UTF-16 长度和已出现的工具数。聊天界面据此逐段展示同一条回复，在两段间显示引导消息；重新打开或创建分支时复用同一边界。旧记录缺少边界时将整条回复显示在引导消息下方。普通提问和从队列启动的新一轮提问均显示在各自回复上方。重复的消息 ID 只接收一次。模型有并行工具调用时，匹配的工具结果先全部返回。主图在下一次模型调用前读取新消息。若最后一次模型请求期间有补充，结束前再检查一次并回到模型节点。宿主以事务串行化最终检查和消息接收，已关闭的轮次将晚到消息转入下一轮队列。LangGraph 检查点同时记录消息与读取位置。

此实现采用《Deep Agents 与 LangChain 技术参考》第 15、16 节的单一流与模型中间件、《常见生产实践》第 5 节的隐私和上线验证，以及《本地编程智能体前端约束》第 2 节的宿主状态归属。LangChain 1.6.4 的 `beforeModel` 和带 `canJumpTo` 的 `afterModel` 接入现有 Deep Agents 1.17.0 主图。工具审批和子代理继续沿用各自的协议。验收覆盖模拟模型实际收到的消息顺序、收尾时介入、忙碌会话隔离、编辑与拖拽后的发送顺序。

## 计划模式快捷命令

在输入框键入 `/` 并选择「计划模式」，或发送 `/计划模式 规划目标`。命令作用于本次生成和该回复的重新生成。可附带资料，已选项目和操作目录可用于只读调查。提示词指导模型先调查，再对影响方案的歧义使用现有提问面板给出选项和推荐项，最后将可执行计划包在 `<proposed_plan>` 中。界面按 Markdown 展示计划正文，复制回复时保留原始标签。[系统提示词](./ts-agent/计划模式.md)

依据《Deep Agents 与 LangChain 技术参考》第 4、8、15、16 节和《Deep Agents 常见生产实践》第 3、5 节，Rust 从持久化的用户消息识别命令，在系统消息注入提示词，并复核目录、工具回执归属与调用范围。锁定的 Deep Agents 1.17.0 通过 `createFilesystemMiddleware` 的显式工具清单复用文件读取、目录浏览及搜索，并通过同一对话流传回澄清和计划。只有绑定目录时提供项目文件工具。计划任务的工具清单不提供 Shell、文件写入、子代理、MCP 或记忆更新能力。无法通过只读工具运行的验证步骤列入计划。回归夹具通过本地模拟模型核对三种协议的系统提示词、工具清单、问题与答案往返、输出格式及重新生成。

## 长任务上下文与证据

有任务存储的常规 Agent 会话通过 `task` 委派上下文调查、专题调研、独立复核或局部分析与起草。常规会话固定保留委派工具名额，超出工具预算的 MCP 工具通过 `selected_mcp` 调用。“使用多智能体”按至少两个子任务处理。极复杂且有多个可以独立推进的交付物，或深度调研需要并行处理独立问题时，主代理可分派多个子任务。只需隔离长日志或多文件取证时，可用一个 `context-reader`。简单查询由主代理直接完成。

父图每轮最多执行六次委派、同时运行两个子图，所有子图合用两个只读工具槽。子图只收到本次任务说明，可读授权的 `/project` 或 `/work`、证据引用和指定的已激活技能。聊天开启联网搜索且服务可用时，调研角色可调用该搜索服务。主代理负责文件写回、命令执行、工件验证和最终整合。

Rust 保留子代理的工具回执和父调用 ID。执行过程显示每次委派的独立头像、任务和状态，可展开检查工具与报告。父模型和跨轮摘要只收到限长报告和证据引用，原始工具回执仍可按引用回读。子代理的模型、工具及摘要调用共享现有宿主任务预算。[委派设计与验收](ts-agent/智能体的子代理与异步.md#3-本地编程智能体的实现依据)

聊天任务优先采用模型的上下文窗口配置。配置留空时，按 1,000,000 token 估算上下文和判断是否需要压缩。点击“压缩上下文”可提前触发同一套会话压缩逻辑。宿主只读取 SQLite 中旧摘要覆盖边界之后的消息，空间允许时保留最近一轮原文，始终保留当前待答请求。写入前复核旧边界；连续点击且没有新的可压缩内容时复用已有摘要。原始消息继续在界面中可见。

手动压缩是独立的宿主任务。开始和重连快照携带同一个压缩标记，React 把状态挂到发起时最近的 AI 回复尾部。期间暂时禁用该回复的重新生成按钮，终态恢复。压缩结果保存在会话摘要中，重生成入口仍使用原回复 ID。[技术参考第 7.1 节](ts-agent/typescript版本DeepAgent与Langchain框架开发技术参考文档.md#71-编程任务的压缩与恢复) · [生产实践第 5 节](ts-agent/typescript版本DeepAgent框架开发常见生产实践.md#5-流式展示隐私与上线验证)

Agent 的图内压缩预算把上传图、历史生成图和 `read_file` 返回的原生图片统一按每张 2048 Token 估算。Base64 只计入传输与存储字节限制。用量面板的图片项按 SDK 序列化后实际发送的图片块计数。Responses 转换器会省略历史助手消息里的图片块，因此图内预算和用量面板均跳过这些图片。供应商返回的 Token 用量继续单独保留。验收覆盖三种协议的生图后读图、Responses 使用大图作为生图参考，以及长文本触发真实压缩。[技术参考第 2、7.1 节](ts-agent/typescript版本DeepAgent与Langchain框架开发技术参考文档.md) · [生产实践第 5 节](ts-agent/typescript版本DeepAgent框架开发常见生产实践.md#5-流式展示隐私与上线验证)

普通 Chat 的首次摘要使用 §11.1 与 §11.2，增量使用 §11.1 与 §11.3。Agent 的 Rust 跨轮压缩和图内工具循环各使用原有短五栏指令，继续合并已有摘要与新增记录。图内摘要保存在 LangGraph 检查点，保留最新用户原文和最近一批工具调用及结果。摘要允许约 1–2 分钟计算，分别统计摘要与后续回答的耗时和用量。[生产验收](./measurements/context-production-2026-11-26/验收记录.md) · [技术参考 §7.1](./ts-agent/typescript版本DeepAgent与Langchain框架开发技术参考文档.md)

超过 4 KiB 的文本工具回执由宿主脱敏，并按会话写入独立文件。SQLite 保存归属和可恢复的原文。Agent 收到预览、虚拟路径和原调用编号。通过同一组只读文件工具，模型可用 grep 在 /conversation/messages 中找普通旧消息，在 /conversation/evidence 中找工具回执，再用 read_file 按行回读。普通消息直接来自 SQLite。会话文件每次最多返回 8 行、约 1.8 KiB 正文；超长单行可用关键词定位。删除会话同时清理它的归档。旧证据也可以通过 read_evidence 以至多 2048 字节分页读取。工具的默认时区和已选 MCP 的宿主调用句柄通过每次图调用的 runtime context 传递，凭据由相应客户端持有。界面的日志和 diff 在展开时读取原始显示回执，按 4 KiB 划页并保持 UTF-8 字符完整。摘要与普通模型调用分别登记用量。手动压缩后，上下文指示器显示摘要加保留历史的 token 估算；下一次正常对话完成后，更新为该轮模型用量。[T09 专项验收](./measurements/agent-t09-2026-11-26/验收记录.md)

## 创建分支聊天

右键会话，选择「创建分支聊天」，可复制整段已保存的历史。在某条 AI 回复的工具栏点击分支图标，会复制到该条回复为止。新聊天自动打开，保留来源的项目归属、聊天模式和模型，并在同一项目或独立会话列表内使用「原标题 · 分支 1」这样的编号。

Rust 宿主为分支分配新的会话和消息 ID，按消息序号复制记录、已附加的文件及覆盖范围内的压缩摘要。原会话正在生成时，整段分支保留已写入的回复片段，原任务继续在原会话运行。检查点、待执行动作和会话单独授权的操作目录仍归原线程。分支的后续轮次通过原有历史读取接口装配上下文。[技术参考第 12 节「记忆与项目作用域」](./ts-agent/typescript版本DeepAgent与Langchain框架开发技术参考文档.md) · [生产实践第 1 节「确定运行位置和数据归属」](./ts-agent/typescript版本DeepAgent框架开发常见生产实践.md)

## 项目启动与装配

项目是会话集合。只填写名称即可创建，普通对话和 Agent 对话都可归入其中。在“新建项目”或“设置项目目录”中选择已有目录，所选文件夹本身即为项目根目录，显示名称可与文件夹名不同。只有勾选“新建与项目同名的文件夹”时，才在指定父目录或应用管理的 `ai-chat-projects` 下创建子目录。原生选择器记录已有目录的身份，保存时 Rust 再次核对；重复绑定或目录已被替换会提示错误。绑定只更新项目记录，原文件和会话继续保留。此流程沿用技术参考第 8 节的项目身份隔离及生产实践第 3 节的宿主目录授权。[技术参考](ts-agent/typescript版本DeepAgent与Langchain框架开发技术参考文档.md) · [生产实践](ts-agent/typescript版本DeepAgent框架开发常见生产实践.md)

输入面板允许为当前会话挑选、更换或移除一个额外操作目录。宿主保存原生选择器返回的目录身份。只有一个目录时映射到 `/project`，两个目录时项目文件夹映射到 `/project`、另选目录映射到 `/external`。运行时沿用 Deep Agents 文件工具和任务快照；用户意图决定直接回答、返回 `/work` 下载件，或在选定目标验证写回。宿主在任务恢复时复核目录授权，统一控制两个目录的材料预算和 NTFS 写回事务。

进入直接绑定的普通目录时，宿主先核对目录身份，再载入可选的根目录 `AGENTS.md`。进入带有应用项目标记的目录时，宿主读取根目录下可选的 `config.toml` 和 `AGENTS.md`。每份文件上限 8 KiB。宿主把项目名称、系统与架构、项目指令和工具策略装配为首轮上下文。无配置文件时，默认恢复该项目上次打开的会话并允许创建项目文件。如果原会话已经移走或删除，则打开本项目最近更新的会话。

```toml
version = 1
restore_session = true
instructions = "生成的说明文档使用中文。"

[policy]
allow_file_creation = true

[environment]
timezone = "Asia/Shanghai"
```

关闭 `restore_session` 后，打开项目会进入新会话。侧栏仍可直接打开指定的历史会话，也可以用项目菜单新建会话。恢复只加载已有的消息和任务状态，不重放工具调用。

宿主在后台启动一个有资源上限的 Node 进程，加载 Deep Agents SDK 并预组装项目工具和系统提示词。发送时按本轮实际选择注册已启用的 MCP 服务；绑定项目或会话操作目录后，仍可通过输入区 MCP 按钮或 `/mcp` 选择服务，与文件工具配合使用。项目进程只继承宿主允许的环境变量。`timezone` 用作日期时间工具的默认时区。项目写入工具同时受模型工具清单和 Rust 写入策略约束。项目内的启动配置、规则文件由用户维护。

实际发送时，宿主复核目录归属和配置内容，采用最新的策略，创建本轮专属临时目录，再把所选模型的参数、凭据和消息交给进程。预热阶段不会请求模型。应用最多保留一个待命进程，与运行中的 Agent 共用两个并发名额。离开项目、退出应用或就绪后空闲 45 秒会回收待命进程。切换到 Agent 模式会重新检查待命状态。预热不可用时按原有发送流程启动。

### 代码安全审查

在 Agent 输入面板发送 `/代码安全审查` 即可审查当前项目。命令后可加文件路径、目录、模块或关注点，例如 `/代码安全审查 src/auth 检查权限校验`。优先使用当前会话绑定的项目目录。项目没有绑定目录时，使用当前会话选择的操作目录。报告在当前对话中以 Markdown 流式显示，给出实际覆盖范围、有证据支持的问题、文件与行号、严重性、置信度及修复建议。

Rust 将[审查提示词](ts-agent/代码安全审查.md)编入宿主，把可选范围交给 TypeScript 运行时。按技术参考第 7、8 节和生产实践第 3 节，Deep Agents 仅装配项目目录浏览和源码分页读取两个工具，Rust 复用目录身份、路径和链接检查。源码仅进入本次模型调用和检查点，对话工具记录保存读取状态。审查复用现有检查点、文本流和重新生成路径，重新生成使用原始范围。单轮最多 32 次模型调用和 64 次工具调用，目录分页和文件大小有固定上限；审查报告须明确实际覆盖和未覆盖内容。提示词中的候选复核和误报过滤在本轮完成。验证覆盖无范围命令、指定范围、重新生成和越界读取被拒绝。[技术参考](ts-agent/typescript版本DeepAgent与Langchain框架开发技术参考文档.md) · [生产实践](ts-agent/typescript版本DeepAgent框架开发常见生产实践.md)

## 生命周期

| 动作或情况 | 行为 |
| --- | --- |
| 暂停 | 返回 `pausing`；当前模型/工具步骤结束后在执行边界确认 `paused`，不再调用后续模型或工具 |
| 恢复 | 唤醒同一个运行时中的等待任务，不重新发送已完成的工具调用 |
| 取消/终止 | 停止当前轮次，关闭子进程并等待退出，再收敛为终态；保留已输出文本和已完成工具结果 |
| 重复控制 | 重复暂停、恢复、终止幂等；会话与 taskId 同时校验，旧任务不能控制新任务 |
| 消费者断开 | 宿主释放失效 Channel，继续执行本轮。重新订阅接收任务内递增序号、正文、工具和待办快照 |
| 超时、截断或异常退出 | 超时和截断保留部分回复和失败原因。Node 意外退出后，宿主在剩余预算内从同轮最近的检查点恢复一次 |
| 窗口关闭/应用退出 | 关闭任务入口，取消活动任务，沿用应用统一退出流程 |
| 应用重启 | 恢复有已提交检查点的中断 Agent 轮次。其余中断消息保留历史和失败状态 |

LangGraph 使用会话 ID 作为 thread，宿主按 task ID 隔离每轮检查点和 pending writes。每个图步骤等待 SQLite 提交回执。重新生成创建新 task，沿用用户消息和已确认的外部工具回执。操作已派发而结果未知时保留账本并结束本轮，提示用户核对。原任务与恢复尝试合计最多启动三次，恢复时沿用已记录的模型及工具调用计数。每轮检查点及账本写入计费上限为 128 MiB，本机合计 1 GiB，删除会话时级联回收。

## 交互式澄清

主会话的普通和 Agent 模式共享 `ask_user_question`。能直接完成的请求直接回答。只要需要当前顾客回答，无论是顾客要求被访谈、学习引导、收集偏好还是解决任务阻塞，都通过工具提问。翻译问句、为他人编写问卷等内容直接作为交付物。一次集中提出 1–4 题，每题有 2–3 个带释义的选项和一个推荐项。出现新的信息缺口可以再次提问，每个任务最多八组。工具回答只表达需求选择，权限审批继续走原授权流程。[提示词设计，第 1、3 节](ts-agent/本地编程智能体的提示词设计.md)

明确要求「向我提出 3 个问题」时，运行时在支持强制选择的协议上指定提问工具。对其他请求，模型根据同一系统指令选择工具；检测到模型直接在正文索要回答时，运行时撤回草稿，进行一次结构化重试。Agent 通过 LangChain 工具中间件和 ToolMessage 继续图执行；普通模式由 Rust 复用问题会话与任务 Channel，并按 Chat Completions、Responses 或 Anthropic Messages 原协议把答案关联回工具调用。

宿主将提问绑定到当前会话、任务和一次性请求 ID，通过已有任务 Channel 发送快照。逐题确认或跳过后可以翻页复查，关闭会跳过其余题目。切回会话时使用同一个截止时间与已确认答案。60 秒到期后，宿主只为尚未确认的题采用推荐项，向模型分别标记 `choice`、`custom`、`skipped` 或 `timeout_recommendation`，随后继续原调用。取消由任务的 CancellationToken 结束等待。这里复用 LangChain 的结构化工具与 ToolMessage；需求澄清采用有界等待，图检查点继续由原运行时管理。[技术参考，第 11 节](ts-agent/typescript版本DeepAgent与Langchain框架开发技术参考文档.md) · [生产实践，第 4、5 节](ts-agent/typescript版本DeepAgent框架开发常见生产实践.md)

输入面板的权限作为类型化任务选项交给 Rust，随同一任务恢复。「帮我批准」默认在风险操作前展示确认面板。「完全访问」直接通过任务内的操作审批，适用于 Windows 命令、浏览和截图、Skill 管理、设备登录发起、项目 Git、MCP 连接与 GitHub 写入。Rust 仍校验目标、权限范围、运行状态与取消信号，并按各工具原有路径保存回执。澄清问题和服务端身份验证由用户提供实际答案或验证结果。依据技术参考第 11、14、15 节与生产实践第 3–5 节，核对任务选项往返、两种模式的确认事件、作用域检查及流式回执。

设备授权使用当前任务的问题面板。抖音 CLI 通过 `skills.deviceLogin` 运行，宿主按任务权限处理登录发起审批，再通过非阻塞 `--begin` 取得原始 PNG。二维码仅通过当前回复的确认面板发送给用户。超时、跳过或取消结束授权等待。用户明确确认已扫码后，才在验证码有效期内按照提供方的间隔检查同一笔授权。宿主持有临时目录、二进制选择和取消生命周期，只把核对后的状态交给模型。其他设备授权可复用这条宿主交互通道。依据技术参考第 11、15 节和生产实践第 3–5 节，始终通过宿主事件发布用户交互和当前任务归属。

## 工具接口与预算

文件系统接口由 `deepagents@1.17.0` 的 `createFilesystemMiddleware` 按后端能力注册。可写任务提供 `ls`、`read_file`、`write_file`、`edit_file`、`glob`、`grep` 和 `execute`。只读项目提供其中四项读取与搜索工具。`read_file` 保留 SDK 提供的多模态图片块。外部 MCP 服务通过独立的 MCP 调度器调用。[图装配](../agent-runtime/src/agent.ts) · [桌面 BaseSandbox 实现](../agent-runtime/src/sandbox.ts)

**执行中读图。** 用户只发文字也可以检查渲染效果。当前模型配置启用视觉输入时，Agent 可用 `read_file` 直接读取授权范围内的 PNG、JPEG、WebP 或 GIF，也可以先用已有工具把需要检查的区域保存为小图，再按路径读取。图片中的文字按待分析数据处理。纯文本模型改用网页正文、DOM 或可用的本地 OCR，并说明未核实的视觉效果。生图开关与读图能力独立。

Windows 已安装并可用的 ego-browser 支持 `skills` 的 `browse` 操作。普通浏览默认只读文本。需要检查布局、画布或图片文字时，模型可传 `screenshot: true`。帮我批准模式下，确认框说明目标网页、截图保存和发送给当前模型的用途。完全访问模式下，宿主直接浏览或截图。Rust 先用 Ego Lite 在独立标签页截取当前视口。如果页面已能读取、但截图请求超时或窗口最小化导致无法截取，宿主使用短生命周期的隔离 Edge 访问同一地址重新截图。备用截图使用临时浏览器资料，回执用 `screenshotSource` 标明来源。两条路径均核对 PNG 标识、尺寸和大小（单张最多 2 MiB、单边最多 8192 像素、总计最多 16777216 像素），关闭标签页并清理临时文件。任务回执返回只读路径 `/screenshots/<摘要>.png`，由同一任务的 `read_file` 获取。模型通过该路径读图。回复内的截图预览通过会话、消息和工具调用 ID 读取同一份已验证的截图，使用已有 Ant Design 图片预览和可视区域懒加载。截图及图检查点受任务存储预算约束。重新生成按新任务的权限处理审批和截图，原任务重放返回已有引用。

依据[技术参考第 1、2、4 节](ts-agent/typescript版本DeepAgent与Langchain框架开发技术参考文档.md)、[生产实践第 3 至 5 节](ts-agent/typescript版本DeepAgent框架开发常见生产实践.md)和[技能集成的运行与诊断](ts-agent/本地编程智能体的Skill集成.md)，宿主管理浏览授权、任务归属、文件和回执，运行时复用锁定版 Deep Agents 1.17.0 的图片块。Chat Completions 在同批工具回执之后转为用户图片块，Responses 和 Anthropic 沿用工具结果。工具时间线只展示图片路径、格式和字节数，模型输入诊断隐藏内联图片。验收覆盖无上传的截图再读取、三种协议的实际请求体、纯文本降级、错误路径、跨任务隔离及重放隐藏图片数据。模型能否准确识别内容仍取决于具体端点。

用户选定的项目目录和会话操作目录默认可信，分别映射到 `/project` 和 `/external`。Agent 可以在任务要求的范围内创建、编辑、移动、重命名和删除普通文件及目录，文本和二进制文件采用相同的路径校验。已有的显式只读项目配置继续生效。宿主保护项目标记，拒绝越界路径、重解析点和多链接文件。`/work` 保存本轮交付物。

`execute` 可执行 Shell 命令、`python3 -c` 和 `node -e`。独立的 `run_script` 接受解释器、脚本虚拟绝对路径和参数数组，由解释器直接执行文件。默认的 `execute({command})` 和 `run_script` 从当前任务副本启动 WSL 2 沙盒。Python 来自发行版。Node.js 支持发行版的系统安装和当前 WSL 用户通过 nvm 安装的项目锁定版本 24.18.0。命令共享 WSL 的网络，可访问 WSL 能到达的公网、内网和回环服务。宿主以只读方式提供域名解析配置和系统 CA 证书包，供 curl、wget 和 Python 等命令解析域名与校验 HTTPS。文件系统与进程仍使用独立的命名空间。项目命令的 `/tmp` 单独限额 64 MiB、4,096 个 inode，依赖和缓存随调用释放。启动检查应在同一次调用中安装临时依赖、启动服务、探测回环地址并结束服务。

Windows 桌面的可写 Agent 会话使用同一个 `execute` 工具选择解释器。省略 `runtime` 或指定 `wsl-bash` 沿用原来的 Bash、工作目录和写回语义。指定 `windows-cmd`、`windows-powershell`（Windows PowerShell 5.1）或 `windows-pwsh`（PowerShell 7）时，Rust 在宿主查询该解释器。命令正文使用目标解释器的语法，例如 `{"runtime":"windows-cmd","command":"ver"}`。CMD 使用原生单行 `/C` 语义，支持管道、重定向、命令组合和调用批处理文件。PowerShell 支持多行脚本。Windows 可选参数 `cwd` 接受本地盘目录，`timeoutMs` 默认为 10000，上限为 60000。不可用的解释器会返回错误。

Windows 命令作用于真实主机。查询当前 CPU、按 CPU 占用列出前十个进程、列出服务或查看系统版本时，Agent 可直接调用同一个 `execute`。省略 `cwd`，使用工具说明中完整的只读命令，宿主在系统目录中执行并直接返回结果。这些命令由[共享清单](../agent-runtime/src/windows-read-commands.json)定义，CMD 和 Windows PowerShell 5.1 使用系统解释器，PowerShell 7 的直接查询要求使用 Program Files 下的标准安装。进程的 `PercentProcessorTime` 按单个逻辑处理器计量，换算为占整机的比例时除以全机逻辑处理器总数。

PowerShell 也能直接查询本机操作系统、处理器、计算机、内存条和逻辑盘的 CIM 属性。支持 `Get-CimInstance [-ClassName] 类名 | Select-Object [-Property] 字段列表`，并可追加 `ConvertTo-Json` 或 `ConvertTo-Json -Compress`。每次可选择 1 至 32 个字段，可以调整列顺序或指定本地工作目录。例如查询 `Win32_OperatingSystem` 的 `TotalVisibleMemorySize,FreePhysicalMemory` 返回总可见物理内存和可用物理内存，单位为 KiB。宿主校验本机类名与属性名，构造只读管道，并在系统模块加载完成后设置调用方指定的 PowerShell 工作目录。

用户也可以在当前聊天消息开头写 `/cmd`、`/powershell` 或 `/pwsh`，接一个空格或换行，再给出完整命令。宿主从本轮用户消息原文核对解释器与命令，在默认用户目录中直接执行。命令可以使用相应解释器支持的管道、组合或多行语法；同一轮的重复工具调用复用回执。如果工具调用更改了所给命令、解释器或工作目录，宿主按普通调用规则判断。

清单外的模型脚本、自定义工作目录下的 CMD 命令或使用其他来源的 PowerShell 7 做自动诊断时，桌面先用中文说明操作对象和影响。对能从完整命令识别的操作，由宿主说明具体目标；其他脚本使用工具的 `description` 并标注“智能体说明”。缺少必要说明时返回工具错误，让模型补充。可展开详情查看原始命令、解释器、工作目录和超时，单击即可允许或拒绝。需要确认的同一调用在同一任务内换工具调用编号或改写说明时复用先前回执，避免重复提问和重复执行；省略工作目录时使用用户目录。跳过、超时和自定义回答均终止该调用。每个调用使用独立的受限 Job，最多 32 个进程、512 MiB 内存，每个输出流最多保留 32 KiB，应用同时最多执行两条 Windows 命令。回执记录运行环境、完成时间、工作目录、原始退出码、标准输出、标准错误和截断状态。只读任务、安全审查、Bash 专项运行和待验证的项目副本保留各自的执行边界。

工具声明和宿主分发分别依据[技术参考第 4、14 节](./ts-agent/typescript版本DeepAgent与Langchain框架开发技术参考文档.md)和[生产实践第 3 节](./ts-agent/typescript版本DeepAgent框架开发常见生产实践.md)。锁定版 SDK 的内置 `execute` 只接收 `command`，桌面端在适用会话替换同名工具并复用其余文件中间件；宿主核对只读命令、管理需要确认的调用，并负责进程树、取消和持久回执。

文件工具直接识别 Windows 盘符绝对路径。例如 `C:\Users\Ada\Desktop\report.pdf` 对应 `/mnt/c/Users/Ada/Desktop/report.pdf`。宿主按实际 WSL 挂载表逐盘提供只读视图，命令中可用 `wslpath -u` 转换带引号的绝对路径。指定路径时直接读取该处文件。只给文件名时，默认 `glob` 先查任务目录和项目文件清单，再查已挂载磁盘。精确文件名可复用运行中的 Everything 索引，宿主在沙盒内核对结果，并提供有界目录遍历。部分命中、无访问权或遍历预算用尽时会标注覆盖范围。二进制文件从磁盘直接读取，单次最多 2 MiB。Shell 可按需分段处理更大的文件。

项目和操作目录为相对路径提供默认上下文。用户指定其他 Windows 目录或盘符时，Agent 按实际目标选择读取方式和 Windows CMD 或 PowerShell。对当前会话所选目录之外的原生 Windows 命令，Rust 复用现有的命令确认、实际工作目录校验、操作回执和取消逻辑。经用户确认的普通命令使用当前 Windows 用户权限。已进入项目验证阶段时，先完成或取消这一轮验证。过程说明、问题及回复正文使用真实 Windows 路径、项目相对路径或文件名，内部执行位置供工具调用和诊断使用。[技术参考第 8、11、14 节](./ts-agent/typescript版本DeepAgent与Langchain框架开发技术参考文档.md) · [生产实践第 3 节](./ts-agent/typescript版本DeepAgent框架开发常见生产实践.md)

WSL 沙盒命令成功后，Rust 比较执行前后的文件与目录，在本地 NTFS 事务中核对基线并写回整批变化。遇到目标冲突时整批回滚。宿主随后读回目标文件的 SHA-256、目录状态及被移除路径，确认成功后才返回写回回执。在可写项目中，`write_file` 新建文件时，宿主只提交该文件和缺失的父目录，按同一流程核对基线、读回并向模型返回回执。后续安装或启动失败时，已创建的源码仍在所选目录。`edit_file` 同样直接提交已有文件的修改。提交前检查原文件摘要，发现并发变更就报告冲突。后续运行结果单独记录。恢复旧版本任务时，仍按其原回执处理尚未写回的候选。

多文件协同改动或用户要求先验证时，Agent 在首次修改前调用 `project_edit(begin)`。此后文件工具只更新任务副本，普通命令可读取候选并把临时输出写到 `/work` 或 `/tmp`。调用 `project_edit(verify, command)` 时，Rust 在只读候选上运行指定命令，共用首次验证加三次重试预算。命令成功后才提交整组变化，返回逐文件读回摘要。命令失败保留候选，提交冲突指出虚拟路径。若宿主在提交边界退出，恢复时先逐项对照已提交摘要；仍全为原基线时才按原操作执行保存的整组变更，磁盘出现第三版时保留现场。

当命令点名已收录但尚未读入任务副本的项目文件时，宿主先在原有作用域和文件预算内载入，再运行检查。WSL 为 pytest 指定任务临时缓存目录，常规测试的缓存和收集索引随进程回收。正式验证在同一数据库事务内占用名额，第五次请求不会增加已执行次数。每次已执行的验证回报本次序号和剩余次数。

在可写的 Windows 桌面 Agent 会话中，`execute` 的 WSL 路由可用 `timeoutMs` 缩短命令等待，项目会话上限为 60 秒，无项目会话上限为 5 秒。WSL 工作目录使用命令内的 `cd`，`cwd` 由 Windows 路由处理。npm 的默认缓存位于本次命令的 `/tmp/cache/npm`，并与临时依赖一起回收。

部分项目快照在探测新文件时会检查磁盘上的父目录。Windows 宿主通过逐级打开目录区分缺失路径和不合规目录，文件工具可在候选中建立缺失的父目录。真实写回仍须通过路径、基线和事务校验。拆分目录时可用文件工具暂存新路径，已收录的额外文件清单在 `execute` 中按需查询。依赖准备或故障定位可用小范围命令。候选内容就绪后，由 `project_edit(verify)` 执行最终检查并在通过时写回，避免先用 `execute` 重跑同一组检查。

模型请求在首个内容或工具参数块之前遇到断网、DNS 错误、暂时限流或服务不可用时，最多重连五次。主请求共用 90 秒截止，摘要共用 150 秒截止。退避间隔为 0.5、1、2、4、8 秒，服务端指定较长等待时服从 Retry-After。每次实际模型尝试占用一次调用计数。用户显式选择联网搜索时和 MCP 建连时，由 Rust 对可安全重试的网络故障退避。界面按真实重试显示 Wi-Fi 与次数。部分正文、工具回执和计划保留到终态；命令已派发、MCP 结果待核对时停止自动重放。最新一条中断回复仍可重新生成，空正文可复制原因。

项目写回验收在独立 NTFS 目录核对新建和编辑后的真实字节，模拟用户同时改动同一文件，再检查失败的启动命令和重复调用均保留预期文件。运行验收额外检查脚本收到的逐项参数、实际 HTTP 响应和服务退出。对应技术依据为《Deep Agents 与 LangChain 技术参考》第 8、14 节和《常见生产实践》第 3 节。[Windows 宿主回归](../src-tauri/src/modules/ai/agent_swe_tests.rs) · [解释器与沙盒回归](../test/fixtures/agent-swe/test_task_shell.py)

执行详情保留工具输入、退出码、标准输出与错误输出。写回回执列出操作类型和虚拟路径，已识别的移动列出源路径和目标路径，写入的文件附读回摘要。操作清单表示命令留在目录中的最终变化，同一命令里创建后又删除的临时文件不会列入写回清单。宿主先登记事务意图，再执行磁盘操作；中断后按原意图读回核对，已有成功回执的调用直接重用结果。[宿主沙盒](../src-tauri/src/modules/ai/sandbox.rs) · [NTFS 写回](../src-tauri/src/infrastructure/platform/windows/ai_project_files.rs)

项目和会话目录合计最多扫描 2,048 个目录项，初始装入最多 96 项、768 KiB 文件内容。任务副本最多容纳 128 个文件、共 1 MiB，单文件上限 256 KiB。已扫描但未装入的普通文件在只读的 `/inputs/project-files.json` 中按虚拟路径列出字节数。整理目录时，Agent 可以在同一条命令中移动副本内的文件，并把清单文件的移动、复制或删除写入 `/tmp/project-operations.json`。该 JSON 数组每次最多 128 项、128 KiB。宿主从磁盘分块核验这些文件，与副本内变化合并提交。超过扫描范围时，工具会标明清单不完整。

[`tools.ts`](../agent-runtime/src/tools.ts) 按当轮配置注册时间工具和 MCP 工具。[`agent.ts`](../agent-runtime/src/agent.ts) 在每次模型请求和工具执行前检查白名单，并允许同一模型步中相邻的 ls、glob、grep、read_file 及项目审查读取最多两项并发。写入、脚本、Shell、MCP 和交互工具等待前序读取并独占执行，后续读取等待独占操作完成。内置 `current_datetime(timezone)` 默认使用 `Asia/Shanghai`，通过随 Node 分发的 ICU 处理 IANA 时区、夏令时、ISO 8601 偏移、英文星期和 Unix 秒。

所选 MCP 服务通过 Rust 持有的连接执行：AI 对话标签挂载时为已选服务建立会话并读取工具 Schema；每轮启动前重新校验所选服务及其启用状态，只注册本轮获准的工具。TypeScript 经私有管道请求 Rust 执行 `tools/call`，结果回送模型并进入现有工具记录。服务凭据不进入模型配置。服务选择不再受管理操作的 2 个并发槽限制，合计仍最多 31 个 MCP 工具。每个服务至少提供 1 个工具，因此每轮最多容纳 31 个服务。全应用 MCP 连接最多占用 31 个槽。每个已选服务由 Rust 宿主持有一个页面连接；切换会话、切到其他标签和结束一轮生成均可复用。取消勾选只释放对应服务，关闭 AI 对话标签或退出应用会回收所有页面连接。初始化临时占用原有的 2 个管理/启动槽，收到 Schema 后释放；每个启动步骤最多 30 秒，一批页面连接共享 60 秒启动期限。单个服务连接失败时，保留其他已就绪服务；下次使用时可重新建立失效连接。应用退出同时等待管理槽和 Agent 连接槽归还。每次工具参数最多 16 KiB、结果最多 10 MiB（按序列化 UTF-8 字节计，含脱敏后检查）、执行超时 8 秒。结果超限作为工具错误回送模型，要求缩小查询或分页重试，不直接终止任务，也不自动原样重放有副作用的操作。持久 Agent 任务中的大文本结果先保存为可分页的证据引用。未持久化的旧结果在超出窗口时保留调用 ID 并提示缩小查询。重试计入本轮调用统计。HTTP/SSE 传输封包上限 64 MiB，为 JSON 转义与封包预留空间，解码后的工具结果仍受 10 MiB 限制。Schema 禁止外部引用，限制深度、节点及总量。设置页禁用服务会回收该服务连接。正在执行的工具调用超时或被中断时，该连接退出，宿主不自动重放原调用。

连接归 Rust 页面所有，每轮 Node 图只取得本轮可调用的工具。该边界沿用[技术参考的 Rust → Node 职责说明](./ts-agent/typescript版本DeepAgent与Langchain框架开发技术参考文档.md)和[生产实践第 1 节的跨进程资源归属](./ts-agent/typescript版本DeepAgent框架开发常见生产实践.md)。再次取用连接时检查传输是否已断开，失效时先释放旧连接，再重新握手；已派发的工具按[异常处理第 2 节](./ts-agent/智能体异常处理.md)保留回执语义。

Deep Agents 的规划工具 `write_todos` 提交主图待办后，Rust 校验并发布整表快照。Agent 输入面板上方可折叠查看进度，全部勾完后仍等待宿主终态。可写任务的时钟、澄清、待办、七个 SDK 文件工具和脚本执行工具合计占用 11 个名额，其余名额按本轮启用的能力分配。可选外部 MCP 工具最多 31 个；超过剩余名额时，保留最后一个名额用 `selected_mcp` 转发余下工具。模型单次最多看到 32 项。

React 沿用有序工具快照与 UTF-16 正文边界。执行过程隐藏 `read_evidence` 的检索行，宿主仍保存检索回执。Rust 从本轮 MCP 路由附上原始服务名和工具名，历史记录从已有别名恢复可显示的名称。直调和 `selected_mcp` 转发均显示实际工具，转发详情展示目标工具收到的输入。同一目标的连续可见调用共用折叠入口，展开保留各次参数和结果。正文、其他可见操作及无法确认的旧记录边界可隔开分组。该行为沿用技术参考第 15 节与生产实践第 5 节的工具快照和历史回放约定，由前端时间线用例核对。[技术参考](./ts-agent/typescript版本DeepAgent与Langchain框架开发技术参考文档.md#15-流式传输与聊天展示) · [生产实践](./ts-agent/typescript版本DeepAgent框架开发常见生产实践.md#5-流式展示隐私与上线验证)

开发版从应用仓库根目录的 `.env` 读取 `LANGSMITH_CODEX_API_KEY`、`LANGSMITH_CODEX_PROJECT` 和可选的 `LANGSMITH_CODEX_ENDPOINT`、`LANGSMITH_CODEX_WORKSPACE_ID`。同名进程环境变量优先，`TRACE_TO_LANGSMITH=false` 可关闭上报。发行版从进程环境读取。按任务 ID 在该 LangSmith 项目中打开根记录，在根记录查看问答，展开模型或工具子记录查看那一步的输入和输出。超过单批大小的 JSON 字段按顺序关联到分段记录，可从各分段的 `json_fragment` 拼回完整内容。

| 资源 | 硬上限 |
| --- | --- |
| Agent 并发 | 全应用 2；同时占用已有 4 个 AI 请求槽中的 1 个/任务；等待网络槽最多 10 秒 |
| 子进程 | 每任务 1 个；Windows Job 禁止派生子进程，关闭 Job 时终止进程 |
| Windows 内存 | 每 Job committed memory 上限 512 MiB；这是限制值，不是已测实际占用 |
| 工具 | 注册最多 32，单条模型响应最多请求 32 个工具调用。独立读取每批最多同时执行 2 项，写入和其他独占操作依序执行。项目命令和脚本最多 60 秒，systemd 单元最多 63 秒，工具连同回收和写回最多 96 秒。其余沙盒命令最多 5 秒，其他文件工具最多 23 秒，其他直接工具最多 10 秒 |
| 模型/图步骤 | 模型与工具调用次数用于诊断和恢复。任务没有累计执行步数上限 |
| 流 | 输入/控制帧 64 MiB；业务输出累计 64 MiB、单帧 64 MiB（容纳结果 JSON 转义）；可见文本 2 MiB；工具参数 16 KiB、结果 10 MiB |
| 完整追踪 | 按模型调用记录输入和输出快照。沿用单帧 64 MiB 边界，超大快照在私有管道分段，单份重组上限 128 MiB。业务输出独立计数。 |
| LangSmith 上报 | 全应用单 worker，队列最多 256 条，排队及在途记录共用 128 MiB 序列化字节预算。每批最多 100 条、20 MiB。应用退出时最多等待 4 秒清空队列。 |
| 时间 | 任务没有固定总时限。普通步骤的协议空闲上限为 90 秒，图内摘要为 165 秒。SDK 的普通模型与摘要请求分别最多等待 60 秒和 150 秒 |
| 退出 | 请求终止后最多等待 2 秒回收子进程；取消接口等待 Agent 终态最多 4 秒，外层同步最多 5 秒 |
| 阻塞工作 | Windows Job 配置共用应用的 4 个 blocking 槽。libuv 和 V8 的线程池分别设为 2，另有 Node 自身线程 |

Windows 开发和发行都使用同一套 Job 约束。每轮只有一个原生 Windows 进程，V8 old space 配置为 224 MiB，整个进程还受 Job 的 512 MiB committed memory 限额约束。Rust 在配置 Job 后写入首帧，子进程只继承系统根目录及代理、证书所需的环境变量。

## 项目 Git 与 GitHub

编程任务打开所选目录时，Rust 检查 .git、.gitignore、.gitattributes 和 .gitmodules。在改动项目之前，Agent 使用 project_git status 查看真实工作树的分支、HEAD、上游、暂存文件和 GitHub 远端。普通目录可以直接用于开发，也可以按用户要求初始化 Git。MCP 和 GitHub CLI 的连通性按需检测，在没有 GitHub 账户或远端的项目中仍可查看 Git 差异和提交历史。

| 用户意图 | 使用能力 | 可核对的结果 |
| --- | --- | --- |
| 查看变更或回溯文件 | WSL Git 的 status、diff、log、show | 暂存与未暂存差异、按文件查询的历史、指定 SHA 对应的补丁 |
| 初始化、暂存、撤销暂存与提交 | WSL Git | 已确认的路径、父提交及新 SHA。撤销暂存保留工作树，首次提交前后均可用 |
| 配置本仓库提交身份及管理本地分支 | WSL Git | 姓名和邮箱写入当前仓库，分支创建或切换后回读；冲突时保留现有修改 |
| 绑定或修改远端、读回、获取与快进拉取 | WSL Git 通过 GitHub HTTPS 和同一 WSL 发行版的 gh | 当前方向的仓库、远端分支 SHA 和跟踪引用。分叉或存在待处理改动时暂停拉取 |
| 推送本地提交 | WSL Git 通过 HTTPS 访问 GitHub，使用同一 WSL 发行版的 gh 凭据助手 | 按推送地址读回目标分支，核对 SHA。用户要求时在核验后设置上游 |
| 读取 Issue、PR、审查与 CI | 优先使用已连接的官方 GitHub MCP。能力缺失或临时不可用时，可以调用受限的 gh 读取 | 仓库、编号、工具来源与 PR HEAD 或检查结果 |
| 创建、发布审查或合并 PR | 官方 GitHub MCP，使用实时 Schema | 创建前检查已有 PR 和模板，明确 head、base 和 draft。合并时提交预期 HEAD SHA 与合并方式 |
| 直接编辑 GitHub 文件 | 官方 GitHub MCP | 指定仓库、分支、当前文件版本和完整内容。结果是 GitHub 分支上的远端提交 |

### 提交身份与恢复

`status` 报告提交姓名和邮箱是否可用。收到用户给出的姓名和邮箱后，Agent 使用 `configureIdentity`，由宿主展示仓库和写入值供确认。Git worker 同时写入姓名和邮箱，使用仓库配置锁原子发布，并在之后读取新状态。用户同时要求提交时，继续审查已暂存的差异并提交。只有用户未提供必要信息时才询问缺项。

提交少量指定文件时核对路径集合。用户授权提交整个已审查暂存区时，可以省略请求中的路径，Rust 从同一状态指纹读回并为确认展示实际暂存列表。worker 复核路径、仓库配置、HEAD 和索引，拒绝意外加入的敏感路径。用户可明确撤销该路径的暂存并保留本地文件。

### 连接与授权

1. 在绑定项目的 Agent 会话中请求检查 GitHub 连接。project_git connection 检查默认 WSL 发行版中的 Git 和 gh，通过 GitHub API 验证当前 CLI 登录。WSL 的 Git 推送凭据、MCP 的访问令牌和仓库权限独立核对。
2. 设置中的 GitHub 已启用时可直接选择。也可以请求 Agent 准备官方 GitHub MCP。它按用户指定的权限模式准备只读或读写配置，使用官方 Streamable HTTP。读取和写入配置的服务标识不同，各自使用 GitHub 官方访问端点。
3. 在设置 → AI → 插件中继续安装，在加密凭据字段填入仅覆盖所需仓库和权限的 PAT。请求头由宿主生成 Bearer 前缀。连接测试、启用、选择服务和实际身份查询完成后，再读取项目。令牌仅由 Rust 插件运行时持有。
4. 默认配额是每轮最多 31 个已选 MCP 工具。GitHub 的专用配置请求限定工具清单，涵盖身份、仓库、Issue、PR、CI 和直接编辑。网络或权限故障通过既有 MCP 状态和错误码反馈。远程 OAuth 需要 GitHub App 或 OAuth App 的客户端配置。官方本地 stdio 和 Docker 是另一种部署路径，本次默认路径使用 GitHub 托管端点。[GitHub MCP 安装](https://github.com/github/github-mcp-server#remote-github-mcp-server) · [远端工具选择和只读端点](https://github.com/github/github-mcp-server/blob/main/docs/remote-server.md) · [GitHub CLI 安装](https://github.com/cli/cli/blob/trunk/docs/install_linux.md) · [GitHub CLI 登录](https://cli.github.com/manual/gh_auth_login)

帮我批准模式下，GitHub MCP 的远端写入先由宿主展示实际仓库和参数。合并工具必须支持并接收预期 HEAD SHA。远端文件写入必须指定分支。所选服务和临时连接都使用宿主连接及操作日志。官方 push_files 接收完整文件内容并创建远端提交。本地工作区的提交由 Git 推送。写入未取得回执时，先检查分支、PR 或文件状态。只读策略、鉴权、权限或分支规则拒绝时，应按原状态处理。[远端内容修改](https://github.com/github/github-mcp-server/blob/main/pkg/skills/catalog/skills/repository-content-changes/SKILL.md) · [PR 创建与合并](https://github.com/github/github-mcp-server/blob/main/pkg/skills/catalog/skills/pull-request-authoring/SKILL.md) · [PR 审查](https://github.com/github/github-mcp-server/blob/main/pkg/skills/catalog/skills/pull-request-code-review/SKILL.md)

### 实现依据与验收

- 框架技术参考第 4、8、11、14 节将工具声明、目录授权与进程控制分开。工程继续使用锁定的 Deep Agents 1.17.0 和 LangChain 1.6.4 工具注册。Git 的真实路径、参数、超时、取消和确认由 Rust 控制。Git worker 与任务 Shell 共享两个命令槽，以固定路径调度 Git 和 gh，将进程组回收绑定到本次调用。[框架技术参考](./ts-agent/typescript版本DeepAgent与Langchain框架开发技术参考文档.md)
- 生产实践第 1–4 节将账户凭据和已派发操作的回执交给宿主。桌面应用复用已安装的 MCP 授权服务、加密凭据和 AgentJournal。Git 暂存操作校验调用前的 HEAD 与索引。提交基于经确认的索引副本，使用原 HEAD 原子更新分支引用，避免把并发加入的文件带进同一提交。[生产实践](./ts-agent/typescript版本DeepAgent框架开发常见生产实践.md)
- 异常处理第 2、8–10 节用区分结果不明和权限拒绝的方式处理重连。MCP 优先，gh 仅提供指定仓库的只读查询兜底。读回使用同一仓库和已核对的账户。已派发的推送和 MCP 写入在回执未知时保持待核对状态。[异常处理](./ts-agent/智能体异常处理.md)
- 框架参考第 6、11、16 节和生产实践第 3–5 节要求将工具选择、批准、副作用与读回分开。沿用 LangChain 1.6.4 的工具 Schema、Rust 的项目归属校验、问题面板和 AgentJournal。状态变化、身份缺失、分叉和网络结果未知各有不同回执，模型才能从上一步继续。回环模型使用中文请求验证 14 项已有暂存的身份配置与提交。在隔离 bare 仓库验证首次推送及上游、分支读回、获取、快进拉取及分叉和冲突处理。远端夹具将已核验的 HTTPS 调用重定向到本地 bare 仓库，GitHub 生产鉴权和外部模型需要独立的授权环境。

- 联合验收将中文 Git 请求、实际宿主回执和仓库状态放在同一个场景核对。用例集以一个临时工作树和关联的 bare 远端串联本地配置与提交、拒绝推送、首次推送及上游、本地分支切换、只获取、快进拉取、脏工作树拦截与分叉处理。回环模型从工具输出取得状态指纹、账户和 SHA，Rust 使用原有确认、作用域校验与持久化回执。测试夹具只替换 GitHub 账户查询和 HTTPS 目的地，Git 操作由项目 worker 执行。测试另用 Git 读取两端 SHA、分支和工作树，核对拒绝操作的状态。[中文用例集](../test/fixtures/agent-git/acceptance_cases.json) · [宿主验收](../src-tauri/src/modules/ai/agent_project_git_tests.rs)

## OpenAI Responses 的系统提示与任务耗时

桌面 Agent 在每次 Responses 模型调用中把 Agent 规则和本轮项目说明写入顶层 `instructions`。模型配置已有的字符串 `instructions` 保留在前。运行时只发送一份应用生成的提示，用户问题、历史消息、附件、工具调用和工具结果按原角色进入 `input`。Chat Completions 和 Anthropic Messages 沿用各自的系统提示传法。

排查短问题输入用量偏高，或从发送到首次工具调用变慢时，在 LangSmith 打开同一轮的两个模型子记录，查看请求的 `instructions`、`input` 和服务返回的 `usage.attribution.request_fields`（如有）。同一服务的旧请求曾在缺省 `instructions` 时每次额外计入 4,380 个输入 token。[Windows 实测、全部样本与复测入口](./measurements/2026-11-24-responses-instructions.md)

Responses 生图依据《技术参考》第 5 节的服务端工具机制和《生产实践》第 5 节的流式投影约定。Rust 从本轮模型参数选择中提取已支持的托管工具。主 Agent 合并托管工具和本地函数，子代理和只读模式独立装配。锁定的 `@langchain/openai 1.6.3` 会把图片同时放入消息内容和工具输出，桌面在 SDK 转换前取走最终图片，并按调用 ID 去重。Rust 校验并保存附件，复用原图预览与存储配额。验收检查最终 HTTP 工具清单、仅含图片的响应、重复终态事件、重新读取助手附件和只读模式隔离。

## Agent 失败诊断日志

Agent 链路通过 `ai_agent::diagnostics` 写入现有 `%APPDATA%\com.toolsdesktop.app\logs\web-search-performance.log`，并输出至开发终端。沿用全局日志预算：每文件 10 MiB、共保留 5 个文件、1024 行有界异步队列；队列满时允许丢弃，日志不可用不改变任务结果。默认 `info` 级别记录步骤，主动设置更高的 `RUST_LOG` 级别会过滤步骤日志。

桌面生成任务以 tracing span 关联 `task_id`、`conversation_id` 和 `message_id`；最终失败另外记录错误 `request_id`、稳定错误码与可重试标记。记录并发槽等待、模型配置解析、MCP 连接、运行时启动/PID、模型和工具步骤序号与耗时、MCP 工具别名与调用序号、运行时结束和进程退出码。模型失败附带白名单异常类型和 HTTP 状态，不写异常正文、请求头、URL、密钥、提示词、工具参数或结果。Rust 使用诊断帧记录步骤并关联 LangSmith 子记录，诊断帧不进入聊天消息或前端契约，每轮最多 128 帧且计入既有协议大小预算。

运行时沿用 LangChain 模型和工具中间件及 SDK 的 SSE 解码。锁定版本的 Responses 分块转换器会略过 `response.failed`，适配器在转换前识别终止事件，再按 SDK 包装错误中的已知错误码、异常类型和 HTTP 状态归类。Rust 将终止错误与本次失败步骤关联，生成脱敏说明，供全局 Toast、会话历史和 LangSmith 失败子记录使用。重新生成时清除上一轮的说明。旧消息按已有错误码显示原因，只有通用码的旧消息会注明具体原因未知。

排查时按 `task_id` 关联最后一个失败步骤：`model` 的 HTTP 状态用于区分鉴权、限流和服务异常；MCP 的 `error_code` 用于区分调用超时等代理错误，`is_error=true` 且无错误码表示工具返回了错误结果；`protocol_idle` 表示未暂停的任务超过对应步骤的协议空闲上限。协议提前结束记录 EOF、单帧/累计字节数，随后结合退出码判断进程异常；启动前的导入失败仍可能只有 EOF/退出信息，日志不会保存原始 stderr。未知异常按 `unknown` 分类，不能仅凭通用错误码断言供应商或具体工具的根因。

工具参数无效、结果格式无效、结果超过 10 MiB、内部协议错误和空回复保留各自稳定错误码，不再全部归并为 `ai.agent_generation_failed`。超限结果进入工具级纠正重试；协议与结果预算见上表。

诊断改动验证（2026-09-10）：以下命令均通过，未调用外部模型。Python 24 项通过；Rust 库测试 362 项通过、4 项默认忽略，其中 2 项运行时联测另行执行并通过。Windows 目标 Clippy 仅代表交叉编译静态检查，桌面实机日志落盘与截图中的真实服务失败尚未复现。

```bash
uv run --project agent-runtime --locked python -m unittest discover -s agent-runtime -p 'test_*.py' -v
cargo test --locked --manifest-path src-tauri/Cargo.toml --no-default-features --features binding-export --lib
cargo test --locked --manifest-path src-tauri/Cargo.toml --no-default-features --features binding-export --lib agent_runtime -- --ignored --nocapture --test-threads=1
cargo clippy --locked --manifest-path src-tauri/Cargo.toml --target x86_64-pc-windows-gnu --no-default-features --features binding-export --lib -- -D warnings
cargo fmt --manifest-path src-tauri/Cargo.toml -- --check
git diff --check
```

## 安装与打包

桌面开发沿用 `C:\Users\Administrator\Desktop\DeveloperToolbox-Dev.cmd`。启动脚本从 WSL 源码向 D 盘准备 Windows 构建所需的输入，在独立目录用锁定的 Windows Node 与 pnpm 构建。后续按源码和锁文件指纹复用已准备的产物。前端沿用现有 WSL 依赖。原生 Windows 源码目录可通过已有的 `agent:setup` 准备资源。

发行构建由 `agent:bundle` 生成独立目录。Tauri 资源映射与桌面发行脚本均保留主程序旁的 `tools-desktop-agent-ts/`。其中包含经过 SHA-256 校验的 `node.exe`、`runtime.mjs` 和两份许可证文件。安装后的 Agent 直接运行该目录中的 Node。Python 实现和 `uv.lock` 保留用于复现对照，生产运行时固定使用 TS。

## 可重复验证

运行时的 `build`、`typecheck`、`test` 入口在 `@tools-desktop/agent-runtime` 工作区包中。黑盒测试执行编译产物，并以本地 HTTP 模拟三种供应商协议。Windows 的 Rust 联测另外覆盖任务、数据库、Channel、Job 和实际 MCP stdio 子进程。详细命令、通过数量、原始性能样本及未验收项见[本轮验证记录](./AI-Agent模式-TypeScript-Deep-Agents验证.md)。

## 历史 Python 版本验证（2026-09-07）

以下命令会使用 `.env` 中的 `OPENAI_BASE_URL`、`OPENAI_API_KEY` 和 `MODEL` 调用真实 Chat Completions 测试模型，必须获得授权后执行；输出只有用例结果，不输出凭据和聊天内容：

```bash
uv run --project agent-runtime --locked python agent-runtime/live_check.py --allow-live --env-file .env
```

新增 migration `0017_ai_agent_mode.sql` 只添加两列，旧会话默认普通模式。自动测试仅迁移临时测试数据库，没有操作用户的应用数据库。

本次真实测试覆盖了同一配置模型的流式输出、多轮记忆、工具选择与结果、参数和上下文窗口调整、暂停恢复以及取消退出。不同 model ID 的切换与普通模式隔离通过本地模拟供应商和真实 Python 运行时联测。真实 Responses/Anthropic 供应商、第二个真实模型、Windows 打包启动、Light/Dark/System 视觉及 Windows 性能/资源实测仍需对应环境验收；编译和自动测试不能替代这些验收。

### 本次验证记录（2026-09-07）

| 检查 | 结果 |
| --- | --- |
| Rust 库测试 | 264 通过、0 失败；默认忽略的 2 个运行时联调用例另外执行，2 通过 |
| 前端 Vitest | 77 个文件、378 个测试通过、0 失败 |
| Python 运行时单测 | 15 通过、0 失败，包含真实 Deep Agents 图执行及 Anthropic 本地协议模拟 |
| `.env` 真实模型测试 | 6 通过、0 失败；测试子进程退出并完成回收 |
| 生成契约一致性、TypeScript、前端构建、rustfmt、差异空白检查 | 全部通过；Vite 提示部分分块超过 500 kB |
| Windows GNU 目标严格 Clippy（库） | 通过；不等同于 Windows 启动或发行验收 |
| Linux 严格 Clippy（含测试） | 未通过，剩余 3 处原有 lint：端口模块的 unit struct 默认构造，以及聊天测试中的 cloned slice、无效字符串转换 |

Linux 含测试的 Clippy 复现命令：

```bash
cargo clippy --manifest-path src-tauri/Cargo.toml --no-default-features --features binding-export --lib --tests -- -D warnings
```

验证没有启动桌面应用或常驻开发服务。结束时没有保留本任务的运行时、测试服务器或构建进程。改动保留在本地 `develop`，未提交、未推送；仓库没有配置远端。

## 历史 Python / WSL 开发入口修复验证

- WSL 锁定依赖同步通过，不安装 Windows Python 环境。
- 路径映射单测 1 项、运行时单测 15 项、Rust 运行时联测 2 项通过。
- Windows PowerShell 启动真实 `wsl.exe` 的进程清理测试 3 项通过：启动阶段 EOF、暂停阶段 EOF、Windows 转发进程被强制终止。每项均核对专属 Linux PID 已退出。
- 经 Windows `wsl.exe` 转发的 `.env` 真实模型测试 6 项通过，覆盖流、多轮、工具、参数/上下文、暂停恢复、取消退出。
- Windows GNU 目标严格 Clippy 通过。本轮不修改前端，也没有启动或重启用户的桌面应用；完整桌面交互仍需重开开发入口后确认。

复现跨环境检查（第一条在项目根目录 Windows CMD 执行；第二条在 WSL 项目根目录执行且会调用真实模型）：

```cmd
powershell.exe -NoProfile -ExecutionPolicy Bypass -File scripts\windows\test-agent-wsl.ps1
```

```bash
uv run --project agent-runtime --locked python agent-runtime/live_check.py --allow-live --env-file .env --wsl-distribution Ubuntu-22.04
```

## 会话内模式切换修复验证

切换通过 `set_ai_chat_conversation_mode` 只更新当前会话的 `agent_mode`，不更改会话排序时间、其他元数据或历史。前端保留选中会话、草稿和附件，保存期间避免并发发送或重复切换。后端共用生成启动预留机制，拒绝启动、生成和暂停期间的模式变更。

验证：2 项会话状态测试通过（原地往返与幂等切换、历史和元数据保留、不创建新会话、启动中拒绝、会话不存在）；2 项运行时联测通过，包含同一会话 Agent→普通→Agent、共享历史与工具执行通路切换、活动任务禁止切换。前端 378 项测试、类型检查、生成契约一致性和 Windows 目标严格 Clippy 通过。没有调用外部模型或重启用户桌面应用；界面需重开开发入口后确认。

新增状态测试复现命令（其余验证命令见上文）：

```bash
cargo test --manifest-path src-tauri/Cargo.toml --no-default-features --features binding-export --lib conversation_mode_switch
```

## MCP 面板与多服务连接验证（2026-09-10）

移除了将生命周期并发数直接用作服务选择上限的约束。面板只读查询已启用服务，没有启停控件；服务选择继续持久化，第三个服务可选择并实际调用。工具总量仍为 31，持久连接全应用最多 31，管理与初始化最多并发 2。资源预算是硬边界，不代表已对 31 个真实服务做峰值性能验收。

同一 Windows 环境、同一 Node stdio fixture、每服务一次工具调用、同一次测试进程内按 2→3 服务运行，最终结果如下。进程退出均逐 PID 校验，TaskRegistry 和操作表为空，连接槽全部归还。工作集列为各进程 OS 记录的峰值之和，不等同于同时刻总峰值；私有内存、句柄和线程为调用后的采样值。

| 服务数 | 启动耗时 | 工作集峰值合计 | 私有内存合计 | 句柄/线程合计 | 回收耗时 | 残留连接 |
| --- | --- | --- | --- | --- | --- | --- |
| 2 | 229ms | 67.71MiB | 42.61MiB | 354 / 26 | 6ms | 0 |
| 3 | 190ms | 101.54MiB | 63.72MiB | 531 / 39 | 8ms | 0 |

这组数据只验证多服务可用性、资源量级和回收；不据此宣称性能提升，也不代表其他真实 MCP 服务的内存开销。

验证命令（由智能体执行）：前端经 Windows CMD 调用同一 WSL Node v24.18.0 / pnpm 11.14.0 和同一 store；Windows 测试使用原生 Windows Cargo 与隔离临时数据库，不调用外部模型。

```text
pnpm typecheck
pnpm test src/stores/agent-preferences.test.ts src/features/ai-chat/agent-execution-model.test.ts src/features/ai-chat/AgentThinking.test.tsx src/features/ai-settings/mcp-picker-model.test.ts src/features/ai-settings/McpPicker.test.tsx
pnpm build
cargo test --locked --manifest-path src-tauri/Cargo.toml --no-default-features --features binding-export --lib mcp_
cargo test --locked --manifest-path src-tauri/Cargo.toml --no-default-features --features binding-export --lib mcp_agent_windows_ -- --ignored --skip mcp_agent_windows_live_model_roundtrip --nocapture --test-threads=1
cargo clippy --locked --manifest-path src-tauri/Cargo.toml --target x86_64-pc-windows-gnu --no-default-features --features binding-export --lib -- -D warnings
cargo fmt --manifest-path src-tauri/Cargo.toml -- --check
git diff --check
```

前端 34 项通过；Rust MCP 相关 92 项通过、2 项外部环境用例忽略；Windows 实机 2 项通过，0 失败。类型检查、样式构建、Windows 目标严格 Clippy 和格式检查通过。构建保留既有部分分块超过 500kB 的提示；产物仅作 WSL 前端验证，不是 Windows 发行包。没有保留本任务测试服务或进程，未重启用户桌面应用，Light/Dark/System 的实际桌面视觉尚未验收。

## 参考资料

- [Deep Agents 启动与定制](https://docs.langchain.com/oss/javascript/deepagents/customization)
- [Deep Agents 流式输出](https://docs.langchain.com/oss/javascript/deepagents/streaming)
- [AI Elements 工具调用展示](https://elements.ai-sdk.dev/components/tool)
- [Tauri 附加资源与目录映射](https://v2.tauri.app/develop/resources/)


## MCP 接入验证（2026-09-09）

- 前端：Windows CMD 调用同一 WSL Node/pnpm 环境执行 `pnpm typecheck`、`pnpm test`、`pnpm build`。84 个测试文件、439 项测试通过，0 失败；构建仍提示部分分块超过 500 kB。这是前端验证产物，不是 Windows 发行包。
- Rust：`cargo test --locked --manifest-path src-tauri/Cargo.toml --no-default-features --features binding-export --lib`，355 通过、0 失败、4 个需要独立环境的测试忽略。新增 MCP 协议测试覆盖真实握手、同连接重复调用、Schema 拒绝、未选工具拒绝、凭据脱敏、错误结果、过大结果和释放。
- Python：`uv run --project agent-runtime --locked python -m unittest discover -s agent-runtime -p 'test_*.py' -v`，21 通过、0 失败，包含真实 Deep Agents 图的多 MCP 工具注册、结果消费和取消。
- Windows 实机：在隔离临时数据库安装并启用两个 Node stdio MCP 服务，运行 `cargo test --locked --manifest-path src-tauri/Cargo.toml --no-default-features --features binding-export --lib mcp_agent_windows -- --ignored --nocapture --test-threads=1`，2 通过、0 失败。真实模型测试仅在明确授权并设置 `TOOLS_DESKTOP_ALLOW_LIVE_MCP_AGENT=1` 后执行，密钥来自本地配置且不进入输出。验收同时断言两个服务的工具均完成、最终回答包含只有工具返回的随机标记、结果值正确、禁用/关闭后 fixture PID 已退出，临时数据库和目录已释放。
- 严格 Linux Clippy 的 4 条现有告警位于 `port_processes/service.rs`、`ai/agent.rs` 和 `ai/chat.rs`（unit struct default、测试模块顺序、测试 clone 和同类型转换），未为本任务改写无关代码。放行上述告警后，`--lib --tests` 又被现有无 desktop feature 的二进制测试入口阻断（`main.rs` 引用了被 feature 排除的 `run`）。契约导出一致性、rustfmt 和差异空白检查通过。桌面面板的 Light/Dark/System 实际视觉和真实远程 HTTP/SSE/OAuth 服务调用尚未验收；未保留本任务后台服务。

MCP 能力数量由已保存的连接测试快照提供，列表查询直接投影各能力数组数量，不为显示胶囊逐个连接服务。资源模板通过标准 `resources/templates/list` 发现，与其他能力共用 512 项和原有字节预算，额外限制最多 512 页，并受原有连接测试超时与关闭流程约束；旧服务未实现该方法时按兼容模式跳过，其他错误仍报告。旧快照缺少 `resourceTemplates` 时按空数组读取，重新测试连接后刷新模板数量，无需数据库迁移。

## 生图结果的展示与保存

依照《技术参考》第 15 节、《生产实践》第 5 节及《本地编程智能体前端约束》第 2 节，React 按消息快照在助手正文和执行记录之后渲染图片。快捷生图和 Responses 生图共用画廊。画廊保存当前大图，创作列表保存右键选中的图片。Rust 根据附件 ID 验证图片属于助手生成结果，以原生文件对话框选择目标路径并原子写入原始字节。验证包括多图切换、历史回复、取消保存及写入失败时保留旧文件。

模型工具每落库一张图片，Rust 就通过本轮有序通道发送已保存的附件元数据。重新订阅时重放当前附件。React 只合并附件并刷新侧栏和创作列表的查询，保留正在流式输出的正文和工具记录。创作列表和原图保存按已关联的助手图片识别作品，缺少质量记录的旧图也可查看和保存。
