import { useEffect, useId, useRef, useState, type FormEvent } from "react";
import { ArrowDown, ArrowUp, FolderOpen, LoaderCircle, Plus, Trash2 } from "lucide-react";
import { Dialog } from "radix-ui";
import { useQueryClient } from "@tanstack/react-query";
import {
  Select, SelectContent, SelectItem, SelectTrigger, SelectValue, showSaveSuccessToast,
} from "../../components/ui";
import { useProtectWorkspace, useWorkspaceProtection } from "../../components/shell/WorkspaceProtection";
import { commands } from "../../lib/ipc/bindings";
import type { EnvironmentSource, EnvironmentValueKind, EnvironmentVariableRow, EnvironmentVariableSnapshot } from "../../lib/ipc/bindings";
import { environmentCommandData, environmentErrorMessage } from "./ipc";
import { directDirectoryValue, movePathEntry, splitPathEntries, type WindowsEnvironmentScope } from "./model";

const workspacePath = "/system/environment";
const sourceKey = (source: Pick<EnvironmentSource, "scope" | "distribution">) => `${source.scope}:${source.distribution ?? "windows"}`;
type DialogCallbacks = {
  onClose: () => void;
  onSaved: (snapshot: EnvironmentVariableSnapshot) => void;
  onPendingChange: (pending: boolean) => void;
  onReturnFocus: () => void;
};

// A dialog owns one draft and one write. Workspace close waits for that write;
// leaving an unsaved draft requires the existing global discard confirmation.
function useDraftProtection(dirty: boolean, description: string, callbacks: DialogCallbacks) {
  const { request } = useWorkspaceProtection();
  const queryClient = useQueryClient();
  const pending = useRef<Promise<void> | null>(null);
  const completed = useRef(false);
  const mounted = useRef(true);
  const [saving, setSaving] = useState(false);
  const [error, setError] = useState<string | null>(null);
  useEffect(() => {
    mounted.current = true;
    return () => { mounted.current = false; };
  }, []);
  useProtectWorkspace(workspacePath, () => !completed.current && (dirty || pending.current) ? {
    description,
    preserveOnNavigate: true,
    // Do not implicitly write system environment variables when closing a tab.
    save: async () => { await pending.current; },
    discard: callbacks.onClose,
  } : null);

  const close = (action = callbacks.onClose) => {
    if (!pending.current) void request([workspacePath], action);
  };
  const save = (write: () => Promise<EnvironmentVariableSnapshot>, successMessage: string) => {
    if (pending.current) return;
    setSaving(true);
    setError(null);
    callbacks.onPendingChange(true);
    pending.current = Promise.resolve().then(async () => {
      await queryClient.cancelQueries({ queryKey: ["environment-variables"] });
      return write();
    }).then((snapshot) => {
      completed.current = true;
      callbacks.onSaved(snapshot);
      showSaveSuccessToast(successMessage);
    }).catch((caught: unknown) => {
      if (mounted.current) setError(environmentErrorMessage(caught));
    }).finally(() => {
      pending.current = null;
      callbacks.onPendingChange(false);
      if (mounted.current) setSaving(false);
    });
  };
  return { saving, error, close, save };
}

