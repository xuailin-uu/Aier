# Windows 正式构建耗时对照

同机 Windows x64，i9-13900H、32 GiB RAM，Rust 1.97.1、Node 24.18.0、pnpm 11.14.0。各用独立干净副本，复用 D 盘 Cargo 目录和 pnpm store。走 scripts/windows/build-desktop.ps1 的 Windows CMD 前端构建、Rust release、NSIS、Tauri 签名和发布清单生成。旧版 7c69bc7，新配置使用 8946716 的两个独立副本，后者只改版本与更新说明。没有使用开发构建或省略验签。

按[Cargo Profiles](https://doc.rust-lang.org/cargo/reference/profiles.html)对比全量 LTO、单代码生成单元与 ThinLTO、主包 16 个代码生成单元。依赖保持 1 个单元，保留 opt-level=s、panic=abort、strip、禁用增量及 12 个构建任务。先用发布目录的 .cargo/config.toml 复测，再将同一组参数移入 Cargo.toml。变更影响 release 构建，开发配置不变。回退时恢复 lto=true 并移除 tools-desktop 包的 release 覆盖。

| 样本 | pnpm 安装 | 索引服务 | 主程序 Cargo | 构建至签名和清单完成 |
| --- | --- | --- | --- | --- |
| 0.1.5，原配置，缓存可用 | 1:50 | 10.11 秒 | 31:01 | 约 35:57 |
| 0.1.6，切换配置后首次 | 1:35.6 | 21.22 秒 | 15:38 | 19:49 |
| 0.1.6，新副本复用依赖缓存 | 1:29 | 7.41 秒 | 11:50 | 16:23 |

三个时间列不涵盖全部阶段，总计还包括类型检查、前端、Agent、打包和签名。旧版总计按 clone.log 与 build.log 修改时间估算，另外两次用 start.txt 和 end.txt 计时。编译日志 Compiling 行数依次为 6、637、6。复测包含 Cargo 锁等待，未扣除。本地构建总计不含推送、网络上传和下载验证，0.1.6 四个附件上传加草稿核对另用 17 秒。0.1.6 的第二次产物仅用于对照，未重复发布。

- D:\DeveloperToolbox 下 Aier-015、Aier-016、Aier-016-warm 目录的 build.log，后两者另有 flags.log、metrics.csv。后两次约每 5 秒采样，rustc 私有提交合计峰值分别 14,990,336,000 和 15,006,158,848 字节。旧版缺少相同采样，不能判断内存是否改善。
- 主程序从 60,765,696 增至 70,546,432 字节，安装包从 52,479,929 增至 52,934,285 字节。制品校验见 audit.log 和 online.log。仓库中的版本号和内置日志也不同，各条件仅有一个样本，不能据此承诺固定耗时。
- 根据[后端规范 §16](../03-backend-standards.md)，构建时间单列。按[框架参考 §6](../ts-agent/typescript版本DeepAgent与Langchain框架开发技术参考文档.md)与[生产实践 §4](../ts-agent/typescript版本DeepAgent框架开发常见生产实践.md)保留原有幂等检查与签名回执。没有新增运行时任务或 SDK 接口。未做完整可见桌面启动、各入口、应用运行资源及长期负载对照，编译收益不代表运行性能收益。
