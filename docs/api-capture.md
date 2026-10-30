# 接口捕获

入口 `/api`：调试、集合、配置。集合未提供界面设计，仅保留禁用菜单入口。视觉继承 `DESIGN.md` 3.4/3.5 的云文档分栏语义令牌。

## 使用与范围

- 默认选择活动物理网卡的 IPv4（排除回环、链路本地和 Mihomo fake-IP），可切换网卡和 1024–65535 监听端口。
- 默认开启工具栏地球图标“自动接管系统代理”：监听成功后将当前用户 WinINet HTTP/HTTPS 代理切换到捕获地址；原手动代理作为上游，保留协议映射与 bypass。停止、页面断开、应用退出时恢复原配置；应用异常退出后在下次启动恢复。暂停只停止记录，继续代理。
- 接管前以 DPAPI 加密版本化备份到 `capture-proxy.dpapi`，原子落盘后才修改系统代理；文件锁防止多个应用实例同时接管。失败尝试回滚，恢复失败保留备份并通过状态和 Toast 报告，可点击重试还原。其他应用或用户改过配置时不覆盖其新设置。
- PAC/WPAD 自动配置与需要凭据或非 HTTP 上游不自动串联，启动时返回明确错误。可关闭地球图标，仅在待调试客户端配置捕获地址。不会修改 WinHTTP；不遵循系统代理或已建立长连接的应用需要自身代理设置／重新连接。
- 可监听明确的本机地址，拒绝通配地址、多播地址与远端客户端；服务作用域限当前计算机。不能将目标端口设置为自身监听端口。
- 暂停仅停止创建新捕获，转发继续；恢复后记录新请求。停止、关闭接口工作区、消费者失联或应用退出都会取消并等待连接任务结束，然后释放监听端口。
- 无信任证书时 HTTPS 以 CONNECT 隧道转发；安装本应用当前用户根证书并重启捕获后，使用 TLS 终止解密，始终验证上游证书。固定证书或使用独立信任库的应用可能拒绝连接。
- 本地连接协商 HTTP/1.1，上游可使用 HTTP/2；WebSocket 转发并记录握手，SSE 流式转发和预览。WebSocket 帧解析、请求重放和集合均不在此实现中。
- “原始”是重建的 HTTP 文本视图，保留重复头、请求参数及有限正文预览，不是线上的 TLS/HTTP2 帧字节。二进制、非 UTF-8 或压缩字节显示 Hex；JSON/Tree 仅在预览可解析为 JSON 时可用。
- 我的收藏是当前应用会话的筛选标记，与普通记录共享保留上限。清空包括收藏；捕获内容不写磁盘。

## 所有权与预算

`CaptureService` 是唯一所有者；监听与订阅任务均注册到 TaskRegistry。启动/停止通过异步生命周期锁串行化，活动订阅唯一，重复启动返回稳定错误码，停止与断开幂等。前端重挂载先等待上一订阅释放。

| 资源 | 上限与释放 |
|---|---|
| 监听 | 每应用 1 个，accept backlog 16；仅显式启动创建，启动准备失败不绑定端口 |
| TCP/CONNECT/WebSocket 连接 | 每应用最多 16 个连接任务，另有 1 个有界准入 socket（最多等待 10 秒）；新连接到来时优雅回收最早空闲连接，每次只回收 1 个；活动响应、握手、SSE、WebSocket 和未解密隧道不参与空闲回收；JoinSet 统一持有，停止接收后请求 graceful shutdown，300 ms 后取消剩余连接并 join；单连接最长 300 秒 |
| 请求头 | 每请求 128 项，HTTP/1 接收缓冲 32 KiB |
| 响应头 | 每响应 128 项、32 KiB；上游 HTTP/2 header list 32 KiB |
| 正文预览 | 每方向 32 KiB，超限仍正常流式转发，预览明确标记截断；Hex 最多显示 4096 字节 |
| 捕获环 | 300 条，淘汰最旧记录，收藏不豁免；在途连接至多额外持有 16 条已淘汰记录 |
| 上游连接池 | 每个浏览器连接仅保留当前 origin 的客户端和最多 1 条空闲连接，空闲 15 秒过期；切换 origin／WebSocket 协议模式时先丢弃旧池，连接关闭与停止时释放；最多 16 个归属明确的池，不建立按域名无限增长的全局缓存；上游连接超时 10 秒，读取空闲超时 60 秒 |
| 系统代理租约 | 每应用 1 个；跨实例文件锁持有至恢复完成；活动期间预留全应用 4 个 blocking slots 中的 1 个，保证退出关闭 semaphore 后仍可执行还原；加密备份最多 128 KiB |
| TLS 握手 | 10 秒；不缓存域名证书，签名、平台 TLS 客户端初始化与 DPAPI/证书库操作共享全应用 4 个 blocking slots；TaskTracker 等待已开始的签名结束后才完成停止 |
| Channel | 每次 1 个未确认通知，ACK 队列容量 1，合并变化至少间隔 250 ms；ACK 超时 10 秒触发释放 |
| 前端 | 虚拟列表；详情仅查询当前记录，关闭后 gcTime=0；JSON Tree 最大 1500 节点、24 层 |

