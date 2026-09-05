import {
  useDeferredValue,
  useEffect,
  useMemo,
  useState,
  type FormEvent,
} from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import {
  ArrowDown,
  ArrowUp,
  ExternalLink,
  FolderOpen,
  LoaderCircle,
  Pencil,
  Plus,
  RefreshCw,
  RotateCcw,
  Search,
  Trash2,
  X,
} from "lucide-react";
import { AlertDialog, Dialog } from "radix-ui";
import { toast } from "sonner";

import { showSaveSuccessToast } from "../../components/ui";
import { commands } from "../../lib/ipc/bindings";
import type {
  EnvironmentSource,
  EnvironmentValueKind,
  EnvironmentVariableRow,
  EnvironmentVariableSnapshot,
} from "../../lib/ipc/bindings";
import { environmentCommandData, environmentErrorMessage } from "./ipc";
import {
  directDirectoryValue,
  filterEnvironmentRows,
  movePathEntry,
  splitPathEntries,
  type WindowsEnvironmentScope,
} from "./model";
import "./environment-variables.css";

const queryKey = ["environment-variables"] as const;

function sourceKey(source: Pick<EnvironmentSource, "scope" | "distribution">): string {
  return `${source.scope}:${source.distribution ?? "windows"}`;
}

export function EnvironmentVariablesPage() {
  const queryClient = useQueryClient();
  const query = useQuery({
    queryKey,
    queryFn: () => environmentCommandData(commands.listEnvironmentVariables()),
  });
  const [search, setSearch] = useState("");
  const deferredSearch = useDeferredValue(search);
  const [scope, setScope] = useState<WindowsEnvironmentScope>("windowsUser");
  const [editing, setEditing] = useState<EnvironmentVariableRow | "new" | null>(null);
  const [pathEditing, setPathEditing] = useState<EnvironmentVariableRow | null>(null);
  const [deleting, setDeleting] = useState<EnvironmentVariableRow | null>(null);
  const [busy, setBusy] = useState(false);

  const snapshot = query.data;
  const filteredRows = useMemo(
    () => filterEnvironmentRows(snapshot?.rows ?? [], deferredSearch, scope),
    [deferredSearch, scope, snapshot?.rows],
  );
  const variableRows = filteredRows.filter((row) => !row.isPath);
  const pathRow = snapshot?.rows.find((row) => row.scope === scope && row.isPath) ?? null;
  const availableSources = (snapshot?.sources ?? []).filter(
    (source) => source.state === "available" && source.editable,
  );

  const updateSnapshot = (next: EnvironmentVariableSnapshot) => {
    queryClient.setQueryData(queryKey, next);
  };

  const refresh = async () => {
    try {
      await query.refetch();
    } catch (error) {
      toast.error("刷新失败", { description: environmentErrorMessage(error) });
    }
  };

  const openSettings = async () => {
    try {
      await environmentCommandData(commands.openEnvironmentSettings());
    } catch (error) {
      toast.error("无法打开系统设置", { description: environmentErrorMessage(error) });
    }
  };

  const restore = async () => {
    if (busy) return;
    setBusy(true);
    try {
      updateSnapshot(await environmentCommandData(commands.restoreEnvironmentVariableChange()));
      toast.success("已恢复上一次环境变量修改");
    } catch (error) {
      toast.error("恢复失败", { description: environmentErrorMessage(error) });
    } finally {
      setBusy(false);
    }
  };

  const remove = async () => {
    if (!deleting || busy) return;
    setBusy(true);
    try {
      updateSnapshot(await environmentCommandData(commands.deleteEnvironmentVariable({
        scope: deleting.scope,
        distribution: deleting.distribution,
        name: deleting.name,
        expectedValue: deleting.value,
      })));
      toast.success(`已删除 ${deleting.name}`);
      setDeleting(null);
    } catch (error) {
      toast.error("删除失败", { description: environmentErrorMessage(error) });
    } finally {
      setBusy(false);
    }
  };

  const openDirectory = async (row: EnvironmentVariableRow, path: string) => {
    try {
      await environmentCommandData(commands.openEnvironmentDirectory({
        scope: row.scope,
        distribution: row.distribution,
        variableName: row.name,
        path,
      }));
    } catch (error) {
      toast.error("无法打开目录", { description: environmentErrorMessage(error) });
    }
  };

  return (
    <section className="environment-variables-page" aria-labelledby="environment-variables-heading">
      <header className="environment-variables-toolbar">
        <div className="environment-toolbar-main">
          <div className="environment-variables-heading">
            <h1 id="environment-variables-heading">环境变量</h1>
            <span>{snapshot ? `${variableRows.length} 个变量` : "Windows"}</span>
          </div>
          <div className="environment-toolbar-actions">
            {snapshot?.restoreAvailable && (
              <button className="button button--secondary" type="button" disabled={busy} onClick={() => void restore()}>
                <RotateCcw size={14} aria-hidden="true" />
                {snapshot.restoreLabel ?? "撤销修改"}
              </button>
            )}
            <button className="icon-button environment-toolbar-icon" type="button" aria-label="刷新环境变量" title="刷新" disabled={query.isFetching} onClick={() => void refresh()}>
              <RefreshCw className={query.isFetching ? "is-spinning" : undefined} size={15} aria-hidden="true" />
            </button>
            <button className="button button--secondary" type="button" onClick={() => void openSettings()}>
              <ExternalLink size={14} aria-hidden="true" />
              系统设置
            </button>
            <button className="button button--primary" type="button" disabled={availableSources.length === 0} onClick={() => setEditing("new")}>
              <Plus size={14} aria-hidden="true" />
              新建变量
            </button>
          </div>
        </div>
        <div className="environment-toolbar-filter-row">
          <label className="environment-search">
            <Search size={15} aria-hidden="true" />
            <span className="sr-only">过滤环境变量</span>
            <input
              type="search"
              value={search}
              placeholder="搜索变量或值"
              onChange={(event) => setSearch(event.target.value)}
            />
            {search && (
              <button type="button" aria-label="清除搜索" onClick={() => setSearch("")}>
                <X size={14} aria-hidden="true" />
              </button>
            )}
          </label>
          <div className="environment-scope-controls">
            <div className="environment-scope-filter" role="group" aria-label="环境变量范围">
              <button type="button" aria-pressed={scope === "windowsUser"} onClick={() => setScope("windowsUser")}>
                用户变量
              </button>
              <button type="button" aria-pressed={scope === "windowsSystem"} onClick={() => setScope("windowsSystem")}>
                系统变量
              </button>
            </div>
            <button
              className="button button--secondary environment-path-manage"
              type="button"
              disabled={!pathRow}
              title={pathRow ? `管理 ${pathRow.sourceLabel} Path` : "当前范围没有 Path 变量"}
              onClick={() => pathRow && setPathEditing(pathRow)}
            >
              Path 管理
            </button>
          </div>
        </div>
      </header>

      {query.isLoading ? (
        <div className="environment-state"><LoaderCircle className="is-spinning" size={18} />正在读取 Windows 环境变量…</div>
      ) : query.isError ? (
        <div className="environment-state environment-state--error" role="alert">
          <span>{environmentErrorMessage(query.error)}</span>
          <button className="button button--secondary" type="button" onClick={() => void refresh()}>重试</button>
        </div>
      ) : (
        <>
          {(snapshot?.sources.some((source) => source.state === "unavailable") || snapshot?.truncated) && (
            <div className="environment-source-notices" aria-label="数据源状态">
              {snapshot?.sources.filter((source) => source.state === "unavailable").map((source) => (
                <span key={sourceKey(source)} title={source.message ?? undefined}>
                  {source.label}：{source.message ?? "不可用"}
                </span>
              ))}
              {snapshot?.truncated && <span>变量数量超过安全上限，当前结果已截断</span>}
            </div>
          )}

          <div className="environment-table-region">
            <table className="environment-table">
              <colgroup>
                <col className="environment-table__index-column" />
                <col className="environment-table__name-column" />
                <col />
                <col className="environment-table__actions-column" />
              </colgroup>
              <thead>
                <tr>
                  <th scope="col">序号</th>
                  <th scope="col">变量</th>
                  <th scope="col">值</th>
                  <th scope="col">操作</th>
                </tr>
              </thead>
              <tbody>
                {variableRows.map((row, index) => {
                  const directory = directDirectoryValue(row.value, row.scope);
                  return (
                    <tr key={row.rowId}>
                      <td className="environment-table__index">{index + 1}</td>
                      <td>
                        <strong title={row.name}>{row.name}</strong>
                      </td>
                      <td><code title={row.value}>{row.value || <span className="environment-empty-value">（空值）</span>}</code></td>
                      <td>
                        <div className="environment-row-actions">
                          {directory && (
                            <button className="environment-action environment-action--open" type="button" title={`在文件资源管理器中打开 ${directory}`} aria-label={`打开 ${row.name} 指向的目录`} onClick={() => void openDirectory(row, directory)}>
                              <FolderOpen size={14} aria-hidden="true" />
                            </button>
                          )}
                          <button className="environment-action environment-action--edit" type="button" title={`编辑 ${row.name}`} aria-label={`编辑 ${row.name}`} onClick={() => setEditing(row)}>
                            <Pencil size={14} aria-hidden="true" />
                          </button>
                          <button className="environment-action environment-action--delete" type="button" title={`删除 ${row.name}`} aria-label={`删除 ${row.name}`} onClick={() => setDeleting(row)}>
                            <Trash2 size={14} aria-hidden="true" />
                          </button>
                        </div>
                      </td>
                    </tr>
                  );
                })}
              </tbody>
            </table>
            {variableRows.length === 0 && (
              <div className="environment-table-empty">{search ? "没有匹配的普通环境变量" : "没有可显示的普通环境变量"}</div>
            )}
          </div>
        </>
      )}

      <VariableDialog
        target={editing}
        sources={availableSources}
        preferredScope={scope}
        onOpenChange={(open) => !open && setEditing(null)}
        onSaved={(next) => { updateSnapshot(next); setEditing(null); }}
      />
      <PathDialog
        row={pathEditing}
        onOpenChange={(open) => !open && setPathEditing(null)}
        onSaved={(next) => { updateSnapshot(next); setPathEditing(null); }}
        onOpenDirectory={openDirectory}
        onDelete={(row) => { setPathEditing(null); setDeleting(row); }}
      />
      <DeleteVariableDialog
        row={deleting}
        busy={busy}
        onOpenChange={(open) => !open && !busy && setDeleting(null)}
        onConfirm={remove}
      />
    </section>
  );
}

