import { CollectionVariableInput } from "./CollectionVariableEditor";
import { useEffect, useRef, useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { Popover, PopoverAnchor, PopoverContent } from "../../components/ui";
import { commands } from "../../lib/ipc/bindings";
import { collectionData, collectionSensitiveKey } from "./api";

export function safeCollectionSuggestion(value: string) {
  if (value.length > 8192 || /[\u0000-\u0020\u007f]/.test(value)) return false;
  try { const url = new URL(value); return ["http:", "https:"].includes(url.protocol) && !url.username && !url.password && ![...url.searchParams.keys()].some(collectionSensitiveKey); }
  catch { return false; }
}
export function CollectionUrlInput({ value, collectionId, enabled, onChange }: { value: string; collectionId: string; enabled: boolean; onChange: (value: string) => void }) {
  const [focused, setFocused] = useState(false);
  const [prefix, setPrefix] = useState(value);
  const [clipboard, setClipboard] = useState("");
  const content = useRef<HTMLDivElement>(null);
  useEffect(() => { if (!enabled || !focused) return; const timer = setTimeout(() => setPrefix(value), 150); return () => clearTimeout(timer); }, [enabled, focused, value]);
  useEffect(() => {
    setClipboard("");
    if (!enabled || !focused) return;
    let disposed = false;
    void navigator.clipboard?.readText().then(text => { if (!disposed && safeCollectionSuggestion(text)) setClipboard(text); }).catch(() => undefined);
    return () => { disposed = true; };
  }, [enabled, focused, collectionId]);
  const history = useQuery({ queryKey: ["api-collections", "url-hints", collectionId, prefix], queryFn: () => collectionData(commands.listApiCollectionUrlSuggestions(collectionId, prefix)), enabled: enabled && focused, retry: false, gcTime: 0 });
  const urls = enabled && focused && !value.includes("[") ? [...new Set([...(clipboard.startsWith(prefix) && clipboard ? [clipboard] : []), ...(history.data ?? []).map(item => item.url)])].filter(url => url !== value && safeCollectionSuggestion(url)).slice(0, 12) : [];
  return <Popover open={urls.length > 0} onOpenChange={open => { if (!open) setFocused(false); }}><PopoverAnchor asChild><label className="field-label collection-url-label" onFocus={() => { setPrefix(value); setFocused(true); }} onBlur={event => { if (!content.current?.contains(event.relatedTarget)) setFocused(false); }}><span className="sr-only">URL</span><CollectionVariableInput value={value} maxLength={8192} autoComplete="off" placeholder="https://" aria-label="URL" onFocus={() => { setPrefix(value); setFocused(true); }} onBlur={event => { if (!content.current?.contains(event.relatedTarget)) setFocused(false); }} onKeyDown={event => { if (!event.defaultPrevented && event.key === "ArrowDown" && urls.length) { event.preventDefault(); content.current?.querySelector<HTMLButtonElement>("button")?.focus(); } }} onValueChange={onChange} /></label></PopoverAnchor><PopoverContent className="collection-url-suggestions" align="start" onOpenAutoFocus={event => event.preventDefault()} onCloseAutoFocus={event => event.preventDefault()} aria-label="URL 输入提示"><div ref={content}>{urls.map(url => <button type="button" key={url} title={url} onClick={() => { onChange(url); setFocused(false); }}>{url}</button>)}</div></PopoverContent></Popover>;
}
