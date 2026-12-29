# 本地知识库测评

这些入口用于 WSL 的隔离集成测试。实验的每次写入都落在独立数据目录和回环服务，Windows 推理产物只放在 D 盘 DeveloperToolbox 下。生成器、向量库和评审器独立启动，脚本不下载模型。无需在应用中配置生产账户。语料生成和留出集见 [夹具说明](../../test/fixtures/knowledge-rag/README.md)，实现依据见 [验收记录](../../docs/measurements/knowledge-rag-2026-12-27.md)。

## 复现实验输入

工作目录为仓库根目录。下表给出命令记录中的变量。所有目录使用绝对路径，测试宿主为 WSL 内 Cargo 产出的测试二进制。

| 变量 | 内容 |
| --- | --- |
| `R` | D 盘独立报告目录的 WSL 路径，含 `dataset/`、`hardware/`、`evidence/authority/` |
| `M` | WSL 实验目录，含 Python 环境、ONNX 权重与 tokenizer、llama.cpp、Qdrant 的独立配置和存储 |
| `DB` | 新实验尚不存在的 WSL 目录。首次入库时创建标记、SQLite、解析文件与映射表 |
| `BIN` | `knowledge_rag_local_e2e` 的测试二进制，整个实验期间冻结 |
| `WIN_PYTHON` | WSL 可启动的 Windows Python 3.12，供匿名管道桥使用 |
| `WIRE` | `$R/accelerated/wire.jsonl`，仅记录模型请求摘要，不含鉴权字段 |

依赖与模型校验清单保存在交付目录的 `evidence/authority/`。需要 Qdrant 1.21.0、BGE 中文小模型 v1.5、BGE reranker base、Qwen3 1.7B Q4_K_M 和独立的 Qwen2.5 3B Instruct Q4_K_M。生成和评审均使用 llama.cpp b13726。CPU 侧的 Windows 依赖与 WSL 前端依赖分开安装。测试安全边界来自 Rust 夹具、回环限定和隔离标记。不要在业务数据目录补建标记。

以下是自动化验证使用的命令和执行顺序。原始数据集与重建数据集二选一，重建时要求输出目录尚不存在。先用同一 WSL 的锁定 pnpm 准备好 Agent 运行时。测试宿主的构建与所有复测使用同一个工作区版本。

```bash
export RUST_MIN_STACK=16777216 TOOLBOX_RAG_CASE_SECONDS=360
export NO_PROXY=127.0.0.1,localhost no_proxy=127.0.0.1,localhost
K=scripts/knowledge-rag
python test/fixtures/knowledge-rag/generate.py "$R/dataset"
python test/fixtures/knowledge-rag/validate.py "$R/dataset" --markitdown
python -m unittest discover -s "$K" -p 'test_*.py'
(cd src-tauri && CARGO_INCREMENTAL=0 CARGO_PROFILE_TEST_DEBUG=0 CARGO_PROFILE_DEV_DEBUG=0 cargo test --locked --no-default-features --features binding-export --lib knowledge -- --skip mineru --test-threads=2)
```

## 回环服务与入库

本轮的 Qdrant 使用独立存储和回环 HTTP 16333、gRPC 16334。先启动该实例，关闭遥测。以下每个常驻进程由一个独立的测试会话持有。先将相同版本的 `accelerator.py` 和 `gen.gguf` 放入 `$R/hardware`，该目录下的 `bin/llama-server.exe` 是 Vulkan 构建。生成端会校验脚本与权重，凭据仅在本机匿名管道和子进程环境中短暂存在。

```bash
python "$K/local_models.py" "$M" "$R/inference.jsonl" --clients 20
python "$K/accelerator.py" gen --python "$WIN_PYTHON" --root "$R/hardware" --slots 20 --pool 49152
python "$K/capture.py" "$WIRE" --vulkan --slots 20 --activity "$DB/activity.jsonl"
"$M/llama-b13726/llama-server" --offline --host 127.0.0.1 --port 18084 --no-webui -m "$M/judge.gguf" --alias qwen2.5-3b-judge -c 49152 --parallel 3 --cont-batching -t 5 -tb 7 --jinja --cache-ram 0
```

生成链路使用 18160 至 18179 对应 18140 至 18159 的独立连接，再经管道转 Windows 的 18087。18086 仅供单独验证。每路有自己的 SQLite 快照、Agent 运行上下文和请求标识。20 路共享 F16 KV 缓存，每个上下文最多使用该次实验指定的 16,384 个位置。争用时可由推理服务暂停再计算，禁止滑窗丢弃前缀。向量与重排共用 18082，各自的编码器互斥，允许独立并行。

```bash
python "$K/run.py" "$BIN" "$R/dataset" "$DB" ingest
python "$K/reconcile.py" "$R/dataset" "$DB" --reembed
python "$K/prepare_parallel.py" "$DB"
python "$K/prepare_parallel.py" "$DB" --verify
```

