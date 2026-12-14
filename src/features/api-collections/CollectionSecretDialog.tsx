import { CollectionSecretVariablePicker } from "./CollectionSecretVariablePicker";
import { useEffect, useRef, useState } from "react";
import { Dialog } from "radix-ui";
import { toast } from "sonner";
import { SecretField } from "../../components/ui";
import { commands, type CollectionConfiguration, type CollectionKeyValue, type CollectionSecretPurpose } from "../../lib/ipc/bindings";
import { collectionData, collectionError } from "./api";

export type OpenCollectionSecret = (purpose: CollectionSecretPurpose, title: string, onStored: (id: string) => void, row?: CollectionKeyValue) => void;
export type CollectionSecretEntry = { row?: CollectionKeyValue | undefined; authorization?: CollectionConfiguration["authorization"]; nodeId: string; purpose: CollectionSecretPurpose; title: string; onStored: (id: string) => void };

export function CollectionSecretDialog({ entry, onClose, onDirty }: { entry: CollectionSecretEntry | null; onClose: () => void; onDirty: (dirty: boolean) => void }) {
  const input = useRef<HTMLInputElement>(null);
  const [pending, setPending] = useState(false);
  const staging = useRef(false);
  const authorization = entry?.purpose.type === "authorization" ? entry.authorization : undefined;
  const saved = authorization?.hasSecret && entry
    ? { type: "collectionAuth" as const, nodeId: entry.nodeId, kind: authorization.kind, draft: authorization.secretDraft }
    : entry?.row?.hasSecret
      ? { type: "collectionRow" as const, nodeId: entry.nodeId, purpose: entry.purpose, draft: entry.row.secretDraft }
      : undefined;
  const key = entry?.row?.key ?? "";
  const keyField = /key$|secret$|token$|authorization$|密钥/i.test(key) && !/password|passwd|passphrase|pwd|密码|口令/i.test(key);
  useEffect(() => { onDirty(false); if (input.current) input.current.value = ""; }, [entry, onDirty]);
  const close = () => { if (staging.current) return; if (input.current) input.current.value = ""; onDirty(false); onClose(); };
  const store = async () => {
    if (!entry || staging.current || !input.current) return;
    if (saved && !input.current.value) { close(); return; }
    staging.current = true; setPending(true);
    try {
      // The field is deliberately uncontrolled: plaintext never enters tab state or query caches.
      const id = await collectionData(commands.stageApiCollectionSecret({ nodeId: entry.nodeId, purpose: entry.purpose, value: input.current.value }));
      if (input.current) input.current.value = "";
      entry.onStored(id); onDirty(false); onClose();
    } catch (error) { toast.error(collectionError(error)); }
    finally { staging.current = false; setPending(false); }
  };
  return <Dialog.Root open={entry !== null} onOpenChange={open => { if (!open) close(); }}><Dialog.Portal><Dialog.Overlay className="dialog-overlay" /><Dialog.Content className="dialog-content dialog-content--small collection-secret-dialog" onKeyDown={event => { if ((event.ctrlKey || event.metaKey) && event.key.toLowerCase() === "s") { event.preventDefault(); event.stopPropagation(); void store(); } }} onOpenAutoFocus={event => { event.preventDefault(); input.current?.focus(); }}><Dialog.Title>{entry?.title ?? "填写敏感值"}</Dialog.Title><Dialog.Description>确认后替换此字段，保存接口配置后生效。取消将保留原值。</Dialog.Description><form onSubmit={event => { event.preventDefault(); void store(); }}>
    <div className="field-label">
      <span>{entry?.row?.key || "值"}</span>
      <SecretField
        label={authorization?.kind === "basic" ? "密码" : authorization?.kind === "apiKey" ? "API Key" : "敏感值"}
        password={authorization ? authorization.kind === "basic" : !keyField}
        saved={saved}
        ref={input}
        maxLength={8192}
        disabled={pending}
        onInput={() => onDirty(true)}
      />
    </div>
    <CollectionSecretVariablePicker disabled={pending} input={input} onDirty={() => onDirty(true)} />
    <div className="dialog-actions"><button type="button" className="button button--secondary" disabled={pending} onClick={close}>取消</button><button type="submit" className="button button--primary" disabled={pending}>{pending ? "处理中…" : "确认"}</button></div></form></Dialog.Content></Dialog.Portal></Dialog.Root>;
}
