# 接口捕获

入口 `/api`：调试、集合、配置。集合已接入嵌套目录、完整右键菜单、名称/URL 搜索、同集合拖拽与键盘移动、HTTP/WS 定义保存及右侧多标签，共用参数/请求头配置、授权继承与有效配置预览；请求发送及 Python 环境和执行按[集合实施计划表](./接口集合-实施计划表.md)逐阶段交付。视觉继承 `DESIGN.md` 3.4/3.5 的分栏语义令牌。

## 使用与范围

- 默认选择活动物理网卡的 IPv4（排除回环、链路本地和 Mihomo fake-IP），可切换网卡和 1024–65535 监听端口。
- 默认开启工具栏地球图标“自动接管系统代理”：监听成功后将当前用户 WinINet HTTP/HTTPS 代理切换到捕获地址；原手动代理作为上游，保留协议映射与 bypass。停止、页面断开、应用退出时恢复原配置；应用异常退出后在下次启动恢复。暂停只停止记录，继续代理。
- 接管前以 DPAPI 加密版本化备份到 `capture-proxy.dpapi`，原子落盘后才修改系统代理；文件锁防止多个应用实例同时接管。写入后读回的配置须和捕获代理一致，接管才算成功。失败尝试回滚，恢复失败保留备份并通过状态和 Toast 报告，可点击重试还原。其他应用或用户改过配置时不覆盖其新设置。
- PAC/WPAD 自动配置与需要凭据或非 HTTP 上游不自动串联，启动时返回明确错误。可关闭地球图标，仅在待调试客户端配置捕获地址。不会修改 WinHTTP；不遵循系统代理或已建立长连接的应用需要自身代理设置／重新连接。
- 可监听明确的本机地址，拒绝通配地址、多播地址与远端客户端；服务作用域限当前计算机。不能将目标端口设置为自身监听端口。
- 暂停仅停止创建新捕获，转发继续；恢复后记录新请求。停止、关闭接口工作区、消费者失联或应用退出都会取消并等待连接任务结束，然后释放监听端口。
- 无信任证书时 HTTPS 以 CONNECT 隧道转发；安装本应用当前用户根证书并重启捕获后，使用 TLS 终止解密，始终验证上游证书。固定证书或使用独立信任库的应用可能拒绝连接。
- 本地连接协商 HTTP/1.1，上游可使用 HTTP/2；WebSocket 转发并记录握手，SSE 流式转发和预览。捕获模块不解析 WebSocket 帧；集合由独立模块承载，进度见集合计划。普通 HTTP/HTTPS 请求可通过右键菜单按 1–5 次重发。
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


### 列表、复选筛选与应用程序（2026-10-30）

- 鼠标点击导航、捕获行及面板空白不绘制焦点框；键盘保留中性焦点反馈。捕获表格按过滤后行索引显示斑马纹，选中优先于悬停和斑马纹。样式同步 DESIGN 与全局语义令牌。
- 列宽复用数据库表格的原生水平 resize、ResizeObserver 和 colgroup；拖动表头右下角，或聚焦表头后使用左右方向键，Shift 扩大步长。范围 48–1200px；观察器在切换页面和卸载时断开。移除收藏列，保留收藏筛选和详情收藏。
- 筛选默认 All，删除“全部版本／全部类型／全部状态”按钮。右侧固定更多图标，提供 CSS、JS 复选项；方法、状态码、服务器 IP、应用程序通过表头下拉复选，同列取并集、跨列取交集。空选择表示不限，各表头可清除筛选。
- URL 展示去除 HTTP/HTTPS 默认端口，保留非默认端口和参数；服务器 IP 列仅显示地址，兼容 IPv4/IPv6。原始记录和复制内容继续保留原捕获值。点击抽屉外关闭，点击其他记录直接切换，外部菜单保持可操作；外部鼠标关闭不强制恢复旧焦点，Escape 关闭仍恢复焦点。
- Rust DTO 新增可空 `application`，通过 Specta 同步 bindings 和测试数据。Windows 每个已准入连接只查询一次 TCP 四元组所属 PID，并只读解析可执行文件名；不请求管理员权限，不保存路径或命令行。最多保留于现有 16 个连接和 300 条记录；无新增进程缓存、轮询或线程池。共享 4 个 blocking slots，等待槽位最多 100ms、等待结果最多 250ms；已开始的查询由现有 TaskTracker 持有并在停止时等待。端口表单次分配限制 4 MiB，解析沿用 4096 行上限。
- 查询超时、权限不足、连接过早消失或超出表上限显示“未知应用”；只识别直接连接捕获器的本机进程，不推断中间代理之前的应用，也不追溯旧记录。

