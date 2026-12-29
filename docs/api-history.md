# 接口历史记录

“接口 → 配置”下方新增历史记录入口，右侧“调试 / 接口”切换默认选择接口。列表按本机日期分组，展开、收起只影响当前视图；使用 TanStack Virtual，接口历史按 50 条分页。

- 调试：一次捕获会话对应一条历史，停止、消费者断开或正常退出时归档。名称默认使用本机日期时间，右键可重命名、删除；批量管理显示复选框，可全选并确认删除。打开会话后显示当次保留的请求，点击复用原捕获详情抽屉读取请求/响应快照，不操作当前捕获器。
- 接口：复用集合 HTTP 请求原有的加密历史，包括成功、失败和取消终态。右键可打开历史请求/响应、复制脱敏 URL、删除；不自动发送网络请求，不修改集合定义。原有集合历史窗口继续可用。
- 配置 → 历史缓存：1 天、7 天、30 天、自定义 1–3650 整数天，默认 7 天。保存后立即清理过期调试历史，普通访问也清理到期记录；没有新增后台轮询。集合历史仍使用原来的条数与字节上限。

## 存储与生命周期

调试历史使用 `CaptureHistoryRepository`，存入应用数据目录固定路径 `capture-history.dpapi`；无新增数据库 migration。版本化设置、元数据和快照整体由 Windows 当前用户 DPAPI 保护。写入使用同目录临时文件、sync_all、原子替换；写入失败保留原文件，未知版本、非法字段、损坏或超限文件拒绝覆盖。进程异常强制终止前尚未停止的捕获会话不保证归档。

| 资源 | 硬上限 |
|---|---|
| 调试历史会话 | 30 条，容量不足淘汰最旧会话 |
| 单次捕获 | 沿用当前内存环最多 300 条、每方向 32 KiB 预览；清空、删除和环淘汰的请求不进入本次停止快照 |
| 历史明文 / 加密文件 | 24 MiB / 32 MiB；超出单会话预算时保存失败并报告错误，保留已有历史 |
| 文件并发与等待 | 1 个串行文件操作；最多接纳 8 个 UI 命令和 1 个捕获生命周期归档，额外 UI 请求返回稳定繁忙错误 |
| 阻塞资源 | 沿用全应用 4 个 blocking slots；快照复制、脱敏、编码、DPAPI 与文件读写均在受限 blocking job 中 |
| 前端历史缓存 | Query 管理，详情关闭 gcTime=0；无 Zustand 正文缓存、无后台轮询 |

捕获任务等待网络、系统代理释放和历史归档完成才终止。应用退出先停止接纳历史命令，等待捕获与已接纳文件操作，再关闭全局 blocking slots。历史归档失败通过现有捕获状态和全局 Toast 报告；接口历史删除先完成全部 ID 校验，再在短事务中删除，不涉及集合定义或 Cookie。

## 验证范围

主题及交互状态以 DESIGN.md 第 3.4、3.5 节为准。源码核对 Light/Dark/System、hover、focus-visible、active、selected、disabled 与组件边界；构建通过不代表 Windows WebView2 视觉验收。

### 2026-11-02 执行记录

前端保持原有 WSL Node 24.18.0 / pnpm 11.14.0 与 `/root/.local/share/pnpm/store/v11`，从 Windows CMD 调用既有 WSL 工具链，未混用 Windows node_modules；只生成 WSL 前端验证产物。后端全部使用固定 Rust 1.97.1、离线依赖和 `--no-default-features --features binding-export`。

