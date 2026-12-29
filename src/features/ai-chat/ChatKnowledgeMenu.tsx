import { useQuery } from "@tanstack/react-query";
import { BookOpen, Library, LoaderCircle, Paperclip, SlidersHorizontal, X } from "lucide-react";
import { Dialog } from "radix-ui";
import { useState } from "react";
import {
  DropdownMenu, DropdownMenuCheckboxItem, DropdownMenuContent, DropdownMenuItem, DropdownMenuLabel,
  DropdownMenuSeparator, DropdownMenuSub, DropdownMenuSubContent, DropdownMenuSubTrigger, DropdownMenuTrigger,
  Select, SelectContent, SelectItem, SelectTrigger, SelectValue, Switch,
} from "../../components/ui";
import { DialogCloseButton } from "../../components/ui/DialogCloseButton";
import { stripUserSkillPrefix } from "../../lib/agent/skill-display";
import { commands, type KnowledgeSearchOptions, type KnowledgeSelection } from "../../lib/ipc/bindings";
import { useWorkspaceVisible } from "../../lib/workspace-resources";
import { AgentModelSelector } from "../ai-settings/chat";
import { commandData, errorMessage } from "../local-terminal/ipc";
import { useChatOwner } from "./chat-view";
import { knowledgeConfigError, removeKnowledgeBase, toggleKnowledgeBase } from "./knowledge-selection";
import "./chat-knowledge.css";

type KnowledgeControl = {
  selection: KnowledgeSelection | undefined;
  onChange: (value: KnowledgeSelection | undefined) => void;
};

function useLibraries() {
  const visible = useWorkspaceVisible();
  return useQuery({
    queryKey: ["knowledge", "bases"], enabled: visible, subscribed: visible, gcTime: 60_000,
    queryFn: () => commandData(commands.listKnowledgeBases()),
  });
}

// Read the highlighted library only. Opening the menu must not fan out across every document list.
function LibraryStatus({ id }: { id: string }) {
  const query = useQuery({
    queryKey: ["knowledge", "documents", id],
    queryFn: () => commandData(commands.listKnowledgeDocuments({ knowledgeBaseId: id })),
    gcTime: 0, retry: false, refetchOnWindowFocus: false,
  });
  if (query.isPending) return <>正在读取索引状态…</>;
  if (query.isError) return <>索引状态不可用</>;
  const ready = query.data.filter(doc => doc.status === "completed").length;
  const indexing = query.data.filter(doc => doc.status === "waiting" || doc.status === "processing").length;
  const failed = query.data.filter(doc => doc.status === "failed").length;
  return <>{query.data.length ? ready + " 份可用" : "暂无文档"}{indexing > 0 && " · " + indexing + " 份索引中"}{failed > 0 && " · " + failed + " 份失败"}</>;
}

function LibraryMenu({ selection, onChange }: KnowledgeControl) {
  const libraries = useLibraries();
  const [focused, setFocused] = useState("");
  if (libraries.isPending) return <DropdownMenuLabel role="status">正在读取知识库…</DropdownMenuLabel>;
  if (libraries.isError) return <>
    <DropdownMenuLabel role="alert">{errorMessage(libraries.error)}</DropdownMenuLabel>
    <DropdownMenuItem onSelect={event => { event.preventDefault(); void libraries.refetch(); }}>重新加载</DropdownMenuItem>
  </>;
  const ids = libraries.data.map(base => base.id);
  const all = selection?.scope.kind === "all";
  return <>
    <DropdownMenuCheckboxItem checked={all} disabled={!ids.length}
      onSelect={event => event.preventDefault()}
      onCheckedChange={checked => onChange(checked ? { scope: { kind: "all" }, options: selection?.options ?? {} } : undefined)}>
      全部知识库
    </DropdownMenuCheckboxItem>
    <DropdownMenuSeparator />
    {!ids.length && <DropdownMenuLabel role="status">暂无知识库，请先在知识库页面创建</DropdownMenuLabel>}
    {libraries.data.map(base => {
      const name = stripUserSkillPrefix(base.name);
      return <DropdownMenuCheckboxItem key={base.id} textValue={name}
        checked={all || (selection?.scope.kind === "selected" && selection.scope.ids.includes(base.id))}
        onSelect={event => event.preventDefault()}
        onFocus={() => setFocused(base.id)}
        onCheckedChange={() => onChange(toggleKnowledgeBase(selection, base.id, ids))}>
        <span className="truncate" title={name}>{name}</span>
      </DropdownMenuCheckboxItem>;
    })}
    {focused && <DropdownMenuLabel className="chat-knowledge-status" role="status">
      <LibraryStatus id={focused} />
    </DropdownMenuLabel>}
    <DropdownMenuSeparator />
    <DropdownMenuItem disabled={!selection} onSelect={() => onChange(undefined)}>清空选择</DropdownMenuItem>
  </>;
}

