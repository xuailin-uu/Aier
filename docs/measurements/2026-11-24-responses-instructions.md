# OpenAI Responses 顶层 instructions 的 token 用量与工具启动耗时

2026-11-24，在 Windows 桌面 Agent 的同一条问时流程上比较两种系统提示传法。旧版把提示作为第一条 system/developer 消息放进 `input`，新版只在顶层 `instructions` 发送这份提示。两版均保留用户消息、工具定义和工具结果。

## 结论

下表取 6 次旧版和 6 次新版。时间单位为毫秒，差值取新版中位数减旧版中位数。

| 观测点 | 旧版中位数 | 新版中位数 | 中位数差 | 旧版最慢 | 新版最慢 |
| --- | ---: | ---: | ---: | ---: | ---: |
| 发送至时钟工具开始 | 3047.5 | 2776.5 | -271 | 3760 | 2984 |
| 发送至最终回答完成 | 5320 | 4658 | -662 | 6241 | 5249 |
| 第一次模型调用 | 2569.5 | 2319.5 | -250 | 2881 | 2525 |
| 第二次模型调用 | 2106 | 1896 | -210 | 2677 | 2373 |
| 时钟工具执行 | 15.5 | 17.5 | +2 | 19 | 26 |

新版在 6 对样本中的 5 对更早开始执行工具。第 5 对新版开始执行工具晚 245 ms，完成回答晚 768 ms。这一对的旧版首轮命中了 4,352 个缓存 token，其余调用的缓存命中均为零。这一组数据无法单独量化缓存对耗时的影响。网络、供应商排队和生成时间也会波动，其他模型、供应商或长会话需要单独对照。

