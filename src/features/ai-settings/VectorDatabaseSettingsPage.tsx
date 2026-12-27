import { useRef } from "react";
import { useSettingsOperation } from "../../lib/settings-operation";
import { useSettingsResidency, useWorkspaceVisible } from "../../lib/workspace-resources";
import { SettingsServiceIcon } from "./SettingsServiceIcon";
import { toast } from "sonner";
import { useMemo, useState, type ReactNode } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import {
  CheckCircle2,
  CircleAlert,
  CircleDashed,
  CircleX,
  LoaderCircle,
  Save,
  SearchCheck,
  Star,
  Trash2,
} from "lucide-react";

import "element-theme-default/lib/button.css";

import {
  ConfirmDialog,
  ElementButton as Button,
  SettingsEntry, SettingsEditor, SettingsGroup, SecretField,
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
  secretChangeForDraft,
  validateVectorDatabaseDraft,
  vectorDatabaseEngineLabels,
  vectorDatabaseEngines,
  type VectorDatabaseDraft,
  type VectorDatabaseDrafts,
  type VectorDatabaseFieldErrors,
} from "./vector-database-form";

const vectorDatabaseSettingsQueryKey = ["ai", "vector-databases"] as const;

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

type BusyAction = "save" | "test" | "default" | "delete" | null;

