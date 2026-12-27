import { useWorkspaceLease, useWorkspaceTabLease } from "../../lib/workspace-resources";
import { useState } from "react";
import { useMutation } from "@tanstack/react-query";
import { toast } from "sonner";
import { ConfirmDialog, Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from "../../components/ui";
import { commands, type CollectionHttpConfiguration, type CollectionRequestSettings } from "../../lib/ipc/bindings";
import { collectionData, collectionError } from "./api";

const options: Array<{ key: Exclude<keyof CollectionRequestSettings, "protocol" | "followDebug">; label: string; detail: string }> = [
  { key: "saveHistory", label: "自动保存", detail: "发送请求后自动保存终态历史记录。" },
  { key: "useCookies", label: "使用 Cookie", detail: "自动收发 Cookie，按集合隔离并保留到下次启动。手动 Cookie 请求头优先。" },
  { key: "requestId", label: "request ID", detail: "为每次请求生成 request-Id 请求头，便于调试。" },
  { key: "verifySsl", label: "SSL 证书校验", detail: "检查 HTTPS 服务器证书及主机名。" },
  { key: "omitEmptyEquals", label: "参数省略等号", detail: "参数值为空时，URL 中省略等号。" },
  { key: "urlSuggestions", label: "URL 输入提示", detail: "显示剪贴板和历史 URL；关闭后停止读取提示来源。" },
];
export function CollectionHttpSettings({ http, collectionId, onChange }: { http: CollectionHttpConfiguration; collectionId: string; onChange: (value: CollectionHttpConfiguration) => void }) {
  const [confirm, setConfirm] = useState(false);
  const clear = useMutation({ mutationFn: () => collectionData(commands.clearApiCollectionCookies(collectionId)), gcTime: 0, onSuccess: () => { setConfirm(false); toast.success("集合 Cookie 已清空"); }, onError: error => toast.error(collectionError(error)) });
  useWorkspaceLease("/api", clear.isPending, "pending");
  useWorkspaceTabLease("/api", confirm);
  return <section className="collection-http-settings" aria-label="HTTP 请求设置">
    <label className="field-label">协议<Select value={http.settings.protocol} onValueChange={protocol => { if (protocol === "auto" || protocol === "http11" || protocol === "http2" || protocol === "http3") onChange({ ...http, settings: { ...http.settings, protocol } }); }}><SelectTrigger aria-label="协议"><SelectValue /></SelectTrigger><SelectContent><SelectItem value="auto">自动</SelectItem><SelectItem value="http11">HTTP/1.1</SelectItem><SelectItem value="http2" disabled={!!http.settings.followDebug}>HTTP/2</SelectItem><SelectItem value="http3" disabled={!!http.settings.followDebug}>HTTP/3</SelectItem></SelectContent></Select></label>
    {http.settings.followDebug && <p>跟随调试已开启，使用客户端 HTTP/1.1；关闭后可选择 HTTP/2 或 HTTP/3。</p>}
    {options.map(option => <label key={option.key} className="collection-check collection-setting"><input type="checkbox" aria-label={option.label} checked={http.settings[option.key]} onChange={event => onChange({ ...http, settings: { ...http.settings, [option.key]: event.target.checked } })} /><span><strong>{option.label}</strong><small>{option.detail}</small></span></label>)}
    <div><button type="button" className="button button--destructive" onClick={() => setConfirm(true)}>清空集合 Cookie</button></div>
    <ConfirmDialog open={confirm} title="清空集合 Cookie" description="删除此集合自动保存的 Cookie，其他集合不受影响。" pending={clear.isPending} confirmLabel="清空" onOpenChange={setConfirm} onConfirm={() => clear.mutate()} />
  </section>;
}