旧版每轮两次模型调用合计 9,325 个输入 token，新版为 565，减少 8,760（93.9%）。旧版的 `usage.attribution.request_fields.instructions.input_tokens` 每次为 4,380，桌面提示另外作为一条输入消息计量。新版的同一字段每次为 111，桌面提示只计一次。该服务返回的旧版 `instructions` 正文为 null，额外默认指令的文字未知。[缺省字段、显式字段与 Chat Completions 的六组独立对照](https://smith.langchain.com/o/b28b8130-e87f-4741-877c-8f2960f0d47f/projects/p/01a20da7-b750-7e61-a76b-7be738619f2c/r/e7264433-7688-4c9e-b646-5a50b70e4ef4)

## 测量边界与复测入口

- Windows x64，无可见窗口，Debug Rust 宿主，真实 `gpt-6.2-sol` 和 Responses 流式接口。温度 0.2，最大输出 512 token，工具为 `current_datetime` 和 `mcp__project_write_file`。各样本使用独立测试 SQLite 和名为 `test` 的新项目、新会话，每次发送“现在几点了”。每轮创建运行时进程，包含本轮从发送到进程启动及工具装配的耗时。用户点击、WebView 分发以及最终绘制位于计时范围之外。
- 计时使用单调时钟，从调用桌面宿主 `start_generation` 前开始，到同一个 IPC Channel 首次收到时钟工具 `running` 和收到最终 `completed`。模型与工具自身的耗时从 LangSmith 子记录读取。构建、建库、建项目及完成后的追踪回读单列在计时范围外。
- 两版共用同一宿主二进制、相同模型服务与工具定义，只替换隔离验证目录的 `runtime.mjs`。6 对按旧/新、新/旧交替串行执行。全部 12 次均在首次请求中调用时钟一次，下一次请求包含真实工具结果，最终回答非空。保留所有样本。
- 逐项比较了首轮请求。把两种位置的提示提取后，提示、剩余消息、工具和模型参数完全相同。同一轮第二次请求的参数及工具调用 ID 与真实返回相符。
- Windows 锁定工具链执行了 `pnpm --filter @tools-desktop/agent-runtime test` 和 `prepare-agent.ps1 -Mode dev`。宿主通过 `cargo test --offline --locked --manifest-path src-tauri/Cargo.toml --no-default-features --features binding-export --lib --no-run` 构建，耗时 2 分 31 秒。用同一测试二进制串行运行 `benchmark_responses_clock_from_send`（标记为 ignored，仅专项实测时显式执行）。样本需配置隔离模型、LangSmith 并指定 `TOOLS_DESKTOP_LANGSMITH_TEST_KIND=live-test`。编译时用 `TOOLBOX_AGENT_DEV_DIR` 指向隔离运行时目录。[宿主计时入口](../../src-tauri/src/modules/ai/agent_tests.rs) · [协议与提示位置测试](../../agent-runtime/test/runtime.smoke.mjs)

两个运行时产物均在 `develop` 的 `cd50c20` 基础上包含当时工作区的完整追踪实现，使用 Node 24.18.0、pnpm 11.14.0 和同一锁文件。运行时回归 54 项通过，常规 Rust AI 回归 107 项通过，12 次真实计时全部通过。Windows 开发运行时与新版被测产物的 SHA-256 一致。验收结束时测试进程和监听端口均为零。

| Windows 运行时产物 | SHA-256 |
| --- | --- |
| 旧版 | `b0b99f95ea11d00e2d497d7f9b6d1ed34defb217a0ad395fc71484e84bf165da` |
| 新版 | `8e68febb9592e11511087e6dd9c414fc6c68bb26cc1ee8ba93c4f4472d92006a` |

## 全部原始样本

每条追踪都包含两次模型请求及一个工具子记录。表格按执行顺序排列，模型列分别为第一次、第二次模型调用的耗时。

| 次序 | 方式 | 至工具开始 ms | 至回答完成 ms | 两次模型 ms | 输入 / 输出 token | 缓存命中 token（两次） | 追踪 |
| ---: | --- | ---: | ---: | --- | --- | --- | --- |
| 1 | 旧 | 3760 | 6241 | 2732 / 2431 | 9325 / 35 | 0 / 0 | [打开](https://smith.langchain.com/o/b28b8130-e87f-4741-877c-8f2960f0d47f/projects/p/01a20da7-b750-7e61-a76b-7be738619f2c/r/82db8697-6a39-411b-8e40-d10816290d72) |
| 2 | 新 | 2359 | 4350 | 1849 / 1928 | 565 / 35 | 0 / 0 | [打开](https://smith.langchain.com/o/b28b8130-e87f-4741-877c-8f2960f0d47f/projects/p/01a20da7-b750-7e61-a76b-7be738619f2c/r/5ef8b6e4-aee8-4609-9bf2-92e93ef2b36c) |
| 3 | 新 | 2719 | 4408 | 2263 / 1642 | 565 / 35 | 0 / 0 | [打开](https://smith.langchain.com/o/b28b8130-e87f-4741-877c-8f2960f0d47f/projects/p/01a20da7-b750-7e61-a76b-7be738619f2c/r/95eeff4d-7d4f-4bca-aa80-8f7df3d2419b) |
| 4 | 旧 | 2915 | 5639 | 2420 / 2677 | 9325 / 35 | 0 / 0 | [打开](https://smith.langchain.com/o/b28b8130-e87f-4741-877c-8f2960f0d47f/projects/p/01a20da7-b750-7e61-a76b-7be738619f2c/r/cc5add0d-5442-40f4-b559-d9646d038d25) |
| 5 | 旧 | 3180 | 5375 | 2719 / 2156 | 9325 / 35 | 0 / 0 | [打开](https://smith.langchain.com/o/b28b8130-e87f-4741-877c-8f2960f0d47f/projects/p/01a20da7-b750-7e61-a76b-7be738619f2c/r/34c72f33-dace-4aa8-aa4c-a24a670c7da7) |
| 6 | 新 | 2876 | 4795 | 2418 / 1864 | 565 / 37 | 0 / 0 | [打开](https://smith.langchain.com/o/b28b8130-e87f-4741-877c-8f2960f0d47f/projects/p/01a20da7-b750-7e61-a76b-7be738619f2c/r/d94c33e2-d5d3-47cd-94ae-13cbe46f10d7) |
| 7 | 新 | 2984 | 5237 | 2525 / 2189 | 565 / 36 | 0 / 0 | [打开](https://smith.langchain.com/o/b28b8130-e87f-4741-877c-8f2960f0d47f/projects/p/01a20da7-b750-7e61-a76b-7be738619f2c/r/cbd454f8-96e3-4c08-933e-1e1d8a5ad204) |
| 8 | 旧 | 3336 | 5265 | 2881 / 1883 | 9325 / 35 | 0 / 0 | [打开](https://smith.langchain.com/o/b28b8130-e87f-4741-877c-8f2960f0d47f/projects/p/01a20da7-b750-7e61-a76b-7be738619f2c/r/2931cb71-a8f4-4090-8114-6052367e574c) |
| 9 | 旧 | 2589 | 4481 | 2120 / 1837 | 9325 / 35 | 4352 / 0 | [打开](https://smith.langchain.com/o/b28b8130-e87f-4741-877c-8f2960f0d47f/projects/p/01a20da7-b750-7e61-a76b-7be738619f2c/r/3bb751e9-52c5-429e-b6b6-7116b591836f) |
| 10 | 新 | 2834 | 5249 | 2376 / 2373 | 565 / 35 | 0 / 0 | [打开](https://smith.langchain.com/o/b28b8130-e87f-4741-877c-8f2960f0d47f/projects/p/01a20da7-b750-7e61-a76b-7be738619f2c/r/a4c96fac-179c-4d78-aeaf-44c3e9bf4aa8) |
| 11 | 新 | 2648 | 4521 | 2171 / 1834 | 565 / 35 | 0 / 0 | [打开](https://smith.langchain.com/o/b28b8130-e87f-4741-877c-8f2960f0d47f/projects/p/01a20da7-b750-7e61-a76b-7be738619f2c/r/ea888d65-928c-4ea3-8aa8-f79c3ed8ab50) |
| 12 | 旧 | 2839 | 4967 | 2395 / 2056 | 9325 / 33 | 0 / 0 | [打开](https://smith.langchain.com/o/b28b8130-e87f-4741-877c-8f2960f0d47f/projects/p/01a20da7-b750-7e61-a76b-7be738619f2c/r/1d253afe-4c10-4a53-af54-63d42112063e) |

后续排查时，先核对实际模型和 API 格式，再检查每一步请求的顶层 `instructions`、输入消息的角色、服务返回的按字段 token 用量及缓存命中数。若 token 与新版基线接近而工具启动仍慢，可对照第一次模型调用耗时。若工具已经开始而最终完成慢，可分别查看工具和第二次模型调用。
