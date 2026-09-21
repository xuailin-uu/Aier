import { useEffect, useMemo, useState, type ReactNode } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import {
  Boxes,
  CheckCircle2,
  CircleAlert,
  CircleDashed,
  CircleX,
  Database,
  Eye,
  EyeOff,
  KeyRound,
  Layers3,
  LoaderCircle,
  Network,
  Save,
  Search,
  SearchCheck,
  Star,
  Trash2,
} from "lucide-react";

import "element-theme-default/lib/button.css";
import "element-theme-default/lib/card.css";
import "element-theme-default/lib/radio.css";

import {
  ConfirmDialog,
  ElementButton as Button,
  ElementCard as Card,
  ElementRadio as Radio,
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
  Switch,
  showSaveSuccessToast,
} from "../../components/ui";
import {
  commands,
  type PostgreSqlSslMode,
  type VectorDatabaseConfig,
  type VectorDatabaseConnection,
  type VectorDatabaseEngine,
  type VectorDatabaseTestResult,
  type VectorDatabaseTestStatus,
  type WeaviateSchema,
} from "../../lib/ipc/bindings";
import { commandData, errorMessage } from "./ipc";
import {
  defaultVectorDatabaseDraft,
  defaultVectorDatabaseDrafts,
  draftMatchesVectorDatabaseConfig,
  draftFromVectorDatabaseConfig,
  hideVectorDatabaseDraftSecret,
  secretChangeForDraft,
  validateVectorDatabaseDraft,
  vectorDatabaseEngineLabels,
  vectorDatabaseEngines,
  type VectorDatabaseDraft,
  type VectorDatabaseDrafts,
  type VectorDatabaseFieldErrors,
} from "./vector-database-form";

const vectorDatabaseSettingsQueryKey = ["ai", "vector-databases"] as const;

const engineIcons = {
  postgresql: Database,
  qdrant: Boxes,
  milvus: Layers3,
  weaviate: Network,
  elasticsearch: Search,
} satisfies Record<VectorDatabaseEngine, typeof Database>;

const sslModeLabels: Record<PostgreSqlSslMode, string> = {
  disable: "禁用",
  prefer: "优先使用",
  require: "要求 TLS",
  verifyFull: "完整证书校验",
};

const weaviateSchemaLabels: Record<WeaviateSchema, string> = {
  http: "HTTP",
  https: "HTTPS",
};

type BusyAction = "save" | "test" | "reveal" | "default" | "delete" | null;