本次前端从 Windows CMD 调用 WSL，确认沿用 WSL Node 24.18.0、pnpm 11.14.0 和 `/root/.local/share/pnpm/store/v11`；没有使用 Windows Node 读写已有 WSL node_modules，没有安装依赖或生成 Windows 桌面发行包。Rust Windows 原生检查使用独立的既有 `%LOCALAPPDATA%\DeveloperToolbox\cargo-target`。

| 命令／检查 | 结果 |
|---|---|
| `pnpm typecheck` | 通过 |
| `pnpm test src/features/api-capture/model.test.ts src/stores/workspace-tabs-store.test.ts` | 19 通过、0 失败；覆盖复选组合、未知应用、CSS/JS、默认与非默认端口、IPv6及参数保留 |
| `cargo test --offline --manifest-path src-tauri/Cargo.toml --no-default-features --features binding-export --lib modules::api_capture -- --test-threads=2` | WSL 和 Windows 原生分别 33 通过、0 失败、1 个性能夹具默认忽略 |
| Windows 原生 Cargo，以上参数改用 `capture_identifies_the_client_of_a_live_local_connection -- --test-threads=1` | 1 通过、0 失败；本机临时 TCP 连接识别当前测试进程，错误端点不匹配 |
| `cargo check --offline --manifest-path src-tauri/Cargo.toml --target x86_64-pc-windows-gnu --no-default-features --features binding-export --lib` | 通过 |
| `cargo run --offline --manifest-path src-tauri/Cargo.toml --no-default-features --features binding-export --bin export-bindings -- --check` | 通过 |
| `cargo clippy --offline --manifest-path src-tauri/Cargo.toml --no-default-features --features binding-export --lib` | 通过，保留 cloud_document_repository 的 2 条既有告警 |
| `cargo fmt --manifest-path src-tauri/Cargo.toml -- --check`、`git diff --check` | 通过 |

Light/Dark/System、hover、focus-visible、active、selected、disabled、选中优先级和菜单浮层边界已作源码检查；未做本轮 Windows 界面视觉、实际拖拽、系统主题切换及真实浏览器流量复核，也未重做性能对照或桌面打包。本轮测试没有改动真实系统代理或 ROOT 证书库，没有调用外部服务；测试监听和进程随回归结束释放，未启动长期开发服务或浏览器。


### 筛选栏与列边界修订（2026-10-30）

- 恢复横向 1xx–5xx 分组，与状态码字段复选过滤共同生效。All 一次重置搜索、收藏、传输、版本、状态范围、内容类型、CSS/JS 和四个字段过滤，并关闭搜索框；任何过滤启用时 All 不显示为选中。
- 搜索移入筛选组右侧，默认仅显示图标，复用现有 Radix/shadcn Popover 点击展开输入框。右侧顺序为搜索、收藏、更多；收藏紧邻更多左侧。字段菜单移除重复字段标题和清除按钮，只显示选项，复选勾选图标通过接口菜单边界 CSS 移至右侧，不影响其他页面菜单。
- 表头与数据列的竖分割线使用 `--capture-column-divider`，映射已有 `--border-strong`。原生拖拽区右边缘距分割线内边缘为 `--capture-column-resize-gap`（2px）；观察宽度及 colgroup 统一计入 2px 净距和 1px 边框。去掉表格的 `min-width: 100%`，修复宽窗口额外扩列造成 URL 拖拽区与实际边界错位。总列宽继续限制在 48–1200px，键盘调宽保持有效。
- 验证从 Windows CMD 调用既有 WSL Node 24.18.0／pnpm 11.14.0／同一 store；未安装依赖或混用 Windows node_modules。`pnpm typecheck` 通过；`pnpm test src/features/api-capture/model.test.ts src/stores/workspace-tabs-store.test.ts` 为 24 通过、0 失败，新增 1xx–5xx 与精确状态码组合及 pending 排除覆盖；`git diff --check` 通过。
- Light/Dark/System 令牌映射、hover、focus-visible、active、selected、disabled、菜单浮层边界和选中优先级已作源码检查；未进行本轮 Windows 实际像素间距、拖拽及界面视觉复核。本轮未改后端，未重跑 Rust 检查；未启动长期服务、浏览器或保留测试进程，临时检查脚本已清理。


### 默认铺满与运行圆点（2026-10-30）

