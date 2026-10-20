import { useState } from "react";
import { ChevronLeft, SlidersHorizontal } from "lucide-react";
import { ElementButton as Button } from "../../components/ui";
import type { KnowledgeBase } from "../../lib/ipc/bindings";
import { KnowledgeDocuments } from "./KnowledgeDocuments";

export function KnowledgeDocumentsPage({ base, onBack, onConfigure }: { base: KnowledgeBase; onBack: () => void; onConfigure: () => void }) {
  const [uploading, setUploading] = useState(false);
  return <section className="knowledge-document-page" aria-label={`${base.name}的文档管理`}>
    <header className="knowledge-document-page-header">
      <button type="button" className="knowledge-icon-button knowledge-return" title="返回知识库" aria-label="返回知识库" disabled={uploading} onClick={onBack}><ChevronLeft size={18} aria-hidden="true" /></button>
      <div><h2>{base.name}</h2><span>文档管理</span></div>
      <Button className="settings-action settings-action--edit" disabled={uploading} onClick={onConfigure}><SlidersHorizontal size={15} aria-hidden="true" />知识库配置</Button>
    </header>
    <KnowledgeDocuments id={base.id} onPendingChange={setUploading} />
  </section>;
}
