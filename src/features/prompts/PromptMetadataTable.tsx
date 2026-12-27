import { useWorkspaceTabDraft } from "../../components/shell/WorkspaceProtection";
import { useWorkspaceTabLease, useWorkspaceVisible } from "../../lib/workspace-resources";
import { useVirtualizer } from "@tanstack/react-virtual";
import { Folder, MoreHorizontal, Pencil, Plus, Tag, Trash2 } from "lucide-react";
import { useEffect, useMemo, useRef, useState, type FormEvent, type ReactNode } from "react";
import { toast } from "sonner";

import {
  ContextMenu, ContextMenuContent, ContextMenuItem, ContextMenuSeparator, ContextMenuTrigger,
  DropdownMenu, DropdownMenuContent, DropdownMenuItem, DropdownMenuSeparator, DropdownMenuTrigger,
  Table, TableBody, TableCell, TableHead, TableHeader, TableRow, showSaveSuccessToast,
} from "../../components/ui";
import type { PromptCategory, PromptTag } from "../../lib/ipc/bindings";
import { promptErrorMessage, type MetadataAction } from "./ipc";

type Props = {
  toolbar?: ReactNode;
  counts: ReadonlyMap<string, number>;
  query: string;
  busy: boolean;
  onCommit: (action: MetadataAction) => Promise<void>;
} & (
  | { kind: "category" | "tag"; items: readonly (PromptCategory | PromptTag)[] }
  | { kind: "teamCategory"; items: readonly Pick<PromptCategory, "id" | "name">[] }
);

const dateFormat = new Intl.DateTimeFormat("zh-CN", {
  year: "numeric", month: "2-digit", day: "2-digit", hour: "2-digit", minute: "2-digit",
});

