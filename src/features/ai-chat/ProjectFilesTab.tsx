import { useQueries } from "@tanstack/react-query";
import ConfigProvider from "antd/es/config-provider";
import Tree from "antd/es/tree";
import { ChevronRight, File, Folder, FolderOpen, RefreshCw, X } from "lucide-react";
import { lazy, Suspense, useEffect, useMemo, useRef, useState } from "react";
import { commands, type AiProjectFileEntry } from "../../lib/ipc/bindings";
import { commandData, errorMessage } from "../local-terminal/ipc";

const ProjectFilePreview = lazy(() => import("./ProjectFilePreview").then((module) => ({ default: module.ProjectFilePreview })));
const root = { key: "[]", parts: [] as string[] };
const maxExpandedFolders = 12;

type ProjectPath = { key: string; parts: string[] };
type FileNode = ProjectPath & {
  kind: AiProjectFileEntry["kind"] | "status";
  title: string;
  isLeaf: boolean;
  disabled?: boolean;
  children?: FileNode[] | undefined;
};

const treeTheme = {
  token: {
    motion: false,
    colorText: "var(--foreground)",
    colorBgContainer: "var(--split-pane-sidebar-background)",
    fontFamily: "var(--font-sans)",
  },
  components: {
    Tree: {
      titleHeight: 28,
      indentSize: 16,
      nodeHoverBg: "var(--split-pane-item-hover)",
      nodeSelectedBg: "var(--split-pane-item-selected)",
      nodeSelectedColor: "var(--foreground)",
    },
  },
};

export function ProjectFilesTab({ projectId, directory, active, onExpandPanel }: {
  projectId: string;
  directory: string;
  active: boolean;
  onExpandPanel: () => void;
}) {
  const [folders, setFolders] = useState<ProjectPath[]>([]);
  const [selectedKey, setSelectedKey] = useState("");
  const [openFile, setOpenFile] = useState<FileNode | null>(null);
  const [limitReached, setLimitReached] = useState(false);
  const [height, setHeight] = useState(0);
  const viewport = useRef<HTMLDivElement>(null);
  const activeKey = useRef<React.Key | null>(null);

  useEffect(() => {
    const view = viewport.current;
    if (!view || !active) return;
    const updateHeight = () => setHeight(view.clientHeight);
    updateHeight();
    const observer = new ResizeObserver(updateHeight);
    observer.observe(view);
    return () => observer.disconnect();
  }, [active]);

  const locations = useMemo(() => [root, ...folders], [folders]);
  const queries = useQueries({
    queries: locations.map(({ parts, key }) => ({
      queryKey: ["ai", "project-files", projectId, directory, key],
      queryFn: () => commandData(commands.listAiProjectFiles({ projectId, relativePath: parts })),
      enabled: active,
      staleTime: Infinity,
      gcTime: 0,
      retry: false,
    })),
  });
  const listings = new Map(locations.map((location, index) => [location.key, queries[index]]));
  const nodesByKey = new Map<string, FileNode>();
  const expandEntries = (location: ProjectPath): FileNode[] | undefined => {
    const query = listings.get(location.key);
    if (!query) return undefined;
    if (query.isFetching || query.isError || !query.data?.length) {
      const title = query.isFetching ? "正在读取目录…" : query.isError ? errorMessage(query.error) : "空目录";
      return [{ ...location, title, kind: "status", key: "status:" + location.key, isLeaf: true, disabled: true }];
    }
    return query.data.map(({ name, kind }) => {
      const parts = [...location.parts, name];
      const key = JSON.stringify(parts);
      const node: FileNode = { key, parts, title: name, kind, isLeaf: kind !== "directory", disabled: kind === "unavailable" };
      nodesByKey.set(key, node);
      if (kind === "directory") node.children = expandEntries(node);
      return node;
    });
  };

  const open = (node?: FileNode) => {
    if (node?.kind !== "file") return;
    setSelectedKey(node.key);
    setOpenFile(node);
    onExpandPanel();
  };

  return <div className="ai-project-panel" data-preview={Boolean(openFile)}>
    <section className="ai-project-panel__tree" aria-label="项目目录">
      <header className="ai-project-panel__bar">
        <FolderOpen size={16} aria-hidden="true" />
        <span title={directory}>{directory}</span>
        <button type="button" className="icon-button" aria-label="刷新项目目录" title="刷新项目目录"
          disabled={queries.some((query) => query.isFetching)}
          onClick={() => { for (const query of queries) void query.refetch(); }}>
          <RefreshCw size={15} aria-hidden="true" />
        </button>
      </header>
      {limitReached && <p className="ai-project-panel__message" role="status">可同时展开 {maxExpandedFolders} 个文件夹，请先收起部分文件夹。</p>}
      <div className="ai-project-panel__tree-viewport" ref={viewport}>
        <ConfigProvider theme={treeTheme}>
          <Tree<FileNode>
            aria-label="项目文件树"
            blockNode
            virtual
            height={height || 1}
            itemHeight={28}
            motion={null}
            expandAction="click"
            treeData={expandEntries(root) ?? []}
            expandedKeys={folders.map(({ key }) => key)}
            selectedKeys={selectedKey ? [selectedKey] : []}
            onExpand={(_, { expanded, node }) => {
              if (expanded && folders.length >= maxExpandedFolders) {
                setLimitReached(true);
                return;
              }
              setLimitReached(false);
              setFolders((current) => expanded
                ? [...current, { key: node.key, parts: node.parts }]
                : current.filter(({ parts }) => !node.parts.every((part, index) => parts[index] === part)));
            }}
            onSelect={(keys) => setSelectedKey(String(keys[0] ?? ""))}
            onActiveChange={(key) => { activeKey.current = key; }}
            onDoubleClick={(_, node) => open(node)}
            onKeyDown={(event) => {
              if (event.key === "Enter" && activeKey.current !== null) open(nodesByKey.get(String(activeKey.current)));
            }}
            switcherIcon={({ expanded }) => <ChevronRight size={14} className="ai-project-panel__chevron" data-expanded={expanded} aria-hidden="true" />}
            titleRender={(node) => {
              const Icon = node.kind === "directory" ? Folder : File;
              return <span className="ai-project-panel__file" title={node.kind === "unavailable" ? "此项目无法预览" : node.title}>
                {node.kind !== "status" && <Icon size={16} aria-hidden="true" />}
                <span>{node.title}</span>
              </span>;
            }}
          />
        </ConfigProvider>
      </div>
    </section>
    {openFile && <section className="ai-project-panel__preview" aria-label="项目文件预览">
      <header className="ai-project-panel__bar">
        <span title={openFile.parts.join("/")}>{openFile.title}</span>
        <button type="button" className="icon-button" aria-label="关闭文件预览" title="关闭文件预览"
          onClick={() => setOpenFile(null)}><X size={16} aria-hidden="true" /></button>
      </header>
      {active && <Suspense fallback={<p className="ai-project-panel__message" role="status">正在加载文件预览…</p>}>
        <ProjectFilePreview key={openFile.key} projectId={projectId} file={openFile} directory={directory} />
      </Suspense>}
    </section>}
  </div>;
}
