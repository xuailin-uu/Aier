import {
  type ReactNode,
  type RefObject,
  useEffect,
  useRef,
  useState,
} from "react";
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
import type { WangMarkdownEditorHandle } from "./WangMarkdownEditor";

type MarkdownContextMenuProps = {
  children: ReactNode;
  editorRef: RefObject<WangMarkdownEditorHandle | null>;
};

export function MarkdownContextMenu({ children, editorRef }: MarkdownContextMenuProps) {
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
    const editor = editorRef.current;
    if (command === "undo") editor?.undo();
    else if (command === "redo") editor?.redo();
    else if (command === "delete") editor?.deleteSelection();
    else if (command === "selectAll") editor?.selectAll();
    else {
      editor?.focus();
      document.execCommand(command);
    }
  };

  const paste = async () => {
    try {
      const text = await navigator.clipboard.readText();
      editorRef.current?.insertText(text);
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
