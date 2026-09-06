# 终端渲染与 Tab 生命周期验证

日期：2026-09-06。分支：`develop`。基线提交：`416d2f5`，包含本次未提交修改。

## 实现边界

本轮把本地终端与 SSH 终端统一到 VS Code 提交
`48ac1875628144c02d79ff412e0323af9991dfc7` 的核心渲染生命周期，不移植 VS Code 的搜索、
图片、连字、装饰、持久会话或智能体标题识别：

- 原始 PTY 输出按 Channel 顺序仅调用一次 `xterm.write(data, parsedCallback)`。不再序列化活动屏幕、
  推断旧文本或把历史写回 xterm；普通滚轮完全由 xterm 处理。
- 固定 `@xterm/xterm 6.1.0-beta.303`、`@xterm/addon-webgl 0.20.0-beta.299`，测试使用
  `@xterm/headless 6.1.0-beta.302`；已移除 Fit 和 Serialize addon。当前 xterm 版本存在
  alternate buffer 小像素滚轮增量被吞掉的上游回归，因此通过 pnpm patch 原样引入 xterm.js
  PR #6118（提交 `87790812dbd86beacfa2446e060a56dbcf14c98a`）的修复；应用层不再注册
  `attachCustomWheelEventHandler`，普通历史滚动和 Codex/Vim 等全屏 TUI 的滚轮输入都交给 xterm。
- WebGL 动态加载；同一实例只有一个加载任务和上下文。加载/激活失败后全局保留 DOM renderer，
  上下文丢失时立即释放当前 WebGL addon。每次渲染器变化后重新测量网格。
- 使用公开的 `terminal.dimensions.css.cell` 计算网格。正常缓冲少于 200 行时立即 resize；长缓冲
  立即调整行数，把列数重排延迟 100ms；隐藏实例使用 idle job，恢复可见时 `flush()` 并重新测量。
- 已启动 Tab 保持 PTY 和 xterm 缓冲，但非活动 Tab 使用 `display:none`。Tab 与 Pane 使用 memo 边界，
  切换只改变旧、新两个 Tab 的可见性。
- `Started` 事件携带 ConPTY 特征。本地 Windows 会话读取 `CurrentBuildNumber`，失败时为 `null`；
  SSH 不设置 Windows PTY 特征。项目未捆绑 ConPTY DLL，因此 `reflowCursorLine` 为 `false`。
- 本地 PTY 参照 VS Code 的终端环境注入方式，显式设置 `TERM_PROGRAM=tools-desktop`、
  `TERM_PROGRAM_VERSION`、`TERM=xterm-256color` 与 `COLORTERM=truecolor`，并移除从启动器继承的
  `WT_SESSION`/`WT_PROFILE_ID`。WSL 在 Linux Bash 启动脚本内重复设置同一组环境，避免 Windows 到
  Linux 的环境传递缺口。这样 Codex 等 TUI 不会把当前 xterm.js 会话误判为 Windows Terminal，
  从而不会选用不兼容的整屏历史插入路径。该逻辑只位于本地 `resolve_shell` 路径，SSH 资产连接的
  环境协商和渲染链保持不变。
- xterm 解析完成后按 JavaScript UTF-16 code unit 确认输出。ACK 为 5,000 的倍数、单次最多
  100,000 且最多一个 IPC 在途；后端未确认量大于 100,000 时暂停，小于 5,000 时恢复。
  本地暂停 PTY 管道读取；SSH 仅暂停 output 分支，输入、resize 和取消仍可处理。
- Tab 关闭时先断开 Channel、输入/resize 调度与 WebGL，清空未发送输入并释放 UI，然后立即发起
  幂等后端关闭；不等待在途 ACK。原有 pane 释放屏障与 3 秒有界后端回收仍保留。

