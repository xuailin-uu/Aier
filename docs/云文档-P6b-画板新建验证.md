# P6b 画板正式新建与修订保存

2026-10-24。此前 P6a 只覆盖适配层，用户实际新建菜单仍无画板。本次补齐生产入口、文档种类、编辑器分流与真实修订持久化。

- 根、各文件夹及空白页的新建菜单加入“画板”，默认名称为 `新建画板.drawnix`；重命名扩展名保留 board 类型。
- Drawnix 按需加载；内容变更以 1s 防抖、连续编辑最长 5s 形成检查点，当前缓冲与在途保存各一份。手动保存、切换和离开先获取最新快照并等待修订落盘；保存失败保留内容，支持重试。纯视口变化不生成修订，缩放状态进入全局状态栏。
- Rust 存储完整原生 JSON 至不可变修订的 `board.drawnix`，复用哈希、上一完整版本恢复、乐观并发、复制/移动/回收流程。
- 校验快照版本、结构、元素 ID/数量、坐标、图片协议/真实类型/尺寸；新增锁定 imagesize 0.15.0，用于读取栅格尺寸而不完整解码，依据[官方接口](https://docs.rs/imagesize/0.15.0/imagesize/)。画板 10 MiB/2,000 元素，嵌入图片总像素最多 16,777,216；拒绝远程图片、SVG 图片和非法链接协议。
- 宿主按实际能力提供菜单项：当前仅提供有效的本地库保存，文件打开/图片导出随真实文件链路接入后展示。图片暂嵌入快照以保留重开内容，独立附件与导入导出尚未完成；本步骤不将整个 P6 标为完成。

## 验证

| 命令/场景 | 结果 |
|---|---|
| `cargo test --manifest-path src-tauri/Cargo.toml --no-default-features --features binding-export cloud_document --lib` | 28 项通过，0 失败；含真实 Drawnix 画笔/箭头快照的重启、改名、独立副本与损坏保存保护，以及越限/图片协议校验 |
| `cargo fmt --manifest-path src-tauri/Cargo.toml --check`、Clippy（绑定导出配置，`--lib -- -D warnings`） | 通过 |
| `pnpm bindings:generate` / `pnpm bindings:check` | 通过 |
| `pnpm typecheck` / `pnpm build` | 通过，保留既有大 chunk 提醒 |
| `pnpm test` | 109 文件、595 项通过，0 失败 |
| `scripts/verify-cloud-library.mjs`（固定 Playwright/Chromium） | 13 组通过、0 页面错误；新增实际画板新建、绘图、自动保存、立即切换重开、失败重试 |
| `scripts/verify-cloud-editors.mjs`（同环境） | 10 组通过、0 页面错误 |

类型检查首次早于 Rust 绑定生成完成而失败，等待生成后通过。所有操作使用隔离 fixture；浏览器原生快照固定为 test/fixtures/cloud-documents/board.drawnix 以覆盖前后端格式一致性。

Windows WebView2、最大负载性能、第三方全局样式全面隔离与真实同步仍未验收。测试服务、浏览器和临时目录已清理；既有 DESIGN.md、tokens.css、Windows 启动脚本与 Windows schema 改动保留。提交仅在 develop 本地，仓库无远端。