function VariableDialog({
  target,
  sources,
  preferredScope,
  onOpenChange,
  onSaved,
}: {
  target: EnvironmentVariableRow | "new" | null;
  sources: EnvironmentSource[];
  preferredScope: WindowsEnvironmentScope;
  onOpenChange: (open: boolean) => void;
  onSaved: (snapshot: EnvironmentVariableSnapshot) => void;
}) {
  const [sourceId, setSourceId] = useState("");
  const [name, setName] = useState("");
  const [value, setValue] = useState("");
  const [valueKind, setValueKind] = useState<EnvironmentValueKind>("string");
  const [saving, setSaving] = useState(false);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    if (!target) return;
    if (target === "new") {
      const preferredSource = sources.find((source) => source.scope === preferredScope);
      setSourceId(preferredSource ? sourceKey(preferredSource) : sources[0] ? sourceKey(sources[0]) : "");
      setName("");
      setValue("");
      setValueKind("string");
    } else {
      setSourceId(sourceKey(target));
      setName(target.name);
      setValue(target.value);
      setValueKind(target.valueKind);
    }
    setError(null);
  }, [preferredScope, sources, target]);

  const submit = async (event: FormEvent) => {
    event.preventDefault();
    if (!target || saving) return;
    const selected = target === "new"
      ? sources.find((source) => sourceKey(source) === sourceId)
      : target;
    if (!selected) return;
    setSaving(true);
    setError(null);
    try {
      const next = await environmentCommandData(commands.saveEnvironmentVariable({
        scope: selected.scope,
        distribution: selected.distribution,
        originalName: target === "new" ? null : target.name,
        expectedValue: target === "new" ? null : target.value,
        name: name.trim(),
        value,
        valueKind: selected.scope === "wsl" ? "string" : valueKind,
        pathEntries: null,
      }));
      onSaved(next);
      showSaveSuccessToast(target === "new" ? `已新建 ${name.trim()}` : `已保存 ${name.trim()}`);
    } catch (caught) {
      setError(environmentErrorMessage(caught));
    } finally {
      setSaving(false);
    }
  };

  return (
    <Dialog.Root open={target !== null} onOpenChange={onOpenChange}>
      <Dialog.Portal>
        <Dialog.Overlay className="dialog-overlay" />
        <Dialog.Content className="dialog-content environment-variable-dialog workspace-dialog">
          <Dialog.Title>{target === "new" ? "新建环境变量" : "编辑环境变量"}</Dialog.Title>
          <Dialog.Description>变量名和值均可编辑，保存后会刷新对应 Windows 或 WSL 环境。</Dialog.Description>
          <form className="environment-form" onSubmit={(event) => void submit(event)}>
            <label>
              <span>来源</span>
              {target === "new" ? (
                <select value={sourceId} required onChange={(event) => setSourceId(event.target.value)}>
                  {sources.map((source) => <option value={sourceKey(source)} key={sourceKey(source)}>{source.label}</option>)}
                </select>
              ) : (
                <span className="environment-form__static">{target?.sourceLabel}</span>
              )}
            </label>
            <label>
              <span>变量名</span>
              <input value={name} required autoFocus maxLength={255} spellCheck={false} onChange={(event) => setName(event.target.value)} />
            </label>
            <label>
              <span>值</span>
              <textarea value={value} rows={5} spellCheck={false} onChange={(event) => setValue(event.target.value)} />
            </label>
            {(target === "new" ? sources.find((source) => sourceKey(source) === sourceId)?.scope : target?.scope) !== "wsl" && (
              <label>
                <span>Windows 类型</span>
                <select value={valueKind} onChange={(event) => setValueKind(event.target.value as EnvironmentValueKind)}>
                  <option value="string">普通字符串（REG_SZ）</option>
                  <option value="expandableString">可展开字符串（REG_EXPAND_SZ）</option>
                </select>
              </label>
            )}
            {error && <p className="environment-form__error" role="alert">{error}</p>}
            <div className="dialog-actions">
              <Dialog.Close className="button button--secondary" disabled={saving}>取消</Dialog.Close>
              <button className="button button--primary" type="submit" disabled={saving || !name.trim()}>
                {saving && <LoaderCircle className="is-spinning" size={14} aria-hidden="true" />}
                保存
              </button>
            </div>
          </form>
        </Dialog.Content>
      </Dialog.Portal>
    </Dialog.Root>
  );
}

