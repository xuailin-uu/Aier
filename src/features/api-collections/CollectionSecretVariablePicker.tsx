import { useContext, useEffect, useRef, useState, type RefObject } from "react";
import { Command } from "cmdk";
import { useVirtualizer } from "@tanstack/react-virtual";
import { Braces } from "lucide-react";
import { Popover, PopoverAnchor, PopoverContent } from "../../components/ui";
import { CollectionVariablesContext } from "./CollectionVariableEditor";

// Only suggestion IDs and cursor offsets enter React state; the credential stays in the native field.
export function CollectionSecretVariablePicker({ input, onDirty, disabled = false }: { disabled?: boolean; input: RefObject<HTMLInputElement | null>; onDirty: () => void }) {
  const items = useContext(CollectionVariablesContext);
  const [open, setOpen] = useState(false);
  const [names, setNames] = useState<string[] | null>(null);
  const [selected, setSelected] = useState("");
  const range = useRef<{ from: number; to: number } | null>(null);
  const list = useRef<HTMLDivElement>(null);
  const visible = names === null ? items : items.filter(item => names.includes(item.name));
  const virtual = useVirtualizer({ count: visible.length, getScrollElement: () => list.current, estimateSize: () => 32, overscan: 5 });
  const detail = visible.find(item => item.name === selected) ?? visible[0];
  const insert = (name: string) => {
    const field = input.current; if (!field) return;
    const from = range.current?.from ?? field.selectionStart ?? field.value.length;
    let to = range.current?.to ?? field.selectionEnd ?? from;
    if (field.value[to] === "]") to += 1;
    const text = `[${name}]`;
    if (field.value.length - (to-from) + text.length > 8192) return;
    field.setRangeText(text, from, to, "end"); field.dispatchEvent(new Event("input", { bubbles: true })); onDirty(); setOpen(false); field.focus();
  };
  // Keep listeners owned by React through the surrounding dialog's event handler.
  return <Popover open={open} onOpenChange={setOpen}><PopoverAnchor asChild><span className="collection-secret-variable-anchor"><button type="button" className="icon-button" aria-label="插入变量" title="插入变量" disabled={disabled || !items.length} onClick={() => { range.current = null; setNames(null); setSelected(items[0]?.name ?? ""); setOpen(value => !value); }}><Braces size={15} /></button></span></PopoverAnchor><PopoverContent className="collection-secret-variable-menu" side="right" align="start" onOpenAutoFocus={event => event.preventDefault()} onCloseAutoFocus={event => { event.preventDefault(); input.current?.focus(); }}>
    <Command shouldFilter={false} value={selected} onValueChange={setSelected}><Command.List ref={list} className="collection-secret-variable-list" aria-label="变量联想"><div style={{ position: "relative", height: virtual.getTotalSize() }}>{virtual.getVirtualItems().map(row => { const item = visible[row.index]; return item && <Command.Item key={item.name} value={item.name} style={{ position: "absolute", top: row.start, height: row.size, width: "100%" }} onMouseEnter={() => setSelected(item.name)} onSelect={() => insert(item.name)}>[{item.name}]</Command.Item>; })}</div></Command.List></Command>{detail && <div className="collection-variable-details"><strong>[{detail.name}]</strong><code>{detail.secret ? "••••（受保护值）" : detail.example || "（空值）"}</code><p>{detail.description}</p></div>}
  </PopoverContent><SecretInputEvents input={input} items={items} onInput={(from, to, names) => { range.current = { from, to }; setNames(names); setSelected(names[0] ?? ""); setOpen(names.length > 0); }} onNavigate={direction => { const index = visible.findIndex(item => item.name === selected); const next = Math.max(0, Math.min(visible.length-1, index+direction)); setSelected(visible[next]?.name ?? ""); virtual.scrollToIndex(next); }} onChoose={() => { if (open && detail) { insert(detail.name); return true; } return false; }} onDismiss={() => setOpen(false)} open={open} /></Popover>;
}
import type { VariableSuggestion } from "./variable-completion";
function SecretInputEvents({ input, items, onInput, onNavigate, onChoose, onDismiss, open }: { input: RefObject<HTMLInputElement | null>; items: readonly VariableSuggestion[]; onInput: (from: number, to: number, names: string[]) => void; onNavigate: (direction: number) => void; onChoose: () => boolean; onDismiss: () => void; open: boolean }) {
  useEffect(() => {
    const field = input.current; if (!field) return;
    const typed = () => {
      const to = field.selectionStart ?? field.value.length;
      const before = field.value.slice(0, to); const from = before.lastIndexOf("[");
      if (from < 0 || before.slice(from).includes("]")) { onDismiss(); return; }
      const prefix = before.slice(from+1).toLocaleLowerCase();
      onInput(from,to,items.filter(item => item.name.toLocaleLowerCase().startsWith(prefix)).map(item => item.name));
    };
    const key = (event: KeyboardEvent) => {
      if (!open) return;
      if (event.key === "Escape") { event.preventDefault(); event.stopPropagation(); onDismiss(); }
      if (event.key === "ArrowDown" || event.key === "ArrowUp") { event.preventDefault(); onNavigate(event.key === "ArrowDown" ? 1 : -1); }
      if ((event.key === "Enter" || event.key === "Tab") && onChoose()) { event.preventDefault(); event.stopPropagation(); }
    };
    field.addEventListener("input",typed); field.addEventListener("keydown",key);
    return () => { field.removeEventListener("input",typed); field.removeEventListener("keydown",key); };
  }, [input, items, onInput, onNavigate, onChoose, onDismiss, open]);
  return null;
}