export function VariableDialog({ target, sources, preferredScope, ...callbacks }: DialogCallbacks & {
  target: EnvironmentVariableRow | "new";
  sources: EnvironmentSource[];
  preferredScope: WindowsEnvironmentScope;
}) {
  const id = useId();
  // Mounted only while open: query refreshes must never reinitialize these values.
  const [initial] = useState(() => {
    const source = sources.find(source => source.scope === preferredScope) ?? sources[0];
    return {
      sourceId: target === "new" ? source ? sourceKey(source) : "" : sourceKey(target),
      name: target === "new" ? "" : target.name,
      value: target === "new" ? "" : target.value,
      valueKind: target === "new" ? "string" as const : target.valueKind,
    };
  });
  const [sourceId, setSourceId] = useState(initial.sourceId);
  const [name, setName] = useState(initial.name);
  const [value, setValue] = useState(initial.value);
  const [valueKind, setValueKind] = useState<EnvironmentValueKind>(initial.valueKind);
  const dirty = name !== initial.name || value !== initial.value || sourceId !== initial.sourceId || valueKind !== initial.valueKind;
  const draft = useDraftProtection(dirty, `${target === "new" ? "新建环境变量" : target.name} 有未保存修改`, callbacks);
  const selected = target === "new" ? sources.find(source => sourceKey(source) === sourceId) : target;
  const submit = (event: FormEvent) => {
    event.preventDefault();
    if (!selected || !name.trim()) return;
    draft.save(() => environmentCommandData(commands.saveEnvironmentVariable({
      scope: selected.scope, distribution: selected.distribution,
      originalName: target === "new" ? null : target.name,
      expectedValue: target === "new" ? null : target.value,
      name: name.trim(), value, valueKind, pathEntries: null,
    })), `已${target === "new" ? "新建" : "保存"} ${name.trim()}`);
  };
  return <Dialog.Root open onOpenChange={open => { if (!open) draft.close(); }}>
    <Dialog.Portal>
      <Dialog.Overlay className="dialog-overlay" />
      <Dialog.Content className="dialog-content environment-variable-dialog environment-scroll-surface workspace-dialog"
        onCloseAutoFocus={event => { event.preventDefault(); callbacks.onReturnFocus(); }}>
        <Dialog.Title>{target === "new" ? "新建环境变量" : "编辑环境变量"}</Dialog.Title>
        <Dialog.Description className="environment-dialog-description">修改当前计算机的 Windows 环境变量。</Dialog.Description>
        <form className="environment-form" onSubmit={submit} aria-busy={draft.saving} aria-describedby={draft.error ? `${id}-error` : undefined}>
          <div className="environment-form__field">
            <label htmlFor={`${id}-source`}>来源</label>
            {target === "new" ? <Select value={sourceId} onValueChange={setSourceId} disabled={draft.saving}>
              <SelectTrigger id={`${id}-source`}><SelectValue /></SelectTrigger>
              <SelectContent className="environment-scroll-surface">{sources.map(source => <SelectItem value={sourceKey(source)} key={sourceKey(source)}>{source.label}</SelectItem>)}</SelectContent>
            </Select> : <span className="environment-form__static">{target.sourceLabel}</span>}
          </div>
          <label htmlFor={`${id}-name`}>变量名 <span className="environment-required" aria-hidden="true">*</span>
            <input id={`${id}-name`} value={name} required autoFocus maxLength={255} disabled={draft.saving} spellCheck={false} onChange={event => setName(event.target.value)} />
          </label>
          <label htmlFor={`${id}-value`}>值
            <textarea id={`${id}-value`} value={value} rows={5} disabled={draft.saving} spellCheck={false} onChange={event => setValue(event.target.value)} />
          </label>
          <div className="environment-form__field">
            <label htmlFor={`${id}-kind`}>Windows 类型</label>
            <Select value={valueKind} disabled={draft.saving} onValueChange={next => { if (next === "string" || next === "expandableString") setValueKind(next); }}>
              <SelectTrigger id={`${id}-kind`}><SelectValue /></SelectTrigger>
              <SelectContent className="environment-scroll-surface">
                <SelectItem value="string">普通字符串（REG_SZ）</SelectItem>
                <SelectItem value="expandableString">可展开字符串（REG_EXPAND_SZ）</SelectItem>
              </SelectContent>
            </Select>
          </div>
          {draft.error && <p id={`${id}-error`} className="environment-form__error" role="alert">{draft.error}</p>}
          <div className="dialog-actions">
            <button className="button button--secondary" type="button" disabled={draft.saving} onClick={() => draft.close()}>取消</button>
            <button className="button button--primary" type="submit" disabled={draft.saving || !name.trim() || !selected}>
              {draft.saving && <LoaderCircle className="is-spinning" size={14} aria-hidden="true" />}{draft.saving ? "保存中…" : "保存"}
            </button>
          </div>
        </form>
      </Dialog.Content>
    </Dialog.Portal>
  </Dialog.Root>;
}