首次绑定、连接失败、客户端断开、清空期间仍在传输、暂停、停止与退出均不创建第二个会话。流使用背压；捕获正文不进入 Zustand。密集变化通过有界 Channel 通知修订，列表与当前详情通过类型化 Command/TanStack Query 按修订读取。

## 证书

- 根证书和私钥整体使用现有 UserDataProtector/DPAPI 加密，版本化存入应用目录 `capture-ca.dpapi`；首次创建使用同目录临时文件、sync_all 与 persist_noclobber。非法版本、超大文件或非普通文件拒绝读取。
- 安装/移除通过统一确认弹窗；后端再次检查确认标记，并停止捕获。只访问 Windows 当前用户 ROOT，不要求程序常驻管理员权限，不调用任意 Shell。
- 移除只匹配本应用保存的证书，保留受保护的密钥材料以允许再次安装；配置显示 SHA-256 指纹。变更只记录操作类型，不记录私钥、请求或响应内容。

## 验证

回归使用本机临时端口与自建隔离证书，禁止接入外部 AI、生产 API 或生产数据库。编译与测试不能替代 Windows 实机视觉、信任库安装/移除和资源性能验收；这些结果须单独记录。

### 2026-10-29 执行记录

本次在 `develop` 修改，未提交、未推送；仓库未配置远端，无法核对 `origin/develop`。现有前端依赖由 WSL 的 Node 24.18.0 / pnpm 11.14.0、同一 pnpm store 生成，本轮保持该环境；未混用 Windows `node_modules`，未生成 Windows 桌面发行包。

| 已执行命令 | 最终结果 |
|---|---|
| `pnpm typecheck` | 通过 |
| `pnpm build` | 通过；保留现有大型 chunk 警告 |
| `pnpm test src/features/api-capture/model.test.ts src/stores/workspace-tabs-store.test.ts` | 14 通过，0 失败 |
| `cargo test --manifest-path src-tauri/Cargo.toml --no-default-features --features binding-export --lib modules::api_capture -- --test-threads=2` | 18 通过，0 失败 |
| `cargo check --manifest-path src-tauri/Cargo.toml --target x86_64-pc-windows-gnu --no-default-features --features binding-export --lib` | Windows 目标交叉编译通过，不等同 Windows 实机测试 |
| `cargo run --manifest-path src-tauri/Cargo.toml --no-default-features --features binding-export --bin export-bindings -- --check` | Rust/TypeScript 契约一致性通过 |
| `cargo fmt --manifest-path src-tauri/Cargo.toml -- --check` | 通过 |
| `cargo clippy --manifest-path src-tauri/Cargo.toml --no-default-features --features binding-export --lib` | 退出码 0；未改动的 cloud_document_repository.rs 第 300、319 行各有 1 条既有告警；严格 `-D warnings` 因此不全绿 |
| `git diff --check` | 通过 |

- 回归包含 HTTP/HTTPS、未解密 CONNECT、WebSocket 升级、暂停、清空、预览截断但转发完整、保留上限、自代理循环拒绝、无消费者启动拒绝、重复启动、停止/消费者断开端口释放和证书确认校验。
- 已完成样式源码检查：Light/Dark/System 通过根主题令牌映射；hover、focus-visible、active、selected、disabled、选中优先于悬停及组件边界层叠已核对。未进行 Windows 实机视觉与交互验收。
- 未执行真实 Windows ROOT 安装/移除，未执行 Windows 桌面打包，未开展 Windows 同机负载、内存、句柄和吞吐基线对照；不作性能最优或无泄漏承诺。
- 本次没有启动长期开发服务或浏览器。回归的临时监听与进程已结束，释放后重新绑定端口的断言通过；原有 1420 开发服务及环境服务保持运行。

