import { useDatabaseNotice } from "./use-database-notice";
import { useVirtualizer } from "@tanstack/react-virtual";
import { useEffect, useRef, useState, type FormEvent } from "react";
import { Dialog, RadioGroup, Tabs } from "radix-ui";
import { Eye, EyeOff, FilePlus2, FolderOpen, LoaderCircle, Zap, X } from "lucide-react";
import { toast } from "sonner";

import { ConfirmDialog, Table, TableHeader, TableBody, TableRow, TableHead, TableCell, Select, SelectContent, SelectItem, SelectTrigger, SelectValue, Switch, showSaveSuccessToast } from "../../components/ui";
import { commands, type DatabaseConnectionConfig, type DatabaseConnectionView, type DatabasePasswordChange, type DatabaseSshConfig, type DatabaseSshCredentials, type RedisConnectionOptions, type MongoConnectionOptions } from "../../lib/ipc/bindings";
import { databaseData, databaseError } from "./api";
import { resolveMongoOptions } from "./mongo-options";

const databaseTypes = [
  { value: "mySql", label: "MySQL", icon: "mysql" },
  { value: "postgresql", label: "PostgreSQL", icon: "postgresql" },
  { value: "mongoDb", label: "MongoDB", icon: "mongodb" },
  { value: "sqlite", label: "SQLite", icon: "sqlite" },
  { value: "redis", label: "Redis", icon: "redis" },
] as const;

type Props = {
  connection: DatabaseConnectionView | null;
  onClose: () => void;
  onSaved: () => void;
};

const initialConfig = (): DatabaseConnectionConfig => ({ schemaVersion: 1, name: "", engine: "mySql", postgresDatabase: null, redisDatabase: null, redis: null, mongo: null, mongoDatabase: null, mongoAuthDatabase: null, host: "127.0.0.1", port: 3306, username: "root", note: "", connectTimeoutSeconds: 10, autoConnect: false, visibleDatabases: [], databaseFilterEnabled: false, ssh: null, sshAssetId: null, tlsMode: "disabled", tlsCaCertificate: null, sqliteFileToken: null, sqliteFileName: null, sqliteReadOnly: false });

