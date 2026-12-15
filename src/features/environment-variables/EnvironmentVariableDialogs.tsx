import { systemWorkspacePath } from "../../lib/workspace-navigation";
import { useEffect, useId, useRef, useState, type FormEvent } from "react";
import { LoaderCircle } from "lucide-react";
import { Dialog } from "radix-ui";
import { useQueryClient } from "@tanstack/react-query";
import {
  Select, SelectContent, SelectItem, SelectTrigger, SelectValue, showSaveSuccessToast,
} from "../../components/ui";
import { useProtectWorkspace, useWorkspaceProtection } from "../../components/shell/WorkspaceProtection";
import { commands } from "../../lib/ipc/bindings";
import type { EnvironmentSource, EnvironmentValueKind, EnvironmentVariableRow, EnvironmentVariableSnapshot } from "../../lib/ipc/bindings";
import { environmentCommandData, environmentErrorMessage } from "./ipc";
import { type WindowsEnvironmentScope } from "./model";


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
  useProtectWorkspace(systemWorkspacePath, () => !completed.current && (dirty || pending.current) ? {
    description,
    preserveOnNavigate: true,
    // Do not implicitly write system environment variables when closing a tab.
    save: async () => { await pending.current; },
    discard: callbacks.onClose,
  } : null);

  const close = (action = callbacks.onClose) => {
    if (!pending.current) void request([systemWorkspacePath], action);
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