### IPv4／捕获入口与界面修订

- Windows 只读诊断发现：系统代理为 `127.0.0.1:7897`，旧捕获器监听 `127.0.0.1:9000`；安装证书不会将系统流量送入捕获器。因此补上可关闭的自动接管和上游串联，而非要求重新安装已有证书。
- 左栏复用云文档 ResizablePanel，初始 18rem（288px），最小 14rem、最大 45%；调试操作收敛为有可访问名称的图标按钮，筛选保持单行横向滚动。
- 配置使用 Radix HTTPS 证书 Tab；删除大标题和使用说明，使用紧凑行、换行指纹、32px 复制按钮；修复 ElementButton 图文纵排。同步 DESIGN 与 tokens。
- 验证使用 WSL 原有 Node/pnpm/store，Windows 目标做交叉编译；未混用 Windows 依赖，未改动正在运行的 Windows 系统代理或 ROOT 信任库。

本轮验证命令与记录：

| 命令／检查 | 结果 |
|---|---|
| `pnpm typecheck` | 通过 |
| `pnpm test src/features/api-capture/model.test.ts src/stores/workspace-tabs-store.test.ts` | 16 通过，0 失败；包含物理 IPv4 优先、fake-IP／回环排除和去重 |
| `cargo test --manifest-path src-tauri/Cargo.toml --no-default-features --features binding-export modules::api_capture --lib` | 27 通过，0 失败；覆盖原捕获链路、上游 HTTP／CONNECT、接管失败回滚、异常退出恢复、恢复重试、外部修改保护、跨实例文件锁、超大备份拒绝 |
| `cargo run --manifest-path src-tauri/Cargo.toml --no-default-features --features binding-export --bin export-bindings` 与生成器 `--check` | 通过；契约同步 `systemProxy` 与恢复错误状态 |
| `cargo check --manifest-path src-tauri/Cargo.toml --target x86_64-pc-windows-gnu --no-default-features --features binding-export --lib` | 通过；WinINet 实现完成 Windows 目标编译检查 |
| `cargo clippy --manifest-path src-tauri/Cargo.toml --no-default-features --features binding-export --lib` | 通过，保留前述 2 条既有 cloud_document_repository 告警 |
| `cargo fmt --manifest-path src-tauri/Cargo.toml -- --check`、`git diff --check` | 通过 |
| 浏览器隔离数据预览 | Light／Dark 截图复核；1280px 窗口初始侧栏 288px，拖动后 368px；800px 窗口内容宽 439px、scrollWidth 439px；复制按钮 32px；筛选单行；选中项 hover 前后均为 `rgb(233,234,234)`；键盘焦点环和已安装按钮禁用有效 |

- System 使用根主题解析后的同一令牌；Windows 系统主题切换、真实 WinINet 接管／还原及浏览器实际流量仍未实机验证。浏览器预览使用隔离数据，不能替代 Windows 捕获验收。
- PAC/WPAD、认证上游和非 HTTP 上游暂不自动串联；客户端证书固定、独立信任库、不遵循 WinINet、旧的长连接仍受前述范围限制。
- 本轮启动的浏览器、测试进程与临时监听均在验证后关闭。本任务未停止原有 1420 开发服务；末次复核时它已不再监听，因此临时使用独立 1421 端口预览并在结束后释放，没有新增长期后台服务。
- `develop` 上修改，未提交、未推送；无远端，无法核对 `origin/develop`。桌面复核仍只使用 `C:\Users\Administrator\Desktop\DeveloperToolbox-Dev.cmd`。

### 捕获延迟修订与 Windows 对照（2026-10-29）

确认两处实现问题：原 accept 分支在 16 条连接仍存活时完全停止接收，空闲浏览器 keep-alive 也占名额；同时生产客户端设置了 `pool_max_idle_per_host(0)`，同一连接上的重复请求也重新建连。前一项使等待发生在请求进入捕获记录前，源站本身的 100ms 不能反映此段等待。

