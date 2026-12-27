import { useWorkspaceTabDraft } from "../../components/shell/WorkspaceProtection";
import { useState } from "react";
import { Dialog } from "radix-ui";
import type { CaptureReplayOptions } from "../../lib/ipc/bindings";
import { parseReplayOptions, type ReplayDraft } from "./model";

const fields = [
  { key: "times", label: "次数", min: 1, max: 1500 },
  { key: "delayMs", label: "延时 (ms)", min: 0, max: 60000 },
  { key: "intervalMs", label: "间隔 (ms)", min: 0, max: 60000 },
] as const;

export function CaptureReplayDialog({ count, enabled, onClose, onConfirm, onRestoreFocus }: {
  count: number;
  enabled: boolean;
  onClose: () => void;
  onRestoreFocus: () => void;
  onConfirm: (options: CaptureReplayOptions) => void;
}) {
  const [draft, setDraft] = useState<ReplayDraft>({ times: "1", delayMs: "0", intervalMs: "0" });
  useWorkspaceTabDraft("/api", draft.times !== "1" || draft.delayMs !== "0" || draft.intervalMs !== "0",
    "重发选项已更改，关闭后将丢弃这些更改。", onClose);
  const [error, setError] = useState<{ field: keyof ReplayDraft; message: string } | null>(null);
  return <Dialog.Root open onOpenChange={open => { if (!open) onClose(); }}><Dialog.Portal>
    <Dialog.Overlay className="dialog-overlay" />
    <Dialog.Content className="dialog-content capture-replay-dialog" onCloseAutoFocus={event => { event.preventDefault(); onRestoreFocus(); }}>
      <Dialog.Title>重发选项</Dialog.Title>
      <Dialog.Description className="sr-only">设置每条选中记录的重发次数、首次发送前的延时和相邻请求之间的间隔。</Dialog.Description>
      <form noValidate onSubmit={event => {
        event.preventDefault();
        if (!enabled) return;
        const result = parseReplayOptions(draft, count);
        if (!result.ok) { setError(result); event.currentTarget.querySelector<HTMLInputElement>(`[name="${result.field}"]`)?.focus(); return; }
        onConfirm(result.options);
      }}>
        <fieldset className="capture-replay-fields" aria-label="重发参数">{fields.map(field => <label key={field.key} className="field-label">
          {field.label}
          <input name={field.key} aria-label={field.label} type="number" inputMode="numeric" min={field.min} max={field.key === "times" ? Math.floor(1500 / Math.max(1, count)) : field.max} step={1} required value={draft[field.key]} aria-invalid={error?.field === field.key || undefined} aria-describedby={error?.field === field.key ? "capture-replay-error" : undefined} onFocus={event => event.currentTarget.select()} onChange={event => { setDraft(previous => ({ ...previous, [field.key]: event.target.value })); setError(null); }} />
        </label>)}</fieldset>
        {(error || !enabled) && <p className="field-error" id="capture-replay-error" role="alert">{!enabled ? "捕获未运行或重发任务正在处理中" : error?.message}</p>}
        <div className="dialog-actions"><Dialog.Close asChild><button type="button" className="button button--secondary">取消</button></Dialog.Close><button type="submit" className="button button--primary" disabled={!enabled}>重发</button></div>
      </form>
    </Dialog.Content>
  </Dialog.Portal></Dialog.Root>;
}
