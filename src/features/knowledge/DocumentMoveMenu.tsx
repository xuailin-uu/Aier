import { useMemo, useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { ArrowRightLeft, ChevronLeft, ChevronRight, Folder, FolderOpen, LoaderCircle } from "lucide-react";
import { DropdownMenu, DropdownMenuContent, DropdownMenuItem, DropdownMenuSeparator, DropdownMenuSub, DropdownMenuSubContent, DropdownMenuSubTrigger, DropdownMenuTrigger } from "../../components/ui";
import { commands, type KnowledgeDocument } from "../../lib/ipc/bindings";
import { commandData, knowledgeErrorMessage } from "./ipc";
import { documentFolderEntries } from "./document-model";

type Destination = { targetBaseId: string; folder: string };
type FolderProps = { documents: KnowledgeDocument[]; baseId: string; path: string; onMove: (destination: Destination) => void };
const menuPageSize = 40;

function FolderBranch({ entry, ...props }: Omit<FolderProps,"path"> & {entry:ReturnType<typeof documentFolderEntries>[number]}) {
  const [open,setOpen]=useState(false);
  if(!entry.hasChildren) return <DropdownMenuItem title={entry.path} onSelect={()=>props.onMove({targetBaseId:props.baseId,folder:entry.path})}><Folder size={15} aria-hidden="true" /><span className="knowledge-folder-menu-name">{entry.name}</span></DropdownMenuItem>;
  const Icon = open ? FolderOpen : Folder;
  return <DropdownMenuSub open={open} onOpenChange={setOpen}><DropdownMenuSubTrigger title={entry.path}><Icon size={15} aria-hidden="true" /><span className="knowledge-folder-menu-name">{entry.name}</span></DropdownMenuSubTrigger><DropdownMenuSubContent className="knowledge-folder-menu">{open&&<FolderOptions {...props} path={entry.path}/>}</DropdownMenuSubContent></DropdownMenuSub>;
}
function FolderOptions({ documents,baseId,path,onMove }:FolderProps) {
  const [page,setPage]=useState(0);
  const folders=useMemo(()=>documentFolderEntries(documents,path),[documents,path]);
  const pages=Math.max(1,Math.ceil(folders.length/menuPageSize));const current=Math.min(page,pages-1);
  return <><DropdownMenuItem title={path||"根目录"} onSelect={()=>onMove({targetBaseId:baseId,folder:path})}><Folder size={15} aria-hidden="true" />{path?"移动到此目录":"根目录"}</DropdownMenuItem>{folders.length>0&&<DropdownMenuSeparator/>}{folders.slice(current*menuPageSize,(current+1)*menuPageSize).map(entry=><FolderBranch key={entry.path} entry={entry} documents={documents} baseId={baseId} onMove={onMove}/>)}{pages>1&&<><DropdownMenuSeparator/><DropdownMenuItem disabled={current===0} onSelect={event=>{event.preventDefault();setPage(current-1);}}><ChevronLeft size={14} aria-hidden="true" />上一页目录</DropdownMenuItem><DropdownMenuItem disabled={current+1===pages} onSelect={event=>{event.preventDefault();setPage(current+1);}}>下一页目录 · {current+1}/{pages}<ChevronRight size={14} aria-hidden="true" /></DropdownMenuItem></>}</>;
}
function RemoteFolders({baseId,onMove}:{baseId:string;onMove:FolderProps["onMove"]}) {
  const query=useQuery({queryKey:["knowledge","documents",baseId],gcTime:0,queryFn:()=>commandData(commands.listKnowledgeDocuments({knowledgeBaseId:baseId}))});
  if(query.isPending)return <DropdownMenuItem disabled><LoaderCircle className="knowledge-directory-loading" size={15} aria-hidden="true" />正在读取目录…</DropdownMenuItem>;
  if(query.isError)return <DropdownMenuItem title={knowledgeErrorMessage(query.error)} onSelect={event=>{event.preventDefault();void query.refetch();}}>目录加载失败，点击重试</DropdownMenuItem>;
  return <FolderOptions documents={query.data} baseId={baseId} path="" onMove={onMove}/>;
}
function TargetBase({id,name,onMove}:{id:string;name:string;onMove:FolderProps["onMove"]}) {
  const [open,setOpen]=useState(false);
  const Icon = open ? FolderOpen : Folder;
  return <DropdownMenuSub open={open} onOpenChange={setOpen}><DropdownMenuSubTrigger title={name}><Icon size={15} aria-hidden="true" /><span className="knowledge-folder-menu-name">{name}</span></DropdownMenuSubTrigger><DropdownMenuSubContent className="knowledge-folder-menu">{open&&<RemoteFolders baseId={id} onMove={onMove}/>}</DropdownMenuSubContent></DropdownMenuSub>;
}
function TargetBases({baseId,onMove}:{baseId:string;onMove:FolderProps["onMove"]}) {
  const [page,setPage]=useState(0);
  const query=useQuery({queryKey:["knowledge","bases"],queryFn:()=>commandData(commands.listKnowledgeBases())});
  if(query.isPending)return <DropdownMenuItem disabled>正在读取知识库…</DropdownMenuItem>;
  if(query.isError)return <DropdownMenuItem title={knowledgeErrorMessage(query.error)} onSelect={event=>{event.preventDefault();void query.refetch();}}>知识库加载失败，点击重试</DropdownMenuItem>;
  const bases=query.data.filter(base=>base.id!==baseId);const pages=Math.max(1,Math.ceil(bases.length/menuPageSize));const current=Math.min(page,pages-1);
  return <>{bases.length===0?<DropdownMenuItem disabled>暂无其他知识库</DropdownMenuItem>:bases.slice(current*menuPageSize,(current+1)*menuPageSize).map(base=><TargetBase key={base.id} id={base.id} name={base.name} onMove={onMove}/>)}{pages>1&&<><DropdownMenuSeparator/><DropdownMenuItem disabled={current===0} onSelect={event=>{event.preventDefault();setPage(current-1);}}>上一页知识库</DropdownMenuItem><DropdownMenuItem disabled={current+1===pages} onSelect={event=>{event.preventDefault();setPage(current+1);}}>下一页知识库 · {current+1}/{pages}</DropdownMenuItem></>}</>;
}
export function DocumentMoveMenu({baseId,documents,other,disabled,onMove}:{baseId:string;documents:KnowledgeDocument[];other:boolean;disabled:boolean;onMove:FolderProps["onMove"]}) {
  const [open,setOpen]=useState(false);
  const Icon = open ? FolderOpen : Folder;
  return <DropdownMenuSub open={open} onOpenChange={setOpen}><DropdownMenuSubTrigger disabled={disabled}>{other?<ArrowRightLeft size={15} aria-hidden="true" />:<Icon size={15} aria-hidden="true" />}{other?"移动到其他知识库":"移动到目录"}</DropdownMenuSubTrigger><DropdownMenuSubContent className="knowledge-folder-menu">{open&&(other?<TargetBases baseId={baseId} onMove={onMove}/>:<FolderOptions documents={documents} baseId={baseId} path="" onMove={onMove}/>)}</DropdownMenuSubContent></DropdownMenuSub>;
}
export function BulkDocumentMoveMenu({baseId,documents,disabled,onMove}:{baseId:string;documents:KnowledgeDocument[];disabled:boolean;onMove:FolderProps["onMove"]}) {
  const [open,setOpen]=useState(false);
  const Icon = open ? FolderOpen : Folder;
  return <DropdownMenu open={open} onOpenChange={setOpen}><DropdownMenuTrigger type="button" className="el-button settings-action" disabled={disabled}><span><Icon size={14} aria-hidden="true" />批量移动目录</span></DropdownMenuTrigger><DropdownMenuContent align="start" className="knowledge-folder-menu">{open&&<FolderOptions documents={documents} baseId={baseId} path="" onMove={onMove}/>}</DropdownMenuContent></DropdownMenu>;
}
