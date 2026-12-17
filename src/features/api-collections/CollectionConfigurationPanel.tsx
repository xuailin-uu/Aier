import type { OpenCollectionSecret } from "./CollectionSecretDialog";
import { CollectionVariableInput } from "./CollectionVariableEditor";
import { useEffect, useRef } from "react";
import { useMutation } from "@tanstack/react-query";
import { useVirtualizer } from "@tanstack/react-virtual";
import { Tabs } from "radix-ui";
import { Check, ChevronDown, ChevronUp, LockKeyhole, ScanEye } from "lucide-react";
import { toast } from "sonner";
import { DropdownMenu, DropdownMenuContent, DropdownMenuItem, DropdownMenuTrigger, Select, SelectContent, SelectItem, SelectTrigger, SelectValue, Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from "../../components/ui";
import { commands, type CollectionAuthType, type CollectionConfiguration, type CollectionDefinition, type CollectionHttpConfiguration, type EffectiveCollectionRow } from "../../lib/ipc/bindings";
import { collectionData, collectionError, type CollectionPanelSection } from "./api";
import { CollectionDefaultHeaders, CollectionHttpBody } from "./CollectionHttpBody";
import { CollectionHttpSettings } from "./CollectionHttpSettings";
import { CollectionKeyValueTable } from "./CollectionKeyValueTable";
import { CollectionScriptPanel } from "./CollectionScriptPanel";


const authLabels: Record<CollectionAuthType, string> = { none: "无", inherit: "继承", basic: "Basic Auth", bearer: "Bearer Token", apiKey: "API Key" };
type Props = { definition: CollectionDefinition; revision: number; owner?: string | undefined; onHttpChange: (http: CollectionHttpConfiguration) => void; canChange: (draft: CollectionDefinition) => boolean; section: CollectionPanelSection; onSection: (value: CollectionPanelSection) => void; onChange: (configuration: CollectionConfiguration) => void; onSave: () => void; onSecret: OpenCollectionSecret };

function EffectiveRows({ rows, title }: { rows: EffectiveCollectionRow[]; title: string }) {
  const scroll = useRef<HTMLDivElement>(null);
  const virtual = useVirtualizer({ count: rows.length, getScrollElement: () => scroll.current, estimateSize: () => 36, overscan: 5 });
  const items = virtual.getVirtualItems();
  return <section className="collection-effective-rows"><h4>{title} ({rows.length})</h4><div ref={scroll} className="collection-grid-scroll"><Table aria-label={`有效${title}`}><TableHeader><TableRow><TableHead>键</TableHead><TableHead>值</TableHead><TableHead>来源</TableHead></TableRow></TableHeader><TableBody>{items[0] && items[0].start > 0 && <TableRow aria-hidden="true" className="collection-grid-spacer" style={{ height: items[0].start }}><TableCell colSpan={3} /></TableRow>}{items.map(item => { const row = rows[item.index]; return row && <TableRow key={item.key} style={{ height: item.size }}><TableCell>{row.key}</TableCell><TableCell>{row.secret && <LockKeyhole size={12} />}{row.value}</TableCell><TableCell title={row.source.nodeId}>{row.source.name}</TableCell></TableRow>; })}{items.at(-1) && virtual.getTotalSize() > items.at(-1)!.end && <TableRow aria-hidden="true" className="collection-grid-spacer" style={{ height: virtual.getTotalSize() - items.at(-1)!.end }}><TableCell colSpan={3} /></TableRow>}</TableBody></Table></div></section>;
}

export function CollectionConfigurationPanel({ definition, revision, owner, onHttpChange, canChange, section, onSection, onChange, onSave, onSecret }: Props) {
  const configuration = definition.configuration;
  const auth = configuration.authorization;
  const tabList = useRef<HTMLDivElement>(null);
  const sections: { value: CollectionPanelSection; label: string }[] = [
    { value: "parameters", label: `参数 (${configuration.parameters.filter(row => row.enabled).length})` },
    { value: "headers", label: `请求头 (${configuration.headers.filter(row => row.enabled).length + (definition.http?.defaultHeaders.filter(row => row.enabled).length ?? 0)})` },
    ...(definition.http ? [{ value: "body" as const, label: "请求体" }] : []),
    { value: "script", label: `脚本${configuration.script.enabled ? " · 已启用" : ""}` },
    { value: "authorization", label: `授权${auth.kind !== "none" ? ` · ${authLabels[auth.kind]}` : ""}` },
    ...(definition.http ? [{ value: "settings" as const, label: "设置" }] : []),
  ];
  useEffect(() => { tabList.current?.querySelector<HTMLElement>('[role="tab"][data-state="active"]')?.scrollIntoView({ block: "nearest", inline: "nearest" }); }, [section]);
  const types: CollectionAuthType[] = definition.node.kind === "collection" ? ["none", "basic", "bearer", "apiKey"] : ["inherit", "none", "basic", "bearer", "apiKey"];
  const preview = useMutation({ mutationFn: () => collectionData(commands.previewApiCollectionConfiguration({ nodeId: definition.node.id, expectedRevision: revision, configuration })), gcTime: 0, onError: error => toast.error(collectionError(error)) });
  const resetPreview = preview.reset;
  useEffect(() => resetPreview(), [configuration, revision, definition.ancestors, resetPreview]);
  return <div className="collection-configuration"><Tabs.Root value={section} onValueChange={value => onSection(value as CollectionPanelSection)}><div className="collection-config-tabbar"><Tabs.List ref={tabList} aria-label="接口配置">{sections.map(item => <Tabs.Trigger key={item.value} value={item.value}>{item.label}</Tabs.Trigger>)}</Tabs.List><DropdownMenu><DropdownMenuTrigger asChild><button type="button" className="icon-button" aria-label="选择配置页签" title="全部配置页签"><ChevronDown size={16} /></button></DropdownMenuTrigger><DropdownMenuContent align="end">{sections.map(item => <DropdownMenuItem key={item.value} onSelect={() => onSection(item.value)}>{item.label}{section === item.value && <Check size={14} className="ml-auto" />}</DropdownMenuItem>)}</DropdownMenuContent></DropdownMenu><button type="button" className="icon-button" aria-label="查看有效配置" title="查看继承后的有效配置" disabled={preview.isPending} onClick={() => preview.mutate()}><ScanEye size={16} /></button></div>
    <Tabs.Content value="parameters"><CollectionKeyValueTable kind="parameters" rows={configuration.parameters} onChange={parameters => onChange({ ...configuration, parameters })} onSecret={onSecret} /></Tabs.Content>
    <Tabs.Content value="headers">{definition.http && <CollectionDefaultHeaders http={definition.http} onChange={onHttpChange} />}<CollectionKeyValueTable kind="headers" rows={configuration.headers} onChange={headers => onChange({ ...configuration, headers })} onSecret={onSecret} /></Tabs.Content>
    {definition.http && <Tabs.Content value="body"><CollectionHttpBody definition={definition} owner={owner} onChange={onHttpChange} canChange={canChange} onSave={onSave} onSecret={onSecret} /></Tabs.Content>}
    {definition.http && <Tabs.Content value="settings"><CollectionHttpSettings http={definition.http} collectionId={definition.node.collectionId} onChange={onHttpChange} /></Tabs.Content>}
    <Tabs.Content value="script"><CollectionScriptPanel key={definition.node.id} definition={definition} owner={owner} canChange={canChange} onSave={onSave} onChange={(code, enabled) => onChange({ ...configuration, script: { code, enabled } })} /></Tabs.Content>
    <Tabs.Content value="authorization"><div className="collection-authorization"><label className="field-label">授权类型<Select value={auth.kind} onValueChange={kind => { if (types.includes(kind as CollectionAuthType)) onChange({ ...configuration, authorization: { ...auth, kind: kind as CollectionAuthType, hasSecret: false, secretDraft: null } }); }}><SelectTrigger aria-label="授权类型"><SelectValue /></SelectTrigger><SelectContent>{types.map(kind => <SelectItem key={kind} value={kind}>{authLabels[kind]}</SelectItem>)}</SelectContent></Select></label>
      {auth.kind === "inherit" && <p>使用最近父级的显式授权；参数和请求头独立继承。</p>}
      {auth.kind === "basic" && <label className="field-label">用户名<CollectionVariableInput aria-label="用户名" value={auth.username} maxLength={256} autoComplete="off" onValueChange={username => onChange({ ...configuration, authorization: { ...auth, username } })} /></label>}
      {auth.kind === "apiKey" && <><label className="field-label">名称<CollectionVariableInput aria-label="API Key 名称" value={auth.keyName} maxLength={256} onValueChange={keyName => onChange({ ...configuration, authorization: { ...auth, keyName } })} /></label><label className="field-label">位置<Select value={auth.location} onValueChange={location => { if (location === "header" || location === "query") onChange({ ...configuration, authorization: { ...auth, location } }); }}><SelectTrigger aria-label="API Key 位置"><SelectValue /></SelectTrigger><SelectContent><SelectItem value="header">Header</SelectItem><SelectItem value="query">Query</SelectItem></SelectContent></Select></label></>}
      {auth.kind !== "none" && auth.kind !== "inherit" && <div className="field-label"><span>{auth.kind === "basic" ? "密码" : auth.kind === "bearer" ? "Token" : "值"}</span><button type="button" className="collection-secret-value" onClick={() => onSecret({ type: "authorization", kind: auth.kind }, auth.kind === "basic" ? "设置 Basic Auth 密码" : auth.kind === "bearer" ? "设置 Bearer Token" : "设置 API Key", secretDraft => onChange({ ...configuration, authorization: { ...auth, hasSecret: true, secretDraft } }))}><LockKeyhole size={14} />{auth.hasSecret ? "查看或更换" : "点击填写"}</button></div>}
    </div></Tabs.Content>
  </Tabs.Root>{preview.data && <div className="collection-effective-preview" aria-label="有效配置预览"><div className="collection-config-toolbar"><strong>有效配置</strong><span className="collection-spacer" /><button type="button" className="icon-button" title="收起有效配置" aria-label="收起有效配置" onClick={() => preview.reset()}><ChevronUp size={16} /></button></div><p>授权：{authLabels[preview.data.authorization.kind]}{preview.data.authorizationSource ? ` · 来自 ${preview.data.authorizationSource.name}` : ""}{preview.data.authorization.hasSecret ? " · 含敏感值" : ""}</p><EffectiveRows rows={preview.data.parameters} title="参数" /><EffectiveRows rows={preview.data.headers} title="请求头" /><p>已启用脚本：{preview.data.scripts.map(source => source.name).join(" → ") || "无"}</p></div>}</div>;
}
