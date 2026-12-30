import { useWorkspaceTabDraft } from "../../components/shell/WorkspaceProtection";
import { useFileSelection } from "./use-file-selection";
import { useWorkspaceLease } from "../../lib/workspace-resources";
import { useEffect, useRef, useState, type FormEvent } from "react";
import { ImagePlus, Link, Save, Trash2 } from "lucide-react";

import { ElementButton as Button } from "../../components/ui";
import type { KnowledgeBase, SaveKnowledgeBaseRequest } from "../../lib/ipc/bindings";
import { KnowledgeCover } from "./KnowledgeCover";
import { knowledgeErrorMessage } from "./ipc";
import { readKnowledgeCoverFile, validateKnowledgeDraft } from "./knowledge-model";

type KnowledgeBaseFormProps = {
  base?: KnowledgeBase;
  pending: boolean;
  onSave: (value: SaveKnowledgeBaseRequest) => Promise<void>;
  onDirtyChange?: (dirty: boolean) => void;
  dialog?: boolean;
  onCancel?: () => void;
};

export function KnowledgeBaseForm({ base, pending, onSave, onDirtyChange, dialog, onCancel }: KnowledgeBaseFormProps) {
  const [id] = useState(() => base?.id ?? crypto.randomUUID());
  const [name, setName] = useState(base?.name ?? "");
  const [description, setDescription] = useState(base?.description ?? "");
  const [cover, setCover] = useState<string | null>(null);
  const [coverMode, setCoverMode] = useState<"local" | "remote">(base?.coverKind === "remote" ? "remote" : "local");
  const [error, setError] = useState<string | null>(null);
  const { selectFiles } = useFileSelection();
  const [readingFile, setReadingFile] = useState(false);
  const fileInput = useRef<HTMLInputElement>(null);
  const fileReadVersion = useRef(0);
  const dirty = name !== (base?.name ?? "") || description !== (base?.description ?? "") || cover !== null;

  useWorkspaceLease("/ai/knowledge", readingFile, "pending");
  useWorkspaceTabDraft("/ai/knowledge", dirty, "知识库信息有未保存的修改。", () => {
    if (!readingFile && !pending) onCancel?.();
  });
  useEffect(() => { onDirtyChange?.(dirty); }, [dirty, onDirtyChange]);
  useEffect(() => () => { ++fileReadVersion.current; }, []);

  function changed() { onDirtyChange?.(true); setError(null); }

  async function submit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    if (pending || readingFile) return;
    const value = { knowledgeBaseId: id, name, description, cover };
    const validation = validateKnowledgeDraft(value);
    if (validation) { setError(validation); return; }
    try {
      await onSave(value);
      onDirtyChange?.(false);
    } catch (cause) { setError(knowledgeErrorMessage(cause)); }
  }

  return (
    <form className="knowledge-form" onSubmit={(event) => void submit(event)}>
      <fieldset disabled={pending}>
        <label className="knowledge-field">
          <span>知识库名称 <span className="knowledge-required" aria-hidden="true">*</span></span>
          <input name="name" required autoFocus maxLength={120} value={name} onChange={(event) => { setName(event.target.value); changed(); }} />
        </label>
        <label className="knowledge-field">
          <span>知识库描述</span>
          <textarea name="description" rows={4} maxLength={2000} value={description} onChange={(event) => { setDescription(event.target.value); changed(); }} />
          <small>{[...description].length} / 2000</small>
        </label>
        <div className="knowledge-field">
          <span>封面图片</span>
          <div className="knowledge-cover-editor">
            <KnowledgeCover base={base} source={cover === null ? undefined : cover} />
            <div className="knowledge-cover-controls">
              <div className="knowledge-inline-actions">
                <Button className="settings-action" nativeType="button" disabled={readingFile} onClick={() => { setCoverMode("local"); selectFiles(fileInput.current); }}>
                  <ImagePlus size={15} aria-hidden="true" />{readingFile ? "读取中…" : "选择本地图片"}
                </Button>
                <Button className="settings-action" nativeType="button" onClick={() => setCoverMode("remote")}>
                  <Link size={15} aria-hidden="true" />网络链接
                </Button>
                <Button className="settings-action settings-action--delete" nativeType="button" disabled={readingFile || (cover === "" || (!cover && (!base || base.coverKind === "none")))} onClick={() => { setCover(""); changed(); }}>
                  <Trash2 size={15} aria-hidden="true" />移除
                </Button>
              </div>
              <input ref={fileInput} type="file" accept="image/png,image/jpeg,image/webp" hidden onChange={async (event) => {
                const file = event.target.files?.[0];
                event.target.value = "";
                if (!file) return;
                const version = ++fileReadVersion.current;
                setReadingFile(true);
                try {
                  const value = await readKnowledgeCoverFile(file);
                  if (version === fileReadVersion.current) { setCover(value); changed(); }
                } catch (cause) { if (version === fileReadVersion.current) setError(knowledgeErrorMessage(cause)); }
                finally { if (version === fileReadVersion.current) setReadingFile(false); }
              }} />
              {coverMode === "remote" && <input aria-label="HTTPS 封面图片链接" type="url" maxLength={2048} placeholder="https://example.com/cover.png" value={cover !== null && !cover.startsWith("data:") ? cover : cover === null ? base?.coverUrl ?? "" : ""} onChange={(event) => { ++fileReadVersion.current; setReadingFile(false); setCover(event.target.value); changed(); }} />}
              <small>本地 PNG/JPEG/WebP；网络图片使用 HTTPS 链接。</small>
            </div>
          </div>
        </div>
      </fieldset>
      {error && <p className="knowledge-error" role="alert">{error}</p>}
      <div className={dialog ? "dialog-actions" : "knowledge-inline-actions"}>
        {dialog && <button type="button" className="button button--secondary" disabled={pending} onClick={onCancel}>取消</button>}
        {dialog ? (
          <button className="button button--primary" type="submit" disabled={pending || readingFile}>{pending ? "保存中…" : "创建"}</button>
        ) : (
          <Button className="settings-action settings-action--primary" nativeType="submit" disabled={pending || readingFile || !dirty}>
            <Save size={15} aria-hidden="true" />{pending ? "保存中…" : "保存"}
          </Button>
        )}
      </div>
    </form>
  );
}
