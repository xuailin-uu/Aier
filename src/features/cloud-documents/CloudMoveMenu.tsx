import { listCloudDocuments } from "./list-request";
import { useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { Folder, FolderOpen, LoaderCircle } from "lucide-react";
import { ContextMenuItem, ContextMenuSub, ContextMenuSubContent, ContextMenuSubTrigger, DropdownMenuItem, DropdownMenuSub, DropdownMenuSubContent, DropdownMenuSubTrigger } from "../../components/ui";
import type { CloudDocumentMeta } from "../../lib/ipc/bindings";
import { cloudErrorMessage, CloudDocumentError } from "./ipc";

type Props = { menu?: "context" | "dropdown"; excluded: ReadonlySet<string>; onMove: (parentId: string | null) => void; disabled: boolean };
type TargetProps = Props & { parentId: string | null; depth: number };
/** Load only the opened folder branch, one bounded page at a time. */
export function CloudMoveMenu({ excluded, onMove, disabled, menu = "context" }: Props) {
  const Sub = menu === "context" ? ContextMenuSub : DropdownMenuSub;
  const Trigger = menu === "context" ? ContextMenuSubTrigger : DropdownMenuSubTrigger;
  const [open, setOpen] = useState(false);
  const Icon = open ? FolderOpen : Folder;
  return <Sub open={open} onOpenChange={setOpen}>
    <Trigger disabled={disabled}><Icon size={14} />移动到</Trigger>
    {open && <CloudMoveTargets parentId={null} depth={0} excluded={excluded} onMove={onMove} disabled={disabled} menu={menu} />}
  </Sub>;
}

function CloudMoveFolder({ meta, path, depth, excluded, onMove, disabled, menu = "context" }: Omit<TargetProps, "parentId"> & { meta: CloudDocumentMeta; path: string }) {
  const Item = menu === "context" ? ContextMenuItem : DropdownMenuItem;
  const Sub = menu === "context" ? ContextMenuSub : DropdownMenuSub;
  const Trigger = menu === "context" ? ContextMenuSubTrigger : DropdownMenuSubTrigger;
  const [open, setOpen] = useState(false);
  const blocked = disabled || excluded.has(meta.id);
  const Icon = open ? FolderOpen : Folder;
  const label = <><Icon size={14} className="cloud-document-icon--folder" data-folder-color={meta.folderColor ?? "amber"} /><span className="min-w-0 flex-1 truncate">{meta.name}</span></>;
  if (depth >= 32) return <Item disabled={blocked} title={path} onSelect={() => onMove(meta.id)}>{label}</Item>;
  return <Sub open={open} onOpenChange={setOpen}>
    <Trigger disabled={blocked} title={path} onClick={() => onMove(meta.id)}>{label}</Trigger>
    {open && <CloudMoveTargets parentId={meta.id} depth={depth + 1} excluded={excluded} onMove={onMove} disabled={disabled} menu={menu} />}
  </Sub>;
}

function CloudMoveTargets({ parentId, depth, excluded, onMove, disabled, menu = "context" }: TargetProps) {
  const Item = menu === "context" ? ContextMenuItem : DropdownMenuItem;
  const Content = menu === "context" ? ContextMenuSubContent : DropdownMenuSubContent;
  const [offset, setOffset] = useState(0);
  const query = useQuery({
    queryKey: ["cloud-move-targets", parentId, offset],
    queryFn: ({ signal }) => listCloudDocuments({ allDocuments: false, kind: null, parentId, search: "", deleted: false, pinnedOnly: false, offset, expandedIds: null, revealId: null, foldersOnly: true }, signal),
    gcTime: 0, staleTime: 0, refetchOnWindowFocus: false,
    retry: (attempt, error) => error instanceof CloudDocumentError && error.detail.code === "cloud_document.busy" && attempt < 3, retryDelay: 250,
  });
  if (parentId !== null && query.data?.entries.length === 0) return null;
  return <Content className="cloud-documents__scroll-surface max-h-[70vh] max-w-[32rem] overflow-y-auto">
      {parentId === null && <Item disabled={disabled} onSelect={() => onMove(null)}>根目录</Item>}
      {query.isPending && <Item disabled><span role="status" aria-label="正在读取目录"><LoaderCircle className="cloud-documents__loading-icon is-spinning" size={16} aria-hidden="true" /></span></Item>}
      {query.isError && <Item onSelect={event => { event.preventDefault(); void query.refetch(); }}>{cloudErrorMessage(query.error)} · 重试</Item>}
      {query.data?.entries.map(meta => <CloudMoveFolder key={meta.id} meta={meta} path={query.data.paths[meta.id] ?? meta.name} depth={depth} excluded={excluded} onMove={onMove} disabled={disabled} menu={menu} />)}
      {offset > 0 && <Item onSelect={event => { event.preventDefault(); setOffset(offset - 40); }}>上一页目录</Item>}
      {query.data?.nextOffset != null && <Item onSelect={event => { event.preventDefault(); setOffset(query.data!.nextOffset!); }}>下一页目录</Item>}
    </Content>;
}
