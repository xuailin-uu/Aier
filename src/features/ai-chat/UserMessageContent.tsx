import { type ReactNode, useId, useLayoutEffect, useRef, useState } from "react";

import { MessageResponse } from "../../components/ai-elements";

export function UserMessageContent({ content, prefix }: { content: string; prefix?: ReactNode }) {
  const contentId = useId();
  const viewport = useRef<HTMLDivElement>(null);
  const body = useRef<HTMLDivElement>(null);
  const [expanded, setExpanded] = useState(false);
  const [hasOverflow, setHasOverflow] = useState(false);

  useLayoutEffect(() => {
    const container = viewport.current;
    const markdown = body.current;
    if (expanded || !container || !markdown) return;
    const measure = () => setHasOverflow(markdown.offsetHeight > container.clientHeight);
    measure();
    const observer = new ResizeObserver(measure);
    observer.observe(container);
    observer.observe(markdown);
    return () => observer.disconnect();
  }, [expanded]);

  return (
    <div className="ai-chat-user-message">
      <div className="ai-chat-user-message__viewport" data-expanded={expanded}
        id={contentId} ref={viewport}
        onFocusCapture={event => {
          // Keep a link or code control that receives keyboard focus visible.
          if (!expanded && event.target.getBoundingClientRect().bottom > event.currentTarget.getBoundingClientRect().bottom) {
            setExpanded(true);
          }
        }}>
        <div className="ai-chat-user-message__body" ref={body}>
          {prefix}
          {content && <MessageResponse>{content}</MessageResponse>}
        </div>
      </div>
      {(hasOverflow || expanded) && (
        <button type="button" className="ai-chat-user-message__toggle"
          aria-controls={contentId} aria-expanded={expanded} onClick={() => setExpanded(value => !value)}>
          {expanded ? "收起" : "展开更多"}
        </button>
      )}
    </div>
  );
}
