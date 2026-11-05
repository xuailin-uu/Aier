import type { FilePreview } from "../../lib/ipc/bindings";
import { sandboxedHtmlDocument } from "../../lib/html-preview";
import "./file-content-preview.css";
import { useEffect, useRef, useState } from "react";
import { FileQuestion } from "lucide-react";

export type FileContentPreviewKind = Extract<FilePreview["kind"], "webpage" | "image" | "pdf" | "audio" | "video">;
// Reuse the file manager's media and sandboxed HTML renderers for stored documents.
export function FileContentPreview({ kind, name, text = "", dataUrl = "", className = "" }: { kind: FileContentPreviewKind; name: string; text?: string; dataUrl?: string; className?: string }) {
  const [failedSource, setFailedSource] = useState<string | null>(null);
  const media = useRef<HTMLMediaElement | null>(null);
  useEffect(() => {
    const element = media.current;
    if (element) element.src = dataUrl;
    return () => { if (element) { element.pause(); element.removeAttribute("src"); element.load(); } };
  }, [kind, dataUrl]);
  if (kind !== "webpage" && failedSource === dataUrl) return <div className="file-content-preview__error" role="status"><FileQuestion size={28} aria-hidden="true" /><span>当前文件无法预览，可使用工具栏查看或导出原文件。</span></div>;
  const classes = `file-content-preview file-content-preview--${kind} ${className}`;
  switch (kind) {
    case "webpage": return <iframe className={classes} srcDoc={sandboxedHtmlDocument(text)} sandbox="" referrerPolicy="no-referrer" title={`${name} 网页预览`} />;
    case "image": return <img className={classes} src={dataUrl} alt={name} onError={() => setFailedSource(dataUrl)} />;
    case "pdf": return <iframe className={classes} src={dataUrl} title={`${name} PDF 预览`} />;
    case "audio": return <audio ref={element => { media.current = element; }} className={classes} controls preload="metadata" onError={() => setFailedSource(dataUrl)} />;
    case "video": return <video ref={element => { media.current = element; }} className={classes} controls preload="metadata" onError={() => setFailedSource(dataUrl)} />;
  }
}
