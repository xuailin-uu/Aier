import { useWorkspaceVisible } from "../../lib/workspace-resources";
import { useChatOwner } from "./chat-view";
import {
  closestCenter,
  pointerWithin,
  useDroppable,
  type CollisionDetection,
  type DragEndEvent,
  type DragStartEvent,
} from "@dnd-kit/core";
import { DragDropContext, useSortableDrag } from "../../components/ui/DragDrop";
import {
  SortableContext,
  verticalListSortingStrategy,
} from "@dnd-kit/sortable";
import { useQuery } from "@tanstack/react-query";
import { useVirtualizer } from "@tanstack/react-virtual";
import Skeleton from "antd/es/skeleton";
import {
  CalendarClock,
  Check,
  ChevronRight,
  Copy,
  Folder,
  FolderMinus,
  FolderOpen,
  FolderPlus,
  GitBranch,
  LoaderCircle,
  MessageSquarePlus,
  MessageSquareText,
  MoreHorizontal,
  Palette,
  PanelLeftClose,
  PanelLeftOpen,
  Pencil,
  Pin,
  PinOff,
  Search,
  Trash2,
  Bot,
  X,
  type LucideIcon,
} from "lucide-react";
import {
  useEffect,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
  type FormEvent,
  type ReactNode,
  type UIEvent,
} from "react";
import { AlertDialog, Dialog } from "radix-ui";
import { toast } from "sonner";
import { RemoteProjectFolderDialog } from "./RemoteProjectFolderDialog";
import { threadReferenceLink } from "./thread-references";

import {
  showSaveSuccessToast,
  ToggleGroup,
  ToggleGroupItem,
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
  ContextMenu,
  ContextMenuContent,
  ContextMenuItem,
  ContextMenuCheckboxItem,
  ContextMenuSeparator,
  ContextMenuSub,
  ContextMenuSubContent,
  ContextMenuSubTrigger,
  ContextMenuTrigger,
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuCheckboxItem,
  DropdownMenuSeparator,
  DropdownMenuSub,
  DropdownMenuSubContent,
  DropdownMenuSubTrigger,
  DropdownMenuTrigger,
} from "../../components/ui";
import {
  commands,
  type AiChatConversation,
  type AiChatGroup,
  type CreateAiChatGroupRequest,
  type AiModel,
} from "../../lib/ipc/bindings";
import { commandData, errorMessage } from "../local-terminal/ipc";
import {
  conversationBatch,
  conversationContainerId,
  groupConversationDates,
  localConversationMatches,
  moveConversationInOrders,
  orderConversations,
  sortConversationGroups,
  ungroupedContainerId,
} from "./sidebar-model";
import { projectColorOptions, useAiChatSidebarStore, type AiChatProjectColor } from "./sidebar-store";
import "./team/navigation.css";
import { GeneratedImageSidebarSection } from "./GeneratedImageHistory";

type SidebarRow =
  | {
      kind: "section";
      id: string;
      title: string;
      expanded: boolean;
      acceptsUngroupedDrop: boolean;
    }
  | {
      kind: "group";
      id: string;
      group: AiChatGroup;
      expanded: boolean;
      searchContext: boolean;
    }
  | {
      kind: "conversation";
      id: string;
      conversation: AiChatConversation;
      depth: 0 | 1;
    }
  | { kind: "showMore"; id: string; label: string; depth: 0 | 1; nextLimit: number }
  | { kind: "ungroupedDrop"; id: string }
  | { kind: "empty"; id: string; message: string };

type MenuSpec =
  | {
      kind: "item";
      id: string;
      label: string;
      icon?: LucideIcon;
      checked?: boolean;
      color?: AiChatProjectColor;
      disabled?: boolean;
      destructive?: boolean;
      action: () => void;
    }
  | { kind: "separator"; id: string }
  | { kind: "submenu"; id: string; label: string; icon?: LucideIcon; children: MenuSpec[] };

type RenameTarget =
  | { kind: "conversation"; value: AiChatConversation }
  | { kind: "group"; value: AiChatGroup };
type DeleteTarget =
  | { kind: "conversation"; value: AiChatConversation }
  | { kind: "group"; value: AiChatGroup };

export type TeamView = "projects" | "rooms" | "members";

export type AiChatSidebarProps = {
  teamView: TeamView;
  onTeamSearch?: (query: string) => void;
  onTeamView: (view: TeamView) => void;
  teamMount: (node: HTMLDivElement | null) => void;
  groups: AiChatGroup[];
  conversations: AiChatConversation[];
  models: AiModel[];
  selectedId: string | null;
  activeConversationIds: ReadonlySet<string>;
  awaitingInputConversationIds?: ReadonlySet<string>;
  creatingConversation: boolean;
  hasMoreConversations: boolean;
  loadingConversations: boolean;
  loadingMoreConversations: boolean;
  onOpenProject: (project: AiChatGroup) => void;
  onSelect: (conversation: AiChatConversation) => void;
  onLoadMoreConversations: () => Promise<void>;
  onCreateConversation: (groupId: string | null) => Promise<AiChatConversation | null>;
  onBranchConversation: (conversation: AiChatConversation) => Promise<void>;
  onRenameConversation: (conversation: AiChatConversation, title: string) => Promise<void>;
  onDeleteConversation: (conversation: AiChatConversation) => Promise<void>;
  onSetConversationPinned: (
    conversation: AiChatConversation,
    pinned: boolean,
  ) => Promise<AiChatConversation>;
  onMoveConversation: (
    conversation: AiChatConversation,
    groupId: string | null,
  ) => Promise<AiChatConversation>;
  onCreateGroup: (request: CreateAiChatGroupRequest) => Promise<AiChatGroup>;
  onDetachDirectory: (group: AiChatGroup) => Promise<void>;
  onRenameGroup: (group: AiChatGroup, name: string) => Promise<void>;
  onDeleteGroup: (group: AiChatGroup) => Promise<void>;
  onRefresh: () => Promise<void>;
  onOpenSchedules: () => void;
  schedulesActive: boolean;
  schedulesRunning: boolean;
  onOpenCreations: () => void;
  creationsActive: boolean;
  onError: (error: unknown) => void;
};

function useDebouncedValue(value: string, delay: number): string {
  const [debounced, setDebounced] = useState(value);
  useEffect(() => {
    const timeout = window.setTimeout(() => setDebounced(value), delay);
    return () => window.clearTimeout(timeout);
  }, [delay, value]);
  return debounced;
}

const conversationSkeletonWidths = [
  "78%",
  "91%",
  "68%",
  "84%",
  "73%",
  "88%",
] as const;

function ConversationListSkeleton({
  compact = false,
}: {
  compact?: boolean;
}) {
  const widths = compact
    ? conversationSkeletonWidths.slice(0, 2)
    : conversationSkeletonWidths;
  const label = compact ? "正在加载更多会话" : "正在加载会话";

  return (
    <div
      className={`ai-chat-sidebar__skeleton${compact ? " ai-chat-sidebar__skeleton--compact" : ""}`}
      role="status"
    >
      <span className="sr-only">{label}</span>
      {widths.map((width, index) => (
        <div className="ai-chat-sidebar__skeleton-row" key={`${width}-${index}`}>
          <Skeleton.Input active block size="small" style={{ width }} />
        </div>
      ))}
    </div>
  );
}

const sidebarCollisionDetection: CollisionDetection = (args) => {
  const pointerCollisions = pointerWithin(args);
  return pointerCollisions.length > 0 ? pointerCollisions : closestCenter(args);
};

