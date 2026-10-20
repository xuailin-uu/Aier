import { useState } from "react";
import { useMutation, useQuery } from "@tanstack/react-query";
import { Dialog } from "radix-ui";
import { toast } from "sonner";
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue, showSaveSuccessToast } from "../../components/ui";
import { commands, type KnowledgeDocument } from "../../lib/ipc/bindings";
import { commandData, knowledgeErrorMessage } from "./ipc";

export function DocumentMoveDialog({ baseId, targets, other, documents, onClose, onComplete }: { baseId: string; targets: KnowledgeDocument[]; other: boolean; documents: KnowledgeDocument[]; onClose: () => void; onComplete: () => void }) {
  const [target, setTarget] = useState(other ? "" : baseId);
  const [folder, setFolder] = useState("");
  const bases = useQuery({ queryKey: ["knowledge", "bases"], queryFn: () => commandData(commands.listKnowledgeBases()), enabled: other });
  const folders = [...new Set(documents.flatMap((doc) => doc.relativePath.split("/").slice(0, -1).map((_, i, parts) => parts.slice(0, i + 1).join("/"))))].sort();
  const mutation = useMutation({ mutationFn: () => other ? commandData(commands.moveKnowledgeDocument({ knowledgeBaseId: baseId, documentId: targets[0]!.id, targetKnowledgeBaseId: target, folder })) : commandData(commands.moveKnowledgeDocuments({ knowledgeBaseId: baseId, documentIds: targets.map((doc) => doc.id), folder })), onSuccess: () => { showSaveSuccessToast("文档已移动"); onComplete(); }, onError: (error) => toast.error("移动失败", { description: knowledgeErrorMessage(error) }) });
  return <Dialog.Root open onOpenChange={(open) => { if (!open && !mutation.isPending) onClose(); }}><Dialog.Portal><Dialog.Overlay className="dialog-overlay" /><Dialog.Content className="dialog-content workspace-dialog knowledge-move-dialog knowledge-operation-dialog">
    <header className="knowledge-operation-heading"><Dialog.Title>{other ? "移动到其他知识库" : "移动到目录"}</Dialog.Title><Dialog.Description>{targets.length === 1 ? targets[0]?.name : `已选 ${targets.length} 份文档`}{other ? " · 将按目标知识库配置重新解析和向量化。" : " · 选择已有目录，或输入新目录。"}</Dialog.Description></header>
    <div className="knowledge-operation-fields">
      {other && <label><span>目标知识库</span><Select value={target} onValueChange={setTarget} disabled={mutation.isPending}><SelectTrigger aria-label="目标知识库"><SelectValue placeholder="选择目标知识库" /></SelectTrigger><SelectContent>{bases.data?.filter((base) => base.id !== baseId).map((base) => <SelectItem key={base.id} value={base.id}>{base.name}</SelectItem>)}</SelectContent></Select></label>}
      {other && bases.isError && <p role="alert" className="knowledge-error">{knowledgeErrorMessage(bases.error)}</p>}
      {other && bases.data?.filter((base) => base.id !== baseId).length === 0 && <p>请先创建其他知识库。</p>}
      {!other && <label><span>已有目录</span><Select value={folders.includes(folder) ? `folder:${folder}` : "root"} onValueChange={(value) => setFolder(value === "root" ? "" : value.slice(7))} disabled={mutation.isPending}><SelectTrigger aria-label="已有目录"><SelectValue /></SelectTrigger><SelectContent><SelectItem value="root">根目录</SelectItem>{folders.map((value) => <SelectItem key={value} value={`folder:${value}`}>根目录 / {value}</SelectItem>)}</SelectContent></Select></label>}
      <label><span>目标目录</span><input aria-label="目标目录路径" placeholder="留空为根目录，例如：资料/产品" maxLength={800} value={folder} disabled={mutation.isPending} onChange={(event) => setFolder(event.target.value)} /></label>
    </div>
    <div className="dialog-actions"><button type="button" className="button button--secondary" disabled={mutation.isPending} onClick={onClose}>取消</button><button type="button" className="button button--primary" disabled={!target || mutation.isPending} onClick={() => mutation.mutate()}>{mutation.isPending ? "移动中…" : "确认移动"}</button></div>
  </Dialog.Content></Dialog.Portal></Dialog.Root>;
}
