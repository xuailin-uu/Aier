import { useState, type FormEvent } from "react";
import { Dialog } from "radix-ui";
import { X } from "lucide-react";
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from "../../components/ui";
import type { ShellKind, ShellProfile, TerminalAsset, TerminalAssetInput } from "../../lib/ipc/bindings";
import { assetDirectoryOptions, assetKindLabels, type AssetKind } from "./asset-model";

export type AssetEditorRequest = { kind: AssetKind; parentId: string | null; asset?: TerminalAsset; renameOnly?: boolean };

export function AssetEditor({ request, assets, profiles, pending, error, onClose, onSave }: {
  request: AssetEditorRequest; assets: TerminalAsset[]; profiles: ShellProfile[]; pending: boolean; error: string | null;
  onClose: () => void; onSave: (input: TerminalAssetInput) => Promise<void>;
}) {
  const initial = request.asset?.input;
  const [name, setName] = useState(initial?.name ?? "");
  const [parentId, setParentId] = useState(initial?.parentId ?? request.parentId);
  const [notes, setNotes] = useState(initial?.notes ?? "");
  const [shellKind, setShellKind] = useState<ShellKind>(initial?.target.kind === "localTerminal" ? initial.target.shellKind : profiles.find((profile) => profile.available)?.kind ?? "powerShell7");
  const [cwd, setCwd] = useState(initial?.target.kind === "localTerminal" ? initial.target.startingDirectory ?? "" : "");
  const [host, setHost] = useState(initial?.target.kind === "ssh" ? initial.target.host : "");
  const [port, setPort] = useState(initial?.target.kind === "ssh" ? String(initial.target.port) : "22");
  const [username, setUsername] = useState(initial?.target.kind === "ssh" ? initial.target.username : "root");
  const [expiresAt, setExpiresAt] = useState(initial?.expiresAt ? localDateTime(initial.expiresAt) : "");
  const options = assetDirectoryOptions(assets, request.asset?.id);
  const title = `${request.renameOnly ? "重命名" : request.asset ? "编辑" : "创建"}${assetKindLabels[request.kind]}`;
  const submit = (event: FormEvent) => {
    event.preventDefault();
    if (pending || !name.trim()) return;
    const target: TerminalAssetInput["target"] = request.kind === "directory" ? { kind: "directory" } : request.kind === "localTerminal" ? { kind: "localTerminal", shellKind, startingDirectory: cwd.trim() || null } : { kind: "ssh", host: host.trim(), port: Number(port), username: username.trim() };
    void onSave({ parentId, name: name.trim(), notes, expiresAt: expiresAt ? new Date(expiresAt).toISOString() : null, target });
  };
  return <Dialog.Root open onOpenChange={(open) => !open && !pending && onClose()}>
    <Dialog.Portal>
      <Dialog.Overlay className="dialog-overlay" />
      <Dialog.Content className="dialog-content terminal-asset-editor" onEscapeKeyDown={(event) => pending && event.preventDefault()} onPointerDownOutside={(event) => pending && event.preventDefault()}>
        <form onSubmit={submit}>
          <div className="dialog-heading">
            <div><Dialog.Title>{title}</Dialog.Title><Dialog.Description>{request.kind === "ssh" ? "保存连接信息；SSH 连接功能将在下一步接入。" : "将资产保存在当前计算机，可通过目录分组管理。"}</Dialog.Description></div>
            <Dialog.Close className="icon-button" aria-label="关闭资产编辑" disabled={pending}><X size={16} /></Dialog.Close>
          </div>
          <fieldset disabled={pending}>
            <label className="field-label">名称<input autoFocus required maxLength={80} value={name} onChange={(event) => setName(event.target.value)} placeholder={request.kind === "directory" ? "例如：开发环境" : "资产名称"} /></label>
            {!request.renameOnly && <>
              <label className="field-label">所属目录<Select value={parentId ?? "root"} onValueChange={(value) => setParentId(value === "root" ? null : value)} disabled={pending}>
                <SelectTrigger aria-label="所属目录"><SelectValue /></SelectTrigger><SelectContent><SelectItem value="root">资产根目录</SelectItem>{options.map((option) => <SelectItem key={option.value} value={option.value}>{option.label}</SelectItem>)}</SelectContent>
              </Select></label>
              {request.kind === "localTerminal" && <>
                <label className="field-label">Shell<Select value={shellKind} onValueChange={(value) => setShellKind(value as ShellKind)} disabled={pending}>
                  <SelectTrigger aria-label="本地 Shell"><SelectValue /></SelectTrigger><SelectContent>{profiles.map((profile) => <SelectItem key={profile.kind} value={profile.kind} disabled={!profile.available}>{profile.displayName}{!profile.available && "（不可用）"}</SelectItem>)}</SelectContent>
                </Select></label>
                <label className="field-label">启动目录<input value={cwd} maxLength={4096} onChange={(event) => setCwd(event.target.value)} placeholder="留空使用 Shell 默认目录" /></label>
              </>}
              {request.kind === "ssh" && <>
                <div className="terminal-asset-editor__connection">
                  <label className="field-label">Host<input required maxLength={253} value={host} onChange={(event) => setHost(event.target.value)} placeholder="IP 地址或域名" autoCapitalize="none" spellCheck={false} /></label>
                  <label className="field-label">端口<input required type="number" min={1} max={65535} step={1} value={port} onChange={(event) => setPort(event.target.value)} /></label>
                </div>
                <label className="field-label">User<input required maxLength={128} value={username} onChange={(event) => setUsername(event.target.value)} autoComplete="off" spellCheck={false} /></label>
                <label className="field-label">到期时间（可选）<input type="datetime-local" value={expiresAt} onChange={(event) => setExpiresAt(event.target.value)} /></label>
              </>}
              <label className="field-label">备注<textarea maxLength={4096} rows={3} value={notes} onChange={(event) => setNotes(event.target.value)} /></label>
            </>}
          </fieldset>
          {error && <p className="terminal-asset-error" role="alert">{error}</p>}
          <div className="dialog-actions"><Dialog.Close className="button button--secondary" disabled={pending}>取消</Dialog.Close><button className={request.asset ? "button button--edit" : "button button--primary"} type="submit" disabled={pending || !name.trim()}>{pending ? "保存中…" : "保存"}</button></div>
        </form>
      </Dialog.Content>
    </Dialog.Portal>
  </Dialog.Root>;
}

function localDateTime(value: string) {
  const date = new Date(value);
  return new Date(date.getTime() - date.getTimezoneOffset() * 60_000).toISOString().slice(0, 16);
}
