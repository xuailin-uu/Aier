import { CollectionSecretVariablePicker } from "./CollectionSecretVariablePicker";
import { useEffect, useRef, useState } from "react";
import { Dialog } from "radix-ui";
import { toast } from "sonner";
import { commands, type CollectionSecretPurpose } from "../../lib/ipc/bindings";
import { collectionData, collectionError } from "./api";

export type CollectionSecretEntry = { nodeId: string; purpose: CollectionSecretPurpose; title: string; onStored: (id: string) => void };

export function CollectionSecretDialog({ entry, onClose, onDirty }: { entry: CollectionSecretEntry | null; onClose: () => void; onDirty: (dirty: boolean) => void }) {
  const input = useRef<HTMLInputElement>(null);
  const [pending, setPending] = useState(false);
  const staging = useRef(false);
  const [visible, setVisible] = useState(false);
  useEffect(() => { setVisible(false); onDirty(false); if (input.current) input.current.value = ""; }, [entry, onDirty]);
  const close = () => { if (staging.current) return; if (input.current) input.current.value = ""; onDirty(false); onClose(); };
  const store = async () => {
    if (!entry || staging.current || !input.current) return;
    staging.current = true; setPending(true);
    try {
      // The field is deliberately uncontrolled: plaintext never enters tab state or query caches.
      const id = await collectionData(commands.stageApiCollectionSecret({ nodeId: entry.nodeId, purpose: entry.purpose, value: input.current.value }));
      if (input.current) input.current.value = "";
      entry.onStored(id); onDirty(false); onClose();
    } catch (error) { toast.error(collectionError(error)); }
    finally { staging.current = false; setPending(false); }
  };
  return <Dialog.Root open={entry !== null} onOpenChange={open => { if (!open) close(); }}><Dialog.Portal><Dialog.Overlay className="dialog-overlay" /><Dialog.Content className="dialog-content dialog-content--small collection-secret-dialog" onKeyDown={event => { if ((event.ctrlKey || event.metaKey) && event.key.toLowerCase() === "s") { event.preventDefault(); event.stopPropagation(); void store(); } }} onOpenAutoFocus={event => { event.preventDefault(); input.current?.focus(); }}><Dialog.Title>{entry?.title ?? "填写敏感值"}</Dialog.Title><Dialog.Description>确认后替换此字段，保存接口配置后生效。取消将保留原值。</Dialog.Description><form onSubmit={event => { event.preventDefault(); void store(); }}><label className="field-label">值<input ref={input} type={visible ? "text" : "password"} autoComplete="new-password" maxLength={8192} disabled={pending} onInput={() => onDirty(true)} /></label><CollectionSecretVariablePicker disabled={pending} input={input} onDirty={() => onDirty(true)} /><label className="collection-check"><input type="checkbox" checked={visible} disabled={pending} onChange={event => setVisible(event.target.checked)} />显示输入值</label><div className="dialog-actions"><button type="button" className="button button--secondary" disabled={pending} onClick={close}>取消</button><button type="submit" className="button button--primary" disabled={pending}>{pending ? "处理中…" : "确认"}</button></div></form></Dialog.Content></Dialog.Portal></Dialog.Root>;
}
