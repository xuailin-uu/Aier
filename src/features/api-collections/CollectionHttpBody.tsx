import { useWorkspaceLease } from "../../lib/workspace-resources";
import type { OpenCollectionSecret } from "./CollectionSecretDialog";
import { CollectionVariableInput } from "./CollectionVariableEditor";
import { lazy, Suspense, useState } from "react";
import { Eye, EyeOff, FileUp, LockKeyhole, X } from "lucide-react";
import { toast } from "sonner";
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue, Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from "../../components/ui";
import { commands, type CollectionBodyKind, type CollectionDefaultHeaderKind, type CollectionDefinition, type CollectionHttpConfiguration } from "../../lib/ipc/bindings";
import { collectionData, collectionError } from "./api";
import { collectionSize } from "./http-api";
import { CollectionKeyValueTable } from "./CollectionKeyValueTable";

const CodeEditor = lazy(async () => ({ default: (await import("./CollectionVariableEditor")).CollectionVariableEditor }));
const kinds: Record<CollectionBodyKind, string> = { none: "无", json: "JSON", text: "text", raw: "raw", xml: "XML", formData: "form-data", file: "文件" };
const names: Record<CollectionDefaultHeaderKind, string> = { requestId: "request-Id", host: "Host", userAgent: "User-Agent", connection: "Connection", accept: "Accept", acceptEncoding: "Accept-Encoding", contentLength: "Content-Length", contentType: "Content-Type" };
type Props = { definition: CollectionDefinition; owner?: string | undefined; onChange: (http: CollectionHttpConfiguration) => void; canChange: (draft: CollectionDefinition) => boolean; onSave: () => void; onSecret: OpenCollectionSecret };

export function CollectionHttpBody({ definition, owner, onChange, canChange, onSave, onSecret }: Props) {
  const [picking, setPicking] = useState(false);
  useWorkspaceLease("/api", picking, "pending");
  const http = definition.http;
  if (!http) return null;
  const { body } = http;
  const kind = body.kind;
  const selected = kind === "json" || kind === "text" || kind === "raw" || kind === "xml" ? kind : null;
  const withText = (value: string): CollectionHttpConfiguration => ({ ...http, body: { ...body, text: { ...body.text, [selected!]: value } } });
  const acceptText = (value: string) => {
    const next = withText(value);
    const bytes = new TextEncoder().encode(Object.values(next.body.text).join("")).length + next.body.formData.reduce((sum, row) => sum + new TextEncoder().encode(row.key + row.value).length, 0);
    return bytes <= 2 * 1024 * 1024 && canChange({ ...definition, http: next });
  };
  const pick = async () => {
    if (!owner || picking) return;
    setPicking(true);
    try {
      const file = await collectionData(commands.pickApiCollectionBodyFile(owner, definition.node.id));
      if (file) onChange({ ...http, body: { ...body, file } });
    } catch (error) { toast.error(collectionError(error)); }
    finally { setPicking(false); }
  };
  return <div className="collection-body"><div className="collection-config-toolbar"><Select value={kind} onValueChange={value => { if (value in kinds) onChange({ ...http, body: { ...body, kind: value as CollectionBodyKind } }); }}><SelectTrigger aria-label="请求体类型"><SelectValue /></SelectTrigger><SelectContent>{Object.entries(kinds).map(([value, label]) => <SelectItem key={value} value={value}>{label}</SelectItem>)}</SelectContent></Select></div>
    {kind === "none" && <p className="collection-empty">此请求不发送正文</p>}
    {selected && <div className="collection-script-editor collection-body-editor"><Suspense fallback={<p className="collection-empty">正在加载编辑器…</p>}><CodeEditor appearance="document" key={`${definition.node.id}-${kind}`} ariaLabel={`${kinds[kind]} 请求体`} fileName={`request.${kind === "raw" ? "txt" : kind}`} initialValue={body.text[selected]} preserveLineEndings maxLength={2 * 1024 * 1024} historyByteLimit={8 * 1024 * 1024} acceptChange={acceptText} onLimitExceeded={() => toast.warning("请求体草稿超过 2 MiB 或工作区 16 MiB 预算，请减少内容。")} onChange={value => onChange(withText(value))} onSave={onSave} /></Suspense></div>}
    {kind === "formData" && <CollectionKeyValueTable kind="formData" rows={body.formData} onChange={formData => onChange({ ...http, body: { ...body, formData } })} onSecret={onSecret} />}
    {kind === "file" && <div className="collection-body-file"><button type="button" className="button button--primary" onClick={() => void pick()} disabled={!owner || picking}><FileUp size={15} />{picking ? "正在选择…" : "选择文件"}</button>{body.file && <><span title={body.file.name}>{body.file.name} · {collectionSize(body.file.size)}</span><button type="button" className="icon-button button--destructive" aria-label="移除请求体文件" onClick={() => onChange({ ...http, body: { ...body, file: null } })}><X size={15} /></button></>}<span>最大 64 MiB</span></div>}
  </div>;
}

export function CollectionDefaultHeaders({ http, onChange }: { http: CollectionHttpConfiguration; onChange: (http: CollectionHttpConfiguration) => void }) {
  const [visible, setVisible] = useState(false);
  const update = (kind: CollectionDefaultHeaderKind, value: Partial<CollectionHttpConfiguration["defaultHeaders"][number]>) => onChange({ ...http, defaultHeaders: http.defaultHeaders.map(row => row.kind === kind ? { ...row, ...value } : row) });
  return <section className="collection-default-headers"><div className="collection-config-toolbar"><span>默认请求头 (8)</span><span className="collection-spacer" /><button type="button" className="icon-button" title={visible ? "隐藏默认请求头" : "显示默认请求头"} aria-label={visible ? "隐藏默认请求头" : "显示默认请求头"} aria-expanded={visible} onClick={() => setVisible(value => !value)}>{visible ? <EyeOff size={16} /> : <Eye size={16} />}</button></div>{visible && <div className="collection-grid-scroll"><Table stickyHeader aria-label="默认请求头"><TableHeader><TableRow><TableHead className="collection-grid-check">启用</TableHead><TableHead>请求头</TableHead><TableHead>值</TableHead></TableRow></TableHeader><TableBody>{http.defaultHeaders.map(row => { const locked = ["host", "contentLength", "contentType"].includes(row.kind); const automatic = row.value === null; return <TableRow key={row.kind}><TableCell><input type="checkbox" aria-label={`启用默认 ${names[row.kind]}`} checked={row.enabled} disabled={locked} onChange={event => update(row.kind, { enabled: event.target.checked })} /></TableCell><TableCell>{names[row.kind]}{automatic && <LockKeyhole size={12} aria-label="自动生成" />}</TableCell><TableCell>{automatic ? <span className="collection-default-automatic">{row.kind === "contentType" ? "根据请求体自动生成" : row.kind === "contentLength" ? "按实际字节自动计算" : "默认自动生成"}</span> : <CollectionVariableInput aria-label={`默认 ${names[row.kind]}`} value={row.value ?? ""} maxLength={8192} onValueChange={value => update(row.kind, { value })} />}</TableCell></TableRow>; })}</TableBody></Table></div>}</section>;
}