function groupNameError(name: string, groups: readonly AiChatGroup[], excludedId?: string): string | null {
  const trimmed = name.trim();
  if (!trimmed) return "项目名称不能为空。";
  if ([...trimmed].length > 80 || [...trimmed].some((character) => /\p{Cc}/u.test(character))) {
    return "项目名称不能超过 80 个字符或包含控制字符。";
  }
  const duplicate = groups.some(
    (group) =>
      group.id !== excludedId && group.name.trim().toLocaleLowerCase() === trimmed.toLocaleLowerCase(),
  );
  return duplicate ? "已存在同名项目。" : null;
}

export function AiChatSidebar({
  teamView, onTeamView, teamMount, onTeamSearch,
  groups,
  conversations,
  models,
  selectedId,
  activeConversationIds,
  awaitingInputConversationIds,
  creatingConversation,
  hasMoreConversations,
  loadingConversations: refreshingConversations,
  loadingMoreConversations,
  onSelect,
  onLoadMoreConversations,
  onCreateConversation,
  onBranchConversation,
  onRenameConversation,
  onDeleteConversation,
  onSetConversationPinned,
  onMoveConversation,
  onCreateGroup,
  onOpenProject,
  onDetachDirectory,
  onRenameGroup,
  onDeleteGroup,
  onRefresh,
  onOpenSchedules,
  schedulesActive,
  schedulesRunning,
  onOpenCreations,
  creationsActive,
  onError,
}: AiChatSidebarProps) {
  const loadingConversations = refreshingConversations && conversations.length === 0;
  const scrollRef = useRef<HTMLDivElement>(null);
  const searchInputRef = useRef<HTMLInputElement>(null);
  const searchTriggerRef = useRef<HTMLButtonElement>(null);
  const newProjectTriggerRef = useRef<HTMLButtonElement>(null);
  const focusSearchOnExpandRef = useRef(false);
  const restoreSearchTriggerFocusRef = useRef(false);
  const expandedForSelectionRef = useRef<string | null>(null);
  const [conversationLimits, setConversationLimits] = useState<Record<string, number>>({});
  const [search, setSearch] = useState("");
  const [searchOpen, setSearchOpen] = useState(false);
  const [openMenu, setOpenMenu] = useState<string | null>(null);
  const [draggedId, setDraggedId] = useState<string | null>(null);
  const [dropBusy, setDropBusy] = useState(false);
  const [groupDialog, setGroupDialog] = useState<{ mode: "create" } | { mode: "bind"; group: AiChatGroup } | null>(null);
  const [renameTarget, setRenameTarget] = useState<RenameTarget | null>(null);
  const [deleteTarget, setDeleteTarget] = useState<DeleteTarget | null>(null);
  const [dialogError, setDialogError] = useState<string | null>(null);
  const [dialogBusy, setDialogBusy] = useState(false);
  const [listVisible, setListVisible] = useState(false);
  useChatOwner(!!groupDialog || !!renameTarget || !!deleteTarget || dialogBusy || !!draggedId || dropBusy || !!search);
  const visible = useWorkspaceVisible();
  const debouncedSearch = useDebouncedValue(search.trim(), 180);
  useEffect(() => {
    onTeamSearch?.(searchOpen && teamView !== "projects" ? search.trim() : "");
  }, [onTeamSearch, search, searchOpen, teamView]);
  const collapsed = useAiChatSidebarStore((state) => state.collapsed);
  const setCollapsed = useAiChatSidebarStore((state) => state.setCollapsed);
  useEffect(() => {
    if (collapsed || (!focusSearchOnExpandRef.current && !searchOpen)) return;
    focusSearchOnExpandRef.current = false;
    searchInputRef.current?.focus();
  }, [collapsed, searchOpen]);
  useLayoutEffect(() => {
    if (searchOpen || !restoreSearchTriggerFocusRef.current) return;
    restoreSearchTriggerFocusRef.current = false;
    searchTriggerRef.current?.focus();
  }, [searchOpen]);
  const expandedGroups = useAiChatSidebarStore((state) => state.expandedGroups);
  const setGroupExpanded = useAiChatSidebarStore((state) => state.setGroupExpanded);
  const expandedDates = useAiChatSidebarStore((state) => state.expandedDates);
  const setDateExpanded = useAiChatSidebarStore((state) => state.setDateExpanded);
  const groupColors = useAiChatSidebarStore((state) => state.groupColors);
  const setGroupColor = useAiChatSidebarStore((state) => state.setGroupColor);
  const pinnedGroups = useAiChatSidebarStore((state) => state.pinnedGroups);
  const setGroupPinned = useAiChatSidebarStore((state) => state.setGroupPinned);
  const conversationOrders = useAiChatSidebarStore((state) => state.conversationOrders);
  const setConversationOrders = useAiChatSidebarStore((state) => state.setConversationOrders);
  const removeGroupMetadata = useAiChatSidebarStore((state) => state.removeGroup);
  const backendSearch = useQuery({
    queryKey: ["ai", "chat", "search", debouncedSearch],
    enabled: visible && teamView === "projects" && debouncedSearch.length >= 2,
    queryFn: () =>
      commandData(commands.searchAiChatConversations({ query: debouncedSearch, limit: 200 })),
    staleTime: 0,
  });
  useEffect(() => {
    if (backendSearch.error) onError(backendSearch.error);
  }, [backendSearch.error, onError]);
  const groupsById = useMemo(() => new Map(groups.map((group) => [group.id, group])), [groups]);
  const modelsById = useMemo(() => new Map(models.map((model) => [model.id, model])), [models]);
  const conversationsById = useMemo(
    () => new Map(conversations.map((conversation) => [conversation.id, conversation])),
    [conversations],
  );
  const selectedGroupId = selectedId
    ? conversationsById.get(selectedId)?.groupId ?? null
    : null;
  const pinnedGroupIds = useMemo(
    () => new Set(Object.entries(pinnedGroups).filter(([, pinned]) => pinned).map(([id]) => id)),
    [pinnedGroups],
  );
  const sortedGroups = useMemo(
    () => sortConversationGroups(groups, pinnedGroupIds),
    [groups, pinnedGroupIds],
  );
  const conversationBuckets = useMemo(() => {
    const byGroup = new Map<string, AiChatConversation[]>();
    const ungrouped: AiChatConversation[] = [];
    const pinned: AiChatConversation[] = [];
    for (const conversation of conversations) {
      if (conversation.isPinned) {
        pinned.push(conversation);
      } else if (conversation.groupId) {
        const values = byGroup.get(conversation.groupId) ?? [];
        values.push(conversation);
        byGroup.set(conversation.groupId, values);
      } else {
        ungrouped.push(conversation);
      }
    }
    pinned.sort((left, right) => right.updatedAt.localeCompare(left.updatedAt));
    return { byGroup, pinned, ungrouped };
  }, [conversations]);
  const normalizedSearch = search.trim();
  const searchMode = normalizedSearch.length > 0;
  const searchResults = useMemo(() => {
    if (!searchMode) return conversations;
    const local = conversations.filter((conversation) =>
      localConversationMatches(conversation, normalizedSearch, groupsById, modelsById),
    );
    const backend = debouncedSearch === normalizedSearch ? (backendSearch.data ?? []) : [];
    const orderedIds = [...backend.map((conversation) => conversation.id), ...local.map((conversation) => conversation.id)];
    const resultById = new Map(
      [...local, ...backend].map((conversation) => [conversation.id, conversation]),
    );
    return [...new Set(orderedIds)].flatMap((id) => {
      const conversation = resultById.get(id);
      return conversation ? [conversation] : [];
    });
  }, [backendSearch.data, conversations, debouncedSearch, groupsById, modelsById, normalizedSearch, searchMode]);

  useEffect(() => {
    if (!selectedId) return;
    if (expandedForSelectionRef.current === selectedId) return;
    const selected = conversationsById.get(selectedId);
    if (!selected) return;
    expandedForSelectionRef.current = selectedId;
    if (selected.isPinned) {
      setDateExpanded("pinned", true);
      return;
    }
    if (selected.groupId) {
      setDateExpanded(pinnedGroupIds.has(selected.groupId) ? "pinned" : "projects", true);
      setGroupExpanded(selected.groupId, true);
      return;
    }
    const section = groupConversationDates([selected], new Date())[0];
    if (section) {
      setDateExpanded("recent", true);
      setDateExpanded(section.id, true);
    }
  }, [conversationsById, pinnedGroupIds, selectedId, setDateExpanded, setGroupExpanded]);

  const rows = useMemo<SidebarRow[]>(() => {
    const result: SidebarRow[] = [];
    const appendConversations = (items: AiChatConversation[], depth: 0 | 1) => {
      for (const conversation of items) {
        result.push({ kind: "conversation", id: `conversation:${conversation.id}`, conversation, depth });
      }
    };
    if (searchMode) {
      const ungrouped: AiChatConversation[] = [];
      const byGroup = new Map<string, AiChatConversation[]>();
      for (const conversation of searchResults) {
        if (!conversation.groupId) {
          ungrouped.push(conversation);
          continue;
        }
        const values = byGroup.get(conversation.groupId) ?? [];
        values.push(conversation);
        byGroup.set(conversation.groupId, values);
      }
      appendConversations(ungrouped, 0);
      for (const group of sortedGroups) {
        const values = byGroup.get(group.id) ?? [];
        if (!values.length) continue;
        result.push({ kind: "group", id: `search-group:${group.id}`, group, expanded: true, searchContext: true });
        appendConversations(values, 1);
      }
      if (!result.length) result.push({ kind: "empty", id: "search-empty", message: backendSearch.isFetching ? "正在搜索会话…" : "没有匹配的会话" });
      return result;
    }

    const appendSection = (id: string, title: string, defaultExpanded = true, acceptsUngroupedDrop = false) => {
      const expanded = expandedDates[id] ?? defaultExpanded;
      result.push({ kind: "section", id, title, expanded, acceptsUngroupedDrop });
      return expanded;
    };
    const appendBatch = (key: string, label: string, items: AiChatConversation[], depth: 0 | 1) => {
      const id = `show-more:${key}`;
      const { visible, nextLimit } = conversationBatch(items, selectedId, conversationLimits[id]);
      appendConversations(visible, depth);
      if (nextLimit !== null) result.push({ kind: "showMore", id, label, depth, nextLimit });
    };
    const appendGroup = (group: AiChatGroup) => {
      const expanded = expandedGroups[group.id] ?? false;
      result.push({ kind: "group", id: `group:${group.id}`, group, expanded, searchContext: false });
      if (expanded) {
        const items = orderConversations(conversationBuckets.byGroup.get(group.id) ?? [], conversationOrders[group.id]);
        appendBatch(`group:${group.id}`, group.name, items, 1);
      }
    };

    if (appendSection("pinned", "置顶")) {
      sortedGroups.filter((group) => pinnedGroupIds.has(group.id)).forEach(appendGroup);
      appendConversations(conversationBuckets.pinned, 0);
    }
    if (appendSection("projects", "项目")) {
      sortedGroups.filter((group) => !pinnedGroupIds.has(group.id)).forEach(appendGroup);
    }
    const recentExpanded = appendSection("recent", "最近", true, true);
    if (draggedId) result.push({ kind: "ungroupedDrop", id: "ungrouped-drop" });
    if (recentExpanded) {
      const ungrouped = orderConversations(conversationBuckets.ungrouped, conversationOrders[ungroupedContainerId]);
      for (const section of groupConversationDates(ungrouped, new Date())) {
        if (appendSection(section.id, section.label, section.defaultExpanded, true)) {
          appendBatch(section.id, section.label, section.sessions, 0);
        }
      }
      if (!conversations.length) result.push({ kind: "empty", id: "conversation-empty", message: "还没有会话" });
    }
    return result;
  }, [backendSearch.isFetching, conversationBuckets, conversationLimits, conversationOrders, conversations.length, draggedId, expandedDates, expandedGroups, pinnedGroupIds, searchMode, searchResults, selectedId, sortedGroups]);

  useLayoutEffect(() => {
    const element = scrollRef.current;
    if (!element || collapsed) {
      setListVisible(false);
      return;
    }
    const updateVisibility = () => {
      const visible = element.clientWidth > 0 && element.clientHeight > 0;
      setListVisible((current) => current === visible ? current : visible);
    };
    updateVisibility();
    const observer = new ResizeObserver(updateVisibility);
    observer.observe(element);
    return () => observer.disconnect();
  }, [collapsed]);

  const virtualizer = useVirtualizer({
    enabled: listVisible && !collapsed && !loadingConversations,
    count: rows.length,
    getScrollElement: () => scrollRef.current,
    getItemKey: (index) => rows[index]?.id ?? index,
    estimateSize: (index) => rows[index]?.kind === "conversation" ? 34 : 32,
    overscan: 10,
  });
  const virtualRows = virtualizer.getVirtualItems();
  const handleConversationScroll = (event: UIEvent<HTMLDivElement>) => {
    if (
      searchMode ||
      refreshingConversations ||
      loadingMoreConversations ||
      !hasMoreConversations
    ) return;
    const element = event.currentTarget;
    if (element.scrollHeight - element.scrollTop - element.clientHeight < 200) {
      void onLoadMoreConversations();
    }
  };
  useLayoutEffect(() => {
    const element = scrollRef.current;
    if (!listVisible || !element || loadingConversations) return;
    const frame = window.requestAnimationFrame(() => {
      const maximumScrollTop = Math.max(0, virtualizer.getTotalSize() - element.clientHeight);
      if (element.scrollTop > maximumScrollTop) element.scrollTop = maximumScrollTop;
      virtualizer.measure();
    });
    return () => window.cancelAnimationFrame(frame);
  }, [listVisible, loadingConversations, rows.length, virtualizer]);
  const sortableIds = useMemo(
    () => rows.filter((row): row is Extract<SidebarRow, { kind: "conversation" }> => row.kind === "conversation").map((row) => row.id),
    [rows],
  );

  const closeMenuAndRun = (action: () => void | Promise<unknown>) => {
    setOpenMenu(null);
    void Promise.resolve(action()).catch(onError);
  };

  const closeSearch = () => {
    restoreSearchTriggerFocusRef.current = true;
    setSearch("");
    setSearchOpen(false);
  };

  const updateOrdersAfterMove = (
    conversation: AiChatConversation,
    targetGroupId: string | null,
    targetConversationId: string | null,
    targetPosition: "before" | "after" = "before",
  ) => {
    const sourceContainer = conversationContainerId(conversation.groupId);
    const targetContainer = conversationContainerId(targetGroupId);
    const sourceValues = conversations.filter((item) => item.groupId === conversation.groupId);
    const targetValues = conversations.filter((item) => item.groupId === targetGroupId);
    setConversationOrders(
      moveConversationInOrders(
        conversationOrders,
        conversation.id,
        sourceContainer,
        targetContainer,
        targetConversationId,
        sourceValues,
        targetValues,
        targetPosition,
      ),
    );
  };

  const moveFromMenu = async (conversation: AiChatConversation, groupId: string | null) => {
    if (conversation.groupId === groupId) return;
    await onMoveConversation(conversation, groupId);
    updateOrdersAfterMove(conversation, groupId, null);
  };

  const conversationMenu = (conversation: AiChatConversation): MenuSpec[] => {
    const items: MenuSpec[] = [
      { kind: "item", id: "copy-id", label: "复制会话ID", icon: Copy, action: () => closeMenuAndRun(async () => {
        try {
          await navigator.clipboard.writeText(threadReferenceLink(conversation.id));
          toast.success("已复制会话 ID，可粘贴到其他会话中引用");
        } catch {
          toast.error("无法复制会话 ID，请检查剪贴板权限");
        }
      }) },
      { kind: "item", id: "branch", label: "创建分支聊天", icon: GitBranch, disabled: creatingConversation, action: () => closeMenuAndRun(() => onBranchConversation(conversation)) },
      { kind: "item", id: "rename", label: "重命名", icon: Pencil, action: () => setRenameTarget({ kind: "conversation", value: conversation }) },
      { kind: "item", id: "pin", label: conversation.isPinned ? "取消置顶" : "置顶", icon: conversation.isPinned ? PinOff : Pin, action: () => closeMenuAndRun(() => onSetConversationPinned(conversation, !conversation.isPinned)) },
    ];
    if (sortedGroups.length > 0) {
      items.push({
        kind: "submenu",
        id: "move",
        label: "移动至项目",
        icon: Folder,
        children: sortedGroups.map<MenuSpec>((group) => ({ kind: "item", id: group.id, label: group.name, checked: conversation.groupId === group.id, action: () => closeMenuAndRun(() => moveFromMenu(conversation, group.id)) })),
      });
    }
    if (conversation.groupId) {
      items.push({ kind: "item", id: "remove-group", label: "移出项目", icon: FolderMinus, action: () => closeMenuAndRun(() => moveFromMenu(conversation, null)) });
    }
    items.push(
      { kind: "separator", id: "danger" },
      { kind: "item", id: "delete", label: "删除会话", icon: Trash2, destructive: true, action: () => setDeleteTarget({ kind: "conversation", value: conversation }) },
    );
    return items;
  };

  const createProjectConversation = (groupId: string) => closeMenuAndRun(async () => {
    const created = await onCreateConversation(groupId);
    if (created) setGroupExpanded(groupId, true);
  });

  const groupMenu = (group: AiChatGroup): MenuSpec[] => [
    {
      kind: "item",
      id: "create-conversation",
      label: "新建会话",
      icon: MessageSquarePlus,
      disabled: creatingConversation,
      action: () => createProjectConversation(group.id),
    },
    ...(group.remoteProjectDirectory ? [] : !group.projectDirectory ? [{
      kind: "item" as const, id: "directory", label: "设置本地目录", icon: FolderPlus,
      action: () => { setDialogError(null); setOpenMenu(null); setGroupDialog({ mode: "bind", group }); },
    }] : [{
      kind: "item" as const, id: "detach-directory", label: "移除目录关联", icon: Folder,
      action: () => closeMenuAndRun(() => onDetachDirectory(group)),
    }]),
    { kind: "separator", id: "manage" },
    { kind: "item", id: "rename", label: "重命名", icon: Pencil, action: () => setRenameTarget({ kind: "group", value: group }) },
    {
      kind: "submenu",
      id: "color",
      label: "修改颜色",
      icon: Palette,
      children: projectColorOptions.map(({ value: color, label }) => ({
        kind: "item" as const,
        id: color,
        label,
        checked: (groupColors[group.id] ?? "none") === color,
        color,
        action: () => {
          setGroupColor(group.id, color);
          setOpenMenu(null);
        },
      })),
    },
    { kind: "item", id: "pin", label: pinnedGroups[group.id] ? "取消置顶" : "置顶项目", icon: pinnedGroups[group.id] ? PinOff : Pin, action: () => { setGroupPinned(group.id, !pinnedGroups[group.id]); setOpenMenu(null); } },
    { kind: "separator", id: "danger" },
    { kind: "item", id: "delete", label: "移除项目", icon: Trash2, destructive: true, action: () => setDeleteTarget({ kind: "group", value: group }) },
  ];

  const handleDragStart = ({ active }: DragStartEvent) => {
    const id = active.data.current?.conversationId;
    if (typeof id === "string") {
      setOpenMenu(null);
      setDraggedId(id);
    }
  };

  const handleDragEnd = async ({ active, over }: DragEndEvent) => {
    setDraggedId(null);
    if (!over || dropBusy) return;
    const conversationId = active.data.current?.conversationId;
    if (typeof conversationId !== "string") return;
    const conversation = conversationsById.get(conversationId);
    if (!conversation) return;
    const overData = over.data.current;
    let targetGroupId: string | null;
    let targetConversationId: string | null = null;
    let targetPosition: "before" | "after" = "before";
    if (overData?.kind === "container") {
      targetGroupId = typeof overData.groupId === "string" ? overData.groupId : null;
    } else if (overData?.kind === "conversation") {
      targetConversationId = typeof overData.conversationId === "string" ? overData.conversationId : null;
      const target = targetConversationId ? conversationsById.get(targetConversationId) : null;
      if (!target || target.id === conversation.id || target.isPinned) return;
      targetGroupId = target.groupId;
      const activeRect = active.rect.current.translated;
      if (activeRect && activeRect.top + activeRect.height / 2 > over.rect.top + over.rect.height / 2) {
        targetPosition = "after";
      }
    } else {
      return;
    }
    setDropBusy(true);
    const originalGroupId = conversation.groupId;
    try {
      let updated = conversation;
      if (targetGroupId !== conversation.groupId) {
        updated = await onMoveConversation(conversation, targetGroupId);
      }
      if (conversation.isPinned) {
        try {
          updated = await onSetConversationPinned(updated, false);
        } catch (error) {
          if (targetGroupId !== originalGroupId) {
            try {
              await onMoveConversation(updated, originalGroupId);
            } catch {
              await onRefresh();
            }
          }
          throw error;
        }
      }
      updateOrdersAfterMove(conversation, targetGroupId, targetConversationId, targetPosition);
      if (targetGroupId) setGroupExpanded(targetGroupId, true);
    } catch (error) {
      onError(error);
    } finally {
      setDropBusy(false);
    }
  };

  const submitGroup = async (request: Omit<CreateAiChatGroupRequest, "existingGroupId">, color: AiChatProjectColor) => {
    if (!groupDialog || dialogBusy) return;
    const excludedId = groupDialog.mode === "bind" ? groupDialog.group.id : undefined;
    const validation = groupNameError(request.name, groups, excludedId);
    if (validation) {
      setDialogError(validation);
      return;
    }
    setDialogBusy(true);
    try {
      const created = await onCreateGroup({ ...request, existingGroupId: excludedId ?? null });
      if (groupDialog.mode === "create") setGroupColor(created.id, color);
      setDateExpanded(pinnedGroupIds.has(created.id) ? "pinned" : "projects", true);
      setGroupExpanded(created.id, true);
      onOpenProject(created);
      showSaveSuccessToast(groupDialog.mode === "create" ? "项目已创建" : "项目目录已设置");
      setGroupDialog(null);
      setDialogError(null);
    } catch (error) {
      setDialogError(errorMessage(error));
    } finally {
      setDialogBusy(false);
    }
  };

  const submitRename = async (title: string) => {
    if (!renameTarget || !title.trim() || dialogBusy) return;
    setDialogBusy(true);
    try {
      if (renameTarget.kind === "conversation") {
        await onRenameConversation(renameTarget.value, title.trim());
      } else {
        const validation = groupNameError(title, groups, renameTarget.value.id);
        if (validation) {
          setDialogError(validation);
          return;
        }
        await onRenameGroup(renameTarget.value, title.trim());
      }
      showSaveSuccessToast("名称已保存");
      setRenameTarget(null);
      setDialogError(null);
    } catch (error) {
      onError(error);
    } finally {
      setDialogBusy(false);
    }
  };

  const confirmDelete = async () => {
    if (!deleteTarget || dialogBusy) return;
    setDialogBusy(true);
    try {
      if (deleteTarget.kind === "conversation") {
        await onDeleteConversation(deleteTarget.value);
      } else {
        await onDeleteGroup(deleteTarget.value);
        removeGroupMetadata(deleteTarget.value.id);
      }
      setDeleteTarget(null);
    } catch (error) {
      onError(error);
    } finally {
      setDialogBusy(false);
    }
  };

  const schedulesButton = <button type="button" className={collapsed ? "icon-button ai-schedule-entry" : "ai-chat-sidebar-action ai-schedule-entry"}
    aria-current={schedulesActive ? "page" : undefined} aria-label="定时任务" title={schedulesRunning ? "定时任务运行中" : "定时任务"} onClick={onOpenSchedules}>
    <CalendarClock size={16} />
    {!collapsed && "定时任务"}
    {schedulesRunning && <LoaderCircle className="is-spinning" size={collapsed ? 10 : 16} aria-label="运行中" />}
  </button>;
  const teamButton = <button type="button" className={collapsed ? "icon-button" : "ai-chat-sidebar-action"}
    aria-current={teamView === "members" ? "page" : undefined} aria-label="智能体团队" title="智能体团队"
    onClick={() => { closeSearch(); setCollapsed(false); onTeamView("members"); }}>
    <Bot size={17} />{!collapsed && "智能体团队"}
  </button>;
  if (collapsed) {
    return (
      <aside className="ai-chat-sidebar ai-chat-sidebar--collapsed" aria-label="会话面板已折叠">
        <div className="ai-chat-sidebar__collapsed-actions">
          <button className="icon-button ai-chat-sidebar__expand" type="button" onClick={() => setCollapsed(false)} aria-label="展开会话面板" title="展开会话面板">
            <PanelLeftOpen size={17} aria-hidden="true" />
          </button>
          <button className="icon-button" type="button" onClick={() => void onCreateConversation(null)} disabled={creatingConversation} aria-label="新建会话" title="新建会话">
            {creatingConversation ? <LoaderCircle className="is-spinning" size={16} aria-hidden="true" /> : <MessageSquarePlus size={17} aria-hidden="true" />}
          </button>
          <button className="icon-button" type="button" onClick={() => { focusSearchOnExpandRef.current = true; setSearchOpen(true); setCollapsed(false); }} aria-label="展开并搜索会话" title="搜索会话">
            <Search size={16} aria-hidden="true" />
          </button>
          {schedulesButton}
          {teamButton}
        </div>
        <nav className="ai-chat-sidebar__collapsed-groups" aria-label="项目">
          {sortedGroups.map((group) => (
            <button
              className={`icon-button ai-chat-sidebar__collapsed-group${selectedGroupId === group.id ? " is-active" : ""}`}
              data-ai-chat-project-color={groupColors[group.id] ?? "none"}
              type="button"
              key={group.id}
              onClick={() => {
                setSearch("");
                setDateExpanded(pinnedGroupIds.has(group.id) ? "pinned" : "projects", true);
                setGroupExpanded(group.id, true);
                setCollapsed(false);
                onOpenProject(group);
              }}
              aria-label={`展开“${group.name}”项目`}
              title={group.name}
            >
              <Folder size={17} aria-hidden="true" />
            </button>
          ))}
        </nav>
      </aside>
    );
  }

  return (
    <aside className="ai-chat-sidebar" aria-label="会话列表">
      <header className="ai-chat-sidebar__header">
        <strong>会话</strong>
        <button className="icon-button" type="button" onClick={() => setCollapsed(true)} aria-label="折叠会话面板" title="折叠会话面板">
          <PanelLeftClose size={17} aria-hidden="true" />
        </button>
      </header>
      <div className="ai-chat-sidebar__controls">
        <button className="ai-chat-sidebar-action" type="button" onClick={() => void onCreateConversation(null)} disabled={creatingConversation}>
          {creatingConversation ? <LoaderCircle className="is-spinning" size={16} /> : <MessageSquarePlus size={17} />}
          新建会话
        </button>
        <div className={`ai-chat-sidebar__search-row${searchOpen ? " is-open" : ""}`}>
          <button
            aria-hidden={searchOpen}
            className="ai-chat-sidebar-action ai-chat-sidebar__search-trigger"
            onClick={() => setSearchOpen(true)}
            ref={searchTriggerRef}
            tabIndex={searchOpen ? -1 : undefined}
            type="button"
          >
            <Search aria-hidden="true" size={16} />
            搜索会话
          </button>
          <label
            aria-hidden={!searchOpen}
            className="search-field ai-chat-search"
            onKeyDown={(event) => {
              if (event.key !== "Escape") return;
              closeSearch();
            }}
          >
            <Search size={16} aria-hidden="true" />
            <input ref={searchInputRef} value={search} onChange={(event) => setSearch(event.target.value)} placeholder={teamView === "projects" ? "搜索会话" : "搜索群组和群消息"} aria-label={teamView === "projects" ? "搜索会话标题、项目、模型和消息正文" : "搜索群组和群消息"} tabIndex={searchOpen ? undefined : -1} />
            <button type="button" className="icon-button" onClick={closeSearch} aria-label="关闭会话搜索" title="关闭会话搜索" tabIndex={searchOpen ? undefined : -1}><X size={13} /></button>
            {backendSearch.isFetching && <LoaderCircle className="is-spinning" size={13} aria-label="正在搜索消息正文" />}
          </label>
        </div>
        {schedulesButton}
        {teamButton}
        <GeneratedImageSidebarSection
          compact={teamView !== "projects"}
          active={creationsActive}
          onOpen={onOpenCreations}
          onOpenConversation={onSelect}
        />
      </div>
      <ToggleGroup type="single" className="team-tabs" aria-label="会话分类" value={teamView === "projects" ? "projects" : "rooms"}
        onValueChange={value => {
          if (value === "rooms" || value === "projects") onTeamView(value);
        }}>
        <ToggleGroupItem value="projects">项目</ToggleGroupItem>
        <ToggleGroupItem value="rooms">群组</ToggleGroupItem>
      </ToggleGroup>
      {teamView !== "projects" && <div className="team-navigation" ref={teamMount} />}
      <DragDropContext collisionDetection={sidebarCollisionDetection} onDragStart={handleDragStart} onDragCancel={() => setDraggedId(null)} onDragEnd={(event) => void handleDragEnd(event)}>
        <div
          aria-busy={refreshingConversations || loadingMoreConversations}
          className="ai-chat-sidebar__scroll"
          hidden={teamView !== "projects"}
          ref={scrollRef}
          onScroll={handleConversationScroll}
        >
          {loadingConversations ? (
            <ConversationListSkeleton />
          ) : (
            <>
              <SortableContext items={sortableIds} strategy={verticalListSortingStrategy}>
                <div className="ai-chat-sidebar__virtual" style={{ height: virtualizer.getTotalSize() }}>
                  {virtualRows.map((virtualRow) => {
                    const row = rows[virtualRow.index];
                    if (!row) return null;
                    return (
                      <div
                        className="ai-chat-sidebar__virtual-row"
                        data-index={virtualRow.index}
                        key={row.id}
                        ref={virtualizer.measureElement}
                        style={{ transform: `translateY(${virtualRow.start}px)` }}
                      >
                        {row.kind === "section" ? (
                          <SectionRow row={row} onToggle={() => setDateExpanded(row.id, !row.expanded)}>
                            {row.id === "projects" && (
                              <button ref={newProjectTriggerRef} className="icon-button" type="button" onClick={() => { setDialogError(null); setGroupDialog({ mode: "create" }); }} aria-label="新建项目" title="新建项目"><FolderPlus size={14} /></button>
                            )}
                          </SectionRow>
                        ) : row.kind === "group" ? (
                          <GroupRow row={row} color={groupColors[row.group.id] ?? "none"} creatingConversation={creatingConversation} openMenu={openMenu} setOpenMenu={setOpenMenu} specs={groupMenu(row.group)} onCreateConversation={() => createProjectConversation(row.group.id)} onToggle={() => {
                            if (!row.searchContext) setGroupExpanded(row.group.id, !row.expanded);
                            if (row.searchContext || !row.expanded) onOpenProject(row.group);
                          }} />
                        ) : row.kind === "conversation" ? (
                          <ConversationRow conversation={row.conversation} depth={row.depth} selected={row.conversation.id === selectedId} active={activeConversationIds.has(row.conversation.id)} awaitingInput={awaitingInputConversationIds?.has(row.conversation.id) ?? false} disabled={dropBusy} openMenu={openMenu} setOpenMenu={setOpenMenu} specs={conversationMenu(row.conversation)} onSelect={() => onSelect(row.conversation)} />
                        ) : row.kind === "showMore" ? (
                          <button
                            className="ai-chat-sidebar__load-more ai-chat-sidebar__show-more"
                            data-depth={row.depth}
                            type="button"
                            aria-label={`展开更多“${row.label}”会话`}
                            disabled={dropBusy}
                            onClick={() => setConversationLimits((limits) => ({ ...limits, [row.id]: row.nextLimit }))}
                          >
                            展开更多
                          </button>
                        ) : row.kind === "ungroupedDrop" ? (
                          <UngroupedDropRow />
                        ) : (
                          <div className="ai-chat-sidebar__empty">{row.message}</div>
                        )}
                      </div>
                    );
                  })}
                </div>
              </SortableContext>
              {!searchMode && loadingMoreConversations ? (
                <ConversationListSkeleton compact />
              ) : !searchMode && hasMoreConversations ? (
                <button
                  className="ai-chat-sidebar__load-more"
                  type="button"
                  onClick={() => void onLoadMoreConversations()}
                >
                  加载更多会话
                </button>
              ) : null}
            </>
          )}
        </div>
      </DragDropContext>

      {groupDialog && <ProjectDialog
        project={groupDialog.mode === "bind" ? groupDialog.group : null}
        error={dialogError}
        busy={dialogBusy}
        onClose={() => { setGroupDialog(null); setDialogError(null); }}
        onReturnFocus={() => {
          const trigger = groupDialog.mode === "bind"
            ? document.getElementById(`ai-project-menu-${groupDialog.group.id}`)
            : newProjectTriggerRef.current;
          (trigger ?? newProjectTriggerRef.current)?.focus();
        }}
        onSubmit={submitGroup}
      />}
      <RenameDialog
        key={renameTarget ? `${renameTarget.kind}:${renameTarget.value.id}` : "rename"}
        target={renameTarget}
        error={dialogError}
        busy={dialogBusy}
        onOpenChange={(open) => { if (!open && !dialogBusy) { setRenameTarget(null); setDialogError(null); } }}
        onSubmit={submitRename}
      />
      <AlertDialog.Root open={deleteTarget !== null} onOpenChange={(open) => !open && !dialogBusy && setDeleteTarget(null)}>
        <AlertDialog.Portal>
          <AlertDialog.Overlay className="dialog-overlay" />
          <AlertDialog.Content className="dialog-content dialog-content--small ai-chat-dialog">
            <AlertDialog.Title>{deleteTarget?.kind === "group" ? "移除项目" : "删除会话"}</AlertDialog.Title>
            <AlertDialog.Description>
              {deleteTarget?.kind === "group"
                ? `“${deleteTarget.value.name}”中的会话将回到日期列表，本地目录和文件会保留。`
                : `将永久删除“${deleteTarget?.value.title ?? ""}”及其消息和附件。`}
            </AlertDialog.Description>
            <div className="dialog-actions">
              <AlertDialog.Cancel className="button button--secondary" disabled={dialogBusy}>取消</AlertDialog.Cancel>
              <AlertDialog.Action className="button button--destructive" disabled={dialogBusy} onClick={(event) => { event.preventDefault(); void confirmDelete(); }}>{dialogBusy ? "处理中…" : deleteTarget?.kind === "group" ? "确认移除" : "确认删除"}</AlertDialog.Action>
            </div>
          </AlertDialog.Content>
        </AlertDialog.Portal>
      </AlertDialog.Root>
    </aside>
  );
}

