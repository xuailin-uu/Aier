import { fileDrag } from "../../lib/chat-drag";
import { scopedFile } from "./chat-drop-files";
import { useQueries, useQuery, useQueryClient } from "@tanstack/react-query";
import { useVirtualizer } from "@tanstack/react-virtual";
import { File, Folder, FolderOpen, Ellipsis, FileSearch, RefreshCw, Search, X } from "lucide-react";
import { lazy, Suspense, useCallback, useEffect, useMemo, useRef, useState, useSyncExternalStore } from "react";
import { useEditorPanes } from "../../components/editors/EditorPanes";
import { EditorTabs, type EditorStatus } from "../../components/editors/EditorTabs";
import { ResizableHandle, ResizablePanel, ResizablePanelGroup } from "../../components/ui/Resizable";
import { DropdownMenu, DropdownMenuContent, DropdownMenuItem, DropdownMenuTrigger } from "../../components/ui/DropdownMenu";
import { TreeExpander, TreeIcon, TreeLabel, TreeNode, TreeNodeTrigger, TreeProvider, TreeView } from "../../components/ui/Tree";
import { commands, type AiProjectFileEntry } from "../../lib/ipc/bindings";
import { commandData, errorMessage } from "../local-terminal/ipc";
import { projectPath, searchProject, type ProjectMatch, type ProjectPath } from "./project-search";
import type { FileDraftSlot } from "./use-file-draft";

const ProjectFilePreview = lazy(() => import("./ProjectFilePreview").then(module => ({ default: module.ProjectFilePreview })));
const root = projectPath([]);
type Row = ProjectMatch & { kind: AiProjectFileEntry["kind"] | "status" };

