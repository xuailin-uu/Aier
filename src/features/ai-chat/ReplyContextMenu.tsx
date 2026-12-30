import { beginChatDrag, endChatDrag } from "../../lib/chat-drag";
import { decodedFile, imageFile, scopedFile } from "./chat-drop-files";
import { Copy, Download, ExternalLink, FolderOpen, MessageSquareText, PanelRightOpen, TextCursorInput } from "lucide-react";
import { useCallback, useMemo, useRef, useState, type ReactElement } from "react";
import { toast } from "sonner";

import { ContextMenu, ContextMenuContent, ContextMenuItem, ContextMenuTrigger } from "../../components/ui";
import { ReplyFileContext } from "../../components/ai-elements";
import { useChatPreferences } from "../../stores/chat-preferences";
import { commands, type AiChatMessage, type ReplyFileTarget } from "../../lib/ipc/bindings";
import { latestAgentFileChange } from "./agent-execution-model";
import { commandData } from "../local-terminal/ipc";
import { maxReplySelectionBytes, replyLinkUrl, selectedReplyText } from "./message-context-actions";

type Target = ({ kind: "file"; path: string } | { kind: "link"; url: string } | { kind: "selection"; text: string }) & { boundary: Element | null };

export type ReplyContextActions = {
  fileConversationId?: string | null | undefined;
  onAppendToComposer: (text: string) => void;
  onPreviewFile: (conversationId: string, path: string) => void;
  onOpenSideBrowser: (url: string) => void;
  onAskSideChat: (text: string) => void;
};

type OutputReceipt = { messageId: string; callId: string };

function isOutput(path: string) {
  return path.startsWith("/outputs/");
}

// Merge the inline-code and Markdown paths mounted in one render. Results
// are never shared between conversations or retained after a message unmounts.
export function replyFileChecker(conversationId: string, output?: OutputReceipt | null) {
  // The completed reply is immutable. Keep only names here. Saving and dragging
  // independently re-check the message and call against the host journal.
  let retained: Promise<Set<string>> | undefined;
  let pending = new Map<string, Array<(available: boolean) => void>>();
  return (path: string) => {
    if (isOutput(path)) {
      if (!output) return Promise.resolve(false);
      retained ??= commandData(commands.readAiAgentArtifacts(conversationId, output.messageId, output.callId))
        .then(snapshot => new Set([...snapshot.files, ...snapshot.images].filter(isOutput)));
      return retained.then(paths => paths.has(path), () => {
        retained = undefined;
        return false;
      });
    }
    return new Promise<boolean>(resolve => {
      if (!pending.size) queueMicrotask(async () => {
        const batch = pending;
        pending = new Map();
        const found = await commandData(commands.availableAiReplyFiles(conversationId, [...batch.keys()]))
          .then(paths => new Set(paths), () => new Set<string>());
        for (const [name, callbacks] of batch) for (const done of callbacks) done(found.has(name));
      });
      const callbacks = pending.get(path) ?? [];
      callbacks.push(resolve);
      pending.set(path, callbacks);
    });
  };
}

