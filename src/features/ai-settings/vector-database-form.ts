import type {
  VectorDatabaseConfig,
  VectorDatabaseConnection,
  VectorDatabaseEngine,
  VectorSecretChange,
} from "../../lib/ipc/bindings";

export type VectorDatabaseDraft = {
  name: string;
  connection: VectorDatabaseConnection;
  secret: string;
  secretDirty: boolean;
  secretVisible: boolean;
  hasSavedSecret: boolean;
  testReceipt: string | null;
};

export type VectorDatabaseDrafts = Record<VectorDatabaseEngine, VectorDatabaseDraft>;

export type VectorDatabaseFieldErrors = Record<string, string>;

export const vectorDatabaseEngines: readonly VectorDatabaseEngine[] = [
  "postgresql",
  "qdrant",
  "milvus",
  "weaviate",
  "elasticsearch",
];

export const vectorDatabaseEngineLabels: Record<VectorDatabaseEngine, string> = {
  postgresql: "PostgreSQL",
  qdrant: "Qdrant",
  milvus: "Milvus",
  weaviate: "Weaviate",
  elasticsearch: "Elasticsearch",
};

export function defaultVectorDatabaseDraft(engine: VectorDatabaseEngine): VectorDatabaseDraft {
  switch (engine) {
    case "postgresql":
      return {
        name: "PostgreSQL",
        connection: {
          type: "postgresql",
          host: "127.0.0.1",
          port: 5432,
          database: "postgres",
          username: "postgres",
          sslMode: "prefer",
        },
        secret: "",
        secretDirty: false,
        secretVisible: false,
        hasSavedSecret: false,
        testReceipt: null,
      };
    case "qdrant":
      return {
        name: "Qdrant",
        connection: {
          type: "qdrant",
          host: "127.0.0.1",
          port: 6333,
          useTls: false,
          collectionPrefix: "developer_toolbox",
          shardNumber: 1,
          replicationFactor: 1,
        },
        secret: "",
        secretDirty: false,
        secretVisible: false,
        hasSavedSecret: false,
        testReceipt: null,
      };
    case "milvus":
      return {
        name: "Milvus",
        connection: {
          type: "milvus",
          address: "http://127.0.0.1:19530",
          database: "_default",
          username: "",
          collectionName: "developer_toolbox_knowledge",
          shardsNum: 1,
          replicaNumber: 1,
        },
        secret: "",
        secretDirty: false,
        secretVisible: false,
        hasSavedSecret: false,
        testReceipt: null,
      };
    case "weaviate":
      return {
        name: "Weaviate",
        connection: {
          type: "weaviate",
          host: "127.0.0.1:8080",
          grpcAddress: "127.0.0.1:50051",
          schema: "http",
          collectionPrefix: "developer_toolbox",
          desireShardCount: 1,
          replicationFactor: 1,
        },
        secret: "",
        secretDirty: false,
        secretVisible: false,
        hasSavedSecret: false,
        testReceipt: null,
      };
    case "elasticsearch":
      return {
        name: "Elasticsearch",
        connection: {
          type: "elasticsearch",
          addr: "http://127.0.0.1:9200",
          username: "",
          indexName: "developer_toolbox_knowledge",
          numberOfShards: 1,
          numberOfReplicas: 0,
        },
        secret: "",
        secretDirty: false,
        secretVisible: false,
        hasSavedSecret: false,
        testReceipt: null,
      };
  }
}

export function defaultVectorDatabaseDrafts(): VectorDatabaseDrafts {
  return {
    postgresql: defaultVectorDatabaseDraft("postgresql"),
    qdrant: defaultVectorDatabaseDraft("qdrant"),
    milvus: defaultVectorDatabaseDraft("milvus"),
    weaviate: defaultVectorDatabaseDraft("weaviate"),
    elasticsearch: defaultVectorDatabaseDraft("elasticsearch"),
  };
}

export function draftFromVectorDatabaseConfig(
  config: VectorDatabaseConfig,
): VectorDatabaseDraft {
  return {
    name: config.name,
    connection: config.connection,
    secret: "",
    secretDirty: false,
    secretVisible: false,
    hasSavedSecret: config.hasSecret,
    testReceipt: null,
  };
}

export function secretChangeForDraft(draft: VectorDatabaseDraft): VectorSecretChange {
  if (!draft.secretDirty) return { type: "unchanged" };
  if (!draft.secret) return { type: "clear" };
  return { type: "replace", value: draft.secret };
}

export function hideVectorDatabaseDraftSecret(
  draft: VectorDatabaseDraft,
): VectorDatabaseDraft {
  return {
    ...draft,
    secret: draft.secretDirty ? draft.secret : "",
    secretVisible: false,
  };
}

export function draftMatchesVectorDatabaseConfig(
  draft: VectorDatabaseDraft,
  config: VectorDatabaseConfig | undefined,
): boolean {
  return Boolean(config)
    && !draft.secretDirty
    && JSON.stringify(draft.connection) === JSON.stringify(config?.connection);
}