function SectionRow({ row, onToggle, children }: { row: Extract<SidebarRow, { kind: "section" }>; onToggle: () => void; children?: ReactNode }) {
  const droppable = useDroppable({ id: `container:${row.id}`, data: { kind: "container", groupId: null }, disabled: !row.acceptsUngroupedDrop });
  return (
    <div ref={droppable.setNodeRef} className={`ai-chat-section-row${droppable.isOver ? " is-drop-target" : ""}`}>
      <button className="ai-chat-section-row__toggle" type="button" onClick={onToggle} aria-expanded={row.expanded}>
        <span>{row.title}</span>
        <ChevronRight className={`ai-chat-expand-icon${row.expanded ? " is-expanded" : ""}`} size={13} aria-hidden="true" />
      </button>
      {children}
      {droppable.isOver && <span className="ai-chat-drop-label">按日期归档</span>}
    </div>
  );
}

function UngroupedDropRow() {
  const droppable = useDroppable({ id: "container:ungrouped-drop", data: { kind: "container", groupId: null } });
  return <div ref={droppable.setNodeRef} className={`ai-chat-ungrouped-drop${droppable.isOver ? " is-drop-target" : ""}`}>{droppable.isOver ? "释放以按日期归档" : "拖到这里移出项目"}</div>;
}