- 表格观察视口实际可用宽度，将剩余空间优先分配给 URL，再分配其他未手动调宽的列；明确调宽的列保持指定宽度。表格、colgroup 和表头原生拖拽区共用最终宽度，继续保留 2px 净距及 48–1200px 列宽约束；窗口和侧栏调整时重新计算，观察器有卸载 cleanup，程序布局变化不会被记为用户调宽。键盘调宽从当前显示宽度开始。
- 明显竖分割线仅保留在表头，数据行不显示竖线，仍保留斑马纹、横线及中性选中反馈。
- 代理左侧圆点跟随 `status.running`，使用 `--capture-running-indicator` 映射绿色 `--success`；启动成功和暂停时均为绿色（暂停不停止代理），停止／未启动时为中性色。同步 DESIGN、令牌和页面边界样式。
- 使用同一 Windows CMD → WSL Node 24.18.0／pnpm 11.14.0／既有 store。`pnpm typecheck` 通过；`pnpm test src/features/api-capture/model.test.ts src/stores/workspace-tabs-store.test.ts` 为 24 通过、0 失败；`git diff --check` 通过。未改后端，不重复 Rust 检查。
- Light/Dark/System、hover、focus-visible、active、selected、disabled 与层叠覆盖已作源码核对；本轮 Windows 实机宽度、拖拽和启动后圆点视觉尚未验证。本轮无长期服务、浏览器或测试进程保留。


### 拖窄字段误增 ID 列修复（2026-10-30）

原因：原铺满策略在 URL 等字段被手动调窄后，仍将释放空间重新分配给其他未操作字段，首先影响 ID。现将初始自动铺满与手动调宽分开：首次鼠标或键盘调宽固定全部当前显示宽度；后续只改变目标字段，右侧留白列吸收剩余宽度，表格仍覆盖视口。窗口变化也只调整留白；字段总宽超过视口时横向滚动。虚拟表格占位行的 colspan 与留白列同步，留白不显示字段标题或竖分割线。

| 本轮检查 | 结果 |
|---|---|
| Windows CMD → 同一 WSL Node 24.18.0／pnpm 11.14.0／既有 store，`pnpm typecheck` | 通过 |
| `pnpm test src/features/api-capture/model.test.ts src/stores/workspace-tabs-store.test.ts` | 34 通过、0 失败；覆盖默认铺满、八个字段分别缩窄时其他字段不变、连续缩窄及窗口变宽／变窄 |
| `node /tmp/tools-desktop-capture-resize-visual.mjs`，隔离 Chromium 原生鼠标拖拽 | 通过；1920px 窗口视口宽 1631px，URL 855→735px，ID 保持 56px；方法 96→76px，其他列不变；URL 再拖宽到 795px；窗口变为 2100px 后字段宽度不变、表格覆盖 1811px 视口；Dark 应用程序 164→144px，ID 仍为 56px |
| `git diff --check` | 通过 |

预览复用既有 shadcn Table 与原生 CSS resize，仅模拟本地 IPC 数据，不访问真实系统代理、ROOT 信任库或外部服务。Light 与 Dark 实际鼠标拖动通过；System 使用相同解析令牌。hover、focus-visible、active、selected、disabled 的既有语义及 2px 间距保持不变。此为 WSL Chromium 交互检查，不等同 Windows WebView2 实机验证。未改后端，未重复 Rust 检查。测试 Chromium 已退出；本轮独占 Vite 1422 已关闭，确认端口释放；临时脚本已清理，无新增保留进程。


### 滑动多选与捕获右键菜单（2026-10-30）