| 已执行命令 | 最终结果 |
|---|---|
| `pnpm install --offline --frozen-lockfile` | Already up to date；依赖与锁文件无变化 |
| `pnpm typecheck` / `pnpm build` | 通过，0 错误；构建保留既有第三方 CSS `:export` 与大型 chunk 提示 |
| `pnpm test src/features/api-capture/history-model.test.ts src/features/api-capture/model.test.ts src/features/api-collections/api.test.ts src/features/api-collections/http-api.test.ts src/features/api-collections/ipc-registration.test.ts` | 54 通过、0 失败；包含日期折叠、原接口回归与 IPC/权限清单一致性 |
| `cargo test --offline --manifest-path src-tauri/Cargo.toml --no-default-features --features binding-export --lib history -- --test-threads=2` | 23 通过、0 失败 |
| 同一 Cargo 配置，`--lib modules::api_capture -- --test-threads=2` | 42 通过、0 失败、1 个性能夹具默认忽略；包含停止、断开和重复关闭归档、跨会话隔离、端口与槽位释放 |
| `cargo check --offline --manifest-path src-tauri/Cargo.toml --target x86_64-pc-windows-gnu --no-default-features --features binding-export --lib` | 通过；该配置保留 2 个既有 `inspect_selected` 未使用提示 |
| 同一 Windows 目标配置，`cargo test ... --lib infrastructure::capture_history_repository -- --test-threads=2` | Windows 原生执行生成的 `.exe`：6 通过、0 失败；包含当前用户 DPAPI、重开读取和原子替换 |
| 同一 Windows 目标配置，`cargo test ... --lib stopping_and_disconnecting_archive_separate_sessions_without_duplicate_requests -- --test-threads=1` | Windows 原生 1 通过、0 失败；同一端口两次捕获、停止/断开/重复关闭均完成归档与资源释放 |
| `cargo clippy --offline --manifest-path src-tauri/Cargo.toml --no-default-features --features binding-export --lib` | 通过；仅保留 `cloud_document_repository.rs:300/319` 的 2 条既有告警 |
| `cargo run --offline --manifest-path src-tauri/Cargo.toml --no-default-features --features binding-export --bin export-bindings -- --check` | Rust/TypeScript 生成契约一致，通过 |
| `cargo fmt --manifest-path src-tauri/Cargo.toml -- --check` / `git diff --check` | 通过 |

源码已核对明暗主题及 System 映射、hover、focus-visible、active、selected、disabled，选中行使用组件内明确规则优先于导航 hover。未进行 Windows WebView2 视觉验收、系统主题切换、桌面发行打包或长时性能对照。测试只使用隔离临时文件、测试数据库和本机接口，没有请求生产或外部 AI。

修改保留在 `develop`，未提交、未推送；仓库没有远端，无法核对 `origin/develop`。没有新增长期服务或浏览器，原有共享服务未停止。Windows 界面复核仍仅使用 `C:\Users\Administrator\Desktop\DeveloperToolbox-Dev.cmd`。

### 历史工作标签与批量管理修订（2026-11-02）

两类历史列表顶部统一提供“批量管理”，进入后显示列表项复选框、全选/本页全选、选中数量及删除确认。翻页或切换类型退出本轮勾选，避免跨类型或跨分页误删；删除成功同时关闭相应历史标签。

右侧沿用集合工作标签样式和 Radix Tabs，可以同时打开调试与接口历史，重复打开定位到已有标签。支持切换、关闭、重命名联动，关闭当前标签选择相邻项。切换历史类型或离开历史页面保留已打开标签元数据，不限制标签数量。仅当前标签挂载历史数据，隐藏工作区和关闭标签均回收正文查询。

调试历史直接展示 ID、方法、URL、状态、服务器、应用、时长和大小的虚拟表格，支持搜索及原详情抽屉。接口历史直接展示方法、URL、状态、耗时和请求/响应分栏，复用公共 Tabs、Resizable、Table、CopyButton 和只读编辑器，展示当次保存的参数、请求头、请求体、响应与原始预览。历史快照不包含可编辑的原集合授权/脚本配置，打开历史不会发送请求。

本轮在 Windows CMD 中沿用同一 WSL Node 24.18.0、pnpm 11.14.0 和 store 执行 `pnpm install --offline --frozen-lockfile`、`pnpm typecheck`、上述同一组前端测试与 `pnpm build`：全部通过，59 项测试通过、0 失败。新增回归覆盖跨类型同 ID 标签隔离、重复打开去重、切换与相邻关闭、批量删除关闭、重命名联动及 32 标签预算。构建仅保留已有第三方 CSS `:export` 和大型 chunk 提示。`git diff --check` 通过。

仅修改前端和设计/交付文档，本轮未重复运行 Rust 回归。已源码核对 Light/Dark/System 及 hover、focus-visible、active、selected、disabled、列表选中优先与组件层叠；未做浏览器或 Windows WebView2 界面实测。未启动服务、浏览器或长期后台进程，临时验证脚本已清理。仍在 develop，未提交、未推送，无远端可同步。