export function VectorDatabaseSettingsPage() {
  const queryClient = useQueryClient();
  const settingsQuery = useQuery({
    queryKey: vectorDatabaseSettingsQueryKey,
    queryFn: () => commandData(commands.getVectorDatabaseSettings()),
  });
  const [activeEngine, setActiveEngine] = useState<VectorDatabaseEngine>("postgresql");
  const [drafts, setDrafts] = useState<VectorDatabaseDrafts>(defaultVectorDatabaseDrafts);
  const [hydrated, setHydrated] = useState(false);
  const [fieldErrors, setFieldErrors] = useState<VectorDatabaseFieldErrors>({});
  const [testResults, setTestResults] = useState<Partial<Record<VectorDatabaseEngine, VectorDatabaseTestResult>>>({});
  const [notice, setNotice] = useState<string | null>(null);
  const [busyAction, setBusyAction] = useState<BusyAction>(null);
  const [deleteEngine, setDeleteEngine] = useState<VectorDatabaseEngine | null>(null);

  const settings = settingsQuery.data;
  const configs = useMemo(
    () => new Map(settings?.configs.map((config) => [config.engine, config]) ?? []),
    [settings?.configs],
  );

  useEffect(() => {
    if (!settings || hydrated) return;
    const next = defaultVectorDatabaseDrafts();
    for (const config of settings.configs) next[config.engine] = draftFromVectorDatabaseConfig(config);
    setDrafts(next);
    setActiveEngine(settings.defaultEngine ?? settings.configs[0]?.engine ?? "postgresql");
    setHydrated(true);
  }, [hydrated, settings]);

  const draft = drafts[activeEngine];
  const savedConfig = configs.get(activeEngine);
  const selectedTestResult = testResults[activeEngine];
  const draftMatchesSaved = draftMatchesVectorDatabaseConfig(draft, savedConfig);
  const displayedConfig = draftMatchesSaved ? savedConfig : undefined;
  const displayedStatus = selectedTestResult?.status ?? displayedConfig?.testStatus ?? "untested";
  const isBusy = busyAction !== null;
  const isDefault = settings?.defaultEngine === activeEngine;

  const updateDraft = (
    engine: VectorDatabaseEngine,
    updater: (current: VectorDatabaseDraft) => VectorDatabaseDraft,
  ) => {
    setDrafts((current) => ({ ...current, [engine]: updater(current[engine]) }));
  };

  const updateConnection = (connection: VectorDatabaseConnection) => {
    updateDraft(activeEngine, (current) => ({
      ...current,
      connection,
      testReceipt: null,
    }));
    setTestResults((current) => ({ ...current, [activeEngine]: undefined }));
    setFieldErrors({});
    setNotice(null);
  };

  const switchEngine = (engine: VectorDatabaseEngine) => {
    if (engine === activeEngine || isBusy) return;
    updateDraft(activeEngine, hideVectorDatabaseDraftSecret);
    setActiveEngine(engine);
    setFieldErrors({});
    setNotice(null);
  };

  const toggleSecretVisibility = async () => {
    if (draft.secretVisible) {
      updateDraft(activeEngine, (current) => ({
        ...current,
        secret: current.secretDirty ? current.secret : "",
        secretVisible: false,
      }));
      return;
    }
    if (draft.secretDirty || draft.secret || !draft.hasSavedSecret) {
      updateDraft(activeEngine, (current) => ({ ...current, secretVisible: true }));
      return;
    }
    setBusyAction("reveal");
    setNotice(null);
    try {
      const revealed = await commandData(
        commands.revealVectorDatabaseSecret({ engine: activeEngine }),
      );
      updateDraft(activeEngine, (current) => ({
        ...current,
        secret: revealed.secret,
        secretVisible: true,
      }));
    } catch (error) {
      setNotice(errorMessage(error));
    } finally {
      setBusyAction(null);
    }
  };

  const testConnection = async () => {
    if (isBusy) return;
    const errors = validateVectorDatabaseDraft(draft);
    if (Object.keys(errors).length > 0) {
      setFieldErrors(errors);
      setNotice("请先修正连接信息后再测试。");
      return;
    }
    setBusyAction("test");
    setFieldErrors({});
    setNotice(null);
    try {
      const result = await commandData(
        commands.testVectorDatabaseConnection({
          connection: draft.connection,
          secretChange: secretChangeForDraft(draft),
        }),
      );
      setTestResults((current) => ({ ...current, [activeEngine]: result }));
      updateDraft(activeEngine, (current) => ({ ...current, testReceipt: result.receiptId }));
      await settingsQuery.refetch();
    } catch (error) {
      setNotice(errorMessage(error));
    } finally {
      setBusyAction(null);
    }
  };

  const save = async () => {
    if (isBusy) return;
    const errors = validateVectorDatabaseDraft(draft);
    if (Object.keys(errors).length > 0) {
      setFieldErrors(errors);
      setNotice("请检查必填项和字段格式。");
      return;
    }
    setBusyAction("save");
    setFieldErrors({});
    setNotice(null);
    try {
      const config = await commandData(
        commands.saveVectorDatabaseConfig({
          name: draft.name.trim(),
          connection: draft.connection,
          secretChange: secretChangeForDraft(draft),
          testReceipt: draft.testReceipt,
        }),
      );
      updateDraft(activeEngine, () => draftFromVectorDatabaseConfig(config));
      setTestResults((current) => ({ ...current, [activeEngine]: undefined }));
      await settingsQuery.refetch();
      showSaveSuccessToast(`${vectorDatabaseEngineLabels[activeEngine]} 配置已保存。`);
    } catch (error) {
      setNotice(errorMessage(error));
    } finally {
      setBusyAction(null);
    }
  };

  const setDefault = async () => {
    if (!savedConfig || isBusy) return;
    setBusyAction("default");
    setNotice(null);
    try {
      const next = await commandData(
        commands.setDefaultVectorDatabaseEngine({ engine: activeEngine }),
      );
      queryClient.setQueryData(vectorDatabaseSettingsQueryKey, next);
    } catch (error) {
      setNotice(errorMessage(error));
    } finally {
      setBusyAction(null);
    }
  };

  const deleteConfig = async () => {
    if (!deleteEngine || isBusy) return;
    setBusyAction("delete");
    setNotice(null);
    try {
      const next = await commandData(
        commands.deleteVectorDatabaseConfig({ engine: deleteEngine }),
      );
      queryClient.setQueryData(vectorDatabaseSettingsQueryKey, next);
      setDrafts((current) => ({
        ...current,
        [deleteEngine]: defaultVectorDatabaseDraft(deleteEngine),
      }));
      setTestResults((current) => ({ ...current, [deleteEngine]: undefined }));
      setDeleteEngine(null);
    } catch (error) {
      setNotice(errorMessage(error));
    } finally {
      setBusyAction(null);
    }
  };

  return (
    <section className="ai-settings vector-database-settings" aria-labelledby="vector-database-heading">
      <header className="settings-section-heading">
        <div>
          <h2 id="vector-database-heading">向量数据库引擎</h2>
          <p>配置知识库使用的 PostgreSQL、Qdrant、Milvus、Weaviate 或 Elasticsearch 连接。</p>
        </div>
      </header>

      {notice && (
        <div className="settings-notice vector-database-notice" role="alert">
          <CircleAlert size={16} aria-hidden="true" />
          <span>{notice}</span>
        </div>
      )}

      {settingsQuery.isError ? (
        <div className="settings-state settings-state--error" role="alert">
          <span>{errorMessage(settingsQuery.error)}</span>
          <Button
            className="settings-action settings-action--test"
            disabled={settingsQuery.isFetching}
            onClick={() => void settingsQuery.refetch()}
          >
            重新加载
          </Button>
        </div>
      ) : settingsQuery.isLoading || !hydrated ? (
        <div className="settings-state">
          <LoaderCircle className="is-spinning" size={18} />正在读取向量数据库配置…
        </div>
      ) : (
        <>
          <Card
            className="vector-database-basic-card"
            bodyStyle={{ padding: "var(--space-4)" }}
            header={<CardHeading icon={KeyRound} title="基本信息" description="名称用于后续知识库选择连接时识别该引擎。" />}
          >
            <div className="vector-database-basic-grid">
              <Field label="配置名称" required error={fieldErrors.name} htmlFor="vector-database-name">
                <input
                  className="settings-field-control"
                  id="vector-database-name"
                  maxLength={80}
                  value={draft.name}
                  onChange={(event) => {
                    updateDraft(activeEngine, (current) => ({ ...current, name: event.target.value }));
                    setFieldErrors((current) => ({ ...current, name: "" }));
                  }}
                />
              </Field>
              <div className="vector-database-default-control">
                <span className="field-label__text">默认引擎</span>
                {isDefault ? (
                  <span className="vector-database-default-badge"><Star size={14} aria-hidden="true" />当前默认</span>
                ) : (
                  <Button
                    className="settings-action settings-action--quiet"
                    disabled={!savedConfig || isBusy}
                    onClick={() => void setDefault()}
                  >
                    <Star size={14} aria-hidden="true" />设为默认
                  </Button>
                )}
                {!savedConfig && <small>保存配置后可设为默认。</small>}
              </div>
            </div>
          </Card>

          <div className="vector-database-workbench">
            <Card className="vector-database-engine-card" bodyStyle={{ padding: "var(--space-2)" }}>
              <div className="vector-database-engine-list" role="radiogroup" aria-label="选择数据库引擎">
                {vectorDatabaseEngines.map((engine) => {
                  const Icon = engineIcons[engine];
                  const config = configs.get(engine);
                  const status = testResults[engine]?.status ?? config?.testStatus ?? "untested";
                  return (
                    <Radio
                      checked={activeEngine === engine}
                      className={activeEngine === engine ? "vector-database-engine-option is-active" : "vector-database-engine-option"}
                      disabled={isBusy}
                      key={engine}
                      value={engine}
                      onChange={() => switchEngine(engine)}
                    >
                      <span className="vector-database-engine-icon"><Icon size={18} aria-hidden="true" /></span>
                      <span className="vector-database-engine-copy">
                        <strong>{vectorDatabaseEngineLabels[engine]}</strong>
                        <span>{config ? "已配置" : "未配置"}</span>
                      </span>
                      {settings?.defaultEngine === engine && <Star className="vector-database-engine-default" size={13} aria-label="默认引擎" />}
                      <StatusIcon status={status} />
                    </Radio>
                  );
                })}
              </div>
            </Card>

            <Card
              className="vector-database-connection-card"
              bodyStyle={{ padding: "var(--space-4)" }}
              header={<CardHeading icon={engineIcons[activeEngine]} title={`${vectorDatabaseEngineLabels[activeEngine]} 连接`} description="测试仅执行只读请求，不会创建表、扩展或 Collection。" />}
            >
              <ConnectionFields
                connection={draft.connection}
                errors={fieldErrors}
                onChange={updateConnection}
              />
              <SecretField
                engine={activeEngine}
                draft={draft}
                error={fieldErrors.credentials}
                revealing={busyAction === "reveal"}
                onChange={(value) => {
                  updateDraft(activeEngine, (current) => ({
                    ...current,
                    secret: value,
                    secretDirty: true,
                    testReceipt: null,
                  }));
                  setTestResults((current) => ({ ...current, [activeEngine]: undefined }));
                  setFieldErrors((current) => ({ ...current, credentials: "" }));
                }}
                onToggle={() => void toggleSecretVisibility()}
              />
              <TestResultPanel
                config={displayedConfig}
                result={selectedTestResult}
                status={displayedStatus}
              />
              <div className="vector-database-actions">
                {savedConfig && (
                  <Button
                    className="settings-action settings-action--delete"
                    disabled={isBusy}
                    onClick={() => setDeleteEngine(activeEngine)}
                  >
                    <Trash2 size={15} aria-hidden="true" />删除配置
                  </Button>
                )}
                <span className="vector-database-actions__spacer" />
                <Button
                  className="settings-action settings-action--test"
                  disabled={isBusy}
                  onClick={() => void testConnection()}
                >
                  {busyAction === "test" ? <LoaderCircle className="is-spinning" size={15} /> : <SearchCheck size={15} aria-hidden="true" />}
                  测试连接
                </Button>
                <Button
                  className="settings-action settings-action--primary"
                  disabled={isBusy}
                  onClick={() => void save()}
                >
                  {busyAction === "save" ? <LoaderCircle className="is-spinning" size={15} /> : <Save size={15} aria-hidden="true" />}
                  保存
                </Button>
              </div>
            </Card>
          </div>
        </>
      )}

      <ConfirmDialog
        confirmLabel="删除配置"
        description={deleteEngine ? `将删除 ${vectorDatabaseEngineLabels[deleteEngine]} 的连接信息和受保护凭证。` : ""}
        open={deleteEngine !== null}
        pending={busyAction === "delete"}
        title="删除向量数据库配置？"
        onConfirm={deleteConfig}
        onOpenChange={(open) => {
          if (!open) setDeleteEngine(null);
        }}
      />
    </section>
  );
}