export function ChatAttachmentMenu({ selection, onChange, onAttach, preparing, disabled, fileDisabled, knowledgeDisabled }: KnowledgeControl & {
  onAttach: () => void;
  preparing: boolean;
  disabled: boolean;
  fileDisabled?: boolean;
  knowledgeDisabled?: boolean;
}) {
  return (
    <DropdownMenu>
      <DropdownMenuTrigger asChild>
        <button type="button" className="icon-button" disabled={disabled || (fileDisabled && knowledgeDisabled)}
          aria-label={preparing ? "正在处理附件" : "添加附件"} aria-busy={preparing}>
          {preparing ? <LoaderCircle className="is-spinning" size={16} /> : <Paperclip size={16} />}
        </button>
      </DropdownMenuTrigger>
      <DropdownMenuContent side="top" align="start" className="chat-attachment-menu" collisionPadding={8}>
        <DropdownMenuItem onSelect={onAttach} disabled={!!fileDisabled}><Paperclip size={15} />选择附件</DropdownMenuItem>
        {!knowledgeDisabled && <DropdownMenuSub>
          <DropdownMenuSubTrigger><Library size={15} />知识库</DropdownMenuSubTrigger>
          <DropdownMenuSubContent className="chat-knowledge-menu glimpse__body" collisionPadding={8}>
            <LibraryMenu selection={selection} onChange={onChange} />
          </DropdownMenuSubContent>
        </DropdownMenuSub>}
      </DropdownMenuContent>
    </DropdownMenu>
  );
}

export function KnowledgeSelectionBar({ selection, onChange }: KnowledgeControl & { selection: KnowledgeSelection }) {
  const libraries = useLibraries();
  const [editing, setEditing] = useState(false);
  useChatOwner(editing);
  const names = new Map(libraries.data?.map(base => [base.id, stripUserSkillPrefix(base.name)]));
  const badges = selection.scope.kind === "all" ? [{ id: undefined, name: "全部知识库" }]
    : selection.scope.ids.map(id => ({ id, name: names.get(id) ?? (libraries.isPending ? "正在读取…" : "知识库不可用") }));
  return <div className="chat-knowledge-selection" role="group" aria-label="已选知识库">
    <Dialog.Root open={editing} onOpenChange={setEditing}>
      <Dialog.Trigger asChild>
        <button type="button" className="icon-button" aria-label="知识库检索配置" title="知识库检索配置"><SlidersHorizontal size={15} /></button>
      </Dialog.Trigger>
      {editing && <KnowledgeSettings initial={selection.options ?? {}} onApply={options => {
        onChange({ ...selection, options });
        setEditing(false);
      }} />}
    </Dialog.Root>
    {badges.map(({ id, name }) => (
      <span key={id ?? "all"} className="chat-knowledge-badge">
        <BookOpen size={14} aria-hidden="true" /><span className="truncate" title={name}>{name}</span>
        <button type="button" className="icon-button" aria-label={"移除" + name} onClick={() => onChange(removeKnowledgeBase(selection, id))}>
          <X size={13} />
        </button>
      </span>
    ))}
  </div>;
}

type NumericOption = "candidateCount" | "topK" | "threshold" | "vectorWeight" | "rerankCount" | "rerankThreshold" | "neighborCount";

