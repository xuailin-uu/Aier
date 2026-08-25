import type { ComponentProps } from "react";
import type { Streamdown } from "streamdown";

import { MessageResponse } from "../ai-elements";

type MarkdownPreviewProps = {
  content: string;
  controls?: ComponentProps<typeof Streamdown>["controls"];
  icons?: ComponentProps<typeof Streamdown>["icons"];
  promptStyles?: boolean;
};

export function MarkdownPreview({ content, controls, icons, promptStyles }: MarkdownPreviewProps) {
  return (
    <MessageResponse
      {...(controls === undefined ? {} : { controls })}
      {...(icons === undefined ? {} : { icons })}
      {...(promptStyles === undefined ? {} : { promptStyles })}
    >
      {content}
    </MessageResponse>
  );
}
