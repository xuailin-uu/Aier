# Windows原生编译内存不足修复验证

日期：2026-11-05。分支：`develop`，未提交、未推送。保留上一轮文件管理前端改动；本轮只改构建环境、开发profile与文档，未改Rust业务源码、依赖、锁文件、调试断言、溢出检查或发布配置。仓库未配置远端，无法核对`origin/develop`。

## 故障依据

桌面入口在`rustc`编译`tools_desktop_lib`时以`0xc0000409 / STATUS_STACK_BUFFER_OVERRUN`结束，Tauri返回101，外层启动器返回1。不能仅按该状态名称判断为应用运行时的栈写越界。

Windows System事件2004在17:24:29、17:31:28明确记录虚拟内存不足，当时`rustc.exe`占用分别为9,693,589,504与9,639,170,048字节，WSL也占用约8GB。诊断时D盘仍有约306GB可用，因此没有清理文件、修改分页文件、关闭共享工具或调整WSL配置。

同机原配置复现的编译器采样达到9,873,887,232字节（约9.20GiB），系统剩余提交内存降至约0.66GiB。为避免再次耗尽内存，主动停止该次诊断创建的编译进程；该次不记为成功构建，也不伪记为完整失败复现。用户失败事件与复现采样均保留。

## 修复

- Windows所有项目入口共用的`build-environment.ps1`增加`CARGO_BUILD_JOBS=2`，CMD导入同样生效。继续关闭增量缓存，Cargo产物和临时文件继续位于D盘。
- `src-tauri/Cargo.toml`增加`[profile.dev.package.tools-desktop] debug="line-tables-only"`，只精简本包开发构建的完整类型、变量和参数调试元数据，保留文件名/行号回溯，不重设依赖的调试profile。完整变量级调试信息不再由这个开发profile提供。

