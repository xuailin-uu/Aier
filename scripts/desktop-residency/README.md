# Windows 窗口释放与任务恢复实测

本目录是隔离验收工具。宿主保持 WebView2，采样由单独的测试进程完成。应用正常启动不加载这些脚本。各场景的释放条件和回退要求见[实施计划](../../docs/WebView2资源释放与后台任务优化实施计划表.md)，本轮的[离线报告](../../docs/measurements/2026-12-26-webview2/index.html)无需服务。

## 一次测量的边界

1. Windows 使用新的 `D:\DeveloperToolbox\residency-YYYYMMDD-HHMM`，下面称实验目录。复制本目录的工具文件到该目录顶层。仅接收无 .git、无重解析点的源码导出。放置待测的 `project` 和旧版 `baseline-package`，保留匹配的锁文件，排除工作区的 node_modules、target、个人配置和真实数据库。基线为 41db1eb。任何系统代理、真实凭据、外部 AI、现有用户窗口都不参与。
2. 在实验目录执行隔离插桩，基线使用 `python3 configure.py baseline`，待测版使用 `python3 configure.py`。只对干净导出执行一次。它创建独立应用标识、测试数据根、验证用可执行目标和窗口测试命令。插桩禁止随产品打包。将两版分别构建并冻结，避免共用二进制或交替写依赖。
3. Windows CMD 加载相应源码的 `scripts\windows\build-environment.cmd`。前端在各自源码目录按锁定 pnpm 安装，使用 `pnpm install --frozen-lockfile` 和 `pnpm desktop:prepare`。原生程序由 Windows Cargo 构建 `residency-fixture`，仅写 `D:\DeveloperToolbox\cargo-target`。调试版使用本机测试站点，发行配置启用 `tauri/custom-protocol` 并嵌入本轮前端。将程序和对应前端分别冻结为 `<版本>\residency-fixture.exe` 和 `<版本>\web\`。报告中的版本标签记录每次冻结的实际产物，二进制和前端入口指纹可在样本表核对。
4. 从隐藏的 Windows PowerShell 进程调用实验目录内的 `measure-isolated.ps1`。它加载同一构建环境，通过 Windows CMD 启动 Node 和 `run.mjs --private-desktop`。只接受专用测试程序，校验测试标记和目录。启动器在非输入桌面创建测试窗口，失败即停止。禁止切换输入桌面，也没有回退到当前桌面的入口。1439 和 19892 仅绑定回环地址，同一时间只运行一组。关闭时记录每个已观测进程是否仍存在，按 PID 和创建时间联合判断。异常应保留原始样本与原因。
5. 测量入口的参数记录如下。每次使用未占用的 Series，同一对照组使用同一负载。运行器每个序列最多接收 100 轮，属于测试参数校验。它不会改变业务或终止应用中的任务。后台桌面的窗口内部可以报告可见，计时仅作为隔离参考。前台历史结果另列。不要在用户当前桌面运行前台场景来补数据。

| 比较 | Variant | Scenario | Series、Rounds 与 Target |
|---|---|---|---|
| 退托盘 | before、b10 | sleep、ai、api | 分别为 longprivate、longactiveprivate、longprivate，各 2 轮。long 前缀等待 126 秒 |
| 设置与普通入口 | before、b11 | settings、routes | private11，各 3 轮。按路径核对就绪与错误 |
| 立即进入端口 | b10、b11 | immediate | privport--system-ports，各 3 轮，Target 为 /system/ports |
| 事务、导出 | b11 | transaction、database | begin11、backup11，各 1 轮 |
| 审批、多任务与长命令 | b11 | mixed | stressclose11，1 轮。更早的 longmixed1 另测两次 126 秒 |
| 撤回休眠许可 | b11 | ai | longactivewithdraw，1 轮。仅在最后复核撤回许可，原 AI 消费者重接 |
| 失败保护 | b11 | settings、api | saveguard1、ackguard1，各 1 轮，验证写入失败、消费者超时及重新绑定 |
| 无主窗、分屏 | b11 | headless、split | prv11，各 1 轮 |

## 数据及判定

- `meter.ps1` 采集进程树和私有工作集、提交、累计 CPU、线程、句柄。整树包含子进程和测试控制台。CPU 按相邻样本间持续存在的同一进程增量累加，单核用满为每秒 1000 毫秒。短命进程可能被漏采。私有工作集和提交量不相加。
- `collect.py` 读取第一段隐藏和对应的首次恢复，在隐藏后 123 至 126 秒取中位数，再对独立轮次取中位数。第二段隐藏和失败仍保留在记录内。用户要求小收益不重复调整，低于 20% 仅记录，不改变错误处理和门槛。分组中位、最差、样本不足、超限、前台与隔离的标记可在报告查询。
- `index-probe.rs` 只注入独立的 toolbox-file-index 单测导出，生成 50 万个模拟文件名。以测试编译器的 JSON 增量记录定位对应测试程序，`index-meter.ps1` 调用指定 ignored 测试并记录峰值。最终两版交替各七次。首版与修订版分开。
- `gpu-probe.py` 在 WSL 的实验目录内读取已导出的 Windows 采集实现，生成独立 Rust 测试入口。`gpu-meter.ps1` 复用同版调试依赖，串行、推迟首采各三轮。快照耗时为微秒，首轮、次轮和推迟的准备开销分别记录。原始旧格式两处 icons 字段按位置兼容。后续使用 snapshot_us 和 app_icons。
- `python3 scripts/desktop-residency/port-process-check.py --out "$lab/logs/port-process-synthetic10.json"` 在 WSL 的合成 proc 树上比较匹配结果和子进程成本。此项不等于宿主或整页耗时。
- 在 WSL 仓库根目录以 `python3 -B scripts/desktop-residency/collect.py --lab "$lab" --out "$lab/report" --config "$lab/overview.json"` 生成离线证据。`lab` 指向 D 盘实验目录的 WSL 挂载路径。原始日志和测试用户目录只保留在本机。报告的 `overview.json` 对应选组和说明，`samples.json` 保存各轮摘要、判定、错误与采样标识，`events.jsonl.gz` 保存逐点计数。报告直接内嵌汇总数据，不访问网络。
- 运行器自测使用 `python3 -B -m unittest discover -s scripts/desktop-residency -p test_collect.py` 和 `node --test scripts/desktop-residency/b3-data.test.mjs`。实验目录的 `report-check.mjs` 由 WSL Node 调用，唯一参数为 Playwright 模块路径。以无头 Chromium 检查三种主题、切换、筛选和下载，对外部请求及页面错误报错。前台交互时延的原始门禁仍见[后端规范](../../docs/03-backend-standards.md)。