function ConnectionFields({
  connection,
  errors,
  onChange,
}: {
  connection: VectorDatabaseConnection;
  errors: VectorDatabaseFieldErrors;
  onChange: (connection: VectorDatabaseConnection) => void;
}) {
  if (connection.type === "postgresql") {
    return (
      <div className="vector-database-form">
        <div className="vector-database-field-grid">
          <Field label="主机" required error={errors.host} htmlFor="postgresql-host">
            <input className="settings-field-control" id="postgresql-host" value={connection.host} onChange={(event) => onChange({ ...connection, host: event.target.value })} />
          </Field>
          <Field label="端口" required error={errors.port} htmlFor="postgresql-port">
            <input className="settings-field-control" id="postgresql-port" min={1} max={65535} type="number" value={connection.port} onChange={(event) => onChange({ ...connection, port: Number(event.target.value) })} />
          </Field>
          <Field label="数据库" required error={errors.database} htmlFor="postgresql-database">
            <input className="settings-field-control" id="postgresql-database" value={connection.database ?? ""} onChange={(event) => onChange({ ...connection, database: event.target.value })} />
          </Field>
          <Field label="用户名" required error={errors.username} htmlFor="postgresql-username">
            <input className="settings-field-control" id="postgresql-username" autoComplete="off" value={connection.username ?? ""} onChange={(event) => onChange({ ...connection, username: event.target.value })} />
          </Field>
        </div>
        <AdvancedSection>
          <Field label="SSL 模式" htmlFor="postgresql-ssl-mode">
            <Select value={connection.sslMode} onValueChange={(value) => onChange({ ...connection, sslMode: value as PostgreSqlSslMode })}>
              <SelectTrigger id="postgresql-ssl-mode" aria-label="PostgreSQL SSL 模式"><SelectValue /></SelectTrigger>
              <SelectContent>
                {(Object.keys(sslModeLabels) as PostgreSqlSslMode[]).map((mode) => <SelectItem value={mode} key={mode}>{sslModeLabels[mode]}</SelectItem>)}
              </SelectContent>
            </Select>
            <small>远程数据库建议使用“要求 TLS”或“完整证书校验”。</small>
          </Field>
        </AdvancedSection>
      </div>
    );
  }
  if (connection.type === "qdrant") {
    return (
      <div className="vector-database-form">
        <div className="vector-database-field-grid">
          <Field label="主机" required error={errors.host} htmlFor="qdrant-host">
            <input className="settings-field-control" id="qdrant-host" value={connection.host} onChange={(event) => onChange({ ...connection, host: event.target.value })} />
          </Field>
          <Field label="端口" error={errors.port} htmlFor="qdrant-port">
            <input className="settings-field-control" id="qdrant-port" min={1} max={65535} type="number" value={connection.port ?? ""} onChange={(event) => onChange({ ...connection, port: event.target.value === "" ? null : Number(event.target.value) })} />
          </Field>
          <div className="vector-database-switch-field">
            <div><span className="field-label__text">使用 TLS</span><small>启用后使用 HTTPS 访问 Qdrant。</small></div>
            <Switch aria-label="Qdrant 使用 TLS" checked={connection.useTls ?? false} onCheckedChange={(checked) => onChange({ ...connection, useTls: checked })} />
          </div>
        </div>
        <AdvancedSection>
          <div className="vector-database-field-grid vector-database-field-grid--three">
            <Field label="Collection 前缀" error={errors.collectionPrefix} htmlFor="qdrant-prefix">
              <input className="settings-field-control" id="qdrant-prefix" value={connection.collectionPrefix ?? ""} onChange={(event) => onChange({ ...connection, collectionPrefix: event.target.value })} />
            </Field>
            <Field label="分片数" error={errors.shardNumber} htmlFor="qdrant-shards">
              <input className="settings-field-control" id="qdrant-shards" min={1} max={1024} type="number" value={connection.shardNumber ?? ""} onChange={(event) => onChange({ ...connection, shardNumber: event.target.value === "" ? null : Number(event.target.value) })} />
            </Field>
            <Field label="副本数" error={errors.replicationFactor} htmlFor="qdrant-replicas">
              <input className="settings-field-control" id="qdrant-replicas" min={1} max={1024} type="number" value={connection.replicationFactor ?? ""} onChange={(event) => onChange({ ...connection, replicationFactor: event.target.value === "" ? null : Number(event.target.value) })} />
            </Field>
          </div>
        </AdvancedSection>
      </div>
    );
  }
  if (connection.type === "milvus") {
    return (
      <div className="vector-database-form">
        <div className="vector-database-field-grid">
          <Field label="地址" required error={errors.address} htmlFor="milvus-address">
            <input className="settings-field-control" id="milvus-address" placeholder="http://127.0.0.1:19530" type="url" value={connection.address} onChange={(event) => onChange({ ...connection, address: event.target.value })} />
          </Field>
          <Field label="数据库" error={errors.database} htmlFor="milvus-database">
            <input className="settings-field-control" id="milvus-database" value={connection.database ?? ""} onChange={(event) => onChange({ ...connection, database: event.target.value })} />
          </Field>
          <Field label="用户名" error={errors.credentials} htmlFor="milvus-username">
            <input className="settings-field-control" id="milvus-username" autoComplete="off" placeholder="未启用认证时留空" value={connection.username ?? ""} onChange={(event) => onChange({ ...connection, username: event.target.value })} />
          </Field>
        </div>
        <AdvancedSection>
          <div className="vector-database-field-grid vector-database-field-grid--three">
            <Field label="Collection 名称" error={errors.collectionName} htmlFor="milvus-collection">
              <input className="settings-field-control" id="milvus-collection" value={connection.collectionName ?? ""} onChange={(event) => onChange({ ...connection, collectionName: event.target.value })} />
            </Field>
            <Field label="分片数" error={errors.shardsNum} htmlFor="milvus-shards">
              <input className="settings-field-control" id="milvus-shards" min={1} max={1024} type="number" value={connection.shardsNum ?? ""} onChange={(event) => onChange({ ...connection, shardsNum: event.target.value === "" ? null : Number(event.target.value) })} />
            </Field>
            <Field label="副本数" error={errors.replicaNumber} htmlFor="milvus-replicas">
              <input className="settings-field-control" id="milvus-replicas" min={1} max={1024} type="number" value={connection.replicaNumber ?? ""} onChange={(event) => onChange({ ...connection, replicaNumber: event.target.value === "" ? null : Number(event.target.value) })} />
            </Field>
          </div>
        </AdvancedSection>
      </div>
    );
  }
  if (connection.type === "weaviate") {
    return (
      <div className="vector-database-form">
        <div className="vector-database-field-grid">
          <Field label="主机" required error={errors.host} htmlFor="weaviate-host">
            <input className="settings-field-control" id="weaviate-host" placeholder="127.0.0.1:8080" value={connection.host} onChange={(event) => onChange({ ...connection, host: event.target.value })} />
          </Field>
          <Field label="gRPC 地址" error={errors.grpcAddress} htmlFor="weaviate-grpc-address">
            <input className="settings-field-control" id="weaviate-grpc-address" placeholder="127.0.0.1:50051" value={connection.grpcAddress ?? ""} onChange={(event) => onChange({ ...connection, grpcAddress: event.target.value })} />
          </Field>
          <Field label="Schema" htmlFor="weaviate-schema">
            <Select value={connection.schema ?? "default"} onValueChange={(value) => onChange({ ...connection, schema: value === "default" ? null : value as WeaviateSchema })}>
              <SelectTrigger id="weaviate-schema" aria-label="Weaviate Schema"><SelectValue /></SelectTrigger>
              <SelectContent>
                <SelectItem value="default">默认（HTTP）</SelectItem>
                {(Object.keys(weaviateSchemaLabels) as WeaviateSchema[]).map((schema) => <SelectItem value={schema} key={schema}>{weaviateSchemaLabels[schema]}</SelectItem>)}
              </SelectContent>
            </Select>
          </Field>
        </div>
        <AdvancedSection>
          <div className="vector-database-field-grid vector-database-field-grid--three">
            <Field label="Collection 前缀" error={errors.collectionPrefix} htmlFor="weaviate-prefix">
              <input className="settings-field-control" id="weaviate-prefix" value={connection.collectionPrefix ?? ""} onChange={(event) => onChange({ ...connection, collectionPrefix: event.target.value })} />
            </Field>
            <Field label="期望分片数" error={errors.desireShardCount} htmlFor="weaviate-shards">
              <input className="settings-field-control" id="weaviate-shards" min={1} max={1024} type="number" value={connection.desireShardCount ?? ""} onChange={(event) => onChange({ ...connection, desireShardCount: event.target.value === "" ? null : Number(event.target.value) })} />
            </Field>
            <Field label="副本数" error={errors.replicationFactor} htmlFor="weaviate-replicas">
              <input className="settings-field-control" id="weaviate-replicas" min={1} max={1024} type="number" value={connection.replicationFactor ?? ""} onChange={(event) => onChange({ ...connection, replicationFactor: event.target.value === "" ? null : Number(event.target.value) })} />
            </Field>
          </div>
        </AdvancedSection>
      </div>
    );
  }
  return (
    <div className="vector-database-form">
      <div className="vector-database-field-grid">
        <Field label="地址" required error={errors.addr} htmlFor="elasticsearch-address">
          <input className="settings-field-control" id="elasticsearch-address" placeholder="http://127.0.0.1:9200" type="url" value={connection.addr} onChange={(event) => onChange({ ...connection, addr: event.target.value })} />
        </Field>
        <Field label="用户名" error={errors.credentials} htmlFor="elasticsearch-username">
          <input className="settings-field-control" id="elasticsearch-username" autoComplete="off" placeholder="未启用认证时留空" value={connection.username ?? ""} onChange={(event) => onChange({ ...connection, username: event.target.value })} />
        </Field>
      </div>
      <AdvancedSection>
        <div className="vector-database-field-grid vector-database-field-grid--three">
          <Field label="索引名称" error={errors.indexName} htmlFor="elasticsearch-index-name">
            <input className="settings-field-control" id="elasticsearch-index-name" value={connection.indexName ?? ""} onChange={(event) => onChange({ ...connection, indexName: event.target.value })} />
          </Field>
          <Field label="分片数" error={errors.numberOfShards} htmlFor="elasticsearch-shards">
            <input className="settings-field-control" id="elasticsearch-shards" min={1} max={1024} type="number" value={connection.numberOfShards ?? ""} onChange={(event) => onChange({ ...connection, numberOfShards: event.target.value === "" ? null : Number(event.target.value) })} />
          </Field>
          <Field label="副本数" error={errors.numberOfReplicas} htmlFor="elasticsearch-replicas">
            <input className="settings-field-control" id="elasticsearch-replicas" min={0} max={1024} type="number" value={connection.numberOfReplicas ?? ""} onChange={(event) => onChange({ ...connection, numberOfReplicas: event.target.value === "" ? null : Number(event.target.value) })} />
          </Field>
        </div>
      </AdvancedSection>
    </div>
  );
}