该配置语义依据[Cargo调试信息说明](https://doc.rust-lang.org/cargo/reference/profiles.html#debug)、[包级profile覆盖](https://doc.rust-lang.org/cargo/reference/profiles.html#overrides)与[编译并发配置](https://doc.rust-lang.org/cargo/reference/config.html#buildjobs)。本轮没有更换工具链、修改全局系统设置或清空构建缓存。

## 实际验证

环境：Windows Rust 1.97.1、Windows Node v24.12.0；源码仍为原WSL仓库，Windows Cargo输出为`D:\DeveloperToolbox\cargo-target`。所有命令由智能体执行，用户无需输入命令。

| 检查 | 结果 |
|---|---|
| PowerShell语法及环境、CMD子进程环境导入 | 6项通过，0失败 |
| Windows `cargo build --locked --offline --bin tools-desktop -vv` | 成功，退出码0；确认根库使用`-C debuginfo=line-tables-only`且没有`-C incremental` |
| 原桌面入口`C:\Users\Administrator\Desktop\DeveloperToolbox-Dev.cmd` | 实际执行Tauri原有`cargo run --no-default-features --features desktop`，成功显示原生应用窗口 |
| 正常关闭原生窗口 | 主窗口关闭后启动器退出码0，未强制终止应用 |

修复后的直接构建耗时3分55秒，159个编译器采样的峰值私有内存为8,419,438,592字节（7.84GiB），系统剩余提交内存最低约1.92GiB。它们是本机本次构建的诊断记录，不是不同负载下的固定内存上限或应用性能结论。桌面入口另按自身feature组合完成了一次构建与窗口冒烟检查。

窗口检查使用本次独占的回环调试端口19934及D盘新WebView缓存，只检查应用框架可见并请求正常关闭，没有执行文件管理、AI、设置或其他功能操作。未运行启动/页面性能专项、三轮性能回归或完整Rust单测/Clippy；本轮无Rust业务代码变化。保留链接器创建DLL导入库的既有非阻断提示。

证据位于`D:\DeveloperToolbox\native-build-fix-20261105`：`resource-exhaustion.json`、原配置`reproduce.log / memory.json`、修复后`fixed-build.log / fixed-memory.json`、原入口`launcher.log`、`smoke.log / smoke-result.json`及检查脚本。

## 收尾

诊断编译、实际启动的应用、启动器、WebView及调试连接均已结束；Windows/WSL复核1421、19934无监听，本次启动的前端服务进程也已退出。本任务保留进程0。未删除源码、未提交改动、应用业务数据或历史构建缓存。构建profile变化的调试信息限制如上；未宣称已完成应用延迟或资源泄漏验收。

## 后续提高编译并发（2026-11-05）

按用户要求，将Windows项目入口的`CARGO_BUILD_JOBS`从2提高到4。调整前实测20个逻辑处理器、系统提交上限61.75GiB、已提交21.14GiB、剩余40.60GiB。本轮未修改分页文件、WSL配置、开发profile或业务代码；上文2并发的构建采样属于历史验证，不代表4并发的内存或速度结果。

执行Windows PowerShell `D:\DeveloperToolbox\build-jobs-4-20261105\check-environment.ps1`：语法、4并发环境变量、增量缓存关闭、Cargo输出目录、临时目录及CMD子进程导入共6项通过、0失败；`git diff --check`通过。证据保存在同目录`validation.log`。

检查时已有Cargo进程PID12596，未中断它，也未额外启动构建争用资源。新限额在下一次通过项目入口启动Cargo时生效；4并发完整构建、峰值内存与提速效果尚未验证。本轮未启动服务，无本轮后台进程残留，未提交或推送。

## 提高到本机逻辑处理器并发上限（2026-11-06）

按用户“继续提高编译并发到系统的可承受的最大性能”的要求，当前Windows入口配置由4提高到`CARGO_BUILD_JOBS=20`。本机为i9-13900H、14核/20逻辑处理器、31.75GiB物理内存；20是本轮测试的最高档，与本机逻辑处理器数量一致，不代表已经证明所有构建场景的绝对最优。保留精简调试信息、关闭增量缓存和D盘产物规则，本轮未修改Cargo profile、系统分页文件或其他应用的资源配置。

### 对比方法与范围

Windows Cargo 1.97.1，同一WSL源码路径、同一D盘依赖缓存，顺序执行：

`cargo build --locked --offline --no-default-features --features desktop --bin tools-desktop -vv`

每轮由统一Windows构建环境入口启动，仅为该轮设置对应的`CARGO_BUILD_JOBS`。只更新`src-tauri/src/lib.rs`修改时间以强制本项目库及可执行程序重编译，轮末校验源码SHA-256并恢复原修改时间，未修改源码正文；未清理依赖缓存。已记录轮次的库源码SHA-256均为`B62238250BB0145DA80AFA8C21B8CCE3935FF97B785A45867FFEA92E5038B3A1`。

采样间隔2秒，记录本轮编译进程树的私有内存总和、工作集和系统可用内存；剩余提交内存低于6GiB、可用物理内存连续3次低于1GiB，或单轮超过15分钟时，只终止本轮创建的进程树。所有轮次均未触发保护。上述保护属于本次测试脚本，不是项目入口的长期监控机制。

测试前系统提交上限为61.75GiB、已提交18.97GiB；测试期间后续只读快照观察到上限77.75GiB，C盘分页文件已分配30GiB、D盘已分配16GiB。本任务没有调整这些系统设置。首轮包含缓存预热，也不与后续轮次强行视为同负载提速证据；其他工具保持运行，不能排除背景负载与文件缓存波动。

### 实测记录

| 轮次 | 并发 | 脚本总计时秒 | 进程树私有内存峰值GiB | 最低可用物理内存GiB | 最低剩余提交内存GiB | 结果 |
|---|---:|---:|---:|---:|---:|---|
| jobs-4-a，预热 | 4 | 202.84 | 8.430 | 7.595 | 37.671 | Cargo日志完成；采集器未取得退出码 |
| jobs-12-a | 12 | 145.84 | 8.861 | 8.318 | 50.294 | 退出0 |
| jobs-20-a | 20 | 145.41 | 8.940 | 8.989 | 50.784 | 退出0 |
| jobs-4-b，预热后复测 | 4 | 154.36 | 8.369 | 10.248 | 51.226 | 退出0 |
| jobs-20-b | 20 | 142.91 | 8.820 | 11.908 | 51.612 | 退出0 |

脚本计时包含环境入口和采样收尾，Cargo日志自身对应耗时另保存在各轮日志中。首轮采集器因PowerShell进程对象未保留退出码而返回1，Cargo日志为`Finished ... in 3m 18s`；修正为由本轮CMD保存明确退出码后，后续4轮均取得0。保留首轮原始结果，不将采集错误改记为已验证的退出0。采样器中的CPU累计字段未用于估算CPU占用率或并行效率。

20并发两轮总计时约143至145秒，12并发约146秒，预热后4并发约154秒。20并发在本轮场景下可用，12以上的收益已很有限；这组数据不足以保证其他负载下固定提速比例。选择20保留本机全部逻辑处理器的调度上限，未扩大单crate代码生成配置，也未测试超出逻辑处理器数量的档位。[Cargo并发设置说明](https://doc.rust-lang.org/cargo/reference/config.html#buildjobs)定义其为编译器进程数量上限；它不保证持续运行20个进程或CPU一直满载。

### 验证与交付边界

Windows执行`powershell.exe -NoProfile -NonInteractive -ExecutionPolicy Bypass -File D:\DeveloperToolbox\build-concurrency-20261106\check-environment.ps1`，语法、20并发环境变量、关闭增量缓存、D盘Cargo目录、D盘临时目录及CMD子进程导入6项通过、0失败。差异检查使用`git diff --check`。本轮未启动应用或前端服务，不运行页面性能专项；未验收全依赖冷构建、Release构建、同时运行多套编译任务时的稳定性，也不宣称已证明全局最大性能。

证据位于`D:\DeveloperToolbox\build-concurrency-20261106`：`benchmark.ps1`、各轮`.cmd / .stdout.log / .stderr.log / .result.json / .samples.json`、`environment.log`。构建和采集进程均自然结束，保留原有工具；其他任务同期产生的源码/脚本改动未纳入本轮修改。未提交或推送。

## 最终选择12并发（2026-11-06）

用户随后明确要求“设置为12吧”，因此当前Windows入口已由20改为`CARGO_BUILD_JOBS=12`。前节20并发配置及测试为历史记录，当前以12为准。已有`jobs-12-a`原生重编译退出0，耗时145.84秒，本次只调整限额与文档，不重复构建。

执行Windows `powershell.exe -NoProfile -NonInteractive -ExecutionPolicy Bypass -File D:\DeveloperToolbox\build-jobs-12-20261106\check-environment.ps1`：PowerShell语法、12并发变量、关闭增量缓存、D盘Cargo目录、D盘临时目录、CMD子进程导入共6项通过、0失败；`git diff --check`通过。证据位于同目录`validation.log`。下次经项目入口创建Cargo进程时生效，不改变已运行进程的环境。本轮未启动服务或后台编译任务，无新增常驻进程，未提交或推送；全依赖冷构建等未验证范围沿用前节。