export function ProjectFilesTab({ projectId, directory, active, onExpandPanel, slot, paneId }: {
  slot: FileDraftSlot; paneId: string; projectId: string; directory: string; active: boolean; onExpandPanel: () => void;
}) {
  const draftKey = (key: string) => paneId + ":" + JSON.stringify([projectId, directory, key]);
  const [files, setFiles] = useState<ProjectPath[]>(() => slot.entries().flatMap(([key, draft]) =>
    key.startsWith(paneId + ":") && draft.source.kind === "project" && draft.source.projectId === projectId && draft.directory === directory
      ? [projectPath(draft.source.relativePath)] : []));
  const [selected, select] = useState(files[0]?.key ?? "");
  const [folders, setFolders] = useState<ProjectPath[]>([]);
  const [search, setSearch] = useState("");
  const [term, setTerm] = useState("");
  const [mode, setMode] = useState<"name" | "content" | null>(null);
  const input = useRef<HTMLInputElement>(null);
  const focusSearch = useRef(false);
  const [actions, setActions] = useState<HTMLDivElement | null>(null);
  const startSearch = (next: "name" | "content") => {
    focusSearch.current = true;
    setMode(next);
    setCursor(0);
  };
  const placeholder = mode === "content" ? "搜索文件内容" : "搜索文件";
  const [cursor, setCursor] = useState(0);
  const viewport = useRef<HTMLDivElement>(null);
  const client = useQueryClient();
  const [treeWidth] = useState(() => typeof document === "undefined" ? undefined :
    getComputedStyle(document.documentElement).getPropertyValue("--ai-chat-project-tree-width").trim() || undefined);
  const panes = useEditorPanes(files.map(file => file.key), selected, select);
  const [fileStates, setFileStates] = useState<Record<string, EditorStatus>>({});
  const onStatus = useCallback((key: string, state: EditorStatus) => {
    setFileStates(current => current[key] === state ? current : { ...current, [key]: state });
  }, []);
  const status = () => files.map(({ key }) => {
    const draft = slot.forKey(draftKey(key)).get();
    return draft?.saving ? "saving" : draft ? "dirty" : fileStates[key] ?? "loading";
  }).join(",");
  const statuses = useSyncExternalStore(slot.subscribe, status, status).split(",");
  const expanded = useMemo(() => new Set(folders.map(folder => folder.key)), [folders]);
  const locations = [root, ...folders];
  const queries = useQueries({
    queries: locations.map(({ parts, key }) => ({
      queryKey: ["ai", "project-files", projectId, directory, key],
      queryFn: () => commandData(commands.listAiProjectFiles({ projectId, relativePath: parts })),
      enabled: active && !search.trim(), staleTime: Infinity, gcTime: 0, retry: false,
    })),
  });
  useEffect(() => {
    const timer = setTimeout(() => setTerm(search.trim()), 250);
    return () => clearTimeout(timer);
  }, [search]);
  const searching = !!search.trim();
  const pattern = useMemo(() => term ? new RegExp("(" + term.replace(/[.*+?^{}$()|[\]\\]/g, "\\$&") + ")", "iu") : null, [term]);
  const highlight = (text: string) => searching && pattern
    ? text.split(pattern).map((part, i) => i % 2 ? <mark key={i}>{part}</mark> : part)
    : text;
  const queryKey = useMemo(() => ["ai", "project-search", projectId, directory, mode, term], [projectId, directory, mode, term]);
  const results = useQuery({
    queryKey, enabled: active && searching && term === search.trim(), gcTime: 0, retry: false, staleTime: Infinity,
    queryFn: ({ signal }) => searchProject(projectId, term, mode === "content", signal,
      partial => client.setQueryData(queryKey, partial)),
  });
  useEffect(() => {
    if (!active || search.trim() !== term) void client.cancelQueries({ queryKey });
  }, [active, search, term, queryKey, client]);
  const listings = new Map(locations.map((location, index) => [location.key, queries[index]]));
  const rows: Row[] = [];
  function append(location: ProjectPath) {
    const query = listings.get(location.key);
    if (!query?.data?.length) {
      const title = query?.isError ? errorMessage(query.error) : query?.isFetching ? "正在读取目录…" : "空目录";
      rows.push({ ...location, title, key: "status:" + location.key, kind: "status" });
      return;
    }
    for (const { name, kind } of query.data) {
      const row = { ...projectPath([...location.parts, name]), kind };
      rows.push(row);
      if (kind === "directory" && expanded.has(row.key)) append(row);
    }
  }
  if (!searching) append(root);
  else if (term === search.trim()) {
    for (const match of results.data?.matches ?? []) rows.push({ ...match, kind: "file" });
  }
  const virtual = useVirtualizer({
    count: rows.length, getScrollElement: () => viewport.current, estimateSize: () => searching ? 48 : 28,
    getItemKey: index => rows[index]!.key,
  });
  const toggle = (key: string) => {
    const node = rows.find(row => row.key === key);
    if (node?.kind !== "directory") return;
    setFolders(current => expanded.has(key)
      ? current.filter(({ parts }) => !node.parts.every((part, index) => parts[index] === part))
      : [...current, projectPath(node.parts)]);
  };
  const open = (row: Row) => {
    if (row.kind !== "file") return;
    setFiles(current => current.some(file => file.key === row.key) ? current : [...current, projectPath(row.parts)]);
    select(row.key);
    onExpandPanel();
  };
  const close = (key: string) => slot.leave(() => {
    const remaining = files.filter(file => file.key !== key);
    setFiles(remaining);
    setFileStates(current => {
      const next = { ...current };
      delete next[key];
      return next;
    });
    if (selected === key) select(remaining[Math.max(0, files.findIndex(file => file.key === key) - 1)]?.key ?? "");
  }, draftKey(key));
  const keyboard = (event: React.KeyboardEvent) => {
    const index = Math.min(cursor, rows.length - 1);
    const row = rows[index];
    if (!row) return;
    let next = index;
    switch (event.key) {
      case "ArrowDown": next = Math.min(index + 1, rows.length - 1); break;
      case "ArrowUp": next = Math.max(0, index - 1); break;
      case "Home": next = 0; break;
      case "End": next = rows.length - 1; break;
      case "ArrowRight":
        if (row.kind === "directory") {
          if (expanded.has(row.key)) next++;
          else toggle(row.key);
        }
        break;
      case "ArrowLeft":
        if (expanded.has(row.key)) toggle(row.key);
        else if (!searching) next = Math.max(0, rows.findIndex(item => item.key === JSON.stringify(row.parts.slice(0, -1))));
        break;
      case "Enter": case " ": if (row.kind === "directory") toggle(row.key); else open(row); break;
      default: return;
    }
    event.preventDefault();
    setCursor(next);
    virtual.scrollToIndex(next, { align: "auto" });
  };
  const loading = searching && (results.isFetching || term !== search.trim());
  return <ResizablePanelGroup className="ai-project-panel" orientation="horizontal">
    <ResizablePanel defaultSize={treeWidth} minSize="12%" id="project-tree">
      <section className="ai-project-panel__tree" aria-label="项目目录">
        <header className="ai-project-panel__bar">
          <span title={directory}>{directory}</span>
          <DropdownMenu>
            <DropdownMenuTrigger asChild>
              <button type="button" className="icon-button" title="更多" aria-label="项目目录更多操作">
                <Ellipsis size={16} aria-hidden="true" />
              </button>
            </DropdownMenuTrigger>
            <DropdownMenuContent align="end" onCloseAutoFocus={event => {
              if (!focusSearch.current) return;
              focusSearch.current = false;
              event.preventDefault();
              input.current?.focus();
            }}>
              <DropdownMenuItem disabled={loading || queries.some(query => query.isFetching)} onSelect={() => {
                if (searching) void results.refetch();
                else for (const query of queries) void query.refetch();
              }}><RefreshCw size={15} />刷新</DropdownMenuItem>
              <DropdownMenuItem onSelect={() => startSearch("name")}><Search size={15} />搜索文件</DropdownMenuItem>
              <DropdownMenuItem onSelect={() => startSearch("content")}><FileSearch size={15} />搜索文件内容</DropdownMenuItem>
            </DropdownMenuContent>
          </DropdownMenu>
        </header>
        {mode && <div className="project-search">
          <label className="search-field feature-sidebar-search"><Search size={15} aria-hidden="true" />
            <input ref={input} type="search" aria-label={placeholder} placeholder={placeholder}
              onKeyDown={event => {
                if (event.key !== "Escape" || event.nativeEvent.isComposing) return;
                event.preventDefault();
                event.stopPropagation();
                setSearch(""); setMode(null); setCursor(0);
              }}
              value={search} onChange={event => { setSearch(event.target.value); setCursor(0); }} />
            {search && <button type="button" className="icon-button feature-sidebar-search__clear" aria-label="清空搜索"
              onClick={() => { setSearch(""); setCursor(0); input.current?.focus(); }}><X size={14} /></button>}
          </label>
          {searching && <small role="status">
            {loading ? "正在查找…" : results.isError ? errorMessage(results.error) : rows.length + " 个匹配文件"}
            {!!results.data?.skipped && " · 已跳过 " + results.data.skipped + " 个不可读、非文本或超限项"}
            {!!results.data?.failed && " · " + results.data.failed + " 个目录未完整搜索"}
          </small>}
        </div>}
        <div ref={viewport} className="ai-project-panel__tree-viewport" tabIndex={0} role="tree" aria-label="项目文件"
          onKeyDown={keyboard} aria-activedescendant={rows.length ? "project-row-" + Math.min(cursor, rows.length - 1) : undefined}>
          <TreeProvider expandedIds={expanded} onToggle={toggle} selectedIds={[selected]} selectable={false}
            onSelectionChange={() => undefined} showLines={false} indent={16}>
            <TreeView style={{ height: virtual.getTotalSize(), position: "relative" }}>
              {virtual.getVirtualItems().map(item => {
                const row = rows[item.index]!;
                const folder = row.kind === "directory";
                const disabled = row.kind === "unavailable" || row.kind === "status";
                const Icon = folder ? expanded.has(row.key) ? FolderOpen : Folder : File;
                const level = searching ? 0 : Math.max(0, row.parts.length - 1);
                return <TreeNode key={row.key} nodeId={row.key} level={level}
                  style={{ position: "absolute", width: "100%", transform: "translateY(" + item.start + "px)" }}>
                  <TreeNodeTrigger
                    {...(row.kind === "file" ? fileDrag(row.title, () => scopedFile(row.title, {
                      kind: "project", projectId, relativePath: row.parts,
                    })) : {})}
                    role="treeitem" aria-level={level + 1} aria-selected={row.key === selected}
                    aria-expanded={folder ? expanded.has(row.key) : undefined} aria-disabled={disabled}
                    id={"project-row-" + item.index} data-cursor={Math.min(cursor, rows.length - 1) === item.index}
                    className="project-tree-row" title={row.parts.join("/") + (row.excerpt ? "\n" + row.excerpt : "")}
                    onClick={() => { setCursor(item.index); open(row); }}>
                    {!searching && <TreeExpander hasChildren={folder} />}
                    {row.kind !== "status" && <TreeIcon icon={<Icon size={16} aria-hidden="true" />} />}
                    <TreeLabel>{highlight(row.title)}{searching && <small>
                      {row.line && <>{row.line} · {highlight(row.excerpt ?? "")} · </>}{highlight(row.parts.join("/"))}
                    </small>}</TreeLabel>
                  </TreeNodeTrigger>
                </TreeNode>;
              })}
            </TreeView>
          </TreeProvider>
        </div>
      </section>
    </ResizablePanel>
    {files.length > 0 && <>
      <ResizableHandle className="editor-panes__divider" />
      <ResizablePanel minSize="15%" id="project-editors">
        <section className="ai-project-panel__preview" aria-label="项目文件编辑器">
          <div className="project-editor-tabs">
            <EditorTabs tabs={files.map((file, index) => ({ key: file.key, name: file.title, path: file.parts.join("/"),
              loadAttachment: () => scopedFile(file.title, { kind: "project", projectId, relativePath: file.parts }),
              status: statuses[index] as EditorStatus }))} active={selected} select={select} close={close} />
            <div className="text-editor__actions" ref={setActions} />
            <div className="text-editor__actions">{panes.actions}</div>
          </div>
          {active && panes.render(key => {
            const file = files.find(file => file.key === key);
            return file && <Suspense fallback={<p role="status">正在加载文件…</p>}>
              <ProjectFilePreview actionsTarget={selected === key ? actions : null} key={file.key} onStatus={onStatus} slot={slot.forKey(draftKey(key))}
                projectId={projectId} file={file} directory={directory} />
            </Suspense>;
          })}
        </section>
      </ResizablePanel>
    </>}
  </ResizablePanelGroup>;
}