export function validateVectorDatabaseDraft(
  draft: VectorDatabaseDraft,
): VectorDatabaseFieldErrors {
  const errors: VectorDatabaseFieldErrors = {};
  const name = draft.name.trim();
  if (!name || [...name].length > 80) errors.name = "配置名称必须为 1 到 80 个字符。";

  const connection = draft.connection;
  if (connection.type === "postgresql" || connection.type === "qdrant") {
    if (!validHost(connection.host)) errors.host = "请输入不含协议和路径的主机名或 IP 地址。";
    if (connection.port != null && !validPort(connection.port)) errors.port = "端口必须在 1 到 65535 之间。";
  }
  if (connection.type === "postgresql") {
    if (!connection.database.trim()) errors.database = "请输入数据库名称。";
    if (!connection.username.trim()) errors.username = "请输入用户名。";
  }
  if (connection.type === "qdrant") {
    if (connection.collectionPrefix?.trim() && !/^[A-Za-z0-9_-]{1,64}$/.test(connection.collectionPrefix)) {
      errors.collectionPrefix = "前缀只能包含字母、数字、下划线和连字符。";
    }
    validateTopology(connection.shardNumber, "shardNumber", errors);
    validateTopology(connection.replicationFactor, "replicationFactor", errors);
  }
  if (connection.type === "milvus") {
    if (!validHttpAddress(connection.address)) errors.address = "请输入仅包含主机和端口的 HTTP(S) 地址。";
    if (connection.collectionName?.trim() && !/^[A-Za-z_][A-Za-z0-9_]{0,254}$/.test(connection.collectionName)) {
      errors.collectionName = "Collection 名称格式不正确。";
    }
    validateTopology(connection.shardsNum, "shardsNum", errors);
    validateTopology(connection.replicaNumber, "replicaNumber", errors);
  }
  if (connection.type === "weaviate") {
    if (!validAuthority(connection.host, false)) errors.host = "请输入可含端口、但不含协议和路径的主机地址。";
    if (connection.grpcAddress?.trim() && !validAuthority(connection.grpcAddress, true)) errors.grpcAddress = "请输入包含端口的 gRPC 地址。";
    if (connection.collectionPrefix?.trim() && !/^[A-Za-z0-9_-]{1,64}$/.test(connection.collectionPrefix)) {
      errors.collectionPrefix = "前缀只能包含字母、数字、下划线和连字符。";
    }
    validateTopology(connection.desireShardCount, "desireShardCount", errors);
    validateTopology(connection.replicationFactor, "replicationFactor", errors);
  }
  if (connection.type === "elasticsearch") {
    if (!validHttpAddress(connection.addr)) errors.addr = "请输入仅包含主机和端口的 HTTP(S) 地址。";
    if (connection.indexName?.trim() && !validElasticsearchIndex(connection.indexName)) errors.indexName = "请输入有效的小写 Elasticsearch 索引名称。";
    validateTopology(connection.numberOfShards, "numberOfShards", errors);
    validateReplicaCount(connection.numberOfReplicas, "numberOfReplicas", errors);
  }
  return errors;
}

function validHost(value: string): boolean {
  const host = value.trim();
  return Boolean(host)
    && host.length <= 253
    && !host.includes("://")
    && !/[\s/@?#]/.test(host);
}

function validPort(value: number): boolean {
  return Number.isInteger(value) && value >= 1 && value <= 65_535;
}

function validHttpAddress(value: string): boolean {
  try {
    const url = new URL(value.trim());
    return (url.protocol === "http:" || url.protocol === "https:")
      && !url.username
      && !url.password
      && (url.pathname === "/" || url.pathname === "")
      && !url.search
      && !url.hash;
  } catch {
    return false;
  }
}

function validAuthority(value: string, requirePort: boolean): boolean {
  const authority = value.trim();
  if (!authority || authority.length > 2_048 || /[\s/@?#]/.test(authority)) return false;
  try {
    const url = new URL(`http://${authority}`);
    const port = url.port ? Number(url.port) : null;
    return Boolean(url.hostname)
      && url.username === ""
      && url.password === ""
      && (url.pathname === "/" || url.pathname === "")
      && (port === null || (Number.isInteger(port) && port >= 1 && port <= 65_535))
      && (!requirePort || port !== null);
  } catch {
    return false;
  }
}

function validElasticsearchIndex(value: string): boolean {
  const index = value.trim();
  return Boolean(index)
    && new TextEncoder().encode(index).length <= 255
    && index !== "."
    && index !== ".."
    && !/[-_+]/.test(index[0] ?? "")
    && !/[\\/*?"<>|,#:\s\u0000-\u001f\u007f]/.test(index)
    && index === index.toLowerCase();
}

function validateTopology(
  value: number | null | undefined,
  field: string,
  errors: VectorDatabaseFieldErrors,
) {
  if (value == null) return;
  if (!Number.isInteger(value) || value < 1 || value > 1_024) {
    errors[field] = "数值必须在 1 到 1024 之间。";
  }
}

function validateReplicaCount(
  value: number | null | undefined,
  field: string,
  errors: VectorDatabaseFieldErrors,
) {
  if (value == null) return;
  if (!Number.isInteger(value) || value < 0 || value > 1_024) {
    errors[field] = "数值必须在 0 到 1024 之间。";
  }
}
