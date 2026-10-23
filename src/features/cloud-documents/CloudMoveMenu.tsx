import { useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { Folder } from "lucide-react";
import { ContextMenuItem, ContextMenuSub, ContextMenuSubContent, ContextMenuSubTrigger, DropdownMenuItem, DropdownMenuSub, DropdownMenuSubContent, DropdownMenuSubTrigger } from "../../components/ui";
import { commands } from "../../lib/ipc/bindings";
import { cloudData, cloudErrorMessage, CloudDocumentError } from "./ipc";

type Props = { menu?: "context" | "dropdown"; parentId: string | null; excluded: ReadonlySet<string>; onMove: (parentId: string | null) => void; disabled: boolean; name?: string; depth?: number };
/** Load only opened cascades, at most 33 levels × 40 metadata entries. */
export function CloudMoveMenu({ parentId, excluded, onMove, disabled, name = "移动到", depth = 0, menu = "context" }: Props) {
  const Sub = menu === "context" ? ContextMenuSub : DropdownMenuSub;
  const Trigger = menu === "context" ? ContextMenuSubTrigger : DropdownMenuSubTrigger;
  const [open, setOpen] = useState(false);
  return <Sub open={open} onOpenChange={setOpen}>
    <Trigger disabled={disabled || (parentId !== null && excluded.has(parentId))}><Folder size={14} />{name}</Trigger>
    {open && <CloudMoveTargets parentId={parentId} excluded={excluded} onMove={onMove} disabled={disabled} depth={depth} menu={menu} />}
  </Sub>;
}

function CloudMoveTargets({ parentId, excluded, onMove, disabled, depth = 0, menu = "context" }: Props) {
  const Item = menu === "context" ? ContextMenuItem : DropdownMenuItem;
  const Content = menu === "context" ? ContextMenuSubContent : DropdownMenuSubContent;
  const [offset, setOffset] = useState(0);
  const query = useQuery({
    queryKey: ["cloud-move-targets", parentId, offset],
    queryFn: () => cloudData(commands.listCloudDocuments({ parentId, search: "", deleted: false, pinnedOnly: false, offset, expandedIds: null, revealId: null, foldersOnly: true })),
    gcTime: 0, staleTime: 0, refetchOnWindowFocus: false,
    retry: (attempt, error) => error instanceof CloudDocumentError && error.detail.code === "cloud_document.busy" && attempt < 3, retryDelay: 250,
  });
  return <Content>
      <Item disabled={disabled} onSelect={() => onMove(parentId)}>{parentId ? "移入此文件夹" : "移至文档库根目录"}</Item>
      {query.isPending && <Item disabled>正在读取目录…</Item>}
      {query.isError && <Item onSelect={event => { event.preventDefault(); void query.refetch(); }}>{cloudErrorMessage(query.error)} · 重试</Item>}
      {depth < 32 && query.data?.entries.map(meta => <CloudMoveMenu key={meta.id} name={meta.name} parentId={meta.id} excluded={excluded} onMove={onMove} disabled={disabled} depth={depth + 1} menu={menu} />)}
      {offset > 0 && <Item onSelect={event => { event.preventDefault(); setOffset(offset - 40); }}>上一页目录</Item>}
      {query.data?.nextOffset != null && <Item onSelect={event => { event.preventDefault(); setOffset(query.data!.nextOffset!); }}>下一页目录</Item>}
    </Content>;
}