export function ReplyContextMenu({
  children, enabled = true, reply, fileConversationId, onPreviewFile, onAppendToComposer, onOpenSideBrowser, onAskSideChat,
}: ReplyContextActions & { children: ReactElement; enabled?: boolean; reply?: AiChatMessage }) {
  const messageId = enabled && reply?.role === "assistant" && reply.status === "completed"
    && reply.conversationId === fileConversationId ? reply.id : null;
  const callId = messageId && reply ? latestAgentFileChange(reply.toolCalls)?.callId : null;
  const output = useMemo(() => messageId && callId ? { messageId, callId } : null, [messageId, callId]);
  const [target, setTarget] = useState<Target | null>(null);
  const actionSelected = useRef(false);
  const run = useCallback((action: () => unknown) => {
    actionSelected.current = true;
    void Promise.resolve().then(action).catch((error: unknown) => {
      toast.error(error instanceof Error ? error.message : "操作失败，请重试");
    });
  }, []);
  const openFile = useCallback((path: string, mode: ReplyFileTarget = useChatPreferences.getState().fileTarget) => {
    if (!fileConversationId) return;
    if (isOutput(path)) {
      if (output) run(() => commandData(commands.saveAiChatArtifact(fileConversationId, output.messageId, output.callId, path)));
      return;
    }
    run(() => mode === "preview"
      ? onPreviewFile(fileConversationId, path)
      : commandData(commands.openAiMessageFile(fileConversationId, path, mode)));
  }, [fileConversationId, onPreviewFile, output, run]);
  const check = useMemo(() => enabled && fileConversationId ? replyFileChecker(fileConversationId, output) : null,
    [enabled, fileConversationId, output]);
  const fileContext = useMemo(() => check ? { check, openFile } : null, [check, openFile]);
  return (
    <ReplyFileContext.Provider value={fileContext}>
      <ContextMenu onOpenChange={(open) => {
        if (open) actionSelected.current = false;
        else setTarget(null);
      }}>
        <ContextMenuTrigger asChild disabled={!enabled} onDragEnd={endChatDrag} onDragStart={event => {
          if (!enabled) return;
          const root = event.currentTarget;
          const selection = window.getSelection();
          if (selection && selectedReplyText(root, selection, event.clientX, event.clientY)) {
            const text = selection.toString();
            beginChatDrag(event, text.slice(0, 100), { text });
            return;
          }
          if (!(event.target instanceof Element)) return;
          const path = event.target.closest<HTMLElement>("button[data-reply-path]")?.dataset.replyPath;
          if (path && fileConversationId) {
            const name = path.split(/[\\/]/u).at(-1) || path;
            if (isOutput(path)) {
              if (output) beginChatDrag(event, name, {
                load: async () => decodedFile(name, await commandData(commands.readAiAgentArtifactBytes(
                  fileConversationId, output.messageId, output.callId, path,
                ))),
              });
              return;
            }
            beginChatDrag(event, name, { load: () => scopedFile(name, { kind: "reply", conversationId: fileConversationId, path }) });
            return;
          }
          const image = event.target.closest<HTMLImageElement>("img.ai-markdown-image, .ai-markdown-linked-image img");
          if (image) {
            const url = image.currentSrc || image.src;
            const name = image.alt || "图片";
            beginChatDrag(event, name, { load: () => imageFile(url, name) });
          }
        }} onClickCapture={event => {
          if (!enabled || event.button !== 0 || !(event.target instanceof Element)) return;
          const link = event.target.closest("a[href]");
          if (!link || link.hasAttribute("download") || !event.currentTarget.contains(link)) return;
          const href = link.getAttribute("href") ?? "";
          if (href.startsWith("#")) return;
          event.preventDefault();
          const url = replyLinkUrl(href);
          if (!url) return toast.error("无法预览此网页链接");
          run(() => useChatPreferences.getState().linkTarget === "browser"
            ? commandData(commands.openAiMessageLink(url))
            : onOpenSideBrowser(url));
        }} onContextMenu={(event) => {
          if (!enabled) return;
          const root = event.currentTarget;
          const boundary = root.closest("[data-reply-menu-boundary]");
          const file = event.target instanceof Element ? event.target.closest<HTMLElement>("button[data-reply-path]") : null;
          if (fileConversationId && file?.dataset.replyPath && root.contains(file)) {
            setTarget({ kind: "file", path: file.dataset.replyPath, boundary });
            return;
          }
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
            {target.kind === "file" && isOutput(target.path) ? (
              <ContextMenuItem onSelect={() => openFile(target.path)}>
                <Download size={14} aria-hidden="true" />下载文件
              </ContextMenuItem>
            ) : target.kind === "file" ? (
              <>
                <ContextMenuItem onSelect={() => openFile(target.path, "preview")}>
                  <PanelRightOpen size={14} aria-hidden="true" />在右侧预览
                </ContextMenuItem>
                <ContextMenuItem onSelect={() => openFile(target.path, "defaultApp")}>
                  <ExternalLink size={14} aria-hidden="true" />在默认应用中打开
                </ContextMenuItem>
                <ContextMenuItem onSelect={() => openFile(target.path, "fileExplorer")}>
                  <FolderOpen size={14} aria-hidden="true" />在资源管理器中打开
                </ContextMenuItem>
                <ContextMenuItem onSelect={() => run(() => navigator.clipboard.writeText(target.path))}>
                  <Copy size={14} aria-hidden="true" />复制文件路径
                </ContextMenuItem>
              </>
            ) : target.kind === "link" ? (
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