- 数据行左键滑动可选择连续区间，Ctrl/Cmd 加选／切换、Shift 连选、Space 切换单行，Ctrl/Cmd+A 选择当前筛选结果。拖动不会打开详情；视口边缘只持有一个 requestAnimationFrame，按帧最多滚动 16px，达到边界、松开、取消、切换页面或卸载时停止并清理。选择集合及手势快照最多 300 项。单击继续查看详情，修饰键选择关闭详情以腾出列表空间。
- 右键已选行保留多选，未选行改为该行；空白右键不复用上次记录目标。菜单复用现有 ContextMenu/Sub 组件：复制 cURL；复制 URL、域名、路径、TSV 行；全选、反选、相同域名、相同路径、相同 URL；浏览器打开；重发 1–5 次；高亮颜色；收藏／取消收藏；删除。除浏览器打开仅作用于右键当前行外，批量操作针对当前筛选结果中的选中项，包含未挂载的虚拟行。域名比较不含端口，路径比较不含查询参数，URL 使用标准解析后的完整地址。
- 选中数量使用全局状态栏。高亮提供无、红、橙、黄、绿、蓝、紫，映射既有语义令牌；淡色行面与左侧色条区分高亮，选中及悬停仍保持中性表面。Light/Dark/System、hover、focus-visible、active、selected、disabled、右键浮层与弹窗规则已作源码核对；不修改其他页面的 ContextMenu 或弹窗按钮样式。
- Rust 新增类型化批量 mutation、cURL 导出、按记录 ID 打开浏览器、重发命令，DTO／Specta bindings／Mock／ACL 同步。每次 1–300 个有效 ID；批量修改先校验全部记录仍存在后原子执行。收藏与高亮只属于本次应用会话，不突破 300 条保留上限；删除不终止网络转发，在途响应不会复活被删记录。浏览器仅接收后端捕获记录中校验后的 HTTP/HTTPS 地址，拒绝控制字符、凭据与其他协议，平台调用共享 4 个 blocking slots。
- cURL 使用 POSIX shell 引号安全转义 URL、方法及请求头；正文使用实际保留的原始字节经 Base64 管道传入，兼容二进制，不读取 Hex／文本预览作为原文。省略 Host、Content-Length、连接相关／Connection 指定逐跳头及代理认证头，由客户端重建。导出最多 4 MiB；cURL 导出与重发共用单任务准入，防止重复快照。请求正文必须已读到结束且未截断，记录必须已完成；未解密 CONNECT、WebSocket、SSE 及不完整请求明确返回错误。
- 重发要求捕获仍在运行，次数 1–5；一个批次最多 300 条记录、1500 次请求，顺序发送且同时最多 1 个请求，不设置自动重试，不跟随重定向。专用客户端不保留跨 origin 空闲连接，经过当前捕获代理发送，使用受保护的本应用 CA 验证解密链路并继续验证上游。初始化共享 4 个 blocking slots；请求复制最多保留 300 份有界请求正文／头。每个请求最多 15 秒（连接最多 10 秒），批次最多 120 秒，响应读取单次最多 8 MiB、批次最多 64 MiB，流式消费，不聚合到内存。
- 重发进入 TaskRegistry，与监听的 CancellationToken、应用退出及消费者断开绑定；已启动的客户端初始化和重发工作由 TaskTracker 追踪，停止等待其释放。重发使用独立的前端忙碌状态，期间仍可通过既有“停止捕获”取消，禁止同批重复启动。失败或超时停止剩余请求并报告稳定错误码，已经发送的请求无法撤回；菜单次数表示对每条选中记录发送相应次数。

本轮验证沿用 Windows CMD → WSL Node 24.18.0／pnpm 11.14.0／同一 store，没有安装依赖或混用 Windows node_modules；Windows 原生 Cargo 使用既有独立 target。命令与结果见本轮最终检查记录；所有网络回归仅使用本机临时端口与隔离数据，没有调用生产、外部 AI、真实系统代理或 ROOT 安装／移除。


| 本轮最终检查 | 结果 |
|---|---|
| `pnpm typecheck` | 通过 |
| `pnpm test src/features/api-capture/model.test.ts src/stores/workspace-tabs-store.test.ts` | 37 通过、0 失败 |
| `cargo test --offline --manifest-path src-tauri/Cargo.toml --no-default-features --features binding-export --lib modules::api_capture -- --test-threads=2` | WSL 与 Windows 原生分别 39 通过、0 失败、1 个性能夹具按默认忽略 |
| `cargo check --offline --manifest-path src-tauri/Cargo.toml --target x86_64-pc-windows-gnu --no-default-features --features binding-export --lib` | 通过；最终改动同时经 Windows 原生 Cargo 测试编译覆盖 |
| `cargo run --offline --manifest-path src-tauri/Cargo.toml --no-default-features --features binding-export --bin export-bindings -- --check` | 通过 |
| `cargo clippy --offline --manifest-path src-tauri/Cargo.toml --no-default-features --features binding-export --lib` | 通过；仅保留 cloud_document_repository 的 2 条既有告警 |
| `cargo fmt --manifest-path src-tauri/Cargo.toml -- --check`、`git diff --check` | 通过 |
| `node /tmp/tools-desktop-capture-actions-visual.mjs` | 隔离 Chromium 验证滑动 1–5 行、右键保留多选、5 行复制、高亮／收藏／删除、全选 120 条含虚拟行、反选、Shift 选择、cURL 导出 ID、重发 3 次、打开当前行、重发期间停止按钮可用；Dark 边缘拖动滚动 480px 后选择 39 条，通过 |