function GroupRow({ row, color, creatingConversation, openMenu, setOpenMenu, specs, onCreateConversation, onToggle }: {
  row: Extract<SidebarRow, { kind: "group" }>;
  color: AiChatProjectColor;
  creatingConversation: boolean;
  openMenu: string | null;
  setOpenMenu: (key: string | null) => void;
  specs: MenuSpec[];
  onCreateConversation: () => void;
  onToggle: () => void;
}) {
  const menuBase = `group:${row.group.id}`;
  const droppable = useDroppable({ id: `container:group:${row.group.id}`, data: { kind: "container", groupId: row.group.id } });
  const FolderIcon = row.expanded ? FolderOpen : Folder;
  return (
    <ContextMenu open={openMenu === `${menuBase}:context`} onOpenChange={(open) => setOpenMenu(open ? `${menuBase}:context` : null)}>
      <ContextMenuTrigger asChild>
        <div ref={droppable.setNodeRef} className={`ai-chat-group-row${droppable.isOver ? " is-drop-target" : ""}`} data-ai-chat-project-color={color}>
          <button className="ai-chat-group-row__toggle" type="button" onClick={onToggle} aria-expanded={row.expanded}>
            <FolderIcon className="ai-chat-project-icon" size={16} aria-hidden="true" />
            <span title={row.group.remoteProjectDirectory ?? row.group.projectDirectory ?? row.group.name}>{row.group.name}</span>
          </button>
          <button
            aria-label={`在${row.group.name}中新建会话`}
            className="ai-chat-row-action"
            disabled={creatingConversation}
            onClick={onCreateConversation}
            title="新建会话"
            type="button"
          >
            <MessageSquarePlus aria-hidden="true" size={16} />
          </button>
          <DropdownMenu open={openMenu === `${menuBase}:more`} onOpenChange={(open) => setOpenMenu(open ? `${menuBase}:more` : null)}>
            <DropdownMenuTrigger asChild>
              <button id={`ai-project-menu-${row.group.id}`} className="ai-chat-row-action" type="button" aria-label={`${row.group.name} 项目操作`} title="更多操作"><MoreHorizontal aria-hidden="true" size={16} /></button>
            </DropdownMenuTrigger>
            <DropdownSpecs specs={specs} />
          </DropdownMenu>
          {droppable.isOver && <span className="ai-chat-drop-label">移到此项目</span>}
        </div>
      </ContextMenuTrigger>
      <ContextSpecs specs={specs} />
    </ContextMenu>
  );
}

