import { CodeXml, Eye, Save } from "lucide-react";
import { useState, useSyncExternalStore, type ReactNode } from "react";
import { toast } from "sonner";
import { FileMarkupPreview } from "../../components/editors/FileMarkupPreview";
import { TextCodeEditor } from "../../components/editors";
import { severeToastClassName, showSaveSuccessToast } from "../../components/ui";
import { commands, type AiFileSource } from "../../lib/ipc/bindings";
import { commandData, errorMessage } from "../local-terminal/ipc";
import type { FileDraftPort } from "./use-file-draft";

export function useFileSource(name: string, source: AiFileSource, slot: FileDraftPort,
  data: { content: string; revision: string | null } | undefined,
  saved: (content: string, revision: string) => void, directory?: string) {
  const html = /\.html?$/i.test(name);
  const markdown = /\.(md|markdown|mdown|mkd)$/i.test(name);
  const draft = useSyncExternalStore(slot.subscribe, slot.get, slot.get);
  const [preview, setPreview] = useState(() => draft?.preview ?? (html || markdown));
  const content = draft?.content ?? data?.content ?? "";
  const { update } = slot;
  const change = (value: string) => {
    const base = draft ?? (data?.revision ? {
      name, source, directory, original: data.content, revision: data.revision, preview, content,
    } : null);
    if (base && !base.saving) update(value === base.original ? null : { ...base, content: value });
  };
  const save = () => {
    const draft = slot.get();
    if (!draft || draft.saving) return;
    const task = commandData(commands.saveAiFileSource({
      source: draft.source, expectedRevision: draft.revision, content: draft.content,
    })).then(revision => {
      saved(draft.content, revision);
      update(null);
      showSaveSuccessToast("已保存 " + name);
    }).catch(error => {
      update(draft);
      toast.error("文件保存失败", { description: errorMessage(error), className: severeToastClassName });
    });
    update({ ...draft, saving: task });
  };
  const editable = !!(draft || data?.revision) && name.toLowerCase() !== ".toolbox-project";
  const sourceLabel = editable ? "编辑源代码" : "查看源代码";
  const actions = <>
    {draft && <small>{draft.saving ? "保存中" : "未保存"}</small>}
    {(html || markdown) && <button className="icon-button" type="button"
      title={preview ? sourceLabel : "预览"} aria-label={preview ? sourceLabel : "预览"}
      onClick={() => {
        if (draft) update({ ...draft, preview: !preview });
        setPreview(!preview);
      }}>{preview ? <CodeXml size={16} /> : <Eye size={16} />}</button>}
    {editable && <button className="icon-button" type="button" title="保存（Ctrl+S）" aria-label="保存"
      disabled={!draft || !!draft.saving} onClick={save}><Save size={15} /></button>}
  </>;
  let body: ReactNode;
  if (preview && (html || markdown)) body = <FileMarkupPreview name={name} content={content} />;
  else body = <TextCodeEditor initialValue={content} ariaLabel={name} fileName={name} appearance="document"
    readOnly={!editable} preserveLineEndings acceptChange={() => !slot.get()?.saving}
    onChange={change} onSave={save} />;
  return { actions, body, dirty: !!draft };
}