function KnowledgeSettings({ initial, onApply }: {
  initial: KnowledgeSearchOptions;
  onApply: (options: KnowledgeSearchOptions) => void;
}) {
  const [draft, setDraft] = useState(initial);
  const [picker, setPicker] = useState(false);
  const models = useQuery({ queryKey: ["ai", "models"], queryFn: () => commandData(commands.listAiModels()), enabled: !!draft.rerank });
  const rerankers = models.data?.filter(model => model.purpose === "rerank") ?? [];
  const conflict = knowledgeConfigError(draft);
  const modelUnavailable = !!draft.rerank && (models.isPending || models.isError || !rerankers.length
    || (!!draft.rerankModelId && !rerankers.some(model => model.id === draft.rerankModelId)));
  const rerankCount = draft.rerank ? draft.rerankCount : undefined;
  const candidates = draft.candidateCount ?? Math.max(20, draft.topK ?? 0, rerankCount ?? 0);
  const update = <K extends keyof KnowledgeSearchOptions>(key: K, value: KnowledgeSearchOptions[K] | undefined) =>
    setDraft(previous => {
      const next = { ...previous };
      if (value == null) delete next[key];
      else next[key] = value;
      return next;
    });
  const numeric = (field: NumericOption, label: string, placeholder: string, min?: number, max?: number, step: number | "any" = "any") =>
    <label className="field-label">{label}
      <input type="number" step={step} min={min} max={max} placeholder={placeholder}
        value={draft[field] ?? ""} onChange={event => update(field, event.target.value === "" ? undefined : event.target.valueAsNumber)} />
    </label>;
  return <Dialog.Portal>
    <Dialog.Overlay className="dialog-overlay" />
    <Dialog.Content className="dialog-content workspace-dialog chat-knowledge-settings">
      <form onSubmit={event => {
        event.stopPropagation();
        event.preventDefault();
        if (!conflict && !modelUnavailable) onApply(draft);
      }}>
        <div className="dialog-heading">
          <div>
            <Dialog.Title>知识库检索配置</Dialog.Title>
            <Dialog.Description>仅影响当前对话后续提问，保留知识库索引设置。留空使用默认值。</Dialog.Description>
          </div>
          <DialogCloseButton aria-label="关闭" />
        </div>
        <div className="chat-knowledge-fields">
          <div className="field-label">检索方式
            <Select value={draft.mode ?? "default"} onValueChange={value => {
              if (value === "hybrid" || value === "vector" || value === "keyword") update("mode", value);
              else update("mode", undefined);
            }}>
              <SelectTrigger aria-label="检索方式"><SelectValue /></SelectTrigger>
              <SelectContent>
                <SelectItem value="default">系统默认（混合检索）</SelectItem>
                <SelectItem value="hybrid">混合检索</SelectItem>
                <SelectItem value="vector">向量检索</SelectItem>
                <SelectItem value="keyword">关键词检索</SelectItem>
              </SelectContent>
            </Select>
          </div>
          {(draft.mode ?? "hybrid") === "hybrid" && numeric("vectorWeight", "向量权重（0 到 1）", "默认 0.7", 0, 1)}
          {numeric("candidateCount", "候选召回数", "默认 " + candidates, 1, undefined, 1)}
          {numeric("topK", "送入模型的片段数（Top K）", Number.isInteger(candidates) && candidates > 0 ? (draft.adaptive ? "自动，最多 " : "默认 ") + Math.min(5, candidates) : "请先修正候选召回数", 1, undefined, 1)}
          {numeric("threshold", "最低相似度（-1 到 1）", "不筛选", -1, 1)}
          {numeric("neighborCount", "相邻片段数", "按索引与检索设置", 0, undefined, 1)}
          <label className="chat-knowledge-toggle">自适应检索
            <Switch aria-label="自适应检索" checked={draft.adaptive ?? false} onCheckedChange={value => update("adaptive", value)} />
          </label>
          <label className="chat-knowledge-toggle">片段去重
            <Switch aria-label="片段去重" checked={draft.deduplicate ?? true} onCheckedChange={value => update("deduplicate", value)} />
          </label>
          <label className="chat-knowledge-toggle">启用重排
            <Switch aria-label="启用重排" checked={draft.rerank ?? false} onCheckedChange={value => update("rerank", value)} />
          </label>
          {draft.rerank && <>
            <div className="field-label chat-knowledge-model">重排模型
              <AgentModelSelector title="重排模型" clearLabel="使用知识库配置" value={draft.rerankModelId ?? null}
                models={rerankers} disabled={models.isPending || models.isError} open={picker}
                onOpenChange={setPicker} onSelect={id => { update("rerankModelId", id ?? undefined); setPicker(false); }} />
              {models.isError ? <small role="alert">{errorMessage(models.error)}</small>
                : models.isPending ? <small role="status">正在读取模型…</small>
                : !rerankers.length ? <small role="alert">尚无重排模型，请在模型池中添加。</small>
                : modelUnavailable ? <small role="alert">已选重排模型不可用，请重新选择。</small>
                : <small>仅当所有选中库都配置了同一重排模型时，才能沿用知识库配置。</small>}
            </div>
            {numeric("rerankCount", "参与重排数", "默认 " + candidates, 1, undefined, 1)}
            {numeric("rerankThreshold", "最低重排分数", "不筛选")}
          </>}
        </div>
        <small className="chat-knowledge-hint">
          候选数按各库合并后计算。相邻数留空时父子索引返回父块，填 0 只取命中块。
          {draft.adaptive && "Top K 留空按分差和覆盖选择证据。相邻数留空时，普通索引按需补全句子。混合检索合并关键词和向量结果。多问缺少主题时会补查，可能增加嵌入请求。可在问题开头用 作者:“林声” 标签:“手册” 筛选，也支持日期、版本、标题和来源。"}
          {draft.rerank && "重排阈值按模型原始分数筛选，设置后仅保留参与重排且达标的片段。"}
        </small>
        {conflict && <div role="alert" className="field-error">{conflict}</div>}
        <div className="dialog-actions">
          <button type="button" className="button button--secondary" onClick={() => setDraft({})}>恢复默认</button>
          <Dialog.Close type="button" className="button button--secondary">取消</Dialog.Close>
          <button type="submit" className="button button--primary" disabled={!!conflict || modelUnavailable}>应用</button>
        </div>
      </form>
    </Dialog.Content>
  </Dialog.Portal>;
}
