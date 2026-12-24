import { AlertTriangle, CheckCircle2, Circle, LoaderCircle, X } from "lucide-react";
import { MoreTabs, useTabOverflow } from "../ui/TabOverflow";
import { fileDrag } from "../../lib/chat-drag";

export type EditorStatus = "loading" | "saved" | "dirty" | "saving" | "error";

export function EditorTabs({ tabs, active, select, close }: {
  tabs: { key: string; path: string; name: string; status: EditorStatus; loadAttachment?: () => Promise<File> }[];
  active: string | null;
  select: (key: string) => void;
  close: (key: string) => void;
}) {
  const { strip, visible, hidden } = useTabOverflow(tabs, active, tab => tab.key);
  return (
    <div ref={strip} className="tab-strip text-editor__tabs">
      <div role="tablist" className="tab-strip__list" aria-label="已打开的文本文件">
      {visible.map((tab) => (
        <div
          className={`text-editor-tab${tab.key === active ? " is-active" : ""}`}
          key={tab.key}
          title={tab.path}
        >
          <button
            {...(tab.loadAttachment ? fileDrag(tab.name, tab.loadAttachment) : {})}
            className="text-editor-tab__select"
            type="button"
            role="tab"
            aria-selected={tab.key === active}
            onClick={() => select(tab.key)}
          >
            <EditorStatusIcon status={tab.status} />
            <span>{tab.name}</span>
          </button>
          <button
            className="text-editor-tab__close"
            type="button"
            aria-label={`关闭 ${tab.name}`}
            onClick={() => close(tab.key)}
          >
            <X size={13} />
          </button>
        </div>
      ))}
      </div>
      <MoreTabs tabs={hidden} getKey={tab => tab.key} label="更多文本文件标签"
        render={tab => <><EditorStatusIcon status={tab.status} /><span title={tab.path}>{tab.name}</span></>}
        onSelect={tab => select(tab.key)} />
    </div>
  );
}

function EditorStatusIcon({ status }: { status: EditorStatus }) {
  const label = statusLabel(status);
  const className = `text-editor-tab__status is-${status}`;
  if (status === "loading" || status === "saving") {
    return <LoaderCircle className={`${className} is-spinning`} aria-label={label} />;
  }
  if (status === "saved") return <CheckCircle2 className={className} aria-label={label} />;
  if (status === "dirty") return <Circle className={className} aria-label={label} />;
  return <AlertTriangle className={className} aria-label={label} />;
}

export function statusLabel(status: EditorStatus): string {
  switch (status) {
    case "loading":
      return "正在读取";
    case "saved":
      return "已保存";
    case "dirty":
      return "有未保存更改";
    case "saving":
      return "正在保存";
    case "error":
      return "操作失败";
  }
}