export function PathDialog({ row, onOpenDirectory, onDelete, ...callbacks }: DialogCallbacks & {
  row: EnvironmentVariableRow;
  onOpenDirectory: (row: EnvironmentVariableRow, path: string) => Promise<void>;
  onDelete: (row: EnvironmentVariableRow) => void;
}) {
  const id = useId();
  const [initial] = useState(() => ({ name: row.name, entries: splitPathEntries(row.value, row.scope) }));
  const [name, setName] = useState(initial.name);
  const [entries, setEntries] = useState(initial.entries);
  const [nextEntryId, setNextEntryId] = useState(initial.entries.length);
  const [entryIds, setEntryIds] = useState(() => initial.entries.map((_, index) => index));
  const dirty = name !== initial.name || entries.length !== initial.entries.length || entries.some((entry, index) => entry !== initial.entries[index]);
  const draft = useDraftProtection(dirty, `${row.sourceLabel} Path 有未保存修改`, callbacks);
  const updateEntry = (index: number, value: string) => setEntries(current => current.map((entry, i) => i === index ? value : entry));
  const move = (index: number, destination: number) => {
    setEntries(current => movePathEntry(current, index, destination));
    setEntryIds(current => { const next = [...current]; const [item] = next.splice(index, 1); if (item !== undefined) next.splice(destination, 0, item); return next; });
  };
  const save = () => draft.save(() => environmentCommandData(commands.saveEnvironmentVariable({
    scope: row.scope, distribution: row.distribution, originalName: row.name, expectedValue: row.value,
    name: name.trim(), value: row.value, valueKind: row.valueKind,
    pathEntries: entries.map(entry => entry.trim()).filter(Boolean),
  })), `已保存 ${name.trim()}`);
  return <Dialog.Root open onOpenChange={open => { if (!open) draft.close(); }}>
    <Dialog.Portal>
      <Dialog.Overlay className="dialog-overlay" />
      <Dialog.Content className="dialog-content environment-path-dialog environment-scroll-surface workspace-dialog"
        onCloseAutoFocus={event => { event.preventDefault(); callbacks.onReturnFocus(); }}>
        <Dialog.Title>管理 {row.sourceLabel} Path</Dialog.Title>
        <Dialog.Description className="environment-dialog-description">编辑目录并调整查找顺序，越靠上的条目优先级越高。</Dialog.Description>
        <label className="environment-path-name" htmlFor={`${id}-name`}>变量名 <span className="environment-required" aria-hidden="true">*</span>
          <input id={`${id}-name`} value={name} required maxLength={255} disabled={draft.saving || !row.editable} spellCheck={false} onChange={event => setName(event.target.value)} />
        </label>
        <div className="environment-path-list" role="list" aria-label="Path 条目" aria-busy={draft.saving}>
          {entries.map((entry, index) => {
            const directory = directDirectoryValue(entry, row.scope);
            return <div className="environment-path-entry" role="listitem" key={entryIds[index]}>
              <span className="environment-path-entry__index">{index + 1}</span>
              <input aria-label={`Path 条目 ${index + 1}`} value={entry} disabled={draft.saving || !row.editable} spellCheck={false} onChange={event => updateEntry(index, event.target.value)} />
              <div className="environment-path-entry__actions">
                {directory && <button type="button" title="在文件资源管理器中打开" aria-label={`打开 Path 条目 ${index + 1}`} disabled={draft.saving} onClick={() => void onOpenDirectory(row, directory)}><FolderOpen size={14} aria-hidden="true" /></button>}
                <button type="button" title="上移" aria-label={`上移 Path 条目 ${index + 1}`} disabled={draft.saving || !row.editable || index === 0} onClick={() => move(index, index - 1)}><ArrowUp size={14} aria-hidden="true" /></button>
                <button type="button" title="下移" aria-label={`下移 Path 条目 ${index + 1}`} disabled={draft.saving || !row.editable || index === entries.length - 1} onClick={() => move(index, index + 1)}><ArrowDown size={14} aria-hidden="true" /></button>
                <button className="environment-path-entry__delete" type="button" title="删除条目" aria-label={`删除 Path 条目 ${index + 1}`} disabled={draft.saving || !row.editable} onClick={() => { setEntries(current => current.filter((_, i) => i !== index)); setEntryIds(current => current.filter((_, i) => i !== index)); }}><Trash2 size={14} aria-hidden="true" /></button>
              </div>
            </div>;
          })}
          {entries.length === 0 && <div className="environment-path-list__empty">Path 当前没有条目</div>}
        </div>
        <button className="button button--secondary environment-path-add" type="button" disabled={draft.saving || !row.editable} onClick={() => { setEntries(current => [...current, ""]); setEntryIds(current => [...current, nextEntryId]); setNextEntryId(current => current + 1); }}><Plus size={14} aria-hidden="true" />新建条目</button>
        {draft.error && <p className="environment-form__error" role="alert">{draft.error}</p>}
        <div className="dialog-actions">
          <button className="button button--destructive environment-path-delete-variable" type="button" disabled={draft.saving || !row.editable} onClick={() => draft.close(() => onDelete(row))}><Trash2 size={14} aria-hidden="true" />删除变量</button>
          <button className="button button--secondary" type="button" disabled={draft.saving} onClick={() => draft.close()}>取消</button>
          <button className="button button--primary" type="button" disabled={draft.saving || !row.editable || !name.trim()} onClick={save}>{draft.saving && <LoaderCircle className="is-spinning" size={14} aria-hidden="true" />}{draft.saving ? "保存中…" : "保存 Path"}</button>
        </div>
      </Dialog.Content>
    </Dialog.Portal>
  </Dialog.Root>;
}