function ConversationRow({ conversation, depth, selected, active, awaitingInput, disabled, openMenu, setOpenMenu, specs, onSelect }: { conversation: AiChatConversation; depth: 0 | 1; selected: boolean; active: boolean; awaitingInput: boolean; disabled: boolean; openMenu: string | null; setOpenMenu: (key: string | null) => void; specs: MenuSpec[]; onSelect: () => void }) {
  const menuBase = `conversation:${conversation.id}`;
  const sortable = useSortableDrag({
    id: `conversation:${conversation.id}`,
    disabled,
    data: { kind: "conversation", conversationId: conversation.id },
    preview: { label: conversation.title },
  });
  return (
    <ContextMenu open={openMenu === `${menuBase}:context`} onOpenChange={(open) => setOpenMenu(open ? `${menuBase}:context` : null)}>
      <ContextMenuTrigger asChild>
        <div ref={sortable.setNodeRef} data-drag-source={sortable.dragSource}
          style={sortable.style} className={`ai-chat-conversation-row ai-chat-conversation-row--depth-${depth}${selected ? " is-active" : ""}`}>
          <button ref={sortable.setActivatorNodeRef} className="ai-chat-conversation-row__select" type="button" onClick={onSelect} title={conversation.title} aria-current={selected ? "page" : undefined} aria-label={`${conversation.title}，点击打开，拖动整理`} {...sortable.attributes} {...sortable.listeners}>
            {conversation.isPinned && !conversation.groupId && <MessageSquareText className="ai-chat-conversation-row__icon" size={16} aria-hidden="true" />}
            <span>{conversation.title}</span>
          </button>
          <div className="ai-chat-conversation-row__status">
            {awaitingInput ? (
              <span className="badge badge--warning ai-chat-conversation-row__badge" role="status" title="需要用户手动输入">
                询问用户问题
              </span>
            ) : active ? (
              <LoaderCircle className="is-spinning" size={13} aria-label="会话正在生成" />
            ) : null}
          </div>
          <DropdownMenu open={openMenu === `${menuBase}:more`} onOpenChange={(open) => setOpenMenu(open ? `${menuBase}:more` : null)}>
            <DropdownMenuTrigger asChild>
              <button className="ai-chat-row-action" type="button" aria-label={`${conversation.title} 会话操作`} title="更多操作"><MoreHorizontal aria-hidden="true" size={16} /></button>
            </DropdownMenuTrigger>
            <DropdownSpecs specs={specs} />
          </DropdownMenu>
        </div>
      </ContextMenuTrigger>
      <ContextSpecs specs={specs} />
    </ContextMenu>
  );
}

