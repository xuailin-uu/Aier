import { useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { Folder } from "lucide-react";
import { ContextMenuItem, ContextMenuSub, ContextMenuSubContent, ContextMenuSubTrigger } from "../../components/ui";
import { commands } from "../../lib/ipc/bindings";
import { cloudData, cloudErrorMessage, CloudDocumentError } from "./ipc";

type Props = { parentId: string | null; excluded: ReadonlySet<string>; onMove: (parentId: string | null) => void; disabled: boolean; name?: string; depth?: number };
/** Load only opened cascades, at most 33 levels × 50 metadata entries. */
export function CloudMoveMenu({ parentId, excluded, onMove, disabled, name = "移动到", depth = 0 }: Props) {
  const [open, setOpen] = useState(false);
  return <ContextMenuSub open={open} onOpenChange={setOpen}>
    <ContextMenuSubTrigger disabled={disabled || (parentId !== null && excluded.has(parentId))}><Folder size={14} />{name}</ContextMenuSubTrigger>
    {open && <CloudMoveTargets parentId={parentId} excluded={excluded} onMove={onMove} disabled={disabled} depth={depth} />}
  </ContextMenuSub>;
}

function CloudMoveTargets({ parentId, excluded, onMove, disabled, depth = 0 }: Props) {
  const [offset, setOffset] = useState(0);
  const query = useQuery({
    queryKey: ["cloud-move-targets", parentId, offset],
    queryFn: () => cloudData(commands.listCloudDocuments({ parentId, search: "", deleted: false, pinnedOnly: false, offset, expandedIds: null, revealId: null, foldersOnly: true })),
    gcTime: 0, staleTime: 0, refetchOnWindowFocus: false,
    retry: (attempt, error) => error instanceof CloudDocumentError && error.detail.code === "cloud_document.busy" && attempt < 3, retryDelay: 250,
  });
  return <ContextMenuSubContent>
      <ContextMenuItem disabled={disabled} onSelect={() => onMove(parentId)}>{parentId ? "移入此文件夹" : "移至文档库根目录"}</ContextMenuItem>
      {query.isPending && <ContextMenuItem disabled>正在读取目录…</ContextMenuItem>}
      {query.isError && <ContextMenuItem onSelect={event => { event.preventDefault(); void query.refetch(); }}>{cloudErrorMessage(query.error)} · 重试</ContextMenuItem>}
      {depth < 32 && query.data?.entries.map(meta => <CloudMoveMenu key={meta.id} name={meta.name} parentId={meta.id} excluded={excluded} onMove={onMove} disabled={disabled} depth={depth + 1} />)}
      {offset > 0 && <ContextMenuItem onSelect={event => { event.preventDefault(); setOffset(offset - 50); }}>上一页目录</ContextMenuItem>}
      {query.data?.nextOffset != null && <ContextMenuItem onSelect={event => { event.preventDefault(); setOffset(query.data!.nextOffset!); }}>下一页目录</ContextMenuItem>}
    </ContextMenuSubContent>;
}
