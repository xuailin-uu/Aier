import { useWorkspaceTabDraft } from "../../components/shell/WorkspaceProtection";
import { useWorkspaceLease } from "../../lib/workspace-resources";
import { useEffect, useRef, useState, type FormEvent } from "react";
import { Dialog, RadioGroup } from "radix-ui";
import { Circle, CircleSlash, LockKeyhole, ShieldOff, FolderOpen, KeyRound, LoaderCircle, PlugZap, Server, Terminal } from "lucide-react";
import { toast } from "sonner";

import { DialogCloseButton } from "../../components/ui/DialogCloseButton";
import { SecretField, ConfirmDialog, Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from "../../components/ui";
import { commands, type ShellKind, type ShellProfile, type SshAuthentication, type TerminalAsset, type TerminalAssetIconColor, type TerminalAssetInput, type TerminalAssetLibrary } from "../../lib/ipc/bindings";
import { assetKindLabels, type AssetKind } from "./asset-model";
import { PrivateKeyPicker } from "./PrivateKeyPicker";
import { commandData, errorMessage } from "./ipc";
import { assetIconColor } from "./ShellIcon";
import "./asset-options.css";

const iconColors = {
  blue: "蓝色", cyan: "青色", green: "绿色", amber: "琥珀色",
  yellow: "黄色", purple: "紫色", rose: "玫红色",
} satisfies Record<TerminalAssetIconColor, string>;

const colorKeys = Object.keys(iconColors) as TerminalAssetIconColor[];

const authMethods = [
  { value: "password", label: "密码", Icon: LockKeyhole },
  { value: "privateKey", label: "私钥", Icon: KeyRound },
  { value: "none", label: "不验证", Icon: ShieldOff },
] as const;

export type AssetEditorRequest = { kind: AssetKind; parentId: string | null; asset?: TerminalAsset; renameOnly?: boolean };

export function AssetEditor({ request, profiles, library, pending, error, onClose, onSave, onLibraryChange }: {
  request: AssetEditorRequest; profiles: ShellProfile[]; library: TerminalAssetLibrary; pending: boolean; error: string | null;
  onClose: () => void; onSave: (input: TerminalAssetInput, password?: string) => Promise<void>;
  onLibraryChange: (library: TerminalAssetLibrary) => void;
}) {
  const initial = request.asset?.input;
  const ssh = initial?.target.kind === "ssh" ? initial.target : null;
  const initialAuthentication = ssh?.authentication;
  const [name, setName] = useState(initial?.name ?? "");
  const [iconColor, setIconColor] = useState(initial?.iconColor ?? undefined);
  const [notes, setNotes] = useState(initial?.notes ?? "");
  const [shellKind, setShellKind] = useState<ShellKind>(initial?.target.kind === "localTerminal" ? initial.target.shellKind : profiles.find((profile) => profile.available)?.kind ?? "cmd");
  const [cwd, setCwd] = useState(initial?.target.kind === "localTerminal" ? initial.target.startingDirectory ?? "" : "");
  const [host, setHost] = useState(ssh?.host ?? "");
  const [port, setPort] = useState(String(ssh?.port ?? 22));
  const [username, setUsername] = useState(ssh?.username ?? "root");
  const [method, setMethod] = useState<SshAuthentication["method"]>(initialAuthentication?.method ?? (ssh ? "none" : "password"));
  const [keyId, setKeyId] = useState(initialAuthentication?.method === "privateKey" ? initialAuthentication.keyId : "");
  const [hostFingerprint, setHostFingerprint] = useState(ssh?.hostKeyFingerprint ?? null);
  const [challenge, setChallenge] = useState<string | null>(null);
  const [pickerOpen, setPickerOpen] = useState(false);
  const [testing, setTesting] = useState(false);
  const [testError, setTestError] = useState<string | null>(null);
  const formRef = useRef<HTMLFormElement>(null);
  const passwordRef = useRef<HTMLInputElement>(null);
  const busyRef = useRef(false);
  const mounted = useRef(true);
  const owner = useRef(crypto.randomUUID());
  useEffect(() => { mounted.current = true; const ownerId = owner.current; return () => { mounted.current = false; void commands.cancelTerminalConnectionTest(ownerId); }; }, []);
  const parentId = initial?.parentId ?? request.parentId;
  const title = `${request.renameOnly ? "重命名" : request.asset ? "编辑" : "创建"}${assetKindLabels[request.kind]}`;
  const credentialId = initialAuthentication?.method === "password" ? initialAuthentication.credentialId : null;
  const selectedKey = library.privateKeys?.find((key) => key.id === keyId);
  const [initialShell] = useState(shellKind);
  useWorkspaceLease("/terminal/local", testing, "pending");
  useWorkspaceTabDraft("/terminal/local", () => {
    if (name !== (initial?.name ?? "")) return true;
    if (request.renameOnly) return false;
    if (iconColor !== (initial?.iconColor ?? undefined) || notes !== (initial?.notes ?? "")) return true;
    if (request.kind === "localTerminal") {
      return shellKind !== initialShell || cwd !== (initial?.target.kind === "localTerminal" ? initial.target.startingDirectory ?? "" : "");
    }
    if (request.kind !== "ssh") return false;
    // Inspect only whether an unsaved credential is present at close. No
    // password or key material is copied to the draft registry or snapshot.
    return host !== (ssh?.host ?? "") || port !== String(ssh?.port ?? 22) || username !== (ssh?.username ?? "root") ||
      method !== (initialAuthentication?.method ?? (ssh ? "none" : "password")) ||
      (method === "password" && Boolean(passwordRef.current?.value)) ||
      (method === "privateKey" && keyId !== (initialAuthentication?.method === "privateKey" ? initialAuthentication.keyId : "")) ||
      hostFingerprint !== (ssh?.hostKeyFingerprint ?? null);
  }, "终端资产有未保存的修改。", () => {
    if (!testing && !pending && !pickerOpen) onClose();
  });
  const input = (fingerprint = hostFingerprint): TerminalAssetInput => ({
    parentId, name: name.trim(), notes, ...(iconColor && { iconColor }), expiresAt: initial?.expiresAt ?? null,
    target: request.kind === "directory" ? { kind: "directory" } : request.kind === "localTerminal" ? { kind: "localTerminal", shellKind, startingDirectory: cwd.trim() || null } : {
      kind: "ssh", host: host.trim(), port: Number(port), username: username.trim(), hostKeyFingerprint: fingerprint,
      authentication: method === "password" ? { method, credentialId } : method === "privateKey" ? { method, keyId } : { method },
    },
  });
  const valid = () => {
    if (!formRef.current?.reportValidity()) return false;
    if (!request.renameOnly && request.kind === "ssh" && method === "privateKey" && !selectedKey) { setTestError("请选择私钥"); return false; }
    return true;
  };
  const submit = (event: FormEvent) => {
    event.preventDefault();
    if (pending || testing || !valid()) return;
    void onSave(input(), method === "password" ? passwordRef.current?.value || undefined : undefined);
  };
  const test = async (fingerprint = hostFingerprint) => {
    if (busyRef.current || pending || !valid()) return;
    busyRef.current = true; setTesting(true); setTestError(null);
    try {
      const result = await commandData(commands.testTerminalConnection({ ownerId: owner.current, input: input(fingerprint), password: method === "password" ? passwordRef.current?.value || null : null }));
      if (!mounted.current) return;
      if (result.status === "hostVerificationRequired") setChallenge(result.fingerprint);
      else {
        setHostFingerprint(result.fingerprint);
        toast.success(`${request.kind === "ssh" ? "SSH 认证及会话验证成功" : "Shell 启动与工作路径验证成功"} · ${result.elapsedMs} ms`, {
          id: "terminal-connection-test-success",
          closeButton: false,
          duration: 2_000,
        });
      }
    } catch (failure) { if (mounted.current) setTestError(errorMessage(failure)); }
    finally { busyRef.current = false; if (mounted.current) setTesting(false); }
  };
  const resetHost = () => { setHostFingerprint(null); setTestError(null); };
  const Icon = request.kind === "ssh" ? Server : request.kind === "localTerminal" ? Terminal : FolderOpen;
  return <Dialog.Root open onOpenChange={(open) => !open && !pending && onClose()}>
    <Dialog.Portal>
      <Dialog.Overlay className="dialog-overlay" />
      <Dialog.Content className="dialog-content terminal-asset-editor terminal-dialog" onEscapeKeyDown={(event) => pending && event.preventDefault()} onPointerDownOutside={(event) => event.preventDefault()}>
        <form ref={formRef} onSubmit={submit} onChange={() => setTestError(null)}>
          <div className="dialog-heading">
            <div><Dialog.Title><Icon style={{ color: assetIconColor(iconColor) }} size={18} aria-hidden="true" />{title}</Dialog.Title><Dialog.Description>{request.kind === "ssh" ? "配置远程主机与认证方式，测试连接后保存。" : request.kind === "localTerminal" ? "选择本机 Shell，设置工作路径与终端名称。" : "资产保存在当前目录，可在资产树中拖拽移动。"}</Dialog.Description></div>
            <DialogCloseButton aria-label="关闭资产编辑" disabled={pending} />
          </div>
          <fieldset disabled={pending || testing}>
            <label className="field-label">名称<input autoFocus required maxLength={80} value={name} onChange={(event) => setName(event.target.value)} placeholder="资产名称" /></label>
            {!request.renameOnly && <>
              <div className="field-label">图标颜色
                <RadioGroup.Root className="terminal-asset-options" aria-label="图标颜色" orientation="horizontal"
                  value={iconColor ?? "default"} disabled={pending || testing}
                  onValueChange={(value) => setIconColor(colorKeys.find((key) => key === value))}>
                  <RadioGroup.Item value="default" aria-label="默认" title="默认"><CircleSlash size={16} /></RadioGroup.Item>
                  {colorKeys.map((color) => (
                    <RadioGroup.Item key={color} value={color} title={iconColors[color]} aria-label={iconColors[color]}>
                      <Circle size={16} fill="currentColor" style={{ color: assetIconColor(color) }} />
                    </RadioGroup.Item>
                  ))}
                </RadioGroup.Root>
              </div>
              {request.kind === "localTerminal" && <>
                <label className="field-label">Shell<Select value={shellKind} onValueChange={(value) => { setShellKind(value as ShellKind); setTestError(null); }} disabled={pending || testing}>
                  <SelectTrigger aria-label="本地 Shell"><SelectValue /></SelectTrigger><SelectContent className="terminal-scroll-surface">{["cmd", "bash", "powerShell7", "windowsPowerShell", "wslDefault"].map((kind) => {
                    const profile = profiles.find((profile) => profile.kind === kind);
                    const label = ({ cmd: "CMD", bash: "Bash", powerShell7: "PowerShell 7", windowsPowerShell: "Windows PowerShell", wslDefault: "WSL" } as Record<string, string>)[kind];
                    return <SelectItem key={kind} value={kind} disabled={!profile?.available}>{label}{!profile?.available && "（不可用）"}</SelectItem>;
                  })}</SelectContent>
                </Select></label>
                <label className="field-label">工作路径<input value={cwd} maxLength={4096} onChange={(event) => setCwd(event.target.value)} placeholder="留空使用默认目录" spellCheck={false} /></label>
              </>}
              {request.kind === "ssh" && <>
                <div className="terminal-asset-editor__connection">
                  <label className="field-label">主机 Host<input required maxLength={253} value={host} onChange={(event) => { setHost(event.target.value); resetHost(); }} placeholder="IP 地址或域名" autoCapitalize="none" spellCheck={false} /></label>
                  <label className="field-label">端口 Port<input required type="number" min={1} max={65535} step={1} value={port} onChange={(event) => { setPort(event.target.value); resetHost(); }} /></label>
                </div>
                <label className="field-label">用户名 User<input required maxLength={128} value={username} onChange={(event) => setUsername(event.target.value)} autoComplete="off" spellCheck={false} /></label>
                <div className="field-label">校验方式
                  <RadioGroup.Root className="terminal-asset-options" aria-label="SSH 校验方式" orientation="horizontal"
                    value={method} disabled={pending || testing} onValueChange={(value) => {
                      if (passwordRef.current) passwordRef.current.value = "";
                      setMethod(value as SshAuthentication["method"]);
                      setTestError(null);
                      if (value === "privateKey") setPickerOpen(true);
                    }}>
                    {authMethods.map(({ value, label, Icon: MethodIcon }) => (
                      <RadioGroup.Item key={value} value={value}><MethodIcon size={16} aria-hidden="true" />{label}</RadioGroup.Item>
                    ))}
                  </RadioGroup.Root>
                </div>
                {method === "password" && <label className="field-label">密码 Password<SecretField label="SSH 密码" password saved={request.asset && credentialId ? { type: "terminalPassword", assetId: request.asset.id } : undefined} ref={passwordRef} required={!credentialId} maxLength={4096} autoComplete="new-password" placeholder={credentialId ? "已保存密码，留空保持不变" : "输入 SSH 密码"} /></label>}
                {method === "privateKey" && <div className="field-label">私钥<button type="button" className="terminal-asset-editor__key" onClick={() => setPickerOpen(true)}><KeyRound size={16} /><span>{selectedKey?.name ?? "请选择私钥"}</span><span className="terminal-asset-editor__key-type">{selectedKey?.algorithm}</span><FolderOpen size={16} /></button></div>}
                {method === "none" && <p className="terminal-asset-editor__hint">不发送登录凭据；服务器必须允许无凭据认证。</p>}
              </>}
              <label className="field-label">备注<textarea maxLength={4096} rows={3} value={notes} onChange={(event) => setNotes(event.target.value)} /></label>
            </>}
          </fieldset>
          {testError && <p className="terminal-asset-error" role="alert">{testError}</p>}
          {error && <p className="terminal-asset-error" role="alert">{error}</p>}
          <div className="dialog-actions">
            {!request.renameOnly && request.kind !== "directory" && <button className="button button--primary" type="button" aria-busy={testing} disabled={pending} onClick={() => testing ? void commands.cancelTerminalConnectionTest(owner.current) : void test()}>{testing ? <LoaderCircle className="is-spinning" size={14} aria-hidden="true" /> : <PlugZap size={14} aria-hidden="true" />}{testing ? "取消测试" : "测试连接"}</button>}
            <Dialog.Close className="button button--secondary" disabled={pending}>取消</Dialog.Close><button className="button button--primary" type="submit" disabled={pending || testing || !name.trim()}>{pending ? "保存中…" : "保存"}</button>
          </div>
        </form>
        {pickerOpen && <PrivateKeyPicker library={library} selectedId={keyId} onLibraryChange={onLibraryChange} onClose={() => setPickerOpen(false)} onSelect={(key) => { setKeyId(key.id); setPickerOpen(false); setTestError(null); }} />}
        <ConfirmDialog open={Boolean(challenge)} contentClassName="terminal-dialog terminal-host-verification" overlayClassName="terminal-host-verification-overlay" title="确认 SSH 主机指纹" description={<><span>首次连接 {host}:{port}。请与服务器管理员提供的指纹核对：</span><code>{challenge}</code><span>确认后将继续认证；保存资产时记住此指纹。</span></>} confirmLabel="信任并测试" confirmVariant="primary" onOpenChange={(open) => !open && setChallenge(null)} onConfirm={() => { const fingerprint = challenge; setChallenge(null); if (fingerprint) { setHostFingerprint(fingerprint); void test(fingerprint); } }} />
      </Dialog.Content>
    </Dialog.Portal>
  </Dialog.Root>;
}