function ContextSpecs({ specs, nested = false }: { specs: MenuSpec[]; nested?: boolean }) {
  const content = specs.map((spec) => {
    if (spec.kind === "separator") return <ContextMenuSeparator key={spec.id} />;
    if (spec.kind === "submenu") return <ContextMenuSub key={spec.id}><ContextMenuSubTrigger>{spec.icon && <spec.icon size={14} />}<span>{spec.label}</span></ContextMenuSubTrigger><ContextMenuSubContent><ContextSpecs specs={spec.children} nested /></ContextMenuSubContent></ContextMenuSub>;
    if (spec.color) return <ContextMenuCheckboxItem key={spec.id} className="menu-color-item" checked={Boolean(spec.checked)} disabled={Boolean(spec.disabled)} onSelect={() => spec.action()}><span className="menu-color-swatch" data-ai-chat-project-color={spec.color} aria-hidden="true" />{spec.label}</ContextMenuCheckboxItem>;
    return <ContextMenuItem key={spec.id} variant={spec.destructive ? "destructive" : "default"} disabled={Boolean(spec.disabled)} onSelect={() => spec.action()}>{spec.icon && <spec.icon size={14} />}<span>{spec.label}</span>{spec.checked && <Check className="ml-auto" size={13} />}</ContextMenuItem>;
  });
  if (nested) return <>{content}</>;
  return <ContextMenuContent>{content}</ContextMenuContent>;
}