新回归覆盖了二进制请求完整重发 5 次后继续捕获、再导出 cURL、拒绝未读完或截断正文、shell 转义、代理认证头过滤、无效 URL／次数／ID／额外字段、批量修改原子性、在途删除不复活、重叠批次拒绝，以及停止后任务／槽位／端口回收。中间回归发现带 Content-Length 的正文读到最后字节后可能不再次轮询 EOF，导致完整重发记录被误判；现同时按完整长度及流结束确认完成，最终两平台回归均通过。

所有外部网络动作在浏览器预览中使用 IPC Mock，Rust 重发只请求本机临时 HTTP 服务；没有实际打开外部浏览器页面或请求真实业务接口。未进行 Windows WebView2 实机菜单／滑动、HTTPS 重发实网、系统主题切换、桌面打包或长时性能验收。测试 Chromium 已退出，本轮独占 Vite 1422 已关闭并确认端口释放；原有共享服务未停止，临时脚本已清理，无本轮保留进程。改动保留在 develop 工作区，未提交、未推送；无远端，无法核对 origin/develop。


### 自定义重发选项（2026-10-30）

重发子菜单保留 1–5 次快捷项，增加“自定义…”。弹窗“重发选项”按参考图纵向提供次数、延时 (ms)、间隔 (ms)，默认 1／0／0；复用现有 Radix Dialog、数字输入、全局弹窗页脚及语义令牌。首次打开聚焦并选中次数；取消、Escape 和关闭不调用重发，关闭后恢复记录行焦点。打开时快照当前选中 ID，确认后关闭弹窗，后台执行期间仍可通过停止捕获取消。

Rust 新增 `CaptureReplayOptions`（times／delayMs／intervalMs），替代原次数参数，Specta bindings、调用方和 Mock 同步。延时仅在首次发送前等待一次；间隔在上一请求完成后、下一请求发送前等待。前后端均校验非负整数：每条次数 1–1500、批次总次数仍最多 1500（多选时相应降低每条上限）；延时及间隔各最多 60000ms，累计计划等待须小于既有 120000ms 批次总超时。保留每请求 15 秒、单任务准入、顺序发送、响应字节上限及取消回收预算，无新增线程、队列、缓存或后台定时任务；等待由原重发任务拥有一个可取消的 Tokio Sleep。

| 最终检查 | 结果 |
|---|---|
| Windows CMD → 既有 WSL Node 24.18.0／pnpm 11.14.0／同一 store，`pnpm typecheck` | 通过 |
| `pnpm test src/features/api-capture/model.test.ts src/stores/workspace-tabs-store.test.ts` | 45 通过、0 失败；新增自定义整数、总次数、毫秒范围及等待预算校验 |
| `cargo test --offline --manifest-path src-tauri/Cargo.toml --no-default-features --features binding-export --lib modules::api_capture -- --test-threads=2` | WSL 与 Windows 原生分别 41 通过、0 失败、1 个性能夹具默认忽略；验证本机五次二进制重发的初始延时／间隔，延时阶段取消不发送请求并释放任务、槽位、端口 |
| `cargo run --offline --manifest-path src-tauri/Cargo.toml --no-default-features --features binding-export --bin export-bindings -- --check` | 通过 |
| `cargo clippy --offline --manifest-path src-tauri/Cargo.toml --no-default-features --features binding-export --lib` | 通过，仅保留 cloud_document_repository 的 2 条既有告警 |
| `cargo fmt --manifest-path src-tauri/Cargo.toml -- --check`、`git diff --check` | 通过 |
| `node /tmp/tools-desktop-custom-replay-visual.mjs` | Chromium 实际菜单与模态框交互通过：默认值和焦点、2 条记录发送 times=7／delayMs=123／intervalMs=45、非法输入不发送、取消与 Escape 不发送、焦点恢复、重新打开恢复默认值、快捷 3 次仍传零延时／间隔、捕获停止后禁用确认；两按钮实测 32px 高 |

已截图复核 Light／Dark 的标题居中、纵向标签／输入布局及底部按钮；System 沿用同一根主题映射，hover、focus-visible、active、disabled、错误态及层叠已作源码核对。未做 Windows WebView2 实机弹窗及系统主题切换，未打包桌面发行产物；网络回归只访问本机临时接口，预览使用隔离 Mock。预览截图留存 `/tmp/custom-replay-light.png`、`/tmp/custom-replay-dark.png`；本轮脚本、Chromium 与独占 Vite 1422 已清理，端口已确认释放，无新增保留进程。未提交、未推送。


