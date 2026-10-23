# P3 Markdown 与旧草稿迁移

2026-10-23，WSL 验证；P2 提交 `8982302`。

## 实现范围

- “快速草稿”导航更名为“云文档”，保留 `/files/drafts` 和既有工作区 Tab。首次进入按 25 条一批读取旧 SQLite 恢复内容，完成或报告失败后加载文档库；不自动打开首个文档。
- 迁移目标 ID 从库 ID 与旧草稿 ID 确定性生成。原内容一次写入不可变修订，读回验证后记成功；发布前中断没有有效头，重试继续；已发布目标不重复创建，也不以旧内容覆盖用户后续修改。
- 保留名称、Markdown 类型、编码、时间戳与正文换行。默认编码字段兼容 P2 的 UTF-8 文档。旧表和外部源文件保持不变；非法名称、同名冲突等逐项报告，提供“打开旧草稿”与重试入口。返回云文档前等待旧恢复副本写入。
- 通过公共出口懒加载原 wangEditor 及 MarkdownContextMenu，保留查找、目录、右键、撤销重做。编辑器尚未完成 120 ms Markdown 转换时也参与关闭保护；页面切换先 flush，旧回调不能污染新文档。
- wangEditor 增加可选图片上传钩子。现阶段沿用原 data URL 处理与内容上限，旧内嵌图片可继续读取；受控独立附件与资源导出留在 P6/P8，未宣称已完成附件外置。

## 验证记录

| 检查 | 结果 |
|---|---|
| `cargo test --manifest-path src-tauri/Cargo.toml --no-default-features --features binding-export cloud_document --lib` | 18 通过、0 失败；新增真实 SQLite 恢复迁移与中断/幂等/源文件不变测试 |
| `cargo clippy --manifest-path src-tauri/Cargo.toml --no-default-features --features binding-export --lib -- -D warnings` | 通过 |
| `cargo fmt --manifest-path src-tauri/Cargo.toml --check` | 通过 |
| `pnpm bindings:generate`、`pnpm bindings:check` | 通过；DTO、Command、权限与类型化 Mock 同步 |
| `pnpm typecheck`、`pnpm build` | 通过；Markdown 继续懒加载，画板/表格尚不进入当前页面 |
| `pnpm test` | 107 文件、591 项通过、0 失败 |
| `pnpm --package=playwright@1.62.1 dlx -c 'node scripts/verify-cloud-library.mjs /root/.cache/ms-playwright/chromium-1243/chrome-linux64/chrome'` | 6 组通过、0 失败；新增 Markdown 立即关闭、A/B 切换、迁移失败恢复入口 |

测试只使用临时数据库/目录与类型化浏览器 fixture，未对用户旧草稿执行迁移。生产迁移在用户通过既有开发启动入口打开云文档时发生，原数据保留。验证端口 1423 与测试浏览器已关闭，原 1420 服务保留。

## 待验收

Windows WebView2 主题和交互、真实用户旧库迁移、旧相对资源/外置附件、编码导出与最大负载性能尚未验收。已有旧草稿的其他行为保留，不把有限测试当作所有 Markdown 语法无损承诺。状态为待验收；后续继续 P4 文档库导航和单项管理。
