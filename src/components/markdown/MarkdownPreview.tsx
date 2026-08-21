import { MessageResponse } from "../ai-elements";

type MarkdownPreviewProps = {
  content: string;
};

export function MarkdownPreview({ content }: MarkdownPreviewProps) {
  return <MessageResponse>{content}</MessageResponse>;
}
