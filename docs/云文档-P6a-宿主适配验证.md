# P6a Drawnix 宿主适配验证

2026-10-23。P5 提交 `2b2fdc2` 后继续检查正式画板接入前的阻碍；沿用 WSL Node 24.18.0 / pnpm 11.14.0 和同一 store。

## 源码发现与实现

核对锁定发布包 `@drawnix/drawnix@0.4.0-0` 的 `index.mjs`：保存、打开、图片导出直接进入浏览器文件 API，保存/导出快捷键复用相同函数；图片预览器在构造时注册 document keydown/wheel 监听和 head 样式，插件未提供所有者清理；菜单悬停关闭计时器缺少卸载清理。

通过 pnpm patch / patch-commit 扩展[已有补丁](../patches/@drawnix__drawnix@0.4.0-0.patch)，未手改 node_modules：

- 增加应用拥有的 Symbol 宿主桥；传入宿主时，菜单保存/打开/导出调用宿主回调，打开动作不再直接替换现有 board.children。错误进入宿主反馈回调。
- 原有全局保存/导出快捷键沿用宿主桥；适配器增加捕获阶段 Ctrl+S / Ctrl+O / Ctrl+Shift+E，使画板内部焦点路径一致。
- 图片拖入/粘贴经过异步 prepareImage；宿主已释放或进入只读时拒绝插入。真实图片校验/落盘将在 P6 后续接入该回调。
- 图片预览器在打开时才安装监听与样式，关闭/适配器卸载时清理；恢复其打开前的 body overflow。菜单悬停计时器在卸载时取消。
- 适配器传递只读状态，设置 Plait readonly 并使编辑区域 inert；StrictMode effect 重放恢复宿主状态，不销毁仍由 React 保留的 board 引用。

[DrawnixEditor](../src/features/cloud-documents/editors/DrawnixEditor.tsx) 和[宿主接口](../src/features/cloud-documents/editors/drawnix-host.ts) 负责生命周期，未增加新的基础 UI。应用采用 ESM 加载，本补丁和验证覆盖 index.mjs；更换包版本或加载方式需要重新检查。正式画板入口必须提供 fileActions；未提供时保留上游行为，仅用于既有独立验证。

## 验证结果

| 命令/场景 | 最终结果 |
|---|---|
| `pnpm typecheck`、`pnpm build` | 通过，保留既有大 chunk 提醒 |
| `pnpm test` | 109 文件、595 项通过，0 失败 |
| `pnpm --package=playwright@1.62.1 dlx -c 'node scripts/verify-cloud-editors.mjs /root/.cache/ms-playwright/chromium-1243/chrome-linux64/chrome'` | 10 组通过，0 页面错误 |
| `node scripts/build-cloud-editors.mjs` | 编辑器独立生产构建通过，135 个产物、15,602,976 字节；临时产物已清理 |
| `git diff --check` | 通过 |

新增验证覆盖菜单宿主回调、快捷键失败反馈、只读写入保护和待完成图片在关闭后不再插入。既有文字/Markdown/画板几何与图片/表格公式样式往返继续通过。20 次 StrictMode 挂载/切换中，静置图片预览器监听集合与动态样式计数均为 0；这不替代实际打开预览器或全应用的 Windows 内存/句柄验收。首次导出菜单验证未选择 PNG 子菜单，改为实际悬停并点击子项后通过。

本步骤没有变更 Rust DTO/IPC，因此未重复执行已通过的 P5 Rust/契约测试。宿主文件动作在隔离 fixture 中计数验证，不是原生文件读写验收。

## 当前边界

生产路由尚未提供画板新建入口。P6 的快照结构校验、修订持久化、独立附件、真实导入/导出 PNG/.drawnix、完整主题样式隔离和状态栏仍需后续实现；P7 表格正式接入、P8 统一导入导出、P9 同步冲突与 P10 整体验收未完成。

pnpm 仅更新现有补丁和对应锁文件哈希，没有增删 SDK 版本。测试浏览器、1423 服务、临时构建/patch 目录已清理；最终检查 1420 和 1423 均无监听，未主动停止此前共享服务。保留原有 DESIGN.md、tokens.css、Windows 启动脚本改动。仓库无远端，只在 develop 本地提交。
