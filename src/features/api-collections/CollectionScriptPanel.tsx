import { useWorkspaceLease, useWorkspaceTabLease } from "../../lib/workspace-resources";
import { lazy, Suspense, useState } from "react";
import { useMutation } from "@tanstack/react-query";
import { FileInput, FileOutput, FileCode2, TerminalSquare, Trash2 } from "lucide-react";
import { toast } from "sonner";
import { ConfirmDialog, showSaveSuccessToast } from "../../components/ui";
import { commands, type CollectionDefinition, type CollectionScriptFileAction } from "../../lib/ipc/bindings";
import { collectionData, collectionError } from "./api";
import { CollectionPythonDialog } from "./CollectionPythonDialog";

const CodeEditor = lazy(async () => ({ default: (await import("./CollectionVariableEditor")).CollectionVariableEditor }));
export const collectionPythonTemplate = `def before_request(request):
    # 请求前执行；顺序为集合、各级文件夹、当前接口。
    # 添加参数：request["parameters"].append({"key": "source", "value": "toolbox"})
    # 添加请求头：request["headers"].append({"name": "X-Client", "value": "Aier"})
    return request
`;
type Props = { definition: CollectionDefinition; owner: string | undefined; onChange: (code: string, enabled: boolean) => void; onSave: () => void; canChange: (definition: CollectionDefinition) => boolean };
export function CollectionScriptPanel({ definition, owner, onChange, onSave, canChange }: Props) {
  const script = definition.configuration.script;
  const [generation, setGeneration] = useState(0);
  const [replacement, setReplacement] = useState<{ code: string; title: string; clear: boolean } | null>(null);
  const [environment, setEnvironment] = useState(false);
  const apply = (code: string) => { onChange(code, script.enabled); setGeneration(value => value + 1); setReplacement(null); };
  const replace = (code: string, title: string, clear = false) => { if (script.code && script.code !== code) setReplacement({ code, title, clear }); else if (script.code !== code) apply(code); };
  const files = useMutation({
    mutationFn: async (action: CollectionScriptFileAction) => {
      if (!owner) throw new Error("接口工作区尚未连接，请稍后重试。");
      return collectionData(commands.editApiCollectionScriptFile({ ownerId: owner, nodeId: definition.node.id, action, code: action === "export" ? script.code : "" }));
    }, gcTime: 0,
    onSuccess: result => {
      if (result?.code != null) replace(result.code, "导入并替换当前脚本");
      if (result?.exported) showSaveSuccessToast("脚本已导出");
    }, onError: error => toast.error(collectionError(error)),
  });
  useWorkspaceLease("/api", files.isPending, "pending");
  useWorkspaceTabLease("/api", !!replacement || environment);
  return <section aria-label="Python 脚本配置">
    <div className="collection-script-toolbar"><label className="collection-check"><input type="checkbox" aria-label="启用 Python 脚本" checked={script.enabled} onChange={event => onChange(script.code, event.target.checked)} />启用</label><span>Python</span><span className="collection-spacer" />
      <button type="button" className="icon-button" aria-label="Python 环境" title="检测 Python 和管理集合环境" disabled={!owner || files.isPending} onClick={() => setEnvironment(true)}><TerminalSquare size={16} /></button>
      <button type="button" className="icon-button" aria-label="导入 Python 脚本" title="导入 .py 文件" disabled={!owner || files.isPending} onClick={() => files.mutate("import")}><FileInput size={16} /></button>
      <button type="button" className="icon-button" aria-label="导出 Python 脚本" title="导出 .py 文件" disabled={!owner || files.isPending || !script.code} onClick={() => files.mutate("export")}><FileOutput size={16} /></button>
      <button type="button" className="icon-button" aria-label="插入 Python 模板" title="插入请求前脚本模板" disabled={files.isPending} onClick={() => replace(collectionPythonTemplate, "替换为 Python 模板")}><FileCode2 size={16} /></button>
      <button type="button" className="icon-button collection-script-clear" aria-label="清空 Python 脚本" title="清空当前脚本" disabled={files.isPending || !script.code} onClick={() => replace("", "清空当前脚本", true)}><Trash2 size={16} /></button>
    </div>
    <div className="collection-script-editor"><Suspense fallback={<p className="collection-empty">正在加载编辑器…</p>}><CodeEditor appearance="document" key={`${definition.node.id}-${generation}`} ariaLabel="Python 请求脚本" fileName="collection-request.py" initialValue={script.code} maxLength={262144} acceptChange={code => !code.includes("\0") && new TextEncoder().encode(code).length <= 262144 && canChange({ ...definition, configuration: { ...definition.configuration, script: { ...script, code } } })} onLimitExceeded={() => toast.warning("脚本最多 256 KiB，且需在当前标签草稿预算内。")} onChange={code => onChange(code, script.enabled)} onSave={onSave} /></Suspense></div>
    <ConfirmDialog open={replacement !== null} title={replacement?.title} description="替换编辑器中的脚本内容。" confirmLabel={replacement?.clear ? "清空" : "替换"} confirmVariant={replacement?.clear ? "destructive" : "primary"} onOpenChange={open => { if (!open) setReplacement(null); }} onConfirm={() => { if (replacement) apply(replacement.code); }} />
    {environment && owner && <CollectionPythonDialog owner={owner} nodeId={definition.node.id} collectionId={definition.node.collectionId} onClose={() => setEnvironment(false)} />}
  </section>;
}
