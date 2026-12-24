import { useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { Dialog } from "radix-ui";
import { LoaderCircle, X } from "lucide-react";
import { toast } from "sonner";
import { ConfirmDialog, Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from "../../components/ui";
import { commands, type CollectionPythonEnvironment } from "../../lib/ipc/bindings";
import { collectionData, collectionError } from "./api";

function problem(error: unknown) {
  if (error && typeof error === "object" && "code" in error && (error.code === "collection.python_cancelled" || error.code === "collection.channel_closed" || error.code === "collection.closing")) return;
  toast.error(collectionError(error));
}
export function CollectionPythonDialog({ owner, nodeId, collectionId, onClose }: { owner: string; nodeId: string; collectionId: string; onClose: () => void }) {
  const client = useQueryClient();
  const key = ["api-collections", "python", collectionId, owner] as const;
  const [candidateId, setCandidateId] = useState("");
  const [confirmClear, setConfirmClear] = useState(false);
  const [closing, setClosing] = useState(false);
  const discovery = useMutation({ mutationFn: () => collectionData(commands.discoverApiCollectionPython(owner, nodeId, true)), gcTime: 0,
    onSuccess: value => {
      const stored = client.getQueryData<CollectionPythonEnvironment | null>(key);
      const candidate = value.candidates.find(candidate => candidate.usable && candidate.version === stored?.pythonVersion) ?? value.candidates.find(candidate => candidate.usable);
      setCandidateId(candidate?.id ?? "");
    }, onError: problem });
  const prepare = useMutation({ mutationFn: (rebuild: boolean) => collectionData(commands.prepareApiCollectionPython({ ownerId: owner, nodeId, candidateId, rebuild })), gcTime: 0,
    onSuccess: value => { client.setQueryData(key, value); toast.success("集合 Python 环境已通过自检"); }, onError: problem });
  const clear = useMutation({ mutationFn: () => collectionData(commands.clearApiCollectionPython(owner, nodeId)), gcTime: 0,
    onSuccess: () => { client.setQueryData(key, null); setConfirmClear(false); toast.success("集合 Python 环境已清理"); }, onError: problem });
  const pending = discovery.isPending || prepare.isPending || clear.isPending || closing;
  const environment = useQuery({ queryKey: key, queryFn: () => collectionData(commands.getApiCollectionPython(owner, nodeId)), enabled: !pending, gcTime: 0, retry: false });
  const close = async () => {
    if (closing) return;
    setClosing(true);
    try { if (pending) await collectionData(commands.cancelApiCollectionPython(owner, nodeId)); onClose(); }
    catch (error) { problem(error); setClosing(false); }
  };
  const usable = !!candidateId && !!discovery.data?.uv.usable;
  return <Dialog.Root open onOpenChange={open => { if (!open) void close(); }}><Dialog.Portal><Dialog.Overlay className="dialog-overlay" /><Dialog.Content className="dialog-content collection-python-dialog"><div className="collection-config-toolbar"><Dialog.Title>集合 Python 环境</Dialog.Title><span className="collection-spacer" /><button type="button" className="icon-button" aria-label="关闭 Python 环境" disabled={closing} onClick={() => void close()}><X size={16} /></button></div><Dialog.Description>检测本机解释器，使用 uv 创建并测试此集合的虚拟环境。</Dialog.Description>
    <div className="collection-python-tools"><button type="button" className="button button--primary" disabled={pending || environment.isFetching} onClick={() => discovery.mutate()}>{discovery.isPending ? "正在检测…" : discovery.data ? "重新检测" : "检测并测试"}</button>{pending && <span className="loading-state" role="status"><LoaderCircle className="is-spinning" size={14} aria-hidden="true" />{closing ? "正在取消并释放资源…" : prepare.isPending ? "正在创建或测试环境…" : clear.isPending ? "正在清理环境…" : "正在测试本机 Python 和 uv…"}</span>}{pending && !closing && <button type="button" className="button button--secondary" onClick={() => void collectionData(commands.cancelApiCollectionPython(owner, nodeId)).catch(problem)}>取消操作</button>}</div>
    {discovery.data && <div className="collection-python-discovery"><label className="field-label">Python 解释器<Select value={candidateId} disabled={pending || !discovery.data.candidates.some(candidate => candidate.usable)} onValueChange={setCandidateId}><SelectTrigger aria-label="Python 解释器"><SelectValue placeholder="未发现可用解释器" /></SelectTrigger><SelectContent>{discovery.data.candidates.map(candidate => <SelectItem key={candidate.id} value={candidate.id} disabled={!candidate.usable}>{candidate.usable ? `Python ${candidate.version} · ${candidate.architecture} 位` : "不可用"} · {candidate.path}</SelectItem>)}</SelectContent></Select></label>
      {discovery.data.candidates.filter(candidate => !candidate.usable).map(candidate => <p key={candidate.id} role="status">{candidate.path}<small>{candidate.problem?.message}</small></p>)}
      {!discovery.data.candidates.length && <p role="status">未发现本机 Python；安装 CPython 后可重新检测。</p>}
      <p>{discovery.data.uv.usable ? discovery.data.uv.version : discovery.data.uv.problem?.message ?? "uv 尚不可用"}</p>
    </div>}
    <div className="collection-python-status" aria-label="集合环境状态">{environment.isFetching ? "正在读取环境状态…" : environment.error ? <p role="status">{collectionError(environment.error)}</p> : environment.data ? <><strong>已就绪 · Python {environment.data.pythonVersion}</strong><p>{environment.data.uvVersion} · 修订 {environment.data.revision} · {(environment.data.bytes / 1024).toFixed(1)} KiB</p></> : "此集合尚未创建虚拟环境"}</div>
    <div className="collection-python-tools"><button type="button" className="button button--primary" disabled={pending || environment.isFetching || !usable} onClick={() => prepare.mutate(false)}>{environment.data ? "测试已有环境" : "创建并自检"}</button><button type="button" className="button button--primary" disabled={pending || environment.isFetching || !usable || !environment.data && !environment.error} onClick={() => prepare.mutate(true)}>重建环境</button><button type="button" className="button button--destructive" disabled={pending || environment.isFetching || !environment.data && !environment.error} onClick={() => setConfirmClear(true)}>清理环境</button></div>
    <div className="dialog-actions"><button type="button" className="button button--secondary" disabled={closing} onClick={() => void close()}>关闭</button></div>
    <ConfirmDialog open={confirmClear} title="清理集合 Python 环境" description="删除此集合的虚拟环境，下次执行脚本时重新创建。" confirmLabel="清理" pending={clear.isPending} onOpenChange={setConfirmClear} onConfirm={() => { clear.mutate(); }} />
  </Dialog.Content></Dialog.Portal></Dialog.Root>;
}
