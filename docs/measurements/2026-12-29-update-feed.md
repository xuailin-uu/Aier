# Windows 公开发行版检查更新

基线为 develop 的 b81b953（0.1.2）。用户看到的文案对应 update.github_rate_limited。旧检查从匿名 REST 接口读取最新发行，429 或带 Retry-After、剩余配额为零这两种信号之一的 403 会触发提示。未找到该次请求响应头，无法定位具体限流类型、网络出口或重置时刻。[GitHub 的限流说明](https://docs.github.com/en/rest/using-the-rest-api/rate-limits-for-the-rest-api)列出了匿名请求的共享范围。

## 实现和适用依据

- [技术参考 §6](../ts-agent/typescript版本DeepAgent与Langchain框架开发技术参考文档.md)、[生产实践 §4](../ts-agent/typescript版本DeepAgent框架开发常见生产实践.md)、[异常处理 §4、§9](../ts-agent/智能体异常处理.md)要求识别限流信号，区分只读查询和有副作用的操作。已有 Rust ReleaseChecks 统一管理启动、每 12 小时及手动检查、操作锁、取消与退出。没有 Agent 或模型调用，沿用宿主的 reqwest 0.13.4，未加重试、轮询、凭据或新队列。
- [W05、W06](../Windows安装与更新-实施计划表.md) 原来在检查和用户确认下载时都依赖 REST 配额。[private_github.rs](../../src-tauri/src/release_updates/private_github.rs) 现在用已配置的 GitHub 正式版附件入口。先严格核对 302 中的仓库、路径和正式版标签。更高版本才读清单和签名，检查时仅对安装包发 HEAD。下载时重新查版本、核对签名文件，用 GET 的 Content-Length 校验实际字节总数，仍验签并核对产品版本。未修改备份、安装授权或交接。直接读取静态附件也可能受网络限制。入口 404 才探测 REST，单独打开历史仍用分页 API。API 受限或附件异常时不将失败当成已是最新。
- 证据在 Windows 的 `D:\DeveloperToolbox\aier-feed-1229`。原样模块与 src/after.rs 的 SHA-256 均为 205ed498389ef218e5c462b79504467b72b5791a40e95eb9d3c904e159117f20。独立 Windows x64 Release 探针复用锁定依赖，以 url::Url 代替 Tauri 的同一类型，提供最小 DTO 和隔离平台桩。未构建完整应用。probe-aier-feed-probe.exe 的 SHA-256 为 66109d45d486d722c767473e24d721a29afc44a08926d9b59247e3e7bf3e7a4a。两份回环探针仅改请求根地址与测试起点等待，源码及脚本在 src、mock.cjs、bench.ps1 中。

## 结果

- Windows 隔离模块的 `cargo test --release --offline --locked --bin aier-feed-probe` 6/6，`cargo clippy --release --locked --offline --bin aier-feed-probe --tests -- -D warnings` 通过。见 test-final.log、clippy-final.log。WSL 用项目已编译依赖执行 rustc --test，首次手选依赖混用两组 serde 产物，修正为同一组后含交接版本测试 7/7，见 /tmp/aier-feed-1229 下的 run.sh、test.log 和 final.log。rustfmt --check 与 git diff --check 通过。
- Windows 公开附件实测见 real.log。当前 0.1.2 返回无更新，465.830 ms。模拟当前 0.1.1 识别 0.1.2、1061 字节说明和发布时间，1413.970 ms。live-final.log 的 beta.1 也识别 0.1.2。仅请求公开静态资源，未调用生产 API。网络结果耗时独立于页面就绪。
- 隔离回环另外 7/7 符合预期。无正式版返回无更新，入口缺失且 API 限流、附件站 429、跨站跳转、签名文件不符、安装包缺失均返回对应错误。齐备的新版本可发现。见 samples.json、requests.log。fixture.cjs 与 fixture.log 覆盖下载取消、版本变化、篡改拒绝、签名正确后完整写入，共 4/4。使用原测试签名、无可执行内容的字节、临时目录和路径及版本桩。没有执行安装器。

## 后台性能与清理

按[后端规范 §16.1–16.3](../03-backend-standards.md)与[逐页表的关于页](../WebView2资源释放与后台任务优化实施计划表.md)核对。既有 12 月 29 日关于页记录没有相同网络故障数据。Windows 同一机器、同一回环服务、每个响应延迟 40 ms、同版顺序检查三次。起点为 Rust check 调用，终点为返回。构建准备单列，首次旧探针含依赖 62 s，复用依赖后三个探针合计 5.51 s，见 before-build.log、mock-build.log。

| 场景 | 原始耗时 ms | 中位 / 最差 ms | 正确返回 | 请求数 |
| --- | --- | --- | --- | --- |
| 正常旧版 | 67.129、43.393、58.340 | 58.340 / 67.129 | 3/3 | REST 3 |
| 正常新版 | 46.493、44.230、47.353 | 46.493 / 47.353 | 3/3 | 静态 3 |
| REST 403 剩余 0，旧版 | 64.855、69.730、45.094 | 64.855 / 69.730 | 0/3 | REST 3 |
| REST 403 剩余 0，新版 | 63.333、76.801、45.566 | 63.333 / 76.801 | 3/3 | 静态 3 |

正常中位与最差分别变化 −11.847、−19.776 ms。限流场景旧版失败耗时仅供追踪。无额外重试。样本是独立进程，每个进程内串行三次。限流组采样峰值依次为旧、新。私有提交量 1130496、1036288 字节，进程总工作集 6356992、6017024 字节，累计 CPU 31.25、15.625 ms，线程 5、5，句柄 72、72。原始采样见 samples.json。探针全部退出，35877 监听已释放，见 cleanup.log。没有新增缓存、线程所有者、定时任务、页面或 IPC。

未验证完整宿主进程树私有工作集、长驻回收与真实界面首次启动、切页、分屏、最小化、托盘重建、关闭及退出，缺同版本桌面样本。按默认无窗口要求未启动或导航用户应用。页面绘制与布局未改。未做安装版端到端升级、真实交接和回滚，不能据此认定完整性能门禁或安装验收通过。