function PathDialog({
  row,
  onOpenChange,
  onSaved,
  onOpenDirectory,
  onDelete,
}: {
  row: EnvironmentVariableRow | null;
  onOpenChange: (open: boolean) => void;
  onSaved: (snapshot: EnvironmentVariableSnapshot) => void;
  onOpenDirectory: (row: EnvironmentVariableRow, path: string) => Promise<void>;
  onDelete: (row: EnvironmentVariableRow) => void;
}) {
  const [name, setName] = useState("");
  const [entries, setEntries] = useState<string[]>([]);
  const [saving, setSaving] = useState(false);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    if (!row) return;
    setName(row.name);
    setEntries(splitPathEntries(row.value, row.scope));
    setError(null);
  }, [row]);

  const updateEntry = (index: number, value: string) => {
    setEntries((current) => current.map((entry, entryIndex) => entryIndex === index ? value : entry));
  };

  const save = async () => {
    if (!row || saving) return;
    const normalizedEntries = entries.map((entry) => entry.trim()).filter(Boolean);
    setSaving(true);
    setError(null);
    try {
      const next = await environmentCommandData(commands.saveEnvironmentVariable({
        scope: row.scope,
        distribution: row.distribution,
        originalName: row.name,
        expectedValue: row.value,
        name: name.trim(),
        value: row.value,
        valueKind: row.valueKind,
        pathEntries: normalizedEntries,
      }));
      onSaved(next);
      showSaveSuccessToast(`已保存 ${name.trim()}`);
    } catch (caught) {
      setError(environmentErrorMessage(caught));
    } finally {
      setSaving(false);
    }
  };

  return (
    <Dialog.Root open={row !== null} onOpenChange={onOpenChange}>
      <Dialog.Portal>
        <Dialog.Overlay className="dialog-overlay" />
        <Dialog.Content className="dialog-content environment-path-dialog workspace-dialog">
          <Dialog.Title>管理 {row?.sourceLabel} Path</Dialog.Title>
          <Dialog.Description>可编辑变量名和每个真实条目，并调整优先级。列表越靠上优先级越高。</Dialog.Description>
          <label className="environment-path-name">
            <span>变量名</span>
            <input value={name} maxLength={255} spellCheck={false} onChange={(event) => setName(event.target.value)} />
          </label>
          <div className="environment-path-list" role="list" aria-label="Path 条目">
            {entries.map((entry, index) => {
              const directory = row ? directDirectoryValue(entry, row.scope) : null;
              return (
                <div className="environment-path-entry" role="listitem" key={index}>
                  <span className="environment-path-entry__index">{index + 1}</span>
                  <input aria-label={`Path 条目 ${index + 1}`} value={entry} spellCheck={false} onChange={(event) => updateEntry(index, event.target.value)} />
                  <div className="environment-path-entry__actions">
                    {directory && row && (
                      <button type="button" title="在文件资源管理器中打开" aria-label={`打开 Path 条目 ${index + 1}`} onClick={() => void onOpenDirectory(row, directory)}><FolderOpen size={14} /></button>
                    )}
                    <button type="button" title="上移" aria-label={`上移 Path 条目 ${index + 1}`} disabled={index === 0} onClick={() => setEntries((current) => movePathEntry(current, index, index - 1))}><ArrowUp size={14} /></button>
                    <button type="button" title="下移" aria-label={`下移 Path 条目 ${index + 1}`} disabled={index === entries.length - 1} onClick={() => setEntries((current) => movePathEntry(current, index, index + 1))}><ArrowDown size={14} /></button>
                    <button className="environment-path-entry__delete" type="button" title="删除条目" aria-label={`删除 Path 条目 ${index + 1}`} onClick={() => setEntries((current) => current.filter((_, entryIndex) => entryIndex !== index))}><Trash2 size={14} /></button>
                  </div>
                </div>
              );
            })}
            {entries.length === 0 && <div className="environment-path-list__empty">Path 当前没有条目</div>}
          </div>
          <button className="button button--secondary environment-path-add" type="button" onClick={() => setEntries((current) => [...current, ""])}>
            <Plus size={14} />新建条目
          </button>
          {error && <p className="environment-form__error" role="alert">{error}</p>}
          <div className="dialog-actions">
            {row && (
              <button className="button button--destructive environment-delete-confirm environment-path-delete-variable" type="button" disabled={saving} onClick={() => onDelete(row)}>
                <Trash2 size={14} />删除变量
              </button>
            )}
            <Dialog.Close className="button button--secondary" disabled={saving}>取消</Dialog.Close>
            <button className="button button--primary" type="button" disabled={saving || !name.trim()} onClick={() => void save()}>
              {saving && <LoaderCircle className="is-spinning" size={14} />}
              保存 Path
            </button>
          </div>
        </Dialog.Content>
      </Dialog.Portal>
    </Dialog.Root>
  );
}