function SecretField({ engine, draft, error, revealing, onChange, onToggle }: {
  engine: VectorDatabaseEngine;
  draft: VectorDatabaseDraft;
  error?: string | undefined;
  revealing: boolean;
  onChange: (value: string) => void;
  onToggle: () => void;
}) {
  const label = engine === "qdrant" || engine === "weaviate" ? "API Key" : "密码";
  return (
    <Field label={label} error={error} htmlFor="vector-database-secret">
      <div className="settings-password-field">
        <input
          autoComplete="off"
          className="settings-field-control"
          id="vector-database-secret"
          maxLength={16 * 1024}
          placeholder={draft.hasSavedSecret && !draft.secretDirty ? "已保存，留空保持不变" : "可选"}
          type={draft.secretVisible ? "text" : "password"}
          value={draft.secret}
          onChange={(event) => onChange(event.target.value)}
        />
        <button
          aria-label={draft.secretVisible ? `隐藏${label}` : `显示${label}`}
          className="settings-password-field__toggle"
          disabled={revealing}
          title={draft.secretVisible ? `隐藏${label}` : `显示${label}`}
          type="button"
          onClick={onToggle}
        >
          {revealing ? <LoaderCircle className="is-spinning" size={16} /> : draft.secretVisible ? <EyeOff size={16} /> : <Eye size={16} />}
        </button>
      </div>
      <small>{draft.hasSavedSecret && !draft.secretDirty ? "密钥按需读取；隐藏或切换引擎后会从表单清除。" : "本地无认证时可留空；保存后使用 Windows 当前用户安全保护。"}</small>
    </Field>
  );
}

