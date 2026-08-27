import { MessageResponse } from "../ai-elements";

type MarkdownPreviewProps = {
  content: string;
  promptStyles?: boolean;
};

export function MarkdownPreview({ content, promptStyles }: MarkdownPreviewProps) {
  return (
    <MessageResponse
      {...(promptStyles === undefined ? {} : { promptStyles })}
    >
      {content}
    </MessageResponse>
  );
}