export function ConnectionDialog({ connection, onClose, onSaved }: Props) {
  const [config, setConfig] = useState<DatabaseConnectionConfig>(() => ({ ...initialConfig(), ...connection?.config, postgresDatabase: connection?.config.postgresDatabase ?? null, redisDatabase: connection?.config.redisDatabase ?? null, redis: connection?.config.engine === "redis" ? connection.config.redis ?? { deployment: "standalone", authentication: connection.hasPassword ? connection.config.username ? "usernamePassword" : "password" : "none", sentinelMaster: null, sentinelUseAuthentication: false } : null, mongo: connection?.config.engine === "mongoDb" ? resolveMongoOptions(connection.config.mongo, connection.hasPassword) : null, mongoDatabase: connection?.config.mongoDatabase ?? null, mongoAuthDatabase: connection?.config.mongoAuthDatabase ?? null, ssh: connection?.config.ssh ?? null, databaseFilterEnabled: connection?.config.databaseFilterEnabled ?? (connection?.config.visibleDatabases.length ?? 0) > 0, sshAssetId: null, tlsMode: "disabled", tlsCaCertificate: null, sqliteFileToken: connection?.config.sqliteFileToken ?? null, sqliteFileName: connection?.config.sqliteFileName ?? null, sqliteReadOnly: connection?.config.sqliteReadOnly ?? false }));
  const dialog = useRef<HTMLDivElement>(null);
  const [sqliteFilePath, setSqliteFilePath] = useState(connection?.sqliteFilePath ?? "");
  const [pickingFile, setPickingFile] = useState(false);
  const [password, setPassword] = useState("");
  const [passwordMode, setPasswordMode] = useState<DatabasePasswordChange["type"]>(connection ? "keep" : "replace");
  const [databases, setDatabases] = useState<string[]>([]);
  const [sshPassword, setSshPassword] = useState("");
  const [sshPrivateKey, setSshPrivateKey] = useState("");
  const [sshPassphrase, setSshPassphrase] = useState("");
  const [sshCredentialsEdited, setSshCredentialsEdited] = useState(false);
  const listGeneration = useRef(0);
  const directListLoading = useRef(false);
  const [databasesLoading, setDatabasesLoading] = useState(false);
  const [databasesLoaded, setDatabasesLoaded] = useState(false);
  const [databaseErrorMessage, setDatabaseErrorMessage] = useState("");
  const [hostConfirmation, setHostConfirmation] = useState<{ fingerprint: string; config: DatabaseConnectionConfig; feedback: boolean } | null>(null);
  const [pending, setPending] = useState<"load" | "test" | "save" | null>(null);
  const [feedback, setFeedback] = useState("");
  useDatabaseNotice(feedback);
  const [section, setSection] = useState("general");
  const [showPassword, setShowPassword] = useState(false);
  const [revealing, setRevealing] = useState(false);
  const [passwordLoaded, setPasswordLoaded] = useState(false);
  const databaseScroll = useRef<HTMLDivElement>(null);
  const databaseVirtual = useVirtualizer({ count: databases.length, getScrollElement: () => databaseScroll.current, getItemKey: (index) => databases[index] ?? index, estimateSize: () => 32, overscan: 6 });
  const databaseRows = databases.length > 50 ? databaseVirtual.getVirtualItems() : databases.map((_, index) => ({ index, start: index * 32, end: (index + 1) * 32 }));
  const databaseTop = databaseRows[0]?.start ?? 0;
  const databaseBottom = databases.length > 50 && databaseRows.length ? databaseVirtual.getTotalSize() - (databaseRows.at(-1)?.end ?? 0) : 0;
  const invalidField = useRef<HTMLInputElement | HTMLTextAreaElement | null>(null);
  const testId = useRef<string | null>(null);
  const mounted = useRef(true);
  useEffect(() => {
    mounted.current = true;
    const preload = setTimeout(() => {
    if (connection?.state === "connected") {
      const generation = ++listGeneration.current;
      directListLoading.current = true; setDatabasesLoading(true);
      void databaseData(commands.listConnectionDatabases(connection.id)).then((names) => {
        if (mounted.current && generation === listGeneration.current) { setDatabases(names); setDatabasesLoaded(true); }
      }).catch((error: unknown) => { if (mounted.current && generation === listGeneration.current) setDatabaseErrorMessage(databaseError(error)); }).finally(() => { directListLoading.current = false; if (mounted.current) setDatabasesLoading(false); });
    } else if (connection && config.engine !== "sqlite") void test(false);
    }, 0);
    return () => {
      clearTimeout(preload);
      mounted.current = false;
      if (testId.current) void commands.cancelDatabaseConnectionTest(testId.current).catch(() => undefined);
    };
  }, []);

  useEffect(() => {
    if (invalidField.current) { invalidField.current.focus(); invalidField.current.reportValidity(); invalidField.current = null; }
  }, [section]);

  useEffect(() => {
    const timer = setTimeout(() => { if (section === "databases" && !databasesLoaded && !pending && config.engine !== "sqlite") void test(false); }, 0);
    return () => clearTimeout(timer);
  }, [section, databasesLoaded, databasesLoading]);

  function invalidateDatabases() { listGeneration.current += 1; setDatabasesLoaded(false); setDatabaseErrorMessage(""); setDatabases([]); }
  function change<K extends keyof DatabaseConnectionConfig>(key: K, value: DatabaseConnectionConfig[K]) {
    setConfig((current) => ({ ...current, [key]: value }));
    if (!["name", "note", "autoConnect", "visibleDatabases", "databaseFilterEnabled"].includes(key)) { invalidateDatabases(); }
    setFeedback("");
  }
  function changeRedis(patch: Partial<RedisConnectionOptions>) {
    change("redis", { deployment: "standalone", authentication: "none", sentinelMaster: null, sentinelUseAuthentication: false, ...config.redis, ...patch });
  }
  function changeMongo(patch: Partial<MongoConnectionOptions>) {
    change("mongo", { deployment: "standalone", authentication: "none", ...config.mongo, ...patch });
  }
  function changeSsh(patch: Partial<DatabaseSshConfig>) {
    if (!config.ssh) return;
    const endpointChanged = "host" in patch || "port" in patch || "username" in patch;
    change("ssh", { ...config.ssh, ...patch, ...(endpointChanged ? { hostKeyFingerprint: null } : {}) });
  }
  function sshCredentials(): DatabaseSshCredentials | null {
    if (!config.ssh) return null;
    if (!sshCredentialsEdited && connection?.config.ssh?.authentication === config.ssh.authentication) return null;
    return config.ssh.authentication === "password" ? { type: "password", password: sshPassword } : { type: "privateKey", privateKey: sshPrivateKey, passphrase: sshPassphrase || null };
  }
  function passwordChange(): DatabasePasswordChange {
    if (config.engine === "sqlite" || (config.engine === "redis" && config.redis?.authentication === "none") || (config.engine === "mongoDb" && config.mongo?.authentication === "none")) return { type: "clear" };
    return passwordMode === "replace" ? { type: "replace", value: password } : { type: passwordMode };
  }
  async function pickSQLiteFile(createNew: boolean) {
    if (pickingFile) return;
    setPickingFile(true);
    setFeedback("");
    try {
      const selection = await databaseData(commands.pickSqliteFile({ createNew }));
      if (!selection || !mounted.current) return;
      setConfig((current) => ({
        ...current,
        engine: "sqlite",
        postgresDatabase: null,
        redisDatabase: null,
        redis: null,
        mongo: null,
        mongoDatabase: null,
        mongoAuthDatabase: null,
        host: "",
        port: 0,
        username: "",
        sshAssetId: null,
        ssh: null,
        tlsMode: "disabled",
        tlsCaCertificate: null,
        sqliteFileToken: selection.token,
        sqliteFileName: selection.fileName,
        sqliteReadOnly: createNew ? false : current.sqliteReadOnly ?? false,
      }));
      setSqliteFilePath(selection.filePath);
      setPasswordMode("clear");
      setPassword("");
      setDatabases([]);
    } catch (error) {
      if (mounted.current) setFeedback(databaseError(error));
    } finally {
      if (mounted.current) setPickingFile(false);
    }
  }
  async function test(showFeedback = true, targetConfig = config) {
    if (testId.current || directListLoading.current && !showFeedback || !targetConfig.name.trim() || targetConfig.engine === "sqlite" && !targetConfig.sqliteFileToken) return;
    const id = crypto.randomUUID(); const generation = ++listGeneration.current; testId.current = id; setPending(showFeedback ? "test" : "load"); setFeedback(""); setDatabaseErrorMessage("");
    try {
      const request = { operationId: id, savedConnectionId: connection?.id ?? null, config: targetConfig, password: passwordChange(), sshCredentials: sshCredentials() };
      if (targetConfig.ssh && !targetConfig.ssh.hostKeyFingerprint) {
        const result = await databaseData(commands.probeDatabaseSsh(request));
        if (!mounted.current) return;
        if (result.status === "hostVerificationRequired") { setHostConfirmation({ fingerprint: result.fingerprint, config: targetConfig, feedback: showFeedback }); return; }
      }
      const result = await databaseData(commands.testDatabaseConnection(request));
      if (mounted.current) {
        if (generation === listGeneration.current) { setDatabases(result.databases); setDatabasesLoaded(true); }
        if (showFeedback) toast.success("连接测试成功", { description: `耗时 ${result.databaseLatencyMs} ms${result.sshLatencyMs === null ? "" : ` · SSH ${result.sshLatencyMs} ms`}` });
      }
    } catch (error) {
      if (mounted.current) {
        setDatabaseErrorMessage(databaseError(error));
        if (showFeedback) toast.error("连接测试失败", { description: databaseError(error) });
      }
    } finally {
      await commands.cancelDatabaseConnectionTest(id).catch(() => undefined);
      if (testId.current === id) testId.current = null;
      if (mounted.current) setPending(null);
    }
  }
  async function togglePassword() {
    if (showPassword) { setShowPassword(false); return; }
    if (connection?.hasPassword && passwordMode === "keep" && !passwordLoaded) {
      setRevealing(true);
      try {
        const value = await databaseData(commands.revealDatabasePassword(connection.id));
        if (mounted.current) { setPassword(value); setPasswordLoaded(true); setShowPassword(true); }
      } catch (error) { if (mounted.current) toast.error(databaseError(error)); }
      finally { if (mounted.current) setRevealing(false); }
    } else setShowPassword(true);
  }
  async function save(event: FormEvent) {
    event.preventDefault(); setPending("save");
    try {
      await databaseData(commands.saveDatabaseConnection({ id: connection?.id ?? null, config, password: passwordChange(), sshCredentials: sshCredentials() }));
      setPassword(""); showSaveSuccessToast("连接已保存"); onSaved(); onClose();
    } catch (error) { toast.error(databaseError(error)); }
    finally { if (mounted.current) setPending(null); }
  }
  return (
    <Dialog.Root open onOpenChange={(open) => { if (!open && !pending) { setPassword(""); onClose(); } }}>
      <Dialog.Portal>
        <Dialog.Overlay className="dialog-overlay" />
        <Dialog.Content ref={dialog} tabIndex={-1} onOpenAutoFocus={(event) => { event.preventDefault(); dialog.current?.focus({ preventScroll: true }); }} className="dialog-content database-scroll-surface database-connection-dialog" aria-describedby={undefined}>
          <form onSubmit={(event) => { void save(event); }} onInvalidCapture={(event) => {
            const field = event.target;
            if (!(field instanceof HTMLInputElement || field instanceof HTMLTextAreaElement)) return;
            const targetSection = field.closest("[data-connection-section]")?.getAttribute("data-connection-section");
            if (targetSection && targetSection !== section) { event.preventDefault(); invalidField.current = field; setSection(targetSection); }
          }}>
            <div className="dialog-heading">
              <Dialog.Title>{connection ? "编辑连接" : "新建连接"}</Dialog.Title>
              <Dialog.Close className="icon-button" aria-label="关闭连接配置" disabled={pending !== null}><X size={16} /></Dialog.Close>
            </div>
            <Tabs.Root value={section} onValueChange={setSection} className="database-connection-dialog__tabs">
              <Tabs.List className="database-table-designer__navigation" aria-label="连接配置分类"><Tabs.Trigger value="general">常规</Tabs.Trigger><Tabs.Trigger value="advanced">高级</Tabs.Trigger><Tabs.Trigger value="databases">自定义数据库</Tabs.Trigger></Tabs.List>
              <Tabs.Content value="general" data-connection-section="general" forceMount hidden={section !== "general"}><fieldset className="database-connection-dialog__fields" disabled={pending !== null || revealing}>
              <label className="field-label database-connection-dialog__wide">连接名称<input required maxLength={80} value={config.name} onChange={(event) => change("name", event.target.value)} /></label>
              <div className="field-label database-connection-dialog__wide"><span id="database-engine-label">数据库类型</span><RadioGroup.Root className="database-connection-dialog__engines" aria-labelledby="database-engine-label" name="database-engine" value={config.engine} disabled={pending !== null || revealing} onValueChange={(value) => {
                if (value !== "mySql" && value !== "postgresql" && value !== "sqlite" && value !== "redis" && value !== "mongoDb") return;
                setConfig((current) => ({
                  ...current,
                  engine: value,
                  postgresDatabase: value === "postgresql" ? current.postgresDatabase ?? "postgres" : null,
                  redisDatabase: value === "redis" ? current.redisDatabase ?? 0 : null,
                  redis: value === "redis" ? current.redis ?? { deployment: "standalone", authentication: "none", sentinelMaster: null, sentinelUseAuthentication: false } : null,
                  mongo: value === "mongoDb" ? current.mongo ?? { deployment: "standalone", authentication: "none" } : null,
                  mongoDatabase: value === "mongoDb" ? current.mongoDatabase ?? null : null,
                  mongoAuthDatabase: value === "mongoDb" ? current.mongoAuthDatabase ?? "admin" : null,
                  host: value === "sqlite" ? "" : current.host || "127.0.0.1",
                  port: value === "sqlite" ? 0 : value === "postgresql" ? 5432 : value === "redis" ? 6379 : value === "mongoDb" ? 27017 : value === "mySql" ? 3306 : current.port || 27017,
                  username: value === "sqlite" ? "" : value === "redis" ? "" : current.username || "root",
                  sshAssetId: null,
                  ssh: value === "sqlite" ? null : current.ssh ?? null,
                  tlsMode: "disabled",
                  tlsCaCertificate: null,
                }));
                if (value === "sqlite") { setPasswordMode("clear"); setPassword(""); setShowPassword(false); } else if (passwordMode === "clear") setPasswordMode(connection?.hasPassword ? "keep" : "replace");
                invalidateDatabases(); setFeedback("");
                }}>{databaseTypes.map((engine) => <RadioGroup.Item key={engine.value} value={engine.value}><img src={`/database-icons/${engine.icon}.svg`} width={18} height={18} alt="" draggable={false} /><span>{engine.label}</span></RadioGroup.Item>)}</RadioGroup.Root></div>
              {config.engine === "sqlite" ? <>
                <div className="field-label database-connection-dialog__wide">
                  <label htmlFor="database-sqlite-file">数据库文件</label>
                  <div className="database-connection-dialog__file">
                    <input id="database-sqlite-file" readOnly placeholder="请选择 SQLite 数据库文件" value={sqliteFilePath} title={sqliteFilePath} />
                    <button className="icon-button" type="button" disabled={pending !== null || pickingFile} aria-label="选择 SQLite 数据库文件" title="选择 SQLite 数据库文件" onClick={() => { void pickSQLiteFile(false); }}>{pickingFile ? <LoaderCircle className="is-spinning" size={16} /> : <FolderOpen size={16} />}</button>
                    <button className="icon-button" type="button" disabled={pending !== null || pickingFile} aria-label="新建 SQLite 数据库文件" title="新建数据库文件" onClick={() => { void pickSQLiteFile(true); }}><FilePlus2 size={16} /></button>
                  </div>
                </div>
                <label className="database-connection-dialog__toggle"><Switch checked={config.sqliteReadOnly ?? false} disabled={pending !== null} onCheckedChange={(value) => change("sqliteReadOnly", value)} />以只读方式打开</label>
              </> : <>
              {config.engine === "postgresql" && <label className="field-label">默认数据库<input required maxLength={128} value={config.postgresDatabase ?? ""} onChange={(event) => change("postgresDatabase", event.target.value)} /></label>}
              {config.engine === "mongoDb" && <>
                <label className="field-label">类型<Select value={config.mongo?.deployment ?? "standalone"} onValueChange={(value) => { if (value === "standalone" || value === "shardCluster" || value === "replicaSet") changeMongo({ deployment: value }); }}><SelectTrigger aria-label="MongoDB 类型"><SelectValue /></SelectTrigger><SelectContent className="database-connection-select-menu"><SelectItem value="standalone">Standalone</SelectItem><SelectItem value="shardCluster">Shard Cluster</SelectItem><SelectItem value="replicaSet">Replica Set</SelectItem></SelectContent></Select></label>
                <label className="field-label">验证<Select value={config.mongo?.authentication ?? "none"} onValueChange={(value) => { if (value === "none" || value === "password") changeMongo({ authentication: value }); }}><SelectTrigger aria-label="MongoDB 验证方式"><SelectValue /></SelectTrigger><SelectContent className="database-connection-select-menu"><SelectItem value="none">None</SelectItem><SelectItem value="password">PASSWORD</SelectItem></SelectContent></Select></label>
              </>}
              {config.engine === "mongoDb" && <label className="field-label">默认数据库（可选）<input maxLength={128} value={config.mongoDatabase ?? ""} onChange={(event) => change("mongoDatabase", event.target.value || null)} /></label>}
              {config.engine === "mongoDb" && config.mongo?.authentication === "password" && <label className="field-label">认证数据库<input required maxLength={128} value={config.mongoAuthDatabase ?? "admin"} onChange={(event) => change("mongoAuthDatabase", event.target.value || null)} /></label>}
              {config.engine === "redis" && <>
                <label className="field-label">支持类型<Select value={config.redis?.deployment ?? "standalone"} onValueChange={(value) => {
                  if (value !== "standalone" && value !== "sentinel" && value !== "cluster") return;
                  setConfig((current) => ({ ...current, redisDatabase: value === "cluster" ? 0 : current.redisDatabase ?? 0, port: value === "sentinel" && current.port === 6379 ? 26379 : value !== "sentinel" && current.port === 26379 ? 6379 : current.port, redis: { deployment: value, authentication: current.redis?.authentication ?? "none", sentinelMaster: current.redis?.sentinelMaster ?? null, sentinelUseAuthentication: current.redis?.sentinelUseAuthentication ?? false } }));
                  invalidateDatabases();
                }}><SelectTrigger aria-label="Redis 支持类型"><SelectValue /></SelectTrigger><SelectContent className="database-connection-select-menu"><SelectItem value="standalone">单机</SelectItem><SelectItem value="sentinel">哨兵</SelectItem><SelectItem value="cluster">集群</SelectItem></SelectContent></Select></label>
                <label className="field-label">验证<Select value={config.redis?.authentication ?? "none"} onValueChange={(value) => { if (value === "none" || value === "password" || value === "usernamePassword") changeRedis({ authentication: value }); }}><SelectTrigger aria-label="Redis 验证方式"><SelectValue /></SelectTrigger><SelectContent className="database-connection-select-menu"><SelectItem value="none">none</SelectItem><SelectItem value="password">PASSWORD</SelectItem><SelectItem value="usernamePassword">用户名和密码</SelectItem></SelectContent></Select></label>
                {config.redis?.deployment === "sentinel" && <>
                  <label className="field-label">主节点名称<input required maxLength={128} placeholder="mymaster" value={config.redis.sentinelMaster ?? ""} onChange={(event) => changeRedis({ sentinelMaster: event.target.value })} /></label>
                  <label className="database-connection-dialog__toggle"><input type="checkbox" checked={config.redis.sentinelUseAuthentication} onChange={(event) => changeRedis({ sentinelUseAuthentication: event.target.checked })} />哨兵使用相同验证信息</label>
                </>}
              </>}
              {config.engine === "redis" && <label className="field-label">{config.redis?.deployment === "cluster" ? "逻辑库（集群仅支持 DB 0）" : "默认逻辑库（0—15）"}<input required type="number" min={0} max={15} disabled={config.redis?.deployment === "cluster"} value={config.redisDatabase ?? 0} onChange={(event) => change("redisDatabase", Number(event.target.value))} /></label>}
              <label className="field-label">{config.engine === "redis" && config.redis?.deployment === "sentinel" ? "哨兵主机名" : config.engine === "redis" && config.redis?.deployment === "cluster" ? "集群入口主机名" : "主机名"}<input required maxLength={253} value={config.host} onChange={(event) => change("host", event.target.value)} /></label>
              <label className="field-label">端口<input required type="number" min={1} max={65535} value={config.port} onChange={(event) => change("port", Number(event.target.value))} /></label>
              {(config.engine !== "redis" || config.redis?.authentication === "usernamePassword") && (config.engine !== "mongoDb" || config.mongo?.authentication === "password") && <label className="field-label">用户名<input required maxLength={128} autoComplete="off" value={config.username} onChange={(event) => change("username", event.target.value)} /></label>}
              {(config.engine !== "redis" || config.redis?.authentication !== "none") && (config.engine !== "mongoDb" || config.mongo?.authentication === "password") && <div className="field-label"><label htmlFor="database-password">密码</label><div className="database-connection-dialog__password"><input id="database-password" required={config.engine === "redis" && config.redis?.authentication !== "none" && !(connection?.hasPassword && passwordMode === "keep")} type={showPassword ? "text" : "password"} autoComplete="new-password" placeholder={connection?.hasPassword && passwordMode === "keep" && !passwordLoaded ? "已保存密码，留空保留" : ""} value={password} disabled={revealing} onChange={(event) => { setPassword(event.target.value); setPasswordMode("replace"); invalidateDatabases(); setFeedback(""); }} /><button type="button" className="icon-button" aria-label={showPassword ? "隐藏密码" : "显示密码"} title={showPassword ? "隐藏密码" : "显示密码"} aria-pressed={showPassword} disabled={pending !== null || revealing} onClick={() => { void togglePassword(); }}>{revealing ? <LoaderCircle className="is-spinning" size={16} /> : showPassword ? <EyeOff size={16} /> : <Eye size={16} />}</button></div></div>}
              </>}
              <label className="field-label database-connection-dialog__wide">备注<textarea maxLength={2000} value={config.note} onChange={(event) => change("note", event.target.value)} /></label>
</fieldset></Tabs.Content>
              <Tabs.Content value="advanced" data-connection-section="advanced" forceMount hidden={section !== "advanced"}><fieldset className="database-connection-dialog__fields" disabled={pending !== null || revealing}>
                <label className="field-label">连接超时（秒）<input required type="number" min={1} max={60} value={config.connectTimeoutSeconds} onChange={(event) => change("connectTimeoutSeconds", Number(event.target.value))} /></label>
                {config.engine !== "sqlite" && <>
                  <label className="database-connection-dialog__toggle"><input type="checkbox" checked={!!config.ssh} onChange={(event) => { setSshCredentialsEdited(true); change("ssh", event.target.checked ? { host: "", port: 22, username: "", authentication: "password", savePassword: true, hostKeyFingerprint: null } : null); }} />使用 SSH 隧道</label>
                  {config.ssh && <div className="database-connection-dialog__ssh database-connection-dialog__wide">
                    <label className="field-label">主机<input required maxLength={253} value={config.ssh.host} onChange={(event) => changeSsh({ host: event.target.value })} /></label>
                    <label className="field-label">端口<input required type="number" min={1} max={65535} value={config.ssh.port} onChange={(event) => changeSsh({ port: Number(event.target.value) })} /></label>
                    <label className="field-label">用户名<input required maxLength={128} autoComplete="off" value={config.ssh.username} onChange={(event) => changeSsh({ username: event.target.value })} /></label>
                    <div className="field-label database-connection-dialog__wide"><span id="database-ssh-auth-label">验证方法</span><RadioGroup.Root className="database-connection-dialog__auth" aria-labelledby="database-ssh-auth-label" orientation="horizontal" value={config.ssh.authentication} disabled={pending !== null} onValueChange={(value) => { if (value === "password" || value === "privateKey") { setSshCredentialsEdited(true); setSshPassword(""); setSshPrivateKey(""); setSshPassphrase(""); changeSsh({ authentication: value }); } }}>{[{ value: "password", label: "密码" }, { value: "privateKey", label: "私钥" }].map((method) => <label key={method.value}><RadioGroup.Item value={method.value} aria-label={`SSH ${method.label}验证`}><RadioGroup.Indicator /></RadioGroup.Item>{method.label}</label>)}</RadioGroup.Root></div>
                    {config.ssh.authentication === "password" ? <label className="field-label">密码<input type="password" autoComplete="new-password" maxLength={4096} placeholder={connection?.config.ssh?.savePassword && !sshCredentialsEdited ? "留空保留已保存的 SSH 密码" : ""} value={sshPassword} onChange={(event) => { setSshPassword(event.target.value); setSshCredentialsEdited(true); invalidateDatabases(); }} /></label> : <>
                      <label className="field-label">私钥<textarea rows={4} maxLength={65536} autoComplete="off" spellCheck={false} value={sshPrivateKey} placeholder={connection?.config.ssh?.savePassword && !sshCredentialsEdited ? "留空保留已保存的私钥" : "粘贴 OpenSSH 或 PEM 私钥"} onChange={(event) => { setSshPrivateKey(event.target.value); setSshCredentialsEdited(true); invalidateDatabases(); }} /></label>
                      <label className="field-label">私钥口令<input type="password" autoComplete="new-password" maxLength={4096} value={sshPassphrase} onChange={(event) => { setSshPassphrase(event.target.value); setSshCredentialsEdited(true); invalidateDatabases(); }} /></label>
                    </>}
                    <label className="database-connection-dialog__toggle"><input type="checkbox" checked={config.ssh.savePassword} onChange={(event) => changeSsh({ savePassword: event.target.checked })} />{config.ssh.authentication === "password" ? "保存密码" : "保存私钥和口令"}</label>
                  </div>}
                </>}
              </fieldset></Tabs.Content>
              <Tabs.Content value="databases" forceMount hidden={section !== "databases"}>
                {config.engine === "sqlite" ? <p className="database-muted">SQLite 使用所选数据库文件。</p> : <div ref={databaseScroll} className="database-connection-dialog__database-table" aria-busy={databasesLoading || pending === "load" || pending === "test"}>
                  <Table><TableHeader><TableRow><TableHead className="database-connection-dialog__check"><input type="checkbox" aria-label="选择全部数据库" checked={databases.length > 0 && databases.every((name) => !(config.databaseFilterEnabled ?? config.visibleDatabases.length > 0) || config.visibleDatabases.includes(name))} disabled={pending !== null || !databases.length} ref={(element) => { if (element) { const count = databases.filter((name) => !(config.databaseFilterEnabled ?? config.visibleDatabases.length > 0) || config.visibleDatabases.includes(name)).length; element.indeterminate = count > 0 && count < databases.length; } }} onChange={(event) => setConfig((current) => ({ ...current, databaseFilterEnabled: !event.target.checked, visibleDatabases: [] }))} /></TableHead><TableHead>数据库</TableHead></TableRow></TableHeader><TableBody>{databaseTop > 0 && <TableRow aria-hidden="true"><TableCell colSpan={2} style={{ height: databaseTop, padding: 0 }} /></TableRow>}{databaseRows.map(({ index }) => {
                    const name = databases[index]; if (name === undefined) return null;
                    const filterEnabled = config.databaseFilterEnabled ?? config.visibleDatabases.length > 0;
                    return <TableRow key={name}><TableCell className="database-connection-dialog__check"><input type="checkbox" aria-label={`显示数据库 ${name}`} checked={!filterEnabled || config.visibleDatabases.includes(name)} disabled={pending !== null} onChange={(event) => setConfig((current) => { const selected = (current.databaseFilterEnabled ?? current.visibleDatabases.length > 0) ? current.visibleDatabases : databases; return { ...current, databaseFilterEnabled: true, visibleDatabases: event.target.checked ? [...new Set([...selected, name])] : selected.filter((item) => item !== name) }; })} /></TableCell><TableCell>{config.engine === "redis" ? `逻辑库 ${name}` : name}</TableCell></TableRow>;
                  })}{databaseBottom > 0 && <TableRow aria-hidden="true"><TableCell colSpan={2} style={{ height: databaseBottom, padding: 0 }} /></TableRow>}{!databases.length && <TableRow><TableCell colSpan={2}>{databasesLoading || pending === "load" || pending === "test" ? <span role="status"><LoaderCircle className="is-spinning" size={15} />正在读取数据库…</span> : databaseErrorMessage || (databasesLoaded ? "没有可用数据库" : "请先填写连接信息")}</TableCell></TableRow>}</TableBody></Table>
                </div>}
              </Tabs.Content>
            </Tabs.Root>
            <div className="dialog-actions database-connection-dialog__actions"><div className="database-connection-dialog__test-actions"><button className="button database-connection-test-button" type="button" disabled={pending !== null || revealing || config.engine === "sqlite" && !config.sqliteFileToken} onClick={() => { void test(); }}>{pending === "test" || pending === "load" ? <LoaderCircle className="is-spinning" size={14} aria-hidden="true" /> : <Zap size={14} aria-hidden="true" />}测试连接</button><label className="database-connection-dialog__toggle"><Switch checked={config.autoConnect} disabled={pending !== null || revealing} onCheckedChange={(value) => change("autoConnect", value)} />启动时自动连接</label>{(pending === "test" || pending === "load") && <button type="button" className="button button--secondary" onClick={() => { if (testId.current) void commands.cancelDatabaseConnectionTest(testId.current).catch(() => undefined); }}>停止测试</button>}</div><Dialog.Close className="button button--secondary" disabled={pending !== null || revealing}>取消</Dialog.Close><button className="button button--primary" type="submit" disabled={pending !== null || revealing || config.engine === "sqlite" && !config.sqliteFileToken}>{pending === "save" ? "保存中…" : "保存"}</button></div>
          </form>
          <ConfirmDialog open={hostConfirmation !== null} pending={pending !== null} title="确认 SSH 主机指纹" description={`请核对 ${hostConfirmation?.config.ssh?.host ?? ""} 的主机指纹：${hostConfirmation?.fingerprint ?? ""}`} confirmLabel="信任并继续" confirmVariant="primary" onOpenChange={(open) => { if (!open) setHostConfirmation(null); }} onConfirm={async () => { const confirmation = hostConfirmation; if (!confirmation?.config.ssh) return; const next = { ...confirmation.config, ssh: { ...confirmation.config.ssh, hostKeyFingerprint: confirmation.fingerprint } }; setConfig(next); setHostConfirmation(null); await test(confirmation.feedback, next); }} />
        </Dialog.Content>
      </Dialog.Portal>
    </Dialog.Root>
  );
}
