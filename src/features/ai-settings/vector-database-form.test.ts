import { describe, expect, it } from "vitest";

import {
  defaultVectorDatabaseDraft,
  draftMatchesVectorDatabaseConfig,
  draftFromVectorDatabaseConfig,
  hideVectorDatabaseDraftSecret,
  secretChangeForDraft,
  validateVectorDatabaseDraft,
} from "./vector-database-form";

describe("vector database form", () => {
  it("allows host-only connections and blank optional numeric inputs", () => {
    const connections = [
      { type: "qdrant", host: "localhost", port: null, useTls: false, collectionPrefix: "", shardNumber: null, replicationFactor: null },
      { type: "milvus", address: "http://localhost:19530", database: "", username: "", collectionName: "", shardsNum: null, replicaNumber: null },
      { type: "weaviate", host: "localhost:8080", grpcAddress: "", schema: null, collectionPrefix: "", desireShardCount: null, replicationFactor: null },
      { type: "elasticsearch", addr: "http://localhost:9200", username: "", indexName: "", numberOfShards: null, numberOfReplicas: null },
    ] as const;
    for (const connection of connections) {
      const draft = { ...defaultVectorDatabaseDraft(connection.type), connection };
      expect(validateVectorDatabaseDraft(draft)).toEqual({});
      expect(secretChangeForDraft(draft)).toEqual({ type: "unchanged" });
    }
  });

  it("creates local defaults for each engine", () => {
    expect(defaultVectorDatabaseDraft("postgresql").connection).toMatchObject({
      type: "postgresql",
      host: "127.0.0.1",
      port: 5432,
      database: "postgres",
      sslMode: "prefer",
    });
    expect(defaultVectorDatabaseDraft("qdrant").connection).toMatchObject({
      type: "qdrant",
      port: 6333,
      shardNumber: 1,
      replicationFactor: 1,
    });
    expect(defaultVectorDatabaseDraft("milvus").connection).toMatchObject({
      type: "milvus",
      address: "http://127.0.0.1:19530",
      database: "_default",
      shardsNum: 1,
      replicaNumber: 1,
    });
    expect(defaultVectorDatabaseDraft("weaviate").connection).toMatchObject({
      type: "weaviate",
      host: "127.0.0.1:8080",
      grpcAddress: "127.0.0.1:50051",
      schema: "http",
      desireShardCount: 1,
      replicationFactor: 1,
    });
    expect(defaultVectorDatabaseDraft("elasticsearch").connection).toMatchObject({
      type: "elasticsearch",
      addr: "http://127.0.0.1:9200",
      indexName: "developer_toolbox_knowledge",
      numberOfShards: 1,
      numberOfReplicas: 0,
    });
  });

  it("keeps stored secrets out of drafts and uses unchanged semantics", () => {
    const draft = draftFromVectorDatabaseConfig({
      engine: "qdrant",
      name: "远程 Qdrant",
      connection: defaultVectorDatabaseDraft("qdrant").connection,
      hasSecret: true,
      testStatus: "untested",
      lastTestedAt: null,
      lastLatencyMs: null,
      lastResultCode: null,
      lastResultMessage: null,
      testDetails: { warnings: [], pgvectorVersion: null },
      createdAt: "2026-01-01T00:00:00Z",
      updatedAt: "2026-01-01T00:00:00Z",
    });
    expect(draft.secret).toBe("");
    expect(draft.hasSavedSecret).toBe(true);
    expect(secretChangeForDraft(draft)).toEqual({ type: "unchanged" });
  });

  it("allows optional milvus credentials and validates supplied collection names", () => {
    const draft = defaultVectorDatabaseDraft("milvus");
    if (draft.connection.type !== "milvus") throw new Error("unexpected draft");
    draft.connection = {
      ...draft.connection,
      username: "root",
      collectionName: "invalid-name",
    };
    const errors = validateVectorDatabaseDraft(draft);
    expect(errors.credentials).toBeUndefined();
    expect(errors.collectionName).toBeTruthy();
  });

  it("maps edited secrets to replace and cleared secrets to clear", () => {
    const draft = defaultVectorDatabaseDraft("qdrant");
    draft.secretDirty = true;
    draft.secret = "new-key";
    expect(secretChangeForDraft(draft)).toEqual({ type: "replace", value: "new-key" });
    draft.secret = "";
    expect(secretChangeForDraft(draft)).toEqual({ type: "clear" });
  });

  it("clears revealed saved secrets but preserves typed unsaved drafts when hidden", () => {
    const revealed = defaultVectorDatabaseDraft("postgresql");
    revealed.secret = "saved-password";
    revealed.secretVisible = true;
    expect(hideVectorDatabaseDraftSecret(revealed)).toMatchObject({
      secret: "",
      secretVisible: false,
    });

    const edited = { ...revealed, secret: "typed-password", secretDirty: true };
    expect(hideVectorDatabaseDraftSecret(edited)).toMatchObject({
      secret: "typed-password",
      secretVisible: false,
    });
  });

  it("rejects protocols in hosts and out-of-range topology values", () => {
    const draft = defaultVectorDatabaseDraft("qdrant");
    if (draft.connection.type !== "qdrant") throw new Error("unexpected draft");
    draft.connection = {
      ...draft.connection,
      host: "https://localhost",
      port: 0,
      shardNumber: 0,
      replicationFactor: 1_025,
    };
    expect(validateVectorDatabaseDraft(draft)).toMatchObject({
      host: expect.any(String),
      port: expect.any(String),
      shardNumber: expect.any(String),
      replicationFactor: expect.any(String),
    });
  });

  it("validates Weaviate addresses and topology fields", () => {
    const draft = defaultVectorDatabaseDraft("weaviate");
    if (draft.connection.type !== "weaviate") throw new Error("unexpected draft");
    draft.connection = {
      ...draft.connection,
      host: "https://localhost:8080",
      grpcAddress: "localhost",
      desireShardCount: 0,
      replicationFactor: 1_025,
    };
    expect(validateVectorDatabaseDraft(draft)).toMatchObject({
      host: expect.any(String),
      grpcAddress: expect.any(String),
      desireShardCount: expect.any(String),
      replicationFactor: expect.any(String),
    });
  });

  it("validates Elasticsearch credentials, index names and replica counts", () => {
    const draft = defaultVectorDatabaseDraft("elasticsearch");
    if (draft.connection.type !== "elasticsearch") throw new Error("unexpected draft");
    draft.connection = {
      ...draft.connection,
      username: "elastic",
      indexName: "Invalid Index",
      numberOfShards: 0,
      numberOfReplicas: -1,
    };
    expect(validateVectorDatabaseDraft(draft)).toMatchObject({
      indexName: expect.any(String),
      numberOfShards: expect.any(String),
      numberOfReplicas: expect.any(String),
    });
  });

  it("invalidates saved test display for connection or secret changes but not name changes", () => {
    const draft = defaultVectorDatabaseDraft("qdrant");
    const config = {
      engine: "qdrant" as const,
      name: "Saved Qdrant",
      connection: draft.connection,
      hasSecret: false,
      testStatus: "healthy" as const,
      lastTestedAt: "2026-01-01T00:00:00Z",
      lastLatencyMs: 3,
      lastResultCode: "vector_database.connection_healthy",
      lastResultMessage: "连接成功",
      testDetails: { warnings: [], pgvectorVersion: null },
      createdAt: "2026-01-01T00:00:00Z",
      updatedAt: "2026-01-01T00:00:00Z",
    };
    draft.name = "Renamed Qdrant";
    expect(draftMatchesVectorDatabaseConfig(draft, config)).toBe(true);
    draft.secretDirty = true;
    expect(draftMatchesVectorDatabaseConfig(draft, config)).toBe(false);
    draft.secretDirty = false;
    if (draft.connection.type !== "qdrant") throw new Error("unexpected draft");
    draft.connection = { ...draft.connection, port: 6334 };
    expect(draftMatchesVectorDatabaseConfig(draft, config)).toBe(false);
  });
});