### 捕获选中行配色（2026-10-30）

选中数据行背景统一为 `#d3def6`、文字为 `#336df4`，通过新增的 `--capture-row-selected-background/foreground` 令牌应用，DESIGN 与页面样式同步；Light/Dark/System 均使用用户指定色值。选中态优先于悬停、按压、斑马纹和高亮底色；状态图标与高亮色条保留各自语义，左侧导航与菜单不受影响。

Windows CMD 调用既有 WSL Node 24.18.0／pnpm 11.14.0／同一 store，`pnpm typecheck`、`git diff --check` 通过。`node /tmp/tools-desktop-capture-selection-visual.mjs` 在 Chromium 中直接加载真实 tokens.css 与 capture.css，Light／Dark 各验证 selected、hover、active、hover+active+focus-visible 四组状态，实际计算背景均为 rgb(211,222,246)、文字均为 rgb(51,109,244)；另验证未选中悬停不套用选中色，合计 9 项样式检查通过、0 失败。System 令牌映射、disabled 与其他组件边界已作源码核对；未进行 Windows WebView2 实机视觉或系统主题切换。本轮只改样式和文档，未重跑 Rust 或功能单测；Chromium 与临时脚本已清理，没有启动服务，无保留进程。未提交、未推送。


### 高亮加深与取消行移入效果（2026-10-30）

`--capture-highlight-tint` 从 14% 提高到 28%，加深六种高亮行背景，仍使用既有语义颜色。捕获列表删除 hover 底色规则，高亮不再排除 hover；普通行、斑马纹、高亮行和选中行移入前后背景及文字保持一致。用户指定的选中背景 `#d3def6`、文字 `#336df4` 继续优先于高亮，键盘焦点、按压及状态图标语义保留。同步 DESIGN、全局令牌与页面 CSS。

Windows CMD → 既有 WSL Node 24.18.0／pnpm 11.14.0／同一 store 的 `pnpm typecheck`、`git diff --check` 通过。`node /tmp/tools-desktop-capture-highlight-visual.mjs` 直接加载真实 tokens.css／capture.css，并模拟共享 TableRow 的 hover 工具样式：Light／Dark 各检查普通、斑马纹、六种高亮、选中、高亮且选中 10 种组合，20 项样式检查通过、0 失败；六种高亮均确认不同于原 14% 背景，移入均不变色，选中行仍为指定蓝色。System 映射、focus-visible、active、disabled 与组件边界已作源码核对；未做 Windows WebView2 实机视觉或系统主题切换。本轮无后端修改，未重复功能或 Rust 测试；临时 Chromium 和脚本已清理，未启动服务，无保留进程。未提交、未推送。

### 详情抽屉布局、搜索与文本着色（2026-10-30）

抽屉定位于筛选栏下方的列表区域；请求区顶部为水平标签，右侧依次显示方法、收藏、关闭，下一行显示 URL，再显示工具栏与标签内容。点击外侧列表、空白、筛选或导航关闭；同次列表点击不会立即重新打开详情。搜索输入框在图标左侧同排展开，复用 TextCodeEditor 的搜索状态和视口标记，支持 Enter／Shift+Enter、Ctrl/Cmd+F，Escape 先关闭搜索。只读编辑器增加键盘焦点入口；普通编辑器仍使用原搜索面板。

原始标签移除“重建的 HTTP 文本”提示，对方法、HTTP/1.x／2／3 协议、路径、头部与 JSON 键着色。URL 按协议绿色、分隔符黑色、域名紫色、路径蓝色展示，使用新增全局语义令牌，同步 DESIGN。原始数据保留实际 URL，展示区域继续隐藏默认端口。

| 检查命令 | 结果 |
|---|---|
| Windows CMD → Ubuntu-22.04 内既有 Node 24.18.0／pnpm 11.14.0／同一 store，`pnpm typecheck` | 通过 |
| `pnpm test src/features/api-capture/model.test.ts src/features/api-capture/http-highlighting.test.ts src/components/editors/preserved-line-endings.test.ts src/stores/workspace-tabs-store.test.ts` | 56 通过、0 失败；覆盖协议版本、头部／转义 JSON 键、URL 分段与现有编辑器回归 |
| `node /tmp/tools-desktop-capture-inspector-visual.mjs` | 隔离 Chromium 交互通过：抽屉顶边等于筛选栏底边、顶部操作顺序、URL 四段颜色、同排搜索及总览过滤、原始文本标记、搜索高亮与 Enter 跳转、Escape、Ctrl+F、四类外侧点击、下一次单击打开另一条记录、800px 窗口无溢出、普通编辑器搜索面板回归 |
| `git diff --check` | 通过 |