function DropdownSpecs({ specs, nested = false }: { specs: MenuSpec[]; nested?: boolean }) {
  const content = specs.map((spec) => {
    if (spec.kind === "separator") return <DropdownMenuSeparator key={spec.id} />;
    if (spec.kind === "submenu") return <DropdownMenuSub key={spec.id}><DropdownMenuSubTrigger>{spec.icon && <spec.icon size={14} />}<span>{spec.label}</span></DropdownMenuSubTrigger><DropdownMenuSubContent><DropdownSpecs specs={spec.children} nested /></DropdownMenuSubContent></DropdownMenuSub>;
    if (spec.color) return <DropdownMenuCheckboxItem key={spec.id} className="menu-color-item" checked={Boolean(spec.checked)} disabled={Boolean(spec.disabled)} onSelect={() => spec.action()}><span className="menu-color-swatch" data-ai-chat-project-color={spec.color} aria-hidden="true" />{spec.label}</DropdownMenuCheckboxItem>;
    return <DropdownMenuItem key={spec.id} variant={spec.destructive ? "destructive" : "default"} disabled={Boolean(spec.disabled)} onSelect={() => spec.action()}>{spec.icon && <spec.icon size={14} />}<span>{spec.label}</span>{spec.checked && <Check className="ml-auto" size={13} />}</DropdownMenuItem>;
  });
  if (nested) return <>{content}</>;
  return <DropdownMenuContent align="end">{content}</DropdownMenuContent>;
}

