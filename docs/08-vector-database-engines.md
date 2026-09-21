# 向量数据库引擎配置

## 1. 范围

- AI 设置支持 PostgreSQL、Qdrant、Milvus、Weaviate、Elasticsearch，每种引擎最多保存一套命名配置。
- 可指定一个默认引擎，供后续知识库创建流程预选；知识库仍应保存显式的引擎引用。
- 当前切片只保存连接参数并执行只读测试，不安装扩展，不创建表、数据库、Collection 或向量数据。

## 2. 配置契约

- Qdrant、Milvus、Weaviate、Elasticsearch 的连接参数仅主机／地址必填，其余字段允许留空；填写后仍执行格式与范围校验。配置名称沿用原规则。
- 可选数值留空保存为 null，不以 0 代替；已有配置与凭据不做迁移或自动回写。Qdrant 未填写端口时仅在连接测试中使用 6333，Weaviate 未选择 schema 时使用 HTTP，未填写 gRPC 地址时跳过其可达性检查，Milvus 未填写数据库时省略 dbName。

- PostgreSQL：主机、端口、数据库、用户名、密码、SSL 模式。SSL 模式为 `disable`、`prefer`、`require`、`verifyFull`。
- Qdrant：主机、端口、API Key、TLS 开关，以及 `collectionPrefix`、`shardNumber`、`replicationFactor`。
- Milvus：HTTP(S) 地址、数据库、用户名、密码，以及 `collectionName`、`shardsNum`、`replicaNumber`。
- Weaviate：主机、gRPC 地址、`schema`（`http` 或 `https`）、API Key，以及 `collectionPrefix`、`desireShardCount`、`replicationFactor`。
- Elasticsearch：HTTP(S) 地址 `addr`、用户名、密码，以及 `indexName`、`numberOfShards`、`numberOfReplicas`。副本数允许为 0。
- 配置名称只用于展示；稳定标识为 `postgresql`、`qdrant`、`milvus`、`weaviate` 或 `elasticsearch`。不同引擎允许使用相同名称。
- 非敏感参数以版本化 JSON 保存在 SQLite。密码和 API Key 单独使用 Windows 当前用户 DPAPI 保护，配置 DTO 只返回 `hasSecret`。

## 3. 连接测试

- 测试使用当前未保存表单，最长 8 秒，全应用最多并发 2 个，不保留外部连接。
- PostgreSQL 执行 `SELECT 1` 并查询 `pg_extension` 中的 `vector`。缺少或无法确认 pgvector 时返回警告，不阻止保存。
- Qdrant 使用 `GET /collections`；配置 API Key 时通过 `api-key` Header 发送。
- Milvus 使用 `POST /v2/vectordb/collections/list` 并传递 `dbName`；同时提供用户名和密码时使用 `username:password` Bearer 凭证。
- Weaviate 使用 `GET /v1/meta` 验证 HTTP API 和 API Key，再建立一次 gRPC 地址的 TCP 连接验证其可达性；API Key 使用 Bearer 凭证。
- Elasticsearch 使用 `GET /` 读取节点版本元数据；同时提供用户名和密码时使用 HTTP Basic 凭证。
- HTTP 客户端禁止重定向并将测试响应限制为 64 KiB。远端返回内容不直接透传到前端或日志。
- HTTP 客户端不保留空闲连接；配置写入、默认切换、删除和测试状态回写通过单一服务锁串行化，避免并发更新写入过期状态。
- `healthy`、`warning`、`failed` 都是测试终态；保存不要求测试成功。

## 4. 测试凭据与状态

- 测试后端为结果签发随机凭据，最长有效 5 分钟、单次使用，进程内最多保留 6 项。
- 保存请求带回测试凭据时，后端重新计算规范化连接和密钥指纹；完全匹配才把测试结果写入配置。
- 修改连接字段或密钥会使状态回到 `untested`；只修改展示名称保留最近测试状态。
- 对当前已保存且完全匹配的配置执行测试时，测试状态立即持久化。

## 5. 默认与删除

- 第一套保存成功的配置自动成为默认引擎。
- 默认引擎不要求测试成功；调用方真正使用连接时仍必须处理连接失败。
- 删除默认配置后按 PostgreSQL、Qdrant、Milvus、Weaviate、Elasticsearch 顺序选择下一套已保存配置；没有剩余配置时默认引擎为空。
