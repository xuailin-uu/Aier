import { runWorkspaceOperation, usePageValue, useSettingsResidency, useWorkspaceVisible } from "../../lib/workspace-resources";
import { useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { toast } from "sonner";

import { PageControls } from "../../components/ui/PageControls";
import {
  ConfirmDialog,
  ElementButton as Button,
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
  SettingsFooter,
  SettingsGroup,
  SettingsRow,
  Switch,
  TextEntryDialog,
  showSaveSuccessToast,
} from "../../components/ui";
import { commands, type AiMemoryChange, type AiMemoryEntry, type AiMemoryScope } from "../../lib/ipc/bindings";
import { commandData, errorMessage } from "./ipc";
import { memoryPreferencesChanged } from "../../stores/chat-preferences";

const pageSize = 10;
const memoryKey = ["ai", "memories"] as const;
const categoryName: Record<string, string> = {
  user: "用户背景与偏好",
  feedback: "反馈和纠正",
  project: "项目背景与决策",
  reference: "外部资料位置",
};

export function MemorySettings() {
  const visible = useWorkspaceVisible();
  const [page, setPage] = usePageValue("/settings/ai/general", "memoryPage", 0);
  const [scope, setScope] = usePageValue<AiMemoryScope | "all">("/settings/ai/general", "memoryScope", "all");
  const [editor, setEditor] = useState<AiMemoryEntry | null>(null);
  const [removing, setRemoving] = useState<AiMemoryEntry | null>(null);
  const [expanded, setExpanded] = usePageValue("/settings/ai/general", "memoryExpanded", false);
  const client = useQueryClient();
  const query = useQuery({
    enabled: visible,
    gcTime: 0,
    queryKey: [...memoryKey, scope, page],
    queryFn: () => commandData(commands.listAiMemories(page * pageSize, scope === "all" ? null : scope)),
    retry: false,
  });
  const change = useMutation({
    mutationFn: (request: AiMemoryChange) => commandData(commands.changeAiMemory(request)),
    onSuccess: async (_, request) => {
      window.dispatchEvent(new Event(memoryPreferencesChanged));
      if (request.action === "forget") {
        if (page && query.data?.entries.length === 1) setPage(page - 1);
        toast.success("已忘记");
      } else {
        showSaveSuccessToast("记忆设置已保存");
      }
      setEditor(null);
      setRemoving(null);
      if (request.action === "configure") setPage(0);
      await client.invalidateQueries({ queryKey: memoryKey });
    },
    onError: (error) => {
      toast.error(errorMessage(error));
      void query.refetch();
    },
  });
  const persist = (request: AiMemoryChange) => {
    void runWorkspaceOperation("/settings/ai/general", () => change.mutateAsync(request)).catch(() => {});
  };
  const data = query.data;
  const busy = change.isPending;
  useSettingsResidency("/settings/ai/general", busy ? "pending" : editor || removing ? "dirty" : "clean");
  const update = (entry: AiMemoryEntry) => ({ id: entry.id, revision: entry.revision });
  return (
    <SettingsGroup title="长期记忆">
      {data ? (
        <>
          <SettingsRow title="使用已有记忆" description="将适用的偏好带入后续对话。关闭后保留本机记录。">
            <Switch aria-label="使用已有记忆" checked={data.recall} disabled={busy}
              onCheckedChange={(recall) => persist({ action: "configure", recall, contribute: data.contribute })} />
          </SettingsRow>
          <SettingsRow title="自动判断并保存" description="将新消息、必要的上下文和相关记忆交给本轮所选模型独立判断，会额外消耗 Tokens。明确要求保存一次即可，同一偏好经两次纠正后自动生效。关闭后停止后台判断。">
            <Switch aria-label="自动判断并保存" checked={data.contribute} disabled={busy}
              onCheckedChange={(contribute) => persist({ action: "configure", recall: data.recall, contribute })} />
          </SettingsRow>
          <SettingsRow title={`本机记忆（${data.total}）`}>
            <Button className="settings-action" size="small" disabled={query.isFetching} onClick={() => void query.refetch()}>刷新</Button>
            <Button className="settings-action" size="small" onClick={() => setExpanded(!expanded)}>{expanded ? "收起" : "管理记忆"}</Button>
          </SettingsRow>
          {expanded && <SettingsRow title="记忆范围">
            <Select value={scope} onValueChange={(value) => {
              if (value === "all" || value === "global" || value === "project") {
                setScope(value);
                setPage(0);
              }
            }}>
              <SelectTrigger aria-label="记忆范围"><SelectValue /></SelectTrigger>
              <SelectContent>
                <SelectItem value="all">全部</SelectItem>
                <SelectItem value="global">全局</SelectItem>
                <SelectItem value="project">项目</SelectItem>
              </SelectContent>
            </Select>
          </SettingsRow>}
          {expanded && !data.total && <SettingsRow title="暂无长期记忆" description="已保存的全局和项目记忆会出现在这里。">{null}</SettingsRow>}
          {expanded && data.entries.map((entry) => (
            <SettingsRow key={entry.id} title={entry.topic} description={
              <>
                {entry.rule}<br />
                {entry.project ? `项目 · ${entry.project}` : "全局"} · {categoryName[entry.kind]}
              </>
            }>
              <Button className="settings-action settings-action--edit" size="small" disabled={busy} onClick={() => setEditor(entry)}>编辑</Button>
              <Button className="settings-action settings-action--delete" size="small" disabled={busy} onClick={() => setRemoving(entry)}>删除</Button>
            </SettingsRow>
          ))}
          {expanded && (page > 0 || data.total > pageSize) && (
            <SettingsFooter>
              <SettingsRow title={`第 ${page + 1} 页，共 ${Math.ceil(data.total / pageSize)} 页`}>
                <PageControls
                  previous={{ disabled: !page || busy, onClick: () => setPage(page - 1) }}
                  next={{ disabled: (page + 1) * pageSize >= data.total || busy, onClick: () => setPage(page + 1) }}
                />
              </SettingsRow>
            </SettingsFooter>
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
        onConfirm={(rule) => persist({ action: "edit", ...update(editor), rule })} />}
      {removing && <ConfirmDialog contentClassName="settings-confirm" open title="忘记这条记忆？" description={`将移除「${removing.topic}」及其记忆索引。原始聊天记录仍会保留。`}
        confirmLabel="忘记" pending={busy} onOpenChange={(open) => { if (!open) setRemoving(null); }}
        onConfirm={() => persist({ action: "forget", ...update(removing) })} />}
    </SettingsGroup>
  );
}
