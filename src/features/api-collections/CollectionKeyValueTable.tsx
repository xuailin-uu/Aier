import { CollectionVariableInput } from "./CollectionVariableEditor";
import { useRef, useState } from "react";
import { useVirtualizer } from "@tanstack/react-virtual";
import { LockKeyhole, MinusCircle } from "lucide-react";
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from "../../components/ui";
import type { CollectionKeyValue, CollectionSecretPurpose } from "../../lib/ipc/bindings";
import { collectionSensitiveKey } from "./api";

type Props = { kind: "parameters" | "headers" | "formData" | "environment"; disabled?: boolean; rows: CollectionKeyValue[]; onChange: (rows: CollectionKeyValue[]) => void; onSecret: (purpose: CollectionSecretPurpose, title: string, onStored: (id: string) => void) => void };
const blank = (): CollectionKeyValue => ({ id: crypto.randomUUID(), enabled: true, key: "", value: "", secret: false, hasSecret: false, secretDraft: null });

export function CollectionKeyValueTable({ kind, rows, onChange, onSecret, disabled = false }: Props) {
  const [tail, setTail] = useState(blank);
  const scroll = useRef<HTMLDivElement>(null);
  const allRows = rows.length < 256 ? [...rows, tail] : rows;
  const virtual = useVirtualizer({ count: allRows.length, getScrollElement: () => scroll.current, estimateSize: () => 36, overscan: 6, getItemKey: index => allRows[index]?.id ?? index });
  const items = virtual.getVirtualItems();
  const update = (row: CollectionKeyValue) => {
    if (row.id === tail.id) { onChange([...rows, row]); setTail(blank()); }
    else onChange(rows.map(item => item.id === row.id ? row : item));
  };
  const label = kind === "parameters" ? "参数" : kind === "headers" ? "请求头" : kind === "environment" ? "环境变量" : "表单";
  return <div className="collection-key-values"><div className="collection-config-toolbar"><span>{label}列表</span><span className="collection-spacer" /><span>{rows.length} / 256</span></div><div ref={scroll} className="collection-grid-scroll"><Table aria-label={`${label}列表`}><TableHeader><TableRow><TableHead className="collection-grid-check">启用</TableHead><TableHead>键</TableHead><TableHead>值</TableHead><TableHead className="collection-grid-remove">操作</TableHead></TableRow></TableHeader><TableBody>
    {items[0] && items[0].start > 0 && <TableRow aria-hidden="true" className="collection-grid-spacer" style={{ height: items[0].start }}><TableCell colSpan={4} /></TableRow>}
    {items.map(item => { const row = allRows[item.index]; if (!row) return null; const isTail = row.id === tail.id; return <TableRow key={row.id} data-row-id={row.id} style={{ height: item.size }}><TableCell><input type="checkbox" disabled={isTail} checked={!isTail && row.enabled} aria-label={`启用${label}第 ${item.index + 1} 行`} onChange={event => update({ ...row, enabled: event.target.checked })} /></TableCell><TableCell><CollectionVariableInput disabled={disabled} aria-label={`${label}键 ${item.index + 1}`} value={row.key} placeholder={kind === "environment" ? "输入变量名" : kind === "parameters" ? "输入参数名" : "输入键名"} maxLength={256} onValueChange={value => { const secret = row.secret || collectionSensitiveKey(value); update({ ...row, key: value, secret, value: secret ? "" : row.value, hasSecret: row.secret && row.hasSecret, secretDraft: row.secret ? row.secretDraft : null }); }} /></TableCell><TableCell><div className="collection-grid-value">{row.secret ? <button type="button" className="collection-secret-value" aria-label={`设置${label}敏感值 ${item.index + 1}`} onClick={() => onSecret(kind === "parameters" || kind === "environment" ? { type: "parameter", rowId: row.id } : kind === "headers" ? { type: "header", rowId: row.id } : { type: "formData", rowId: row.id }, `设置${label}敏感值`, id => update({ ...row, secret: true, hasSecret: true, secretDraft: id, value: "" }))}><LockKeyhole size={13} />{row.hasSecret ? "已设置 · 更换" : "填写敏感值"}</button> : <><CollectionVariableInput disabled={disabled} aria-label={`${label}值 ${item.index + 1}`} value={row.value} placeholder="输入值" maxLength={8192} onValueChange={value => update({ ...row, value })} /><button type="button" className="icon-button" title="使用敏感值" aria-label={`将${label}值 ${item.index + 1} 设为敏感值`} disabled={isTail} onClick={() => onSecret(kind === "parameters" || kind === "environment" ? { type: "parameter", rowId: row.id } : kind === "headers" ? { type: "header", rowId: row.id } : { type: "formData", rowId: row.id }, `设置${label}敏感值`, id => update({ ...row, secret: true, hasSecret: true, secretDraft: id, value: "" }))}><LockKeyhole size={13} /></button></>}</div></TableCell><TableCell><button type="button" className="icon-button button--destructive" disabled={isTail} aria-label={`移除${label}第 ${item.index + 1} 行`} onClick={() => onChange(rows.filter(value => value.id !== row.id))}><MinusCircle size={15} /></button></TableCell></TableRow>; })}
    {items.at(-1) && virtual.getTotalSize() > items.at(-1)!.end && <TableRow aria-hidden="true" className="collection-grid-spacer" style={{ height: virtual.getTotalSize() - items.at(-1)!.end }}><TableCell colSpan={4} /></TableRow>}
  </TableBody></Table></div></div>;
}