export function VectorDatabaseSettingsPage() {
  const queryClient = useQueryClient();
  const visible = useWorkspaceVisible();
  const settingsQuery = useQuery({
    enabled: visible,
    queryKey: vectorDatabaseSettingsQueryKey,
    queryFn: () => commandData(commands.getVectorDatabaseSettings()),
  });
  const [activeEngine, setActiveEngine] = useState<VectorDatabaseEngine>("postgresql");
  const [drafts, setDrafts] = useState<VectorDatabaseDrafts>(defaultVectorDatabaseDrafts);
  const [fieldErrors, setFieldErrors] = useState<VectorDatabaseFieldErrors>({});
  const [testResults, setTestResults] = useState<Partial<Record<VectorDatabaseEngine, VectorDatabaseTestResult>>>({});
  const [editing, setEditing] = useState(false);
  const [localAction, setBusyAction] = useState<BusyAction>(null);
  const [deleteEngine, setDeleteEngine] = useState<VectorDatabaseEngine | null>(null);

  const draftVersion = useRef(0);
  const testedVersion = useRef<number | null>(null);
  const probe = useSettingsOperation("/settings/ai/vector-databases", ["vectorTest"], ({ result, error }, owner) => {
    void queryClient.invalidateQueries({ queryKey: vectorDatabaseSettingsQueryKey });
    if (error) { toast.error(error.message); return; }
    if (result?.kind !== "vectorTest") return;
    // Only the unchanged draft that was tested may consume its save receipt.
    if (editing && owner.target?.kind === "vector" && owner.target.value === activeEngine &&
        testedVersion.current === draftVersion.current) {
      setTestResults(current => ({ ...current, [activeEngine]: result.value }));
      updateDraft(activeEngine, current => ({ ...current, testReceipt: result.value.receiptId }));
    }
    const { status } = result.value;
    toast[status === "healthy" ? "success" : status === "failed" ? "error" : "warning"](testStatusLabel(status));
  });
  const busyAction = localAction ?? (probe.pending ? "test" : null);
  useSettingsResidency("/settings/ai/vector-databases",
    localAction ? "pending" : editing || deleteEngine ? "dirty" : "clean");
  const settings = settingsQuery.data;
  const configs = useMemo(
    () => new Map(settings?.configs.map((config) => [config.engine, config]) ?? []),
    [settings?.configs],
  );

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
    draftVersion.current++;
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
  };

  const openEditor = (engine: VectorDatabaseEngine) => {
    const config = configs.get(engine);
    updateDraft(engine, () => config ? draftFromVectorDatabaseConfig(config) : defaultVectorDatabaseDraft(engine));
    setActiveEngine(engine);
    setFieldErrors({});
    setEditing(true);
  };

  const closeEditor = () => {
    updateDraft(activeEngine, () => defaultVectorDatabaseDraft(activeEngine));
    setTestResults(current => ({ ...current, [activeEngine]: undefined }));
    setEditing(false);
  };

  const testConnection = async () => {
    if (isBusy) return;
    const errors = validateVectorDatabaseDraft(draft);
    if (Object.keys(errors).length > 0) {
      setFieldErrors(errors);
      toast.error("请先修正连接信息后再测试。");
      return;
    }
    setFieldErrors({});
    testedVersion.current = draftVersion.current;
    await probe.start({
      kind: "vectorTest",
      request: { connection: draft.connection, secretChange: secretChangeForDraft(draft) },
    });
  };

  const save = async () => {
    if (isBusy) return;
    const errors = validateVectorDatabaseDraft(draft);
    if (Object.keys(errors).length > 0) {
      setFieldErrors(errors);
      toast.error("请检查必填项和字段格式。");
      return;
    }
    setBusyAction("save");
    setFieldErrors({});
    try {
      const config = await commandData(
        commands.saveVectorDatabaseConfig({
          name: draft.name.trim(),
          connection: draft.connection,
          secretChange: secretChangeForDraft(draft),
          testReceipt: draft.testReceipt,
        }),
      );
      queryClient.setQueryData(vectorDatabaseSettingsQueryKey, settings && {
        ...settings, configs: [...settings.configs.filter(item => item.engine !== activeEngine), config],
      });
      setEditing(false);
      updateDraft(activeEngine, () => draftFromVectorDatabaseConfig(config));
      setTestResults((current) => ({ ...current, [activeEngine]: undefined }));
      await settingsQuery.refetch();
      showSaveSuccessToast(`${vectorDatabaseEngineLabels[activeEngine]} 配置已保存。`);
    } catch (error) {
      toast.error(errorMessage(error));
    } finally {
      setBusyAction(null);
    }
  };

  const setDefault = async (engine: VectorDatabaseEngine) => {
    if (!configs.has(engine) || isBusy) return;
    setBusyAction("default");
    try {
      const next = await commandData(
        commands.setDefaultVectorDatabaseEngine({ engine }),
      );
      queryClient.setQueryData(vectorDatabaseSettingsQueryKey, next);
      toast.success(vectorDatabaseEngineLabels[engine] + " 已设为默认");
    } catch (error) {
      toast.error(errorMessage(error));
    } finally {
      setBusyAction(null);
    }
  };

  const deleteConfig = async () => {
    if (!deleteEngine || isBusy) return;
    setBusyAction("delete");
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
      setEditing(false);
      toast.success("已删除连接配置");
    } catch (error) {
      toast.error(errorMessage(error));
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

      {settingsQuery.isError ? (
        <div className="settings-state settings-state--error" role="alert">
          <span>{errorMessage(settingsQuery.error)}</span>
          <Button
            className="settings-action settings-action--quiet"
            disabled={settingsQuery.isFetching}
            onClick={() => void settingsQuery.refetch()}
          >
            重新加载
          </Button>
        </div>
      ) : settingsQuery.isLoading || !settings ? (
        <div className="settings-state">
          <LoaderCircle className="is-spinning" size={18} />
          正在读取向量数据库配置…
        </div>
      ) : (
        <>
          <SettingsGroup title="数据库连接">
            {vectorDatabaseEngines.map((engine) => {
              const config = configs.get(engine);
              return (
                <SettingsEntry
                  key={engine}
                  name={vectorDatabaseEngineLabels[engine]}
                  icon={<SettingsServiceIcon service={engine} />}
                  disabled={isBusy}
                  onEdit={() => openEditor(engine)}
                  detail={config ? config.name + " · " + testStatusLabel(config.testStatus) : "未配置"}
                  isDefault={settings?.defaultEngine === engine}
                  actions={
                    config
                      ? [
                          {
                            label: "设为默认",
                            icon: Star,
                            disabled: settings?.defaultEngine === engine,
                            run: () => void setDefault(engine),
                          },
                          {
                            label: "删除配置",
                            icon: Trash2,
                            destructive: true,
                            run: () => setDeleteEngine(engine),
                          },
                        ]
                      : []
                  }
                />
              );
            })}
          </SettingsGroup>
          {editing && (
            <SettingsEditor
              icon={<SettingsServiceIcon service={activeEngine} size={20} />}
              title={vectorDatabaseEngineLabels[activeEngine] + " 连接"}
              description="测试只读取连接信息，不会创建表、扩展或 Collection。"
              busy={isBusy}
              onClose={closeEditor}
              footer={
                <div className="dialog-actions vector-database-actions">
                  <Button
                    className="settings-action settings-action--quiet"
                    disabled={isBusy}
                    onClick={closeEditor}
                  >
                    取消
                  </Button>
                  <span className="vector-database-actions__spacer" />
                  <Button
                    className="settings-action settings-action--quiet"
                    disabled={isBusy}
                    onClick={() => void testConnection()}
                  >
                    {busyAction === "test" ? (
                      <LoaderCircle className="is-spinning" size={15} />
                    ) : (
                      <SearchCheck size={15} aria-hidden="true" />
                    )}
                    测试连接
                  </Button>
                  <Button
                    className="settings-action settings-action--primary"
                    disabled={isBusy}
                    onClick={() => void save()}
                  >
                    {busyAction === "save" ? (
                      <LoaderCircle className="is-spinning" size={15} />
                    ) : (
                      <Save size={15} aria-hidden="true" />
                    )}
                    保存
                  </Button>
                </div>
              }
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
                    <span className="vector-database-default-badge">
                      <Star size={14} aria-hidden="true" />
                      当前默认
                    </span>
                  ) : (
                    <Button
                      className="settings-action settings-action--quiet"
                      disabled={!savedConfig || isBusy}
                      onClick={() => void setDefault(activeEngine)}
                    >
                      <Star size={14} aria-hidden="true" />
                      设为默认
                    </Button>
                  )}
                  {!savedConfig && <small>保存配置后可设为默认。</small>}
                </div>
              </div>
              <ConnectionFields
                connection={draft.connection}
                errors={fieldErrors}
                onChange={updateConnection}
              />
              <VectorSecretField
                engine={activeEngine}
                draft={draft}
                error={fieldErrors.credentials}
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
              />
              <TestResultPanel config={displayedConfig} result={selectedTestResult} status={displayedStatus} />
            </SettingsEditor>
          )}
        </>
      )}

      <ConfirmDialog
        contentClassName="settings-confirm"
        confirmLabel="删除配置"
        description={
          deleteEngine ? `将删除 ${vectorDatabaseEngineLabels[deleteEngine]} 的连接信息和受保护凭证。` : ""
        }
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

function VectorSecretField({ engine, draft, error, onChange }: {
  engine: VectorDatabaseEngine;
  draft: VectorDatabaseDraft;
  error?: string | undefined;
  onChange: (value: string) => void;
}) {
  const label = engine === "qdrant" || engine === "weaviate" ? "API Key" : "密码";
  return (
    <Field label={label} error={error} htmlFor="vector-database-secret">
      <SecretField
        key={engine}
        id="vector-database-secret"
        label={label}
        password={label === "密码"}
        saved={draft.hasSavedSecret && !draft.secretDirty ? { type: "vector", engine } : undefined}
        maxLength={16 * 1024}
        placeholder="可选"
        value={draft.secret}
        onChange={(event) => onChange(event.target.value)}
      />
      <small>{draft.hasSavedSecret && !draft.secretDirty ? "留空保持不变，输入新值可替换。" : "本地无认证时可留空；保存后使用 Windows 当前用户安全保护。"}</small>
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
