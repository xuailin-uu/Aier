import { type ReactNode, useEffect, useRef, useState } from "react";
import {
  ClipboardPaste,
  Copy,
  Redo2,
  Scissors,
  TextSelect,
  Trash2,
  Undo2,
} from "lucide-react";
import { toast } from "sonner";

import {
  ContextMenu,
  ContextMenuContent,
  ContextMenuItem,
  ContextMenuSeparator,
  ContextMenuTrigger,
} from "../../components/ui";

export function MarkdownContextMenu({ children }: { children: ReactNode }) {
  const rootRef = useRef<HTMLDivElement>(null);
  const [hasSelection, setHasSelection] = useState(false);

  useEffect(() => {
    const updateSelection = () => {
      const selection = window.getSelection();
      const anchor = selection?.anchorNode;
      setHasSelection(Boolean(
        selection
        && !selection.isCollapsed
        && anchor
        && rootRef.current?.contains(anchor),
      ));
    };
    document.addEventListener("selectionchange", updateSelection);
    return () => document.removeEventListener("selectionchange", updateSelection);
  }, []);

  const run = (command: "copy" | "cut" | "delete" | "undo" | "redo" | "selectAll") => {
    const editor = rootRef.current?.querySelector<HTMLElement>(".ProseMirror");
    editor?.focus();
    if (command === "selectAll" && editor) {
      const selection = window.getSelection();
      const range = document.createRange();
      range.selectNodeContents(editor);
      selection?.removeAllRanges();
      selection?.addRange(range);
      return;
    }
    document.execCommand(command);
  };

  const paste = async () => {
    const editor = rootRef.current?.querySelector<HTMLElement>(".ProseMirror");
    try {
      const text = await navigator.clipboard.readText();
      editor?.focus();
      document.execCommand("insertText", false, text);
    } catch {
      toast.error("无法读取系统剪贴板");
    }
  };

  return (
    <ContextMenu>
      <ContextMenuTrigger asChild>
        <div className="quick-draft-markdown" ref={rootRef}>{children}</div>
      </ContextMenuTrigger>
      <ContextMenuContent>
        <ContextMenuItem onSelect={() => run("undo")}><Undo2 size={14} /> 撤销</ContextMenuItem>
        <ContextMenuItem onSelect={() => run("redo")}><Redo2 size={14} /> 重做</ContextMenuItem>
        <ContextMenuSeparator />
        <ContextMenuItem disabled={!hasSelection} onSelect={() => run("copy")}>
          <Copy size={14} /> 复制
        </ContextMenuItem>
        <ContextMenuItem disabled={!hasSelection} onSelect={() => run("cut")}>
          <Scissors size={14} /> 剪切
        </ContextMenuItem>
        <ContextMenuItem variant="destructive" disabled={!hasSelection} onSelect={() => run("delete")}>
          <Trash2 size={14} /> 删除所选文本
        </ContextMenuItem>
        <ContextMenuItem onSelect={() => void paste()}>
          <ClipboardPaste size={14} /> 粘贴
        </ContextMenuItem>
        <ContextMenuSeparator />
        <ContextMenuItem onSelect={() => run("selectAll")}>
          <TextSelect size={14} /> 全选
        </ContextMenuItem>
      </ContextMenuContent>
    </ContextMenu>
  );
}
