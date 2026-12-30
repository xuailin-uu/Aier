import { useWorkspaceTabDraft } from "../../components/shell/WorkspaceProtection";
import { useWorkspaceLease, useWorkspaceVisible } from "../../lib/workspace-resources";
import { useEffect, useState } from "react";
import { Dialog } from "radix-ui";
import { FileText, Upload, X } from "lucide-react";
import { toast } from "sonner";
import { useQuery } from "@tanstack/react-query";
import { DialogCloseButton } from "../../components/ui/DialogCloseButton";
import { showSaveSuccessToast, ElementButton as Button, Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from "../../components/ui";
import { commands, type ParserEngineKind } from "../../lib/ipc/bindings";
import { commandData, knowledgeErrorMessage } from "./ipc";
import { formatDocumentSize, type PendingDocument } from "./document-model";
import { defaultParser, parserFileLabels } from "./knowledge-settings";

type UploadAction = "upload" | "process";

export function DocumentUploadDialog({ id, files, onChange, onComplete, onPendingChange }: { onPendingChange: (value: boolean) => void; id: string; files: PendingDocument[]; onChange: (files: PendingDocument[]) => void; onComplete: () => void }) {
  const active = useWorkspaceVisible();
  const settings = useQuery({ enabled: active, queryKey: ["knowledge", "settings", id], refetchOnWindowFocus: false, queryFn: () => commandData(commands.getKnowledgeBaseSettings({ knowledgeBaseId: id })) });
  const first = files[0];
  const previous = first?.previous;
  const [tags, setTags] = useState<string[]>(() => previous?.tags ?? []);
  const [tagInput, setTagInput] = useState("");
  const [engines, setEngines] = useState<Record<string, ParserEngineKind>>(() => first && previous ? { [first.type]: previous.engine } : {});
  const [action, setAction] = useState<UploadAction | null>(null);
  const pending = action !== null;
  const canConfirm = !pending && files.length > 0 && !!settings.data;
  const [progress, setProgress] = useState(0);
  useWorkspaceLease("/ai/knowledge", pending, "pending");
  useWorkspaceTabDraft("/ai/knowledge", files.length > 0,
    pending ? "文档正在上传。" : "还有尚未上传的文件及解析选项。",
    () => { if (!pending) onChange([]); });
  useEffect(() => { onPendingChange(pending); return () => onPendingChange(false); }, [pending, onPendingChange]);
  const types = [...new Set(files.map((file) => file.type))];
  useEffect(() => {
    if (settings.data) setEngines(previous => ({
      ...Object.fromEntries(settings.data.parsing.rules.map((rule) => [rule.fileType, rule.engine])),
      ...previous,
    }));
  }, [settings.data]);
  function addTag() {
    const value = tagInput.trim();
    if (!value) return;
    if (value.length > 40 || tags.length >= 32) { toast.warning("每个标签最多 40 个字符，每次最多 32 个标签"); return; }
    setTags((previous) => previous.includes(value) ? previous : [...previous, value]); setTagInput("");
  }
  async function confirm(nextAction: UploadAction) {
    if (!canConfirm) return;
    const processAfterUpload = nextAction === "process";
    const finalTags = [...new Set([...tags, ...(tagInput.trim() ? [tagInput.trim()] : [])])];
    if (finalTags.length > 32 || finalTags.some((tag) => tag.length > 40)) { toast.warning("请检查标签数量与长度"); return; }
    setAction(nextAction); setProgress(0);
    // Sequential uploads cap file-byte memory and IPC pressure at one file.
    const remaining = [...files];
    try {
      for (const entry of files) {
        await commandData(commands.uploadKnowledgeDocument({
          knowledgeBaseId: id,
          documentId: entry.id,
          ...(entry.previous && { expectedRevision: entry.previous.updatedAt }),
          relativePath: entry.path,
          processAfterUpload,
          tags: finalTags,
          engine: engines[entry.type] ?? defaultParser(entry.type),
          contentBase64: await readUploadBase64(entry.file),
        }));
        remaining.shift(); setProgress((previous) => previous + 1);
      }
      onChange([]);
      onComplete();
      showSaveSuccessToast(previous ? "文档更新完成" : processAfterUpload ? "文档已上传并加入处理队列" : "文档已上传");
    } catch (error) {
      onChange(remaining); onComplete(); toast.error(previous ? "文档更新失败" : "部分文档上传失败", { description: knowledgeErrorMessage(error) });
    } finally { setAction(null); }
  }
  return <Dialog.Root open={files.length > 0} onOpenChange={(open) => { if (!open && !pending) onChange([]); }}>
    <Dialog.Portal><Dialog.Overlay className="dialog-overlay" /><Dialog.Content className="dialog-content workspace-dialog knowledge-upload-dialog" onInteractOutside={(event) => event.preventDefault()} onEscapeKeyDown={(event) => { if (pending) event.preventDefault(); }}>
      <header className="knowledge-upload-heading"><div><Dialog.Title>{previous ? "更新文档版本" : "上传文档确认"}</Dialog.Title><Dialog.Description>{first && previous
        ? `将用「${first.file.name}」更新「${previous.relativePath}」。发布后旧引用需重新检索。`
        : "选择「确认全部上传」可稍后处理，选择「确认上传并处理」将立即加入解析和向量化队列。"}</Dialog.Description></div>
        <DialogCloseButton disabled={pending} aria-label={previous ? "取消更新" : "取消上传"} title={previous ? "取消更新" : "取消上传"} />
      </header>
      <div className="knowledge-upload-body"><section aria-label="待上传文件" className="knowledge-upload-files"><h3>文件列表 <small>{files.length} 项</small></h3><div className="knowledge-upload-list">{files.map((entry) => <div key={entry.id} className="knowledge-upload-file"><FileText size={19} aria-hidden="true" /><div><strong title={entry.path}>{entry.path}</strong><small>{formatDocumentSize(entry.file.size)}</small></div><button type="button" className="icon-button" disabled={pending} aria-label={`移除 ${entry.path}`} onClick={() => onChange(files.filter((file) => file.id !== entry.id))}><X size={15} aria-hidden="true" /></button></div>)}</div></section>
        <section aria-label="上传解析配置" className="knowledge-upload-config"><h3>解析配置</h3><label className="knowledge-field"><span>文档标签</span><input value={tagInput} maxLength={40} disabled={pending} placeholder="输入标签名称，回车添加" onChange={(event) => setTagInput(event.target.value)} onKeyDown={(event) => { if (event.key === "Enter") { event.preventDefault(); addTag(); } }} onBlur={addTag} /></label><div className="knowledge-document-tags">{tags.map((tag) => <button key={tag} type="button" disabled={pending} onClick={() => setTags(tags.filter((value) => value !== tag))} aria-label={`移除标签 ${tag}`}>{tag}<X size={12} aria-hidden="true" /></button>)}</div>
        <h3>按文件类型选择解析引擎</h3>{settings.isPending ? <p role="status">正在读取解析配置…</p> : settings.isError ? <p role="alert">{knowledgeErrorMessage(settings.error)}</p> : types.map((type) => <div key={type} className="knowledge-field"><span>{parserFileLabels[type] ?? type}</span><Select disabled={pending} value={engines[type] ?? defaultParser(type)} onValueChange={(value) => setEngines((previous) => ({ ...previous, [type]: value as ParserEngineKind }))}><SelectTrigger aria-label={`${type} 解析引擎`}><SelectValue /></SelectTrigger><SelectContent>{type !== "image" && <SelectItem value="markitdown">MarkItDown</SelectItem>}{["image", "pdf"].includes(type) && <SelectItem value="mineru">MinerU</SelectItem>}</SelectContent></Select></div>)}
        <p className="knowledge-help">{previous ? "保留原路径。发布前如有其他修改，请关闭后重新选择文件。" : "标签应用于本次全部文件，解析后的文档按当前知识库分块和模型配置进行向量化。"}</p></section></div>
      <div className="dialog-actions">
        <span role="status">{pending ? `已上传 ${progress} / ${files.length}` : `${files.length} 个文件 · ${formatDocumentSize(files.reduce((total, entry) => total + entry.file.size, 0))}`}</span>
        {!previous && <Button className="settings-action settings-action--primary" disabled={!canConfirm} onClick={() => void confirm("upload")}>
          <Upload size={15} aria-hidden="true" />{action === "upload" ? "上传中…" : "确认全部上传"}
        </Button>}
        <Button className="settings-action settings-action--primary" disabled={!canConfirm} onClick={() => void confirm("process")}>
          {previous ? (pending ? "更新中…" : "确认更新") : (action === "process" ? "上传中…" : "确认上传并处理")}
        </Button>
      </div>
    </Dialog.Content></Dialog.Portal>
  </Dialog.Root>;
}

async function readUploadBase64(file: File): Promise<string> {
  return new Promise((resolve, reject) => {
    const reader = new FileReader();
    reader.onerror = () => reject(new Error("无法读取待上传文件"));
    reader.onload = () => { if (typeof reader.result === "string") resolve(reader.result.slice(reader.result.indexOf(",") + 1)); else reject(new Error("文件读取结果无效")); };
    reader.readAsDataURL(file);
  });
}