function TestResultPanel({ config, result, status }: {
  config?: VectorDatabaseConfig | undefined;
  result?: VectorDatabaseTestResult | undefined;
  status: VectorDatabaseTestStatus;
}) {
  const message = result?.message ?? config?.lastResultMessage ?? "尚未测试当前连接。";
  const warnings = result?.warnings ?? config?.testDetails.warnings ?? [];
  const latency = result?.latencyMs ?? config?.lastLatencyMs;
  const pgvectorVersion = result?.pgvectorVersion ?? config?.testDetails.pgvectorVersion;
  return (
    <div className={`vector-database-test-result is-${status}`} aria-live="polite">
      <StatusIcon status={status} />
      <div>
        <strong>{testStatusLabel(status)}</strong>
        <p>{message}{latency !== null && latency !== undefined ? ` · ${latency}ms` : ""}</p>
        {pgvectorVersion && <small>pgvector {pgvectorVersion}</small>}
        {warnings.map((warning) => <small key={warning}>{warning}</small>)}
      </div>
    </div>
  );
}

function StatusIcon({ status }: { status: VectorDatabaseTestStatus }) {
  if (status === "healthy") return <CheckCircle2 className="vector-database-status-icon is-healthy" size={15} aria-label="测试成功" />;
  if (status === "warning") return <CircleAlert className="vector-database-status-icon is-warning" size={15} aria-label="测试有警告" />;
  if (status === "failed") return <CircleX className="vector-database-status-icon is-failed" size={15} aria-label="测试失败" />;
  return <CircleDashed className="vector-database-status-icon is-untested" size={15} aria-label="尚未测试" />;
}