已截图检查 Light／Dark，System 主题映射及 hover、focus-visible、active、selected、disabled 与层叠作源码核对。用户指定的 `://` 黑色在深色主题仍保持黑色。未进行 Windows WebView2 实机视觉、系统主题切换或桌面打包；本轮未修改后端，未重跑 Rust 检查。预览使用隔离 IPC Mock，没有请求真实接口；截图留存 `/tmp/capture-inspector-light.png`、`/tmp/capture-inspector-dark.png`。临时 Chromium、脚本和独占 Vite 1422 已关闭清理，端口确认释放，无新增保留进程。修改保留在 develop，未提交、未推送；仓库无远端，无法核对 origin/develop。


### 总览标签专属 URL 行（2026-10-30）

仅请求区总览显示 URL 行及其复制按钮；其他请求标签与响应标签均不显示 URL 行。总览移除搜索／复制工具栏，直接显示总览表格；其他标签保留原有搜索、复制和正文模式控件。复用现有组件与主题令牌，仅调整条件渲染，同步 DESIGN，无新增 CSS 或配色。

Windows CMD → Ubuntu-22.04 内既有 pnpm 执行 `pnpm typecheck` 通过（0 错误），`git diff --check` 通过。已源码核对标签切换时清空搜索，以及 Light/Dark/System、hover、focus-visible、active、selected、disabled 沿用既有样式；本轮未重跑单测、浏览器交互或 Windows WebView2 实机视觉。未启动服务，无新增保留进程；改动未提交、未推送。

### 接口环境变量（2026-11-02）

- 配置页新增“环境变量”页签，复用参数键值表格、受保护值弹窗、虚拟列表与公共右键菜单。固定全局集合不能删除或重命名；支持创建、复制、重命名、激活／停用、颜色高亮、删除及显式保存。接口内切换配置分类、调试或集合时保留草稿；关闭工作区与窗口时与接口草稿共同参与离开保护。
- 每个接口保存自己的环境选择；下拉框只列已激活集合，允许“不设环境”。选中时合并全局和所选集合，所选集合的同名变量优先；不设环境仅使用预设变量。普通变量写为 `[名称]`，预设写为 `[$名称]`。已停用或删除的所选集合在发送前返回 `collection.environment_inactive`，要求重新选择，不静默改用其他集合。
- 可编辑文本复用公共 CodeMirror 编辑器，通过 `[`、Ctrl+Space 或右键“变量联想”补全；环境变量在预设之前，完整引用背景高亮，悬停说明显示示例与来源。敏感弹窗保留原生临时输入，通过同一变量列表插入引用，不把输入明文写入 React 草稿或 Query 缓存。无环境或不存在的普通引用保留原文，以兼容 JSON 数组及 Python 下标；未知 `$` 预设明确报错。
- 提供 date、datetime、timestamp、timestampInSeconds、timestampISO、guid、randomBoolean、randomEmail、randomInt3、randomPhoneNumberCN 十项预设。日期使用本机时区，ISO 使用 UTC；随机整数含 0 与 1000 两端。单次请求内相同预设复用同一值，WS 每条新消息重新生成直接使用的预设。
- 后端在最终 URL、参数、请求头、授权、文本／表单正文、脚本及 WS 消息进入现有发送链路前展开变量，随后重新校验大小、协议、头部字符与授权字段。敏感值沿用脱敏匹配器，并登记 URL 编码和 JSON 转义形式；WS 使用连接时冻结的环境快照，关闭连接后释放。
- 版本 1 的集合元数据与变量整体以当前用户 DPAPI 保护，保存到应用数据目录 `api-environments.dpapi`。使用同目录临时文件、sync_all、原子替换与修订号冲突检查；失败保留原文件。没有新增 SQLite migration。敏感变量复用节点／字段绑定、30 分钟 TTL、最多 256 项的受保护草稿，不通过列表返回明文。

