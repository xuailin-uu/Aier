# SWE-bench Bash Only 测评方案

本轮项目实测按用户要求限定为 100 题，接续已启动的试题，并用同题号的公开 Codex 与 Claude 成绩对照。下文的 500 题用于说明原全量设计和全量公开基线。[当前运行及选题规则](../measurements/swe-bench-bash-only-2026-11-27/全量实测运行.md#当前实测范围为-100-题)

## 测什么

正式成绩覆盖冻结的 SWE-bench Verified `test` 全部 500 题。项目组用 Windows 无界面宿主运行实际 Deep Agents 图，每次模型请求只暴露 `execute`。基线取官方 mini-SWE-agent Bash Only 两次公开运行，同题逐一对照 GPT-5.2-Codex 与 Claude Opus 4.6。用相同判题器重读公开测试日志并保留发行版差异。正常桌面 Agent 的工具、上下文、恢复和写回能力仍可用同题单独诊断。复现榜单时逐项匹配其 mini-SWE-agent 版本、模型配置与运行参数。[Verified Bash Only 官方口径](https://www.swebench.com/verified.html)

Codex CLI 和 Claude Code 是原生客户端对照组，保留各自常规工具时计入 Verified Agent 成绩。选用相同题序、每题一次、相同镜像、网络范围和判题器。模型也相同时才据此归因于客户端，使用不同模型时报告客户端和模型组合的整体表现。若实际模型请求的工具清单可证明全程只开放 Bash，则额外报告该限制配置。公开文献的原生客户端结果单列为外部参照。[原生客户端公开对照，表 12](https://arxiv.org/abs/2611.07461)

现有 T07 自编命令题和 T08 真实项目专项卷继续各自计分。历史 T07 内置工具组四项均通过，T08 整卷最终为 15/15。它们提供工具执行、Windows 事务和恢复的回归参照。Verified 单独以能应用的补丁与独立测试计分，校准用的原始提交与参考补丁也单独报告。[T07 实测](../measurements/agent-swe-2026-11-25/验收记录.md) · [T08 实测](../measurements/agent-t08-project-2026-11-25/验收记录.md) · [官方评分](https://www.swebench.com/SWE-bench/api/harness/)

## 样本、环境与预算

| 批次 | 冻结范围与验收 |
| --- | --- |
| 判题校准 | 使用 Verified `test` 里的 `sympy__sympy-20590`。原始提交必须实际跑出目标断言失败，参考补丁必须修复它，且两次所有 `PASS_TO_PASS` 都通过。两次各使用一个全新容器，模型请求为 0。 |
| 10 题试测 | 从 Django、Matplotlib、scikit-learn、Sphinx、SymPy 各选两题验证宿主、镜像租约与计费链。各仓库按 `sha256("tools-desktop-verified-pilot-v1:" + instance_id)` 升序取前两道常规功能题。正式成绩使用下行完整题单。[试测题单](../../test/fixtures/agent-swe/bash-only/pilot-v1.json) |
| 500 题正式测评 | 冻结全部题号、基准提交、题面摘要及官方镜像标签。每一组都记 `resolved / 500`，公开基线一次性对齐 500 个题号，本地实测按资源预算分批执行，用独立 run ID 和题目终态续跑。未完成的题仍留在分母，单列失败原因。全量题单含之前用于校准和试测的题。[全量逐题对照](../measurements/swe-bench-bash-only-2026-11-27/cases.csv) |

数据冻结为 `SWE-bench/SWE-bench_Verified` 的 `78f471bf655a3137b2e8a75af1501690ec009ec3`，判题使用本地 `swebench 5.0.2` 和官方 Linux/amd64 镜像。保存 Parquet SHA-256、题目 `base_commit`、镜像 manifest digest、测评器版本和源码指纹。模型基线选择 mini-SWE-agent `v2.4.6`，仓库 `benchmarks/swebench.yaml` 的 SHA-256 为 `9a9c86ac10428b86b932c972b15fefc2f7b6e92230bac5ebdc47e83232a8315e`，保留其 250 步、3 USD 和单命令 60 秒上限。模型版本、供应商、协议、推理档位、价格表、有效提示指纹和运行环境在首测前冻结，登记无法由供应商控制的参数。[数据集修订](https://huggingface.co/datasets/SWE-bench/SWE-bench_Verified/commit/78f471bf655a3137b2e8a75af1501690ec009ec3) · [判题器发行版](https://pypi.org/project/swebench/5.0.2/) · [mini-SWE-agent 配置](https://github.com/SWE-agent/mini-swe-agent/blob/v2.4.6/src/minisweagent/config/benchmarks/swebench.yaml)

实测初始预算为同一时间只运行一题。沿用每题 20 分钟墙钟上限（从派发到候选补丁固化）、单命令 60 秒、单题 250 次模型尝试、250 次实际工具派发和每题最高 3 USD 的初始参数，宿主更低的既有上限继续生效。每组 500 题按该上限计算最高 1,500 USD，实际开跑按独立模型配置、冻结费率与本次批准的总上限执行，同一次运行达到预算时保留逐题进度。公开日志复核的模型费用为 0。全量镜像按批拉取，单题结束时回收容器及本次持有的可丢弃镜像引用，保留用户原有镜像与服务。判题校准单次测试上限 180 秒，其余题的测试时限按参考补丁的运行条件在推理前冻结。[项目任务预算与统计口径](./Agent分期执行验收规范.md#3-逐题统计与分母)

## 如何接入项目

1. **任务准备。** 评测器在独立任务目录从冻结的镜像及基准提交建立一次性工作树。输入导出器按题写入题面和工作树定位字段。宿主收到基准和镜像信息，Agent 只收到 `problem_statement` 与基准工作树。参考补丁、`test_patch`、目标测试标识和判题脚本由判题进程持有，公开成绩缓存也在模型视图之外。Windows 宿主复用现有 T08 无界面入口的受理与终态验证方式，为每题分配新会话、SQLite 和任务 ID。普通桌面能力组在隔离的测试项目上核对宿主写回回执；模型基线组和项目 Bash Only 组只在各自一次性工作树形成候选。[500 题输入导出](../../test/fixtures/agent-swe/bash-only/prepare_full.py) · [T08 无界面宿主](../../src-tauri/src/modules/ai/agent_swe_project_tests.rs)
2. **约束实际工具面。** 复用现有 `DesktopToolPolicy` 模型发送前过滤、解析模型响应后检查以及工具派发前校验。锁定的 `deepagents@1.17.0` 要求 `createFilesystemMiddleware` 的显式工具列表包含 `read_file`，因此测试组应在最终模型请求和执行边界缩为 `execute`，只检查 SDK 装配清单会得到错误结论。为 Bash Only 组装配只描述任务和 Shell 的提示，停用独立文件工具、TODO、MCP、子代理、证据回读、记忆注入和供应商托管工具。使用 loopback 假模型抓取每次请求的 `tools`，必须准确等于 `['execute']`，另模拟一次越权 `read_file` 调用并核对实际派发为零。正常桌面组继续验证原工具清单。可见工具的单一性、模型回执和宿主派发都单独取证。[TS 技术参考 §4、§16](./typescript版本DeepAgent与Langchain框架开发技术参考文档.md) · [图与模型中间件](../../agent-runtime/src/agent.ts) · [锁文件](../../pnpm-lock.yaml)
3. **隔离 Shell 与工作树。** Node 复用 `DesktopSandbox` 的私有传输与调用标识，Rust 拥有任务期的容器租约、命令派发、期限、计数、补丁封存和等待回收。测试后端须禁出站、禁宿主磁盘和凭据访问，镜像与依赖提前准备。每题同一个容器，跨调用保留项目文件，每条 Bash 进入固定工作目录并独立返回观察结果。现行产品 `execute` 可访问网络及 Windows 只读磁盘，试测采用仅供测试宿主装配的后端，且要以实际挂载和网络探针证明边界。接入时独立验证命令超时、任务取消、失联后清理和测试容器的 CPU、内存、PID、磁盘、输出预算；先以 2 核、2 GiB、128 PID 为非浏览器样例起点，磁盘与日志在试运行前按实际隔离实现冻结并断言。验证裁剪命令输出后，原始证据仍可从判题侧读回。[TS 技术参考 §8、§14](./typescript版本DeepAgent与Langchain框架开发技术参考文档.md) · [生产实践 §1、§3](./typescript版本DeepAgent框架开发常见生产实践.md) · [产品执行契约](../06-ai-agent-mode.md#工具接口与预算)
4. **固化候选并独立评分。** 宿主相对已登记的基准生成 Git diff，包含新增、删除与二进制变动，冻结 diff 的 SHA-256 后输出官方 JSONL 接口字段 `instance_id`、`model_name_or_path`、`model_patch`。禁止夹带判题输入、修改测试基础设施或由回答正文替代实际 diff。用全新评分容器应用候选，按官方 `FAIL_TO_PASS` 和 `PASS_TO_PASS` 运行。无补丁、不能应用、回归、超时、模型错误、未跑及基础设施故障都占冻结分母，逐项归因。新的复测使用新 run ID 并关联首次证据，防止命中按 run ID 复用的旧判题缓存。重试只针对受控且无副作用的操作，模型尝试和工具调用累计到同一题级预算。[TS 技术参考 §6](./typescript版本DeepAgent与Langchain框架开发技术参考文档.md) · [生产实践 §4](./typescript版本DeepAgent框架开发常见生产实践.md) · [官方判题接口与缓存](https://www.swebench.com/SWE-bench/guides/evaluation/)
5. **记录与回收。** 每题登记 `suiteVersion / runId / instanceId / taskId / attempt`、模型请求/用量、工具轮和实际派发、补丁哈希、测试状态、失败代码及容器回收。首测与复测分栏，缺少用量写未知并保留覆盖率；公开/托管追踪须是隔离工作区并获授权，题面和模型输入只按批准范围发送。最终按每组 `resolved / 500`、各仓库分子和分母、配对净差及仅一组修复的题号汇总。通过题须有独立证据，遗漏题号、重复计分、宿主外执行及资源残留均为 0。此范围适用生产实践的作用域、取消和追踪设计，OAuth、远程 Agent Server 和前端组件没有接入点。[生产实践 §1、§4–5](./typescript版本DeepAgent框架开发常见生产实践.md) · [分期验收规范 §§2–4](./Agent分期执行验收规范.md)

## 首轮实施与验收

2026-11-27 在 `develop@8716f91` 上完成判题校准和 10 题冻结。脚本使用官方 `run_instance` 和日志解析，以公开样例检查真实失败状态，限定容器断网、去掉额外能力、禁止挂载宿主目录。校准只用官方参考补丁与未打补丁的原始提交。Docker 镜像缓存作为复测输入保留。10 道试测题的官方镜像均确认有 Linux/amd64 manifest。逐题环境校准、Windows 无界面适配、模型推理、平台写回和 LangSmith 对账待验收，0 次外部模型调用。[校准入口](../../test/fixtures/agent-swe/bash-only/calibrate.py) · [实测记录](../measurements/swe-bench-bash-only-2026-11-27/验收记录.md)

已交叉核对锁定的 `deepagents@1.17.0`、`@langchain/core@1.3.7`、`@langchain/langgraph@1.6.1` 的类型声明及当前装配。首轮接入 Python 判题校准，尚未验证上节的项目侧协议、预算与容器租约。已有后端标准 §16.1–16.2 及启动历史基线用于桌面性能比较，本轮命令及判题耗时属于任务评测，未进行专项桌面性能检测。[后端标准 §16](../03-backend-standards.md#16-日志与可观测性) · [2026-11-03 历史基线](../启动加载与退出保护修复验证.md) · [2026-11-06 验证记录](../2026-11-06代码提交前验证.md)

## 全量结果

500 道题均已生成独立输入，两份公开 Bash Only 日志各重判 500 题。项目逐题实测记录可追加到同一个对照脚本，未执行题保留为未完成。项目首批覆盖 2/500 题，其中 Windows 原生 Node 运行时生成的 `sympy__sympy-12096` 补丁通过独立判题，会话因预算提前终止。首批同时登记候选判题和正常任务终态。正式全量运行及 Windows Rust 宿主、同环境原生客户端的全量实测待开展。[全量公开对照](../measurements/swe-bench-bash-only-2026-11-27/全量对照.md) · [项目实测](../measurements/swe-bench-bash-only-2026-11-27/项目实测.md) · [对照脚本](../../test/fixtures/agent-swe/bash-only/compare_full.py)

正式全量队列已于 2026-11-27 11:35 启动。按用户本次授权取消费用上限，固定 WSL Node 构建和模型，500 道题逐题运行，可对同一结果目录续跑。Windows Rust 宿主和同环境原生客户端仍单独验收。[全量运行记录](../measurements/swe-bench-bash-only-2026-11-27/全量实测运行.md)
