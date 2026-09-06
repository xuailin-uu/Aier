import { useEffect, useRef, useState, type FormEvent } from "react";
import { Dialog } from "radix-ui";
import { FileKey, FolderOpen, KeyRound, Pencil, Plus, TextCursorInput, Trash2, X } from "lucide-react";
import { ConfirmDialog, ContextMenu, ContextMenuContent, ContextMenuItem, ContextMenuSeparator, ContextMenuTrigger, showSaveSuccessToast, Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from "../../components/ui";
import { commands, type SelectedPrivateKeyFile, type SshPrivateKey, type TerminalAssetLibrary } from "../../lib/ipc/bindings";
import { commandData, errorMessage } from "./ipc";
import "./private-key-picker.css";

type KeyEditorRequest = { key?: SshPrivateKey; renameOnly?: boolean };
export function PrivateKeyPicker({ library, selectedId, onSelect, onClose, onLibraryChange }: {
  library: TerminalAssetLibrary; selectedId: string; onSelect: (key: SshPrivateKey) => void;
  onClose: () => void; onLibraryChange: (library: TerminalAssetLibrary) => void;
}) {
  const [selected, setSelected] = useState(selectedId);
  const [editor, setEditor] = useState<KeyEditorRequest | null>(null);
  const [deleting, setDeleting] = useState<SshPrivateKey | null>(null);
  const [pending, setPending] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [page, setPage] = useState(0);
  const revisionRef = useRef(library.revision);
  const keys = library.privateKeys ?? [];
  const pageCount = Math.max(1, Math.ceil(keys.length / 12));
  const currentPage = Math.min(page, pageCount - 1);
  const selectedKey = keys.find((key) => key.id === selected);
  const openEditor = (request: KeyEditorRequest) => { revisionRef.current = library.revision; setError(null); setEditor(request); };
  const remove = async () => {
    if (!deleting || pending) return;
    setPending(true); setError(null);
    try {
      const result = await commandData(commands.mutateSshPrivateKey({ expectedRevision: revisionRef.current, operation: "delete", id: deleting.id, name: "", fileToken: null, passphrase: null }));
      onLibraryChange(result); setDeleting(null);
    } catch (failure) { setError(errorMessage(failure)); }
    finally { setPending(false); }
  };
  return <Dialog.Root open onOpenChange={(open) => !open && !pending && !editor && onClose()}>
    <Dialog.Portal><Dialog.Overlay className="dialog-overlay terminal-key-picker-overlay" /><Dialog.Content className="dialog-content terminal-dialog terminal-key-picker" onPointerDownOutside={(event) => event.preventDefault()}>
      <div className="dialog-heading"><div><Dialog.Title><KeyRound size={18} />请选择私钥</Dialog.Title><Dialog.Description>选择已校验的本地私钥用于 SSH 认证。</Dialog.Description></div><Dialog.Close className="icon-button" aria-label="关闭私钥选择" disabled={pending}><X size={16} /></Dialog.Close></div>
      <div className="terminal-key-picker__toolbar"><span>{keys.length} 个私钥</span><button type="button" className="button button--primary" onClick={() => openEditor({})} disabled={pending || keys.length >= 128}><Plus size={14} />新建</button></div>
      <div className="terminal-key-picker__table">
        <Table><TableHeader><TableRow><TableHead>名称</TableHead><TableHead>文件名</TableHead><TableHead>类型</TableHead><TableHead>更新时间</TableHead></TableRow></TableHeader><TableBody>
          {keys.slice(currentPage * 12, (currentPage + 1) * 12).map((key) => <ContextMenu key={key.id}><ContextMenuTrigger asChild><TableRow tabIndex={0} aria-selected={selected === key.id} data-state={selected === key.id ? "selected" : undefined} onClick={() => setSelected(key.id)} onContextMenu={() => setSelected(key.id)} onDoubleClick={() => onSelect(key)} onKeyDown={(event) => { if (event.key === "Enter") { event.preventDefault(); onSelect(key); } if (event.key === " ") { event.preventDefault(); setSelected(key.id); } if (event.key === "F2") { event.preventDefault(); openEditor({ key, renameOnly: true }); } }}>
            <TableCell><span className="terminal-key-picker__name"><FileKey size={15} /><span title={key.name}>{key.name}</span></span></TableCell><TableCell title={key.fileName}>{key.fileName}</TableCell><TableCell>{key.algorithm}</TableCell><TableCell>{new Date(key.updatedAt).toLocaleString("zh-CN", { hour12: false })}</TableCell>
          </TableRow></ContextMenuTrigger><ContextMenuContent className="terminal-key-menu">
            <ContextMenuItem disabled={keys.length >= 128} onSelect={() => openEditor({})}><Plus />新建</ContextMenuItem>
            <ContextMenuItem className="terminal-key-menu__edit" onSelect={() => openEditor({ key })}><Pencil />编辑</ContextMenuItem>
            <ContextMenuItem onSelect={() => openEditor({ key, renameOnly: true })}><TextCursorInput />重命名</ContextMenuItem>
            <ContextMenuSeparator /><ContextMenuItem variant="destructive" onSelect={() => { revisionRef.current = library.revision; setError(null); setDeleting(key); }}><Trash2 />删除</ContextMenuItem>
          </ContextMenuContent></ContextMenu>)}
          {!keys.length && <TableRow><TableCell colSpan={4}><div className="terminal-key-picker__empty"><KeyRound size={24} /><span>还没有私钥</span><span>点击“新建”，选择本地私钥文件并校验。</span></div></TableCell></TableRow>}
        </TableBody></Table>
      </div>
      <div className="terminal-key-picker__pagination"><button type="button" className="button button--secondary" disabled={currentPage === 0} onClick={() => setPage(currentPage - 1)}>上一页</button><span>{currentPage + 1} / {pageCount}</span><button type="button" className="button button--secondary" disabled={currentPage + 1 >= pageCount} onClick={() => setPage(currentPage + 1)}>下一页</button></div>
      {selectedKey && <p className="terminal-key-picker__fingerprint" title={selectedKey.fingerprint}>{selectedKey.fingerprint}</p>}
      {error && !deleting && <p className="terminal-asset-error" role="alert">{error}</p>}
      <div className="dialog-actions"><Dialog.Close className="button button--secondary" disabled={pending}>取消</Dialog.Close><button type="button" className="button button--primary" disabled={!selectedKey || pending} onClick={() => selectedKey && onSelect(selectedKey)}>选择私钥</button></div>
      {editor && <PrivateKeyEditor request={editor} revision={revisionRef.current} onClose={() => setEditor(null)} onSaved={(result, id) => { onLibraryChange(result); if (id) { setSelected(id); const index = (result.privateKeys ?? []).findIndex((key) => key.id === id); setPage(Math.floor(Math.max(0, index) / 12)); } setEditor(null); }} />}
      <ConfirmDialog open={Boolean(deleting)} contentClassName="terminal-dialog terminal-key-confirmation" overlayClassName="terminal-key-confirmation-overlay" title={`删除“${deleting?.name ?? ""}”？`} description={<><span>删除已保存的私钥，不影响原始文件。被 SSH 资产引用的私钥无法删除。</span>{error && <span className="terminal-asset-error" role="alert">{error}</span>}</>} pending={pending} onOpenChange={(open) => !open && setDeleting(null)} onConfirm={remove} />
    </Dialog.Content></Dialog.Portal>
  </Dialog.Root>;
}

function PrivateKeyEditor({ request, revision, onClose, onSaved }: { request: KeyEditorRequest; revision: number; onClose: () => void; onSaved: (library: TerminalAssetLibrary, id?: string) => void }) {
  const [name, setName] = useState(request.key?.name ?? "");
  const [file, setFile] = useState<SelectedPrivateKeyFile | null>(null);
  const [pending, setPending] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const passphrase = useRef<HTMLInputElement>(null);
  const tokenRef = useRef<string | null>(null);
  const busyRef = useRef(false);
  useEffect(() => () => { if (tokenRef.current) void commands.discardSshPrivateKeyFile(tokenRef.current); }, []);
  const selectFile = async () => {
    if (busyRef.current) return;
    busyRef.current = true; setPending(true); setError(null);
    try {
      const result = await commandData(commands.selectSshPrivateKeyFile());
      if (result) { if (tokenRef.current) void commands.discardSshPrivateKeyFile(tokenRef.current); tokenRef.current = result.token; setFile(result); if (!name.trim()) setName(result.fileName.slice(0, 80)); }
    } catch (failure) { setError(errorMessage(failure)); }
    finally { busyRef.current = false; setPending(false); }
  };
  const save = async (event: FormEvent) => {
    event.preventDefault();
    if (busyRef.current || (!request.key && !file)) return;
    busyRef.current = true; setPending(true); setError(null);
    try {
      const result = await commandData(commands.mutateSshPrivateKey({ expectedRevision: revision, operation: "save", id: request.key?.id ?? null, name: name.trim(), fileToken: file?.token ?? null, passphrase: passphrase.current?.value || null }));
      tokenRef.current = null;
      if (passphrase.current) passphrase.current.value = "";
      showSaveSuccessToast(request.renameOnly ? "私钥已重命名" : "私钥已校验并保存");
      onSaved(result, request.key?.id ?? result.privateKeys?.find((key) => key.name === name.trim())?.id);
    } catch (failure) { setError(errorMessage(failure)); }
    finally { busyRef.current = false; setPending(false); }
  };
  return <Dialog.Root open onOpenChange={(open) => !open && !pending && onClose()}><Dialog.Portal><Dialog.Overlay className="dialog-overlay terminal-key-editor-overlay" /><Dialog.Content className="dialog-content terminal-dialog terminal-asset-editor terminal-key-editor" onPointerDownOutside={(event) => event.preventDefault()} onEscapeKeyDown={(event) => pending && event.preventDefault()}><form onSubmit={(event) => void save(event)}>
    <div className="dialog-heading"><div><Dialog.Title>{request.renameOnly ? "重命名私钥" : request.key ? "编辑私钥" : "新建私钥"}</Dialog.Title><Dialog.Description>{request.renameOnly ? "修改私钥在列表中的名称。" : "导入 OpenSSH 或未加密 PEM 私钥，保存时校验文件与口令。"}</Dialog.Description></div><Dialog.Close className="icon-button" aria-label="关闭私钥编辑" disabled={pending}><X size={16} /></Dialog.Close></div>
    <fieldset disabled={pending}><label className="field-label">名称<input required autoFocus maxLength={80} value={name} onChange={(event) => setName(event.target.value)} /></label>
      {!request.renameOnly && <><div className="field-label">私钥文件<button type="button" className="terminal-asset-editor__key" onClick={() => void selectFile()}><FolderOpen size={16} /><span>{file?.fileName ?? request.key?.fileName ?? "选择本地私钥文件"}</span></button></div><label className="field-label">私钥口令（可选）<input ref={passphrase} type="password" maxLength={1024} autoComplete="new-password" disabled={pending || !file} placeholder="加密私钥需要输入口令" /></label>{request.key && <p className="terminal-asset-editor__hint">重新选择文件可替换此私钥，引用它的 SSH 资产将使用新私钥。</p>}</>}
    </fieldset>{error && <p className="terminal-asset-error" role="alert">{error}</p>}<div className="dialog-actions"><Dialog.Close className="button button--secondary" disabled={pending}>取消</Dialog.Close><button className="button button--primary" type="submit" disabled={pending || !name.trim() || (!request.key && !file)}>{pending ? "处理中…" : "保存"}</button></div>
  </form></Dialog.Content></Dialog.Portal></Dialog.Root>;
}