首次准备检查模型 ID、隔离提供方、独立文件和回环端口，仅在测试库把文本提供方从串行捕获切到并行捕获。写入阶段开始后仅允许只读核验。测评实例的服务及检查记录由本轮写入 `$DB/evidence.json`，缺证时不要复制其他轮次的成绩。实时页由 `progress.py "$DB" "$R" --serve 18126` 提供，`publish.py "$DB" "$R" "$M/snapshots" --follow` 按完整记录更新快照。

## 分阶段执行

先设 `PHASE=nonpdf`。对应的主执行和盲评在独立会话并行运行。阶段锁记录题库、评分输入和主机版本。热更新并发度时先向本轮调度进程发送 USR1，等待所有已分派请求落盘，检查 drained 标记，随后以相同参数和目标并发恢复。窗口 360 秒用于保留原有时限口径。20 路时从 4 路到 20 路按并发倍率延长观察至 1,800 秒，延迟结果仍独立计数。该参数只影响测试进程。

```bash
python "$K/parallel.py" "$BIN" "$R/dataset" "$DB" "$WIRE" "$PHASE" --slots 20 --observation-seconds 1800
python "$K/parallel_judge.py" "$R/dataset" "$DB" --labels "$PHASE" --slots 3 --follow "$DB/$PHASE.complete"
```

每题轮换 B 纯向量、C 混合、D 混合加重排及显式零阈值，再运行 A 无库、E 仅标准原文。N 为 10，K 为 3，混合权重为 0.7。主任务完成后核验日志、评分与失败复测。独立检索可在对应阶段已生成 inputs 后用副本并行执行，结束时加 `--export-only` 重新对账。仅原始执行失败或空答进入复测，保留首次记录。非 PDF 复测的 ATTEMPT 为 2，全量为 3，以便在同一条 HTTP 记录中区分。

```bash
python "$K/retrieval_review.py" "$BIN" "$R/dataset" "$DB" "$M/sweep-$PHASE" "$R/evidence/retrieval-$PHASE" "$PHASE"
python "$K/wire_audit.py" "$DB" "$WIRE"
python "$K/score.py" "$R/dataset" "$DB"
python "$K/repeat_failures.py" "$BIN" "$R/dataset" "$DB" "$WIRE" "$R/evidence/repeat-$PHASE-$ATTEMPT" "$PHASE" --slots 20 --attempt "$ATTEMPT" --observe 1800 --judges 3
python "$K/report.py" "$R/dataset" "$DB" "$R/nonpdf" --phases nonpdf --route agent
python "$K/verify_report.py" "$R/dataset" "$DB" "$R/nonpdf" --wire "$WIRE"
```

以上最后两行仅在非 PDF 阶段执行。未选择知识库时的问答不计检索均值。没有相关证据的题另算误召回、澄清与拒答。无可核验声明时忠实度留空。盲评由 `judge.py` 的量表和校验规则约束，使用问答及实际上下文，同一请求正文可复用已有判词，核对具体证据时仍按本题重新算分。

## PDF 和最终归档

先保存完整的非 PDF 验收快照与对账文件，再调用 MinerU。此处只接受真实解析结果，失败计数和未覆盖题保留。禁止将转换后的 Markdown 作为新语料重复入库。

```bash
python "$K/run.py" "$BIN" "$R/dataset" "$DB" pdf
python "$K/reconcile.py" "$R/dataset" "$DB" --pdf --reembed
```

随后以 `PHASE=full` 重跑 120 题的五个方案，完成独立检索、盲评、失败复测与对账。停止临时发布进程，使用下列入口封存并核对报告。

```bash
python "$K/report.py" "$R/dataset" "$DB" "$R" --phases nonpdf full --route agent
python "$K/verify_report.py" "$R/dataset" "$DB" "$R" --wire "$WIRE"
node "$K/check-report.mjs" "$R"
```

报告校验会对照题库、原文哈希、UTF-16 定位、逐题 HTTP、评审日志、CSV、汇总和配对分母。浏览器检查使用无窗 Chromium 和本地 Playwright。最后使用 `progress.py "$DB" "$R" --final` 保存静态进度，关闭本轮独占服务并核对进程和端口。早期诊断、压力测试与复测均保留独立标识。

## 已知错引回归

`association_check.py` 用于两轮主试验和失败复测封存后的单独诊断。先固定清单、旧运行时和修订运行时的摘要。仅允许切换至清单中的修订运行时。对同一份完整语料执行相同检索任务，按来源、版本、段落和引文匹配首轮输入，在隔离目录下输出两版答案、请求对账和盲评回执。清单来自已见题，不能用作独立留出集或更改首测分数。

```bash
python "$K/association_check.py" "$BIN" "$R/dataset" "$DB" "$WIRE" "$R/evidence/association" "$R/evidence/checks/association-plan.json"
```
