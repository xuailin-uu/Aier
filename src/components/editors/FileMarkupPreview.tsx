import { CodeXml, Eye } from "lucide-react";
import { MessageResponse } from "../ai-elements";
import { FileContentPreview } from "./FileContentPreview";

export const supportsMarkup = (name: string) => /\.(html?|md|markdown|mdown|mkd)$/i.test(name);

export function MarkupToggle({ preview, toggle }: { preview: boolean; toggle: () => void }) {
  const label = preview ? "编辑源代码" : "预览";
  const Icon = preview ? CodeXml : Eye;
  return <button type="button" className="icon-button" title={label} aria-label={label} onClick={toggle}>
    <Icon size={16} aria-hidden="true" />
  </button>;
}

export function FileMarkupPreview({ name, content }: { name: string; content: string }) {
  return /\.html?$/i.test(name) ? <FileContentPreview kind="webpage" name={name} text={content} />
    : <div className="editor-markdown-preview ai-project-panel__markdown">
      <MessageResponse dompurifyConfig={{ FORBID_TAGS: ["img"] }}>{content}</MessageResponse>
    </div>;
}