| 新增资源 | 硬上限与所有者 |
|---|---|
| 环境集合与变量 | 最多 100 个集合，每集合最多 256 行；变量键 256 字节、值 8192 字节；整个版本化文件明文编码最多 2 MiB，保护后最多 3 MiB；ApiCollectionRepository 唯一拥有，无轮询或常驻缓存 |
| 展开 | 每字段输出最多 2 MiB、每解析器累计最多 16 MiB、递归最多 16 层；最终字段继续受既有 URL、行、脚本、正文预算约束；CPU／文件／DPAPI 操作共用全应用 4 个 blocking slots 和现有任务跟踪、关闭屏障 |
| WS 快照 | 每活动连接有效变量最多 2 MiB，4 个连接合计最多 8 MiB；终态前释放。含变量的待发送消息按至少 1 MiB 预留既有 2 MiB 队列预算，展开后仍受单消息 1 MiB 限制；重发按原始消息签名检查，避免随机预设破坏幂等 |
| 脱敏 | 沿用既有 1200 个模式、128 KiB 模式文本和 8 MiB 匹配器上限；超限发送失败，不放宽既有预算 |
| 前端 | 集合列表与参数表虚拟化；联想最多渲染 30 项，敏感输入的变量菜单虚拟化；编辑器、监听器与菜单在卸载时对称清理 |

环境集合与接口节点禁止共用 UUID，双向创建均在同一写入屏障内检查，避免敏感草稿的归属发生别名冲突。敏感值正文与 URL 编码别名在每次登记前检查既有 1200 项／128 KiB 上限，拒绝超预算后继续分配；普通变量仍受展开总量约束。

本轮验证使用独立 Windows 前端验证副本，统一使用 Windows Node 与 pnpm 11.14.0 及其 store。开发入口原有 WSL 依赖通过 Windows CMD 调用相同的 WSL Node 24.18.0／pnpm 11.14.0，以原 `/root/.local/share/pnpm/store/v11` 离线从锁文件同步；没有在两个系统之间复用 `node_modules`。

| 执行环境与命令 | 最终结果 |
|---|---|
| Windows CMD：`pnpm install --frozen-lockfile`、`pnpm typecheck`、`pnpm build` | 通过，0 错误；保留依赖 CSS `:export` 与大型 chunk 告警 |
| Windows CMD：`pnpm test src/features/api-collections` | 4 个文件，15 通过、0 失败 |
| Windows 原生：`cargo test --manifest-path src-tauri/Cargo.toml --no-default-features --features binding-export --lib api_collection -- --test-threads=2` | 完整回归 120 通过、0 失败 |
| Windows 原生：同上分别筛选 `infrastructure::api_collection_repository`、`environment` | 归属校验后 Repository 回归 30 通过；最终环境与预算回归 30 通过；均 0 失败，与完整回归存在重叠 |
| Windows 原生：同上筛选 `dpapi_round_trip`，单线程 | 当前用户 DPAPI 真实往返 1 通过、0 失败 |
| WSL：同上筛选 `api_collection` | 完整回归 108 通过、0 失败 |
| WSL：同上分别筛选 `infrastructure::api_collection_repository`、`environment` | 最终增量检查分别 30、26 通过，均 0 失败，与完整回归存在重叠 |
| WSL：`cargo run --manifest-path src-tauri/Cargo.toml --no-default-features --features binding-export --bin export-bindings -- --check` | Rust／TypeScript 契约一致 |
| WSL：`cargo fmt --manifest-path src-tauri/Cargo.toml -- --check`、`cargo clippy --manifest-path src-tauri/Cargo.toml --no-default-features --features binding-export --lib` | 通过；Clippy 保留未修改的 cloud_document_repository.rs 第 300、319 行两条告警，不声明严格 `-D warnings` 通过 |
| `git diff --check` | 通过 |

Light／Dark／System、hover、focus-visible、active、selected、disabled、选中优先级及样式边界已作源码核对；尚未进行 Windows WebView2 实机视觉、交互、系统主题切换与性能基线验收，也未制作桌面发行包。回归使用隔离临时数据库、本机回环接口和测试证书，没有调用生产或外部 AI。验证进程均已退出，没有新增保留的开发服务、浏览器或监听端口。改动留在 develop，未提交、未推送；仓库无远端，无法核对 origin/develop。

最终进程复核确认：本任务的 pnpm、Rust 测试、编译与检查进程均已结束。原有 Windows 桌面实例 `tools-desktop.exe`（PID 14988，17:09 启动）及其 Cargo 父进程（PID 28544，17:05 启动）保留，未停止共享实例。界面复核需要先关闭旧桌面窗口，再双击 `C:\Users\Administrator\Desktop\DeveloperToolbox-Dev.cmd`，以加载新增的后端 Command。