export function PromptMetadataTable({ kind, items, counts, query, busy, toolbar, onCommit }: Props) {
  const label = kind === "tag" ? "标签" : "分类";
  const Icon = kind === "tag" ? Tag : Folder;
  const team = kind === "teamCategory";
  const columns = team ? 3 : 4;
  const [action, setAction] = useState<MetadataAction | null>(null);
  const active = useWorkspaceVisible();
  const owner = team ? "/ai/chat" : "/ai/prompt";
  useWorkspaceTabLease(owner, !!action, "dirty");
  const [error, setError] = useState("");
  const scroll = useRef<HTMLDivElement>(null);
  const input = useRef<HTMLInputElement>(null);
  const cancel = useRef<HTMLButtonElement>(null);
  const createButton = useRef<HTMLButtonElement>(null);
  const returnFocus = useRef<MetadataAction | null>(null);
  const keyword = query.trim().toLocaleLowerCase();
  const rows = useMemo(
    () => items.filter((item) => item.name.toLocaleLowerCase().includes(keyword)),
    [items, keyword],
  );
  const virtual = useVirtualizer({
    count: rows.length,
    enabled: active,
    getScrollElement: () => scroll.current,
    getItemKey: (index) => rows[index]!.id,
    estimateSize: () => 49,
    overscan: 6,
  });
  const visible = virtual.getVirtualItems();
  const before = visible[0]?.start ?? 0;
  const after = virtual.getTotalSize() - (visible.at(-1)?.end ?? 0);
  const target = action && action.type !== "create" ? items.find((item) => item.id === action.id) : null;
  const draft = action && action.type !== "delete" ? action.name.trim() : "";
  useWorkspaceTabDraft(owner, !!action && action.type !== "delete" &&
    action.name !== (action.type === "create" ? "" : target?.name), (team ? "团队" : "提示词") + label + "有未保存的修改。", () => setAction(null));
  const canSubmit = action?.type === "delete" || (draft.length > 0 && draft !== target?.name);

  useEffect(() => {
    scroll.current?.scrollTo(0, 0);
  }, [keyword]);

  const actionId = action?.type === "create" ? null : action?.id;
  const actionType = action?.type;
  // A sidebar search can filter out the row whose draft still needs saving or cancelling.
  const separateEditor = actionType === "create" || (actionId != null && !rows.some((item) => item.id === actionId));

  useEffect(() => {
    if (!active) return;
    if (actionType === "delete") cancel.current?.focus();
    else if (actionType) {
      input.current?.focus();
      input.current?.select();
    } else if (returnFocus.current) {
      const previous = returnFocus.current;
      returnFocus.current = null;
      const button = previous.type === "create" ? null : scroll.current?.querySelector<HTMLButtonElement>(
        `[data-item-id="${CSS.escape(previous.id)}"] .prompt-metadata-more`,
      );
      (button ?? createButton.current)?.focus();
    }
  }, [actionType, actionId, active]);

  if (!active) return null;
  const finish = () => {
    returnFocus.current = action;
    setAction(null);
    setError("");
  };

  const submit = async (event: FormEvent<HTMLFormElement>) => {
    event.preventDefault();
    if (!action || !canSubmit || busy) return;
    setError("");
    try {
      await onCommit(action.type === "delete" ? action : { ...action, name: draft });
      if (team) return finish();
      if (action.type === "delete") toast.success(`${label}已删除`);
      else showSaveSuccessToast(action.type === "create" ? `${label}已创建。` : `${label}名称已保存。`);
      finish();
    } catch (cause) {
      if (!team) setError(promptErrorMessage(cause));
    }
  };

  const actionsDisabled = busy || action !== null;
  const rowActions = (item: Props["items"][number], menu: "context" | "dropdown") => {
    const Item = menu === "context" ? ContextMenuItem : DropdownMenuItem;
    const Separator = menu === "context" ? ContextMenuSeparator : DropdownMenuSeparator;
    return (
      <>
        <Item disabled={actionsDisabled} onSelect={() => setAction({ type: "rename", id: item.id, name: item.name })}>
          <Pencil size={14} aria-hidden="true" />重命名
        </Item>
        <Separator />
        <Item variant="destructive" disabled={actionsDisabled} onSelect={() => setAction({ type: "delete", id: item.id })}>
          <Trash2 size={14} aria-hidden="true" />删除
        </Item>
      </>
    );
  };

  // After a selection the inline form owns focus, even if the search box opened the menu.
  const keepFormFocus = (event: Event) => {
    if (cancel.current) event.preventDefault();
  };

  const editor = action && (
    <TableCell colSpan={columns}>
      <form
        className="prompt-metadata-form"
        onSubmit={submit}
        onKeyDown={(event) => {
          if (event.key === "Escape" && !event.nativeEvent.isComposing && !busy) finish();
        }}
      >
        {action.type === "delete" ? (
          <span role="status">
            确认删除{label}“{target?.name}”？{team
              ? `仅解除与 ${counts.get(action.id) ?? 0} 个智能体的关联，智能体将保留。`
              : `仅解除与 ${counts.get(action.id) ?? 0} 条提示词的关联，提示词将保留。`}
          </span>
        ) : (
          <input
            ref={input}
            aria-label={`${label}名称`}
            aria-invalid={!!error}
            placeholder={`输入${label}名称`}
            maxLength={team ? undefined : kind === "category" ? 40 : 32}
            value={action.name}
            disabled={busy}
            onChange={(event) => {
              setError("");
              setAction({ ...action, name: event.target.value });
            }}
          />
        )}
        <button type="button" className="button button--secondary" ref={cancel} disabled={busy} onClick={finish}>
          取消
        </button>
        <button
          type="submit"
          className={action.type === "delete" ? "button button--destructive" : "button button--primary"}
          disabled={busy || !canSubmit}
        >
          {action.type === "delete" ? "确认删除" : "保存"}
        </button>
        {error && <span role="alert">{error}</span>}
      </form>
    </TableCell>
  );

  return (
    <section className="ui-list-page prompt-metadata" aria-label={`${label}管理`}>
      <header className="ui-list-toolbar prompt-library-heading">
        <div className="ui-list-toolbar prompt-library-title">
          <h1>{label}管理</h1>
          <span aria-live="polite">{keyword ? `筛选结果 ${rows.length} / ${items.length} 项` : `共 ${items.length} 项`}</span>
        </div>
        {toolbar}
        <button
          type="button"
          className="button button--primary ui-list-action"
          ref={createButton}
          disabled={actionsDisabled}
          onClick={() => {
            scroll.current?.scrollTo(0, 0);
            setAction({ type: "create", name: "" });
          }}
        >
          <Plus size={15} aria-hidden="true" />新建{label}
        </button>
      </header>
      <div className="ui-list-scroll prompt-metadata-scroll" ref={scroll}>
        <Table variant="list" aria-label={`${label}列表`} aria-busy={busy}>
          <colgroup>
            <col />
            <col className="prompt-metadata-count" />
            {!team && <col className="prompt-metadata-date" />}
            <col className="prompt-metadata-actions" />
          </colgroup>
          <TableHeader>
            <TableRow>
              <TableHead>{label}名称</TableHead>
              <TableHead className="prompt-metadata-count">{team ? "智能体数量" : "提示词数量"}</TableHead>
              {!team && <TableHead className="prompt-metadata-date">更新时间</TableHead>}
              <TableHead className="prompt-metadata-actions">操作</TableHead>
            </TableRow>
          </TableHeader>
          <TableBody>
            {separateEditor && <TableRow>{editor}</TableRow>}
            {before > 0 && <tr aria-hidden="true"><td colSpan={columns} style={{ height: before }} /></tr>}
            {visible.map((entry) => {
              const item = rows[entry.index]!;
              if (actionId === item.id) {
                return (
                  <TableRow key={item.id} data-index={entry.index} ref={virtual.measureElement}>
                    {editor}
                  </TableRow>
                );
              }
              const updated = "updatedAt" in item && typeof item.updatedAt === "string" ? Date.parse(item.updatedAt) : NaN;
              return (
                <ContextMenu key={item.id}>
                  <ContextMenuTrigger asChild disabled={actionsDisabled}>
                    <TableRow
                      data-slot="table-row"
                      data-item-id={item.id}
                      data-index={entry.index}
                      ref={virtual.measureElement}
                    >
                      <TableCell>
                        <span className="prompt-metadata-name">
                          <Icon size={16} aria-hidden="true" />
                          <span title={item.name}>{item.name}</span>
                        </span>
                      </TableCell>
                      <TableCell className="prompt-metadata-count">{counts.get(item.id) ?? 0}</TableCell>
                      {!team && <TableCell className="prompt-metadata-date">
                        {Number.isNaN(updated) ? "—" : dateFormat.format(updated)}
                      </TableCell>}
                      <TableCell>
                        <DropdownMenu>
                          <DropdownMenuTrigger asChild disabled={actionsDisabled}>
                            <button
                              type="button"
                              className="icon-button prompt-metadata-more"
                              aria-label={`${label}“${item.name}”的更多操作`}
                              title="更多操作"
                            >
                              <MoreHorizontal size={16} aria-hidden="true" />
                            </button>
                          </DropdownMenuTrigger>
                          <DropdownMenuContent
                            align="end"
                            className="prompt-scroll-surface"
                            onCloseAutoFocus={keepFormFocus}
                          >
                            {rowActions(item, "dropdown")}
                          </DropdownMenuContent>
                        </DropdownMenu>
                      </TableCell>
                    </TableRow>
                  </ContextMenuTrigger>
                  <ContextMenuContent className="prompt-scroll-surface" onCloseAutoFocus={keepFormFocus}>
                    {rowActions(item, "context")}
                  </ContextMenuContent>
                </ContextMenu>
              );
            })}
            {after > 0 && <tr aria-hidden="true"><td colSpan={columns} style={{ height: after }} /></tr>}
            {!rows.length && !action && (
              <TableRow>
                <TableCell className="prompt-metadata-empty" colSpan={columns}>
                  {keyword ? `没有匹配的${label}` : `暂无${label}`}
                </TableCell>
              </TableRow>
            )}
          </TableBody>
        </Table>
      </div>
    </section>
  );
}