function DeleteVariableDialog({
  row,
  busy,
  onOpenChange,
  onConfirm,
}: {
  row: EnvironmentVariableRow | null;
  busy: boolean;
  onOpenChange: (open: boolean) => void;
  onConfirm: () => Promise<void>;
}) {
  return (
    <AlertDialog.Root open={row !== null} onOpenChange={onOpenChange}>
      <AlertDialog.Portal>
        <AlertDialog.Overlay className="dialog-overlay" />
        <AlertDialog.Content className="dialog-content dialog-content--small workspace-dialog">
          <AlertDialog.Title>删除环境变量</AlertDialog.Title>
          <AlertDialog.Description>
            将从 {row?.sourceLabel} 删除“{row?.name}”。保存后可在本页撤销最近一次修改。
          </AlertDialog.Description>
          <div className="dialog-actions">
            <AlertDialog.Cancel className="button button--secondary" disabled={busy}>取消</AlertDialog.Cancel>
            <AlertDialog.Action className="button button--destructive environment-delete-confirm" disabled={busy} onClick={(event) => { event.preventDefault(); void onConfirm(); }}>
              {busy && <LoaderCircle className="is-spinning" size={14} />}
              确认删除
            </AlertDialog.Action>
          </div>
        </AlertDialog.Content>
      </AlertDialog.Portal>
    </AlertDialog.Root>
  );
}
