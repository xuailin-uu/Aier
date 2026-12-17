import { useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { toast } from "sonner";
import {
  ConfirmDialog,
  ElementButton as Button,
  SettingsGroup,
  SettingsRow,
  Switch,
  TextEntryDialog,
  showSaveSuccessToast,
} from "../../components/ui";
import { commands, type AiMemoryChange, type AiMemoryEntry } from "../../lib/ipc/bindings";
import { commandData, errorMessage } from "./ipc";
import { memoryPreferencesChanged } from "../../stores/chat-preferences";

const pageSize = 10;
const memoryKey = ["ai", "memories"] as const;
const sourceName: Record<string, string> = {
  explicit: "明确要求", correction: "首次纠正", confirmed: "多次纠正", hint: "待核实",
};
const stateName: Record<string, string> = { candidate: "候选", active: "生效中", archived: "已归档" };

export function MemorySettings() {
  const [page, setPage] = useState(0);
  const [editor, setEditor] = useState<AiMemoryEntry | null>(null);
  const [removing, setRemoving] = useState<AiMemoryEntry | null>(null);
  const [expanded, setExpanded] = useState(false);
  const client = useQueryClient();
  const query = useQuery({
    queryKey: [...memoryKey, page],
    queryFn: () => commandData(commands.listAiMemories(page * pageSize)),
    refetchInterval: (q) => q.state.data?.pending ? 5000 : false,
    retry: false,
  });
  const change = useMutation({
    mutationFn: (request: AiMemoryChange) => commandData(commands.changeAiMemory(request)),
    onSuccess: async (_, request) => {
      window.dispatchEvent(new Event(memoryPreferencesChanged));
      if (request.action === "forget") {
        if (page && query.data?.entries.length === 1) setPage(page - 1);
        toast.success("已忘记");
      } else if (request.action === "retry") {
        toast.info("已重新安排判断");
      } else {
        showSaveSuccessToast("记忆设置已保存");
      }
      setEditor(null);
      setRemoving(null);
      await client.invalidateQueries({ queryKey: memoryKey });
    },
    onError: (error) => {
      toast.error(errorMessage(error));
      void query.refetch();
    },
  });
  const data = query.data;
  const busy = change.isPending;
  const update = (entry: AiMemoryEntry) => ({ id: entry.id, revision: entry.revision });
  return (
    <SettingsGroup title="长期记忆">
      {data ? (
        <>
          <SettingsRow title="使用已有记忆" description="将适用的偏好带入后续对话。关闭后保留本机记录。">
            <Switch aria-label="使用已有记忆" checked={data.recall} disabled={busy}
              onCheckedChange={(recall) => change.mutate({ action: "configure", recall, contribute: data.contribute })} />
          </SettingsRow>
          <SettingsRow title="自动判断并保存" description="将新消息、必要的上下文和相关记忆交给本轮所选模型独立判断，会额外消耗 Tokens。明确要求保存一次即可，同一偏好经两次纠正后自动生效。关闭后停止后台判断。">
            <Switch aria-label="自动判断并保存" checked={data.contribute} disabled={busy}
              onCheckedChange={(contribute) => change.mutate({ action: "configure", recall: data.recall, contribute })} />
          </SettingsRow>
          <SettingsRow title={`本机记忆（${data.total}）`}
            description={`待判断 ${data.pending} · 失败 ${data.failed} · 后台请求 ${data.requests} · 已报告输入 ${data.inputTokens} / 输出 ${data.outputTokens} Tokens`}>
            {data.failed > 0 && <Button className="settings-action" size="small" disabled={!data.contribute || busy} onClick={() => change.mutate({ action: "retry" })}>重试</Button>}
            <Button className="settings-action" size="small" disabled={query.isFetching} onClick={() => void query.refetch()}>刷新</Button>
            <Button className="settings-action" size="small" onClick={() => setExpanded(!expanded)}>{expanded ? "收起" : "管理记忆"}</Button>
          </SettingsRow>
          {expanded && !data.total && <SettingsRow title="暂无自动记忆" description="原有的项目指令和本机偏好仍由原文件管理。">{null}</SettingsRow>}
          {expanded && data.entries.map((entry) => (
            <SettingsRow key={entry.id} title={entry.topic} description={
              <>
                {entry.rule}<br />
                {[entry.project ?? "个人", stateName[entry.state], sourceName[entry.kind],
                  entry.origin && ("来源 · " + entry.origin), `依据 ${entry.evidence} 条`, `采用 ${entry.uses} 次`,
                  entry.expires && ("到期 " + new Date(entry.expires).toLocaleDateString())].filter(Boolean).join(" · ")}
              </>
            }>
              <Button className="settings-action" size="small" disabled={busy} onClick={() => change.mutate({ action: "lock", ...update(entry), locked: !entry.locked })}>
                {entry.locked ? "解锁" : "锁定"}
              </Button>
              <Button className="settings-action settings-action--edit" size="small" disabled={busy} onClick={() => setEditor(entry)}>编辑</Button>
              <Button className="settings-action settings-action--delete" size="small" disabled={busy} onClick={() => setRemoving(entry)}>忘记</Button>
            </SettingsRow>
          ))}
          {expanded && (page > 0 || data.total > pageSize) && (
            <SettingsRow title={`第 ${page + 1} 页，共 ${Math.ceil(data.total / pageSize)} 页`}>
              <Button className="settings-action" size="small" disabled={!page || busy} onClick={() => setPage(page - 1)}>上一页</Button>
              <Button className="settings-action" size="small" disabled={(page + 1) * pageSize >= data.total || busy} onClick={() => setPage(page + 1)}>下一页</Button>
            </SettingsRow>
          )}
        </>
      ) : (
        <SettingsRow title="本机记忆">
          {query.isError ? <Button className="settings-action" size="small" onClick={() => void query.refetch()}>读取失败，重试</Button> : <span role="status">正在读取…</span>}
        </SettingsRow>
      )}
      {editor && <TextEntryDialog open title="编辑并保存为长期记忆" label={editor.topic}
        initialValue={editor.rule} confirmLabel="保存" maxLength={2048} pending={busy}
        onOpenChange={(open) => { if (!open) setEditor(null); }}
        onConfirm={(rule) => change.mutate({ action: "edit", ...update(editor), rule })} />}
      {removing && <ConfirmDialog open title="忘记这条记忆？" description={`将移除「${removing.topic}」及其记忆索引。原始聊天记录仍会保留。`}
        confirmLabel="忘记" pending={busy} onOpenChange={(open) => { if (!open) setRemoving(null); }}
        onConfirm={() => change.mutate({ action: "forget", ...update(removing) })} />}
    </SettingsGroup>
  );
}
