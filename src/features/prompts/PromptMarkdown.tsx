import { MarkdownPreview } from "../../components/markdown";

type PromptMarkdownPreviewProps = {
  id: string;
  value: string;
};

export function PromptMarkdownPreview({ id, value }: PromptMarkdownPreviewProps) {
  return (
    <div className="prompt-md-preview" id={id}>
      <MarkdownPreview content={value} promptStyles />
    </div>
  );
}