- 准入改为 16 个任务加 1 个有界待准入 socket。新连接到来时只优雅关闭最早空闲连接，等待其退出后再启动新任务；不能因为存留的 Notify 再额外回收第二条连接。全部忙碌时等待任务完成或变为空闲，准入最多 10 秒，停止时关闭待准入 socket。
- 交换令牌持续覆盖响应正文和升级隧道；TLS 握手、进行中的请求、SSE、WebSocket、未解密 CONNECT 均不作为空闲连接回收。优雅关闭仍会完成 Hyper 已排队的响应写入。
- 上游客户端按浏览器连接归属，只缓存当前 origin；同源串行请求复用 1 条连接，切换 origin／协议模式先释放旧池；池空闲期限 15 秒。平台 TLS 客户端创建进入现有有界 blocking/TaskTracker。接入 socket 与隧道启用 TCP_NODELAY。
- 没有改动 DTO、前端、系统代理接管或证书信任流程。

同机同负载原生 Windows Debug 测试：Windows 10 build 19045，i9-13900H、20 个逻辑处理器、约 32 GiB RAM；基线 Git 为 `708949906c73c9b030ae1dc11908cefb2ea1fb46`，本轮均为未提交工作树，前后测试二进制 SHA-256 和最终源码 SHA-256 随原始数据保存。源服务在本机临时端口固定等待 100ms；完成并保留 16 条浏览器式连接后，再发送一个请求。每版本 3 轮，截止时间 1500ms。

| Windows 原生指标 | 修复前 | 修复后 |
|---|---:|---:|
| 直接请求中位数 | 107.37ms | 102.71ms |
| 16 条空闲连接后的请求 | 3/3 超时（均超过 1500ms） | 3/3 成功，107.18–110.84ms |
| 上项中位数／最差值 | 截止时间处截断，不能推断真实尾延迟 | 109.73ms／110.84ms |
| 同一连接 4 次请求的上游建连次数 | 每轮 4 次 | 每轮 1 次 |
| 4 次串行请求中位数 | 441.17ms | 439.91ms |
| 测试进程 Private Bytes／Working Set 峰值 | 3,473,408／16,769,024 bytes | 4,771,840／18,522,112 bytes |
| 测试进程句柄／线程峰值 | 162／6 | 195／7 |
| 单次三轮测试进程累计 CPU 样本最大值 | 156.25ms | 265.63ms |

新增有限的空闲复用会保留少量连接与客户端对象，资源峰值并未全面降低；上表仅是该隔离负载的 100ms 间隔采样，不是全应用资源／吞吐验收。WSL 对照也复现原排队，并在修复后三轮完成；其冷客户端 TLS 信任初始化开销不同，不代替 Windows 结果。

原始记录：`docs/measurements/api-capture-latency-2026-10-29/results.json`、`windows-before-resources.json`、`windows-after-resources.json`。可重复夹具为 `latency_tests::capture_latency_profile`（默认 ignored），采样器保存为 `scripts/windows/measure-api-capture-latency.ps1`（本轮使用同内容的临时路径脚本）。夹具不写系统代理或 ROOT 信任库，不请求外部站点。

| 本轮执行检查 | 结果 |
|---|---|
| WSL `cargo test --manifest-path src-tauri/Cargo.toml --no-default-features --features binding-export --lib modules::api_capture -- --include-ignored --nocapture --test-threads=1` | 34 通过、0 失败，含三轮延迟夹具 |
| Windows 原生 Cargo，`--no-default-features --features binding-export --lib modules::api_capture -- --nocapture --test-threads=1` | 33 通过、0 失败，延迟夹具默认忽略 |
| Windows 原生显式运行 `capture_latency_profile --ignored --nocapture --test-threads=1` | 前后各 3 轮；修复后夹具 1 通过、0 失败 |
| `cargo fmt --manifest-path src-tauri/Cargo.toml -- --check`、`git diff --check` | 通过 |
| `cargo clippy --manifest-path src-tauri/Cargo.toml --no-default-features --features binding-export --lib` | 通过；保留 cloud_document_repository 的 2 条既有告警 |

新增回归覆盖空闲连接饱和后仍可请求、一次只回收最早空闲连接、活动流不中断、同源复用、跨 origin 释放旧池、停止后上游 EOF；既有 HTTPS 解密、WebSocket、暂停、清空、正文上限与退出回收继续通过。实际浏览器站点、真实 HTTPS RTT、系统代理串联吞吐和完整 Windows 长时资源协议未测试；不能将局部请求延迟结果表述为全局性能最优或无泄漏。
