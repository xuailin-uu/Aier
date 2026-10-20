import { useEffect, useRef, useState, type FormEvent } from "react";
import { Dialog } from "radix-ui";
import { X } from "lucide-react";
import { toast } from "sonner";

import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue, Switch, showSaveSuccessToast } from "../../components/ui";
import { commands, type DatabaseConnectionConfig, type DatabaseConnectionView, type DatabasePasswordChange } from "../../lib/ipc/bindings";
import { databaseData, databaseError } from "./api";

type Props = {
  connection: DatabaseConnectionView | null;
  onClose: () => void;
  onSaved: () => void;
};

const initialConfig = (): DatabaseConnectionConfig => ({ schemaVersion: 1, name: "", engine: "mySql", host: "127.0.0.1", port: 3306, username: "root", note: "", connectTimeoutSeconds: 10, autoConnect: false, visibleDatabases: [] });

export function ConnectionDialog({ connection, onClose, onSaved }: Props) {
  const [config, setConfig] = useState(() => connection?.config ?? initialConfig());
  const [password, setPassword] = useState("");
  const [passwordMode, setPasswordMode] = useState<DatabasePasswordChange["type"]>(connection ? "keep" : "replace");
  const [databases, setDatabases] = useState<string[]>([]);
  const [pending, setPending] = useState<"test" | "save" | null>(null);
  const [feedback, setFeedback] = useState("");
  const testId = useRef<string | null>(null);
  const mounted = useRef(true);
  useEffect(() => {
    mounted.current = true;
    return () => {
      mounted.current = false;
      if (testId.current) void commands.cancelDatabaseConnectionTest(testId.current).catch(() => undefined);
    };
  }, []);

  function change<K extends keyof DatabaseConnectionConfig>(key: K, value: DatabaseConnectionConfig[K]) {
    setConfig((current) => ({ ...current, [key]: value }));
    setDatabases([]); setFeedback("");
  }
  function passwordChange(): DatabasePasswordChange {
    return passwordMode === "replace" ? { type: "replace", value: password } : { type: passwordMode };
  }
  async function test() {
    const id = crypto.randomUUID(); testId.current = id; setPending("test"); setFeedback("");
    try {
      const result = await databaseData(commands.testDatabaseConnection({ operationId: id, savedConnectionId: connection?.id ?? null, config, password: passwordChange() }));
      if (mounted.current) { setDatabases(result.databases); setFeedback(`连接成功 · ${result.latencyMs} ms`); }
    } catch (error) {
      if (mounted.current) setFeedback(databaseError(error));
    } finally {
      // A late cancellation also covers a close that raced IPC delivery.
      await commands.cancelDatabaseConnectionTest(id).catch(() => undefined);
      if (testId.current === id) testId.current = null;
      if (mounted.current) setPending(null);
    }
  }
  async function save(event: FormEvent) {
    event.preventDefault(); setPending("save");
    try {
      await databaseData(commands.saveDatabaseConnection({ id: connection?.id ?? null, config, password: passwordChange() }));
      setPassword(""); showSaveSuccessToast("连接已保存"); onSaved(); onClose();
    } catch (error) { toast.error(databaseError(error)); }
    finally { if (mounted.current) setPending(null); }
  }
  return (
    <Dialog.Root open onOpenChange={(open) => { if (!open && !pending) { setPassword(""); onClose(); } }}>
      <Dialog.Portal>
        <Dialog.Overlay className="dialog-overlay" />
        <Dialog.Content className="dialog-content database-connection-dialog" aria-describedby="database-connection-description">
          <form onSubmit={(event) => { void save(event); }}>
            <div className="dialog-heading">
              <Dialog.Title>{connection ? "编辑连接" : "新建连接"}</Dialog.Title>
              <Dialog.Close className="icon-button" aria-label="关闭连接配置" disabled={pending !== null}><X size={16} /></Dialog.Close>
            </div>
            <Dialog.Description id="database-connection-description">MySQL 直接 TCP 连接，不使用 SSH 或 TLS。密码不会在编辑时回显；保存更改会关闭已有活动连接及未提交会话；已提交操作、DDL 和非事务表操作不能回滚。</Dialog.Description>
            <fieldset className="database-connection-dialog__fields" disabled={pending !== null}>
              <label className="field-label">连接名称<input autoFocus required maxLength={80} value={config.name} onChange={(event) => change("name", event.target.value)} /></label>
              <label className="field-label">数据库类型<Select value={config.engine} disabled={pending !== null}><SelectTrigger aria-label="数据库类型"><SelectValue /></SelectTrigger><SelectContent><SelectItem value="mySql">MySQL</SelectItem></SelectContent></Select></label>
              <label className="field-label">主机名<input required maxLength={253} value={config.host} onChange={(event) => change("host", event.target.value)} /></label>
              <label className="field-label">端口<input required type="number" min={1} max={65535} value={config.port} onChange={(event) => change("port", Number(event.target.value))} /></label>
              <label className="field-label">用户名<input required maxLength={128} autoComplete="off" value={config.username} onChange={(event) => change("username", event.target.value)} /></label>
              <label className="field-label">连接超时（秒）<input required type="number" min={1} max={60} value={config.connectTimeoutSeconds} onChange={(event) => change("connectTimeoutSeconds", Number(event.target.value))} /></label>
              <label className="field-label">密码操作<Select value={passwordMode} disabled={pending !== null} onValueChange={(value) => { if (value === "keep" || value === "replace" || value === "clear") { setPasswordMode(value); setPassword(""); setDatabases([]); setFeedback(""); } }}><SelectTrigger aria-label="密码操作"><SelectValue /></SelectTrigger><SelectContent>{connection && <SelectItem value="keep">保留已保存密码</SelectItem>}<SelectItem value="replace">使用新密码（允许空密码）</SelectItem><SelectItem value="clear">清除密码</SelectItem></SelectContent></Select></label>
              {passwordMode === "replace" && <label className="field-label">新密码<input type="password" autoComplete="new-password" value={password} onChange={(event) => { setPassword(event.target.value); setDatabases([]); setFeedback(""); }} /></label>}
              <label className="field-label database-connection-dialog__wide">备注<textarea maxLength={2000} value={config.note} onChange={(event) => change("note", event.target.value)} /></label>
              <label className="database-connection-dialog__toggle"><Switch checked={config.autoConnect} disabled={pending !== null} onCheckedChange={(value) => change("autoConnect", value)} />启动时自动连接（失败后手动重试）</label>
              <section className="database-connection-dialog__wide" aria-label="数据库显示范围">
                <p>显示范围：{config.visibleDatabases.length ? `已选 ${config.visibleDatabases.length} 个数据库` : "显示账号可访问的全部数据库"}</p>
                <p className="database-muted">测试连接后可多选。此选项仅筛选导航显示。</p>
                {databases.length > 0 && <div className="database-connection-dialog__databases">{databases.map((name) => <label key={name}><input type="checkbox" checked={config.visibleDatabases.includes(name)} onChange={(event) => setConfig((current) => ({ ...current, visibleDatabases: event.target.checked ? [...current.visibleDatabases, name] : current.visibleDatabases.filter((item) => item !== name) }))} />{name}</label>)}</div>}
                {config.visibleDatabases.length > 0 && <button className="button button--secondary" type="button" onClick={() => setConfig((current) => ({ ...current, visibleDatabases: [] }))}>显示全部</button>}
              </section>
            </fieldset>
            {feedback && <p role="status">{feedback}</p>}
            <div className="database-connection-dialog__test"><button className="button button--secondary" type="button" disabled={pending !== null} onClick={() => { void test(); }}>{pending === "test" ? "正在测试…" : "测试连接并读取数据库"}</button>{pending === "test" && <button type="button" className="button button--secondary" onClick={() => { if (testId.current) void commands.cancelDatabaseConnectionTest(testId.current).catch(() => undefined); }}>停止测试</button>}</div>
            <div className="dialog-actions"><Dialog.Close className="button button--secondary" disabled={pending !== null}>取消</Dialog.Close><button className="button button--primary" type="submit" disabled={pending !== null}>{pending === "save" ? "保存中…" : "保存"}</button></div>
          </form>
        </Dialog.Content>
      </Dialog.Portal>
    </Dialog.Root>
  );
}