function testStatusLabel(status: VectorDatabaseTestStatus) {
  switch (status) {
    case "healthy": return "连接正常";
    case "warning": return "连接成功但有警告";
    case "failed": return "连接失败";
    case "untested": return "尚未测试";
  }
}

function Field({ label, required, error, htmlFor, children }: {
  label: string;
  required?: boolean;
  error?: string | undefined;
  htmlFor: string;
  children: ReactNode;
}) {
  return (
    <div className="field-label vector-database-field">
      <label className="field-label__text" htmlFor={htmlFor}>{label}{required && <span className="field-required" aria-hidden="true">*</span>}</label>
      {children}
      {error && <small className="field-error" role="alert">{error}</small>}
    </div>
  );
}

function AdvancedSection({ children }: { children: ReactNode }) {
  return (
    <section className="vector-database-advanced" aria-labelledby="vector-database-advanced-heading">
      <div className="vector-database-advanced__heading">
        <h4 id="vector-database-advanced-heading">高级设置</h4>
        <p>这些参数会在下一步创建知识库集合时使用。</p>
      </div>
      {children}
    </section>
  );
}

function CardHeading({ icon: Icon, title, description }: {
  icon: typeof Database;
  title: string;
  description: string;
}) {
  return (
    <div className="vector-database-card-heading">
      <span aria-hidden="true"><Icon size={18} /></span>
      <div><h3>{title}</h3><p>{description}</p></div>
    </div>
  );
}