终端启用 `scrollOnEraseInDisplay: true` 和 5,000 行 scrollback。应用输出 ED2 时，旧视口进入
scrollback 的行为完全采用 xterm/VS Code 语义；不再用本地去重逻辑改变结果。

## 自动验证结果

环境：WSL，Node 24.18.0，pnpm 11.14.0，Rust 1.97.1；均使用仓库既有 WSL 依赖和同一 pnpm store。

```bash
pnpm test
pnpm typecheck
pnpm build
pnpm bindings:check
cargo fmt --all -- --check
cargo test --manifest-path src-tauri/Cargo.toml --lib --no-default-features
cargo clippy --manifest-path src-tauri/Cargo.toml --lib --no-default-features -- -D warnings -A clippy::default_constructed_unit_structs
cargo check --manifest-path src-tauri/Cargo.toml --target x86_64-pc-windows-gnu --lib
pnpm --package=playwright@1.62.1 dlx -c 'node scripts/verify-terminal-scroll.mjs /root/.cache/ms-playwright/chromium_headless_shell-1234/chrome-headless-shell-linux64/chrome-headless-shell'
```

- 前端：74 个测试文件、354 项通过、0 失败；类型检查与生产构建通过。
- Rust：246 项通过、0 失败；格式、bindings、一项既有 Clippy 告警豁免后的严格 Clippy、
  Windows GNU 目标编译检查通过。
- Chromium 页面回归：6 项通过、0 失败、0 页面异常。覆盖原始输出只写一次、原生滚轮在继续输出时
  保持 viewport、resize 不回灌、隐藏时继续解析/ACK 且不产生 render event、重新显示后刷新视口，
  以及 Codex 使用的 alternate buffer 中 `deltaY=-20/+20` 的平滑滚轮输入会发送 `ESC[A/B`。
- 单元测试覆盖 UTF-16 计数、ACK 高低水位和单在途限制、关闭唤醒、本地与 SSH 控制分支、
  200 行/100ms/隐藏/flush resize 分支、WebGL 激活失败与上下文丢失，以及 CJK/emoji、ANSI 覆盖、
  CSI 2J/3J、DEC 2026、alternate buffer、滚动和连续 resize 的固定转录比较。

未豁免的 `cargo clippy ... -D warnings` 仍会被任务外既有的
`modules/port_processes/service.rs:106` `default_constructed_unit_structs` 告警阻断；本轮没有修改该模块。

## WSL 诊断采样

`pnpm measure:terminal-scrollback` 使用锁定的 `@xterm/headless`，对 8 个会话、每会话 5,030 行和
502,998 字节重复运行三次：写入耗时中位数 109.5ms、最差 113.3ms；保留堆均为 17.58MiB，
释放后均为 2.48MiB。这只验证有界 headless buffer，不包含 WebView2、WebGL、IPC、ConPTY 或 SSH，
也不是满足仓库性能结论要求的 Windows 前后对照。

## Windows 实机门禁

当前环境不能执行 Windows WebView2 / ConPTY、Windows PowerShell 5.1、PowerShell 7 或真实 SSH
整链路验收，因此本轮状态只能表述为“实现与静态检查通过，性能待实机验证”。不得据此宣称
“性能已优化完成”或“无泄漏”。

实机必须按 `docs/03-backend-standards.md` 保存原始 CSV/JSON，每项至少重复三次并报告中位数与
最差值：冷启动及 1/4/8 会话、8 个空闲会话 5 分钟且整机平均 CPU 不超过 5%、单会话连续输出
不少于 100MiB、连续 30 次创建/关闭、主窗口关闭与应用退出，以及 PowerShell 5.1、PowerShell 7
和 SSH 的输出连续性与资源回收。还需确认移动窗口不触发 write、resize 不回灌、WebGL 与 DOM
fallback 内容一致、隐藏 Tab 无 render event，以及 Tab 新建/切换/关闭反馈不超过 100ms。关闭后
三秒内进程、线程、句柄与内存必须回到规定基线。
