import { Copy, ExternalLink, MessageSquareText, PanelRightOpen, TextCursorInput } from "lucide-react";
import { useCallback, useRef, useState, type ReactElement } from "react";
import { toast } from "sonner";

import { ContextMenu, ContextMenuContent, ContextMenuItem, ContextMenuTrigger } from "../../components/ui";
import { ReplyFileContext } from "../../components/ai-elements";
import { useChatPreferences } from "../../stores/chat-preferences";
import { commands } from "../../lib/ipc/bindings";
import { maxReplySelectionBytes, replyLinkUrl, selectedReplyText } from "./message-context-actions";

type Target = ({ kind: "link"; url: string } | { kind: "selection"; text: string }) & { boundary: Element | null };

export type ReplyContextActions = {
  fileConversationId?: string | null | undefined;
  onAppendToComposer: (text: string) => void;
  onOpenSideBrowser: (url: string) => void;
  onAskSideChat: (text: string) => void;
};

export function ReplyContextMenu({
  children, enabled = true, fileConversationId, onAppendToComposer, onOpenSideBrowser, onAskSideChat,
}: ReplyContextActions & { children: ReactElement; enabled?: boolean }) {
  const [target, setTarget] = useState<Target | null>(null);
  const actionSelected = useRef(false);
  const openFile = useCallback((path: string) => {
    if (!fileConversationId) return;
    const target = useChatPreferences.getState().fileTarget;
    void commands.openAiMessageFile(fileConversationId, path, target).then(result => {
      if (result.status === "error") toast.error(result.error.message);
    }).catch(() => toast.error("无法打开回复中的文件"));
  }, [fileConversationId]);
  const run = (action: () => void | Promise<void>) => {
    actionSelected.current = true;
    void Promise.resolve().then(action).catch((error: unknown) => {
      toast.error(error instanceof Error ? error.message : "操作失败，请重试");
    });
  };
  return (
    <ReplyFileContext.Provider value={enabled && fileConversationId ? openFile : null}>
      <ContextMenu onOpenChange={(open) => {
        if (open) actionSelected.current = false;
        else setTarget(null);
      }}>
        <ContextMenuTrigger asChild disabled={!enabled} onContextMenu={(event) => {
          if (!enabled) return;
          const root = event.currentTarget;
          const boundary = root.closest("[data-reply-menu-boundary]");
          const text = selectedReplyText(root, window.getSelection(), event.clientX, event.clientY);
          if (text) {
            if (new TextEncoder().encode(text).length > maxReplySelectionBytes) {
              event.preventDefault();
              setTarget(null);
              toast.warning("选中文字超过 64 KiB，请缩小选区。");
              return;
            }
            setTarget({ kind: "selection", text, boundary });
            return;
          }
          const link = event.target instanceof Element ? event.target.closest("a[href]") : null;
          const url = link && root.contains(link) ? replyLinkUrl(link.getAttribute("href") ?? "") : null;
          if (url) setTarget({ kind: "link", url, boundary });
          else {
            setTarget(null);
            event.preventDefault();
          }
        }}>
          {children}
        </ContextMenuTrigger>
        {target && (
          <ContextMenuContent
            data-ai-reply-context-menu=""
            collisionBoundary={target.boundary ?? []}
            collisionPadding={8}
            onCloseAutoFocus={(event) => {
              if (actionSelected.current) event.preventDefault();
            }}
          >
            {target.kind === "link" ? (
              <>
                <ContextMenuItem onSelect={() => run(async () => {
                  const result = await commands.openAiMessageLink(target.url);
                  if (result.status === "error") throw new Error(result.error.message);
                })}>
                  <ExternalLink size={14} aria-hidden="true" />在浏览器打开
                </ContextMenuItem>
                <ContextMenuItem onSelect={() => run(() => onOpenSideBrowser(target.url))}>
                  <PanelRightOpen size={14} aria-hidden="true" />在侧边浏览器打开
                </ContextMenuItem>
              </>
            ) : (
              <>
                <ContextMenuItem onSelect={() => run(() => onAppendToComposer(target.text))}>
                  <TextCursorInput size={14} aria-hidden="true" />添加到对话框
                </ContextMenuItem>
                <ContextMenuItem onSelect={() => run(() => navigator.clipboard.writeText(target.text))}>
                  <Copy size={14} aria-hidden="true" />复制
                </ContextMenuItem>
                <ContextMenuItem onSelect={() => run(() => onAskSideChat(target.text))}>
                  <MessageSquareText size={14} aria-hidden="true" />在侧边聊天框中提问
                </ContextMenuItem>
              </>
            )}
          </ContextMenuContent>
        )}
      </ContextMenu>
    </ReplyFileContext.Provider>
  );
}
