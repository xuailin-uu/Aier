# 终端长文本滚动修复验证

日期：2026-09-05。分支：develop，基线：195b4cd，包含本次未提交修改。

## 复现与原因

使用真实的 React `TerminalPane`、项目样式和 xterm 6.0.0，通过模拟 Tauri Channel 投递输出，然后使用 Chromium 鼠标滚轮读取结果。仅模拟后端会话；没有调用智能体或外部 AI。

在 800×320 的页面、17 行终端中：

| 输入与操作 | 修改前 | 修改后 |
| --- | --- | --- |
| 100 行普通追加输出后上滚 | 原生 `baseY=84`，能够上滚 | 保持原行为，继续输出不拉回底部 |
| 80 帧光标归位重绘，每帧显示连续文本的下一段 | `baseY=0`，没有可读历史，上滚无效 | 旧正文进入同一 xterm 的原生 `baseY`，普通滚轮可查看 |
| 清屏、清历史、归位后逐帧重绘 | `baseY=0`，没有可读历史，上滚无效 | 去重重建原生 scrollback，保持当前 `viewportY` |
| 上滚阅读时程序发送 `CSI 6n` 查询光标位置 | 旧覆盖层可能被自动回复关闭 | 原生视口不变，回复坐标和终端模式保持正确 |
| IPC 在重绘正文中间断开 | 把新旧混合的半帧提交为历史，丢失开头三行 | 等待完整帧或下一次重绘边界 |
| 滚动后查看带 ANSI 样式的文本 | 历史覆盖层丢失样式或与实时终端叠加 | 原生单元格直接保留颜色、粗体等属性 |

最终确认的缺陷：

1. 历史采集被限制在另一条屏幕模式路径，普通缓冲区里的光标重定位和清屏重绘没有采集。其旧文本是被覆盖的，不会自动成为原生 scrollback。只改滚轮判断不能恢复已经丢失的文本。
2. 先前修复创建了独立历史覆盖层。实时终端、历史终端和状态按钮处于不同 DOM 层，产生遮挡、双光标和样式不同步。
3. 全帧渲染器发送 `CSI 3J` 时，xterm 会清除原生 scrollback；用户已经上滚时还会丢失原生视口位置。
4. 终端状态不仅包含文本，还包含 ANSI 单元格属性、光标和 bracketed-paste 等模式。用 React 文本层重画无法完整保存这些状态。

清屏重绘是实际存在的终端渲染方式，例如 [Ink 6.0.1 的完整帧输出路径](https://github.com/vadimdemedes/ink/blob/v6.0.1/src/ink.tsx#L170)。这里的回放验证不代表已经抓取或验证用户安装的各个 CLI 版本。

## 改动范围

- `TerminalPane` 只创建一个 xterm 实例和一个 `.terminal-pane__xterm` 容器。历史 JSX、历史状态按钮、覆盖层 CSS 和覆盖层滚轮事件已删除。
- `terminal-normal-history.ts` 在解析器重绘边界记录即将被覆盖的行，处理 IPC 半帧和清屏后的重复全文回放。
- 捕获行通过同一个 xterm 的全屏滚动写入原生 scrollback，再恢复实时屏幕、光标、ANSI 属性和终端模式。显示和选择始终由同一个 xterm buffer 完成。
- 遇到 `CSI 3J` 时，从有界去重记录重建同一个原生 scrollback，并恢复用户此前的原生 `viewportY` 行锚点。
- 每窗格的 xterm scrollback 为 5,000 行；重绘检测记录同时受 5,000 行和 1,000,000 字符上限约束。marker、解析器订阅和输出队列均由窗格生命周期释放。
- 普通命令继续沿用原生滚动路径；没有修改依赖、后端 DTO 或已有 AI 聊天改动。

本地 Shell 没有改用 [AI SDK Elements Terminal](https://elements.ai-sdk.dev/components/terminal)。该组件的契约是输出字符串、流式状态和自动滚动，并使用 `ansi-to-react` 显示 ANSI 样式；它没有 ConPTY 终端需要的键盘输入、光标寻址、清屏重绘、尺寸协商和交互式 TUI 屏幕模型。它适用于 AI 聊天中的命令输出，但不能在不降级功能的情况下取代这里的 xterm。

## 执行结果

环境：WSL，Node 24.18.0，pnpm 11.14.0，同一 pnpm store 和既有 WSL 依赖。

```bash
pnpm test
pnpm typecheck
git diff --check
pnpm --package=playwright@1.62.1 dlx -c 'node scripts/verify-terminal-scroll.mjs /root/.cache/ms-playwright/chromium_headless_shell-1234/chrome-headless-shell-linux64/chrome-headless-shell'
```

- 全量单测：65 个文件，325 项通过，0 项失败。
- TypeScript：通过。
- 差异空白检查：通过。
- 页面回归：15 项通过，0 项失败，0 个页面异常；确认只有一个 xterm、没有历史覆盖层，并覆盖原生 `baseY/viewportY`、ANSI 样式、光标回复、终端模式和深色主题。

页面脚本固定监听 127.0.0.1:1421，使用独立的临时 Vite 缓存；退出时关闭页面、浏览器、Vite 和临时缓存。验证后确认 1421 端口及浏览器进程已释放。本次没有遗留服务或测试进程。

脚本首个可选参数是已有 Chromium 可执行文件路径；未提供时使用 Playwright 默认浏览器。Playwright 通过锁定版本的 pnpm dlx 提供，不加入项目依赖。

## 验证边界

本轮自动化没有直接启动 Windows WebView2 / ConPTY 或调用真实 AI；用户已在目标应用中确认原生滚动效果正常。没有执行 Windows 发行构建或性能基线，不宣称所有终端输出协议或性能表现都已验证。若应用没有输出某段历史，单靠终端重绘推断无法还原该段内容。