function ProjectDialog({ project, error, busy, onClose, onReturnFocus, onSubmit }: {
  project: AiChatGroup | null;
  error: string | null;
  busy: boolean;
  onClose: () => void;
  onReturnFocus: () => void;
  onSubmit: (request: Omit<CreateAiChatGroupRequest, "existingGroupId">, color: AiChatProjectColor) => Promise<void>;
}) {
  const [enteredName, setName] = useState<string | null>(project?.name ?? null);
  const [color, setColor] = useState<AiChatProjectColor>("blue");
  const [picked, setPicked] = useState("");
  const [createDirectory, setCreateDirectory] = useState(false);
  const [picking, setPicking] = useState(false);
  const [pickerError, setPickerError] = useState<string | null>(null);
  const [remoteMode, setRemoteMode] = useState(false);
  const [remoteAsset, setRemoteAsset] = useState("");
  const [remoteDirectory, setRemoteDirectory] = useState("");
  const [folderPicker, setFolderPicker] = useState<{ directory: string | null } | null>(null);
  const locked = busy || picking;
  const remoteConnections = useQuery({
    queryKey: ["ai-chat", "remote-project-connections"],
    queryFn: () => commandData(commands.listAiRemoteProjectConnections()),
    enabled: remoteMode,
    networkMode: "always",
    staleTime: 0,
  });
  const selectedAsset = remoteConnections.data?.find(item => item.assetId === remoteAsset);
  const suggestedName = remoteMode && remoteDirectory
    ? (remoteDirectory.split("/").at(-1) || selectedAsset?.label || "").slice(0, 80) : "";
  const name = enteredName ?? suggestedName;
  const directory = createDirectory && picked && name.trim()
    ? picked.replace(/[\\/]$/, "") + (picked.includes("\\") ? "\\" : "/") + name.trim()
    : picked;
  const canSubmit = !locked && Boolean(name.trim()) && (remoteMode
    ? Boolean(selectedAsset && remoteDirectory && !folderPicker)
    : !project || createDirectory || Boolean(picked));
  const chooseDirectory = async () => {
    setPicking(true);
    setPickerError(null);
    try {
      const selected = await commandData(commands.pickAiProjectParent(!createDirectory));
      if (selected !== null) {
        setPicked(selected);
        if (!createDirectory && !name.trim()) setName(selected.split(/[\\/]/).filter(Boolean).at(-1)?.slice(0, 80) ?? "");
      }
    } catch (failure) {
      setPickerError(errorMessage(failure));
    } finally {
      setPicking(false);
    }
  };
  const submit = (event: FormEvent) => {
    event.preventDefault();
    if (canSubmit) void onSubmit({
      name: name.trim(), existingDirectory: !remoteMode && !createDirectory ? picked || null : null,
      parentDirectory: !remoteMode && createDirectory ? picked : "",
      createDirectory: !remoteMode && createDirectory,
      ...(remoteMode && { remoteProject: { assetId: remoteAsset, directory: remoteDirectory } }),
    }, color);
  };
  return (
    <Dialog.Root open onOpenChange={(open) => { if (!open && !locked) onClose(); }}>
      <Dialog.Portal>
        <Dialog.Overlay className="dialog-overlay" />
        <Dialog.Content
          className="dialog-content dialog-content--small ai-chat-dialog"
          onCloseAutoFocus={(event) => { event.preventDefault(); onReturnFocus(); }}
        >
          <form onSubmit={submit}>
            <Dialog.Title>{project ? "设置项目目录" : "新建项目"}</Dialog.Title>
            <Dialog.Description className="ai-project-description">
              {remoteMode ? "选择已保存的 SSH 资产，测试连接后选择项目文件夹。"
                : project ? "选择项目文件所在的目录。" : "选择已有目录作为项目目录，也可以稍后设置。"}
            </Dialog.Description>
            <label className="field-label">项目名称
              <input autoFocus value={name} onChange={(event) => setName(event.target.value)} maxLength={80} disabled={locked} required />
            </label>
            {!project && <label className="checkbox-field">
              <input type="checkbox" checked={remoteMode} disabled={locked}
                onChange={event => { setRemoteMode(event.target.checked); setPickerError(null); }} /> 使用 SSH 连接
            </label>}
            {remoteMode ? (
              <div className="field-label ai-project-ssh">
                <div className="ai-project-ssh__row">
                  <Select value={remoteAsset} disabled={locked || !remoteConnections.data?.length}
                    onValueChange={value => {
                      setRemoteAsset(value);
                      setRemoteDirectory("");
                      setPickerError(null);
                    }}>
                    <SelectTrigger aria-label="SSH 连接资产">
                      <SelectValue placeholder={remoteConnections.isLoading ? "正在读取 SSH 资产…" : "选择 SSH 连接资产"} />
                    </SelectTrigger>
                    <SelectContent>
                      {remoteConnections.data?.map(connection => <SelectItem key={connection.assetId} value={connection.assetId}>
                        {connection.label}（{connection.username}@{connection.host}:{connection.port}）
                      </SelectItem>)}
                    </SelectContent>
                  </Select>
                  <button type="button" className="button button--secondary" disabled={locked || !selectedAsset}
                    onClick={() => setFolderPicker({ directory: null })}>测试连接</button>
                </div>
                {remoteConnections.isError ? <p className="field-error" role="alert">{errorMessage(remoteConnections.error)}</p>
                  : !remoteConnections.isLoading && !remoteConnections.data?.length
                    ? <p role="status">请先在终端资产中添加 SSH 连接。</p> : null}
                <div className="field-label">项目目录
                  <div className="ai-project-ssh__row">
                    <input aria-label="SSH 项目目录" readOnly title={remoteDirectory} value={remoteDirectory} placeholder="测试连接后选择远程文件夹" />
                    <button type="button" className="button button--secondary" disabled={locked || !selectedAsset}
                      onClick={() => setFolderPicker({ directory: remoteDirectory || null })}>
                      <FolderOpen size={15} aria-hidden="true" />浏览
                    </button>
                  </div>
                </div>
              </div>
            ) : <>
              <label className="checkbox-field">
                <input type="checkbox" checked={createDirectory} disabled={locked}
                  onChange={event => { setCreateDirectory(event.target.checked); setPicked(""); setPickerError(null); }} /> 新建与项目同名的文件夹
              </label>
              <div className="field-label">
                <button className="button button--secondary" type="button" onClick={() => void chooseDirectory()} disabled={locked}>
                  <Folder size={15} aria-hidden="true" />{picking ? "正在选择…" : createDirectory ? "选择父目录…" : "选择已有目录…"}
                </button>
                <label className="field-label">项目目录
                  <input readOnly title={directory} value={directory} placeholder={createDirectory ? "默认在应用项目目录下创建" : "尚未选择目录"} />
                </label>
                {picked && <button type="button" className="button button--secondary" disabled={locked} onClick={() => setPicked("")}>清除选择</button>}
              </div>
            </>}
            {!project && <div className="ai-chat-color-picker">
              <span>颜色标签</span>
              <ToggleGroup variant="plain" type="single" aria-label="颜色标签" value={color} disabled={locked}
                onValueChange={value => {
                  const option = projectColorOptions.find(item => item.value === value);
                  if (option) setColor(option.value);
                }}>
                {projectColorOptions.map(({ value, label }) => (
                  <ToggleGroupItem key={value} value={value} title={label} aria-label={label}>
                    <span className="menu-color-swatch" data-ai-chat-project-color={value} aria-hidden="true" />
                  </ToggleGroupItem>
                ))}
              </ToggleGroup>
            </div>}
            {(pickerError || error) && <p className="field-error" role="alert">{pickerError ?? error}</p>}
            <div className="dialog-actions">
              <Dialog.Close className="button button--secondary" disabled={locked} type="button">取消</Dialog.Close>
              <button className="button button--primary" type="submit" disabled={!canSubmit}>
                {busy ? "正在保存…" : project ? "保存" : "创建项目"}
              </button>
            </div>
          </form>
          {remoteMode && folderPicker && selectedAsset && (
            <RemoteProjectFolderDialog assetId={selectedAsset.assetId} initialDirectory={folderPicker.directory}
              onClose={() => setFolderPicker(null)}
              onChoose={path => {
                setRemoteDirectory(path);
                if (!name.trim()) setName(null);
                setFolderPicker(null);
              }} />
          )}
        </Dialog.Content>
      </Dialog.Portal>
    </Dialog.Root>
  );
}

function RenameDialog({ target, error, busy, onOpenChange, onSubmit }: { target: RenameTarget | null; error: string | null; busy: boolean; onOpenChange: (open: boolean) => void; onSubmit: (value: string) => Promise<void> }) {
  const [value, setValue] = useState(
    target ? (target.kind === "conversation" ? target.value.title : target.value.name) : "",
  );
  const submit = (event: FormEvent) => { event.preventDefault(); if (value.trim()) void onSubmit(value); };
  return <Dialog.Root open={target !== null} onOpenChange={onOpenChange}><Dialog.Portal><Dialog.Overlay className="dialog-overlay" /><Dialog.Content className="dialog-content dialog-content--small ai-chat-dialog"><form onSubmit={submit}><Dialog.Title>{target?.kind === "group" ? "重命名项目" : "重命名会话"}</Dialog.Title><Dialog.Description className="sr-only">输入新的名称并确认保存。</Dialog.Description><label className="field-label">名称<input autoFocus value={value} onChange={(event) => setValue(event.target.value)} maxLength={80} aria-invalid={Boolean(error)} disabled={busy} /></label>{error && <p className="field-error" role="alert">{error}</p>}<div className="dialog-actions"><Dialog.Close className="button button--secondary" disabled={busy}>取消</Dialog.Close><button className="button button--primary" type="submit" disabled={busy || !value.trim()}>{busy ? "处理中…" : "确认"}</button></div></form></Dialog.Content></Dialog.Portal></Dialog.Root>;
}
