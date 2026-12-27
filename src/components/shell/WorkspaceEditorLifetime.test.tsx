import { act, Children, isValidElement, StrictMode, useImperativeHandle, useState, type ReactNode, type Ref } from "react";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { MemoryRouter, useNavigate, type NavigateFunction } from "react-router-dom";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { createCommitHost } from "../../../test/react-commit-host";
import { KnowledgeBaseForm } from "../../features/knowledge/KnowledgeBaseForm";
import type { AssetActions } from "../../features/local-terminal/AssetViews";
import { TerminalAssets } from "../../features/local-terminal/TerminalAssets";
import { PromptEditorPage } from "../../features/prompts/PromptEditorPage";
import { commands } from "../../lib/ipc/bindings";
import { acquireWorkspaceLease, getWorkspaceResourceCounts, setNativeWindowVisible, useWorkspaceTabLease } from "../../lib/workspace-resources";
import { useUiStore } from "../../stores/ui-store";
import { useWorkspaceTabsStore } from "../../stores/workspace-tabs-store";
import { TextEntryDialog } from "../ui/TextEntryDialog";
import { WorkspaceProtectionProvider, useWorkspaceProtection, useWorkspaceTabDraft } from "./WorkspaceProtection";
import { WorkspaceTabs } from "./WorkspaceTabs";

type Confirmation = { open: boolean; description: string; onOpenChange(open: boolean): void; onConfirm(): Promise<void> };
let prompt: Confirmation;
let pendingMarkup = false;
let changePrompt: (value: string) => void;
let promptText = "";
let openAsset: (type: "directory" | "ssh") => void;
let assetActions: AssetActions;
const credential = { value: "" };
let changeIcon: (value: string) => void;
let removeCover: () => void;
let pickCover: (() => void) | undefined;
let input: HTMLInputElement;
let changeName: (value: string) => void;
let displayedName: string;
const changed = vi.fn();
function inspectName(children: ReactNode) {
  Children.forEach(children, child => {
    if (!isValidElement<{ children?: ReactNode; value: string; onChange(event: { target: { value: string } }): void }>(child)) return;
    if (child.type === "input") {
      displayedName = child.props.value;
      changeName = value => child.props.onChange({ target: { value } });
    } else inspectName(child.props.children);
  });
}
let navigate: NavigateFunction;
let protection: ReturnType<typeof useWorkspaceProtection>;
let root: ReturnType<typeof createCommitHost>["root"];
let client: QueryClient;
const save = vi.fn(), close = vi.fn();
const pass = vi.hoisted(() => ({ children }: { children: ReactNode }) => children);
vi.mock("../../lib/window-residency", () => ({ useWindowResidency: () => vi.fn() }));
vi.mock("./use-status-bar-targets", () => ({ useStatusBarTargets: () => null }));
vi.mock("radix-ui/tabs", () => ({ Root: pass }));
vi.mock("../ui/ConfirmDialog", () => ({
  ConfirmDialog: (next: Confirmation) => { prompt = next; return null; },
}));
vi.mock("../ui/ResponsiveTabs", () => ({ Root: pass, List: pass, Trigger: pass,
  Content: ({ value, children }: { value: string; children: ReactNode }) => value === "edit" ? children : null,
}));
vi.mock("../ui", () => ({
  SecretField: ({ ref }: { ref: Ref<unknown> }) => { useImperativeHandle(ref, () => credential); return null; },
  ConfirmDialog: () => null, ResizablePanel: pass, ResizablePanelGroup: pass, ResizableHandle: () => null,
  Select: () => null, SelectContent: pass, SelectItem: pass, SelectTrigger: pass, SelectValue: () => null,
  ElementButton: ({ className, onClick }: { className: string; onClick: () => void }) => {
    if (className.endsWith("--delete")) removeCover = onClick;
    else if (className === "settings-action" && !pickCover) pickCover = onClick;
    return null;
  },
}));
vi.mock("../ui/DialogCloseButton", () => ({ DialogCloseButton: () => null }));
vi.mock("radix-ui", () => ({
  Dialog: { Root: pass, Portal: pass,
    Content: ({ className, children }: { className: string; children: ReactNode }) => {
      if (className.includes("text-entry-dialog")) inspectName(children);
      return children;
    },
    Overlay: () => null, Close: pass, Title: pass, Description: pass },
  RadioGroup: { Root: ({ onValueChange }: { onValueChange: typeof changeIcon }) => { changeIcon = onValueChange; return null; },
    Item: pass },
}));
vi.mock("../../features/knowledge/KnowledgeCover", () => ({ KnowledgeCover: () => null }));
vi.mock("../../features/local-terminal/AssetViews", () => ({
  AssetSidebar: () => null, useAssetColumns: () => ({}),
  AssetTable: ({ onCreate, actions }: { onCreate: typeof openAsset; actions: AssetActions }) => {
    openAsset = onCreate; assetActions = actions; return null;
  },
}));
vi.mock("../../features/prompts/prompt-preload", () => ({
  loadPromptEditorModule: async () => ({
    WangMarkdownEditor({ ref, onChange, value }: { ref: Ref<unknown>; onChange: typeof changePrompt; value: string }) {
      changePrompt = onChange;
      promptText = value;
      useImperativeHandle(ref, () => ({ hasPendingChanges: () => pendingMarkup, flush: () => value }));
      return null;
    },
  }),
}));
function NameEditor({ path }: { path: string }) {
  const [open, setOpen] = useState(true);
  const [dirty, setDirty] = useState(false);
  useWorkspaceTabLease(path, open);
  useWorkspaceTabDraft(path, dirty, "名称有未保存的修改。", () => setOpen(false));
  return <TextEntryDialog open={open} title="名称" label="名称"
    initialValue={path === "/files/drafts" ? "original.md" : ""} onOpenChange={setOpen}
    onDirtyChange={value => { changed(value); setDirty(value); }} onConfirm={save} />;
}
function Workspace() {
  protection = useWorkspaceProtection();
  navigate = useNavigate();
  return <WorkspaceTabs renderWorkspaceRoute={path => {
    if (path === "/files/drafts" || path === "/files/explorer" || path === "/api") return <NameEditor path={path} />;
    if (path === "/ai/prompt") return <PromptEditorPage busy={false} categories={[]} tags={[]} prompt={null} onBack={close} onSubmit={save} />;
    if (path === "/ai/knowledge") return <KnowledgeBaseForm onSave={save} pending={false} onCancel={close}
      base={{ id: "test", name: "Example", favorite: false, description: "", coverKind: "remote",
        coverUrl: null, createdAt: "", updatedAt: "" }} />;
    if (path === "/terminal/local") return <TerminalAssets profiles={[]} listVisible onShowList={vi.fn()}
      onOpenAsset={() => null}>{list => list}</TerminalAssets>;
    return null;
  }} />;
}
const render = (path: string) => act(async () => {
  root.render(<StrictMode><QueryClientProvider client={client}><MemoryRouter initialEntries={[path]}>
    <WorkspaceProtectionProvider><Workspace /></WorkspaceProtectionProvider>
  </MemoryRouter></QueryClientProvider></StrictMode>);
});
beforeEach(() => {
  vi.clearAllMocks();
  vi.spyOn(commands, "cancelTerminalConnectionTest").mockResolvedValue(undefined);
  vi.spyOn(commands, "listTerminalAssets").mockResolvedValue({ status: "ok",
    data: { schemaVersion: 1, revision: 1, assets: [] } });
  pendingMarkup = false;
  credential.value = "";
  pickCover = undefined;
  client = new QueryClient();
  client.setQueryData(["terminal-assets"], { schemaVersion: 1, revision: 1, assets: [] });
  useUiStore.setState({ workspaceTabsEnabled: false });
  root = createCommitHost().root;
  const create = document.createElement;
  document.createElement = ((tag: string) => {
    const node = create(tag);
    Object.assign(node, { focus: vi.fn(), click: () => { input = node as HTMLInputElement; } });
    return node;
  }) as typeof document.createElement;
});
afterEach(async () => {
  await act(async () => root.unmount());
  useUiStore.setState({ workspaceTabsEnabled: true });
  useWorkspaceTabsStore.getState().closeAllTabs();
  setNativeWindowVisible(true);
  client.clear();
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
  expect(getWorkspaceResourceCounts()).toMatchObject({ consumers: 0, dirty: 0, pending: 0 });
});

it("releases a clean prompt editor after the tab closes while preserving a split until it is closed", async () => {
  const path = "/ai/prompt";
  await render(path);
  await act(async () => { await navigate("/overview"); });
  const tabs = useWorkspaceTabsStore.getState();
  await act(() => tabs.splitTab(path, "right"));
  expect(getWorkspaceResourceCounts().consumers).toBe(1);
  expect(protection.wouldBlock([path])).toBe(false);
  await act(async () => { expect(await protection.request([path], () => tabs.closeTab(path))).toBe(true); });
  expect(getWorkspaceResourceCounts().consumers).toBe(0);
});

it("does not discard pending HTML before the Markdown editor emits a change", async () => {
  const path = "/ai/prompt";
  await render(path);
  pendingMarkup = true;
  expect(protection.wouldBlock([path])).toBe(true);
  pendingMarkup = false;
  expect(protection.wouldBlock([path])).toBe(false);
});

it.each(["/ai/prompt", "/ai/knowledge", "/terminal/local"])("keeps edits in %s across a split and requires explicit discard", async path => {
  await render(path);
  expect(protection.wouldBlock([path])).toBe(false);
  if (path === "/ai/prompt") await act(() => changePrompt("local draft"));
  if (path === "/ai/knowledge") await act(() => removeCover());
  if (path === "/terminal/local") {
    await act(() => openAsset("directory"));
    expect(protection.wouldBlock([path])).toBe(false);
    await act(() => changeIcon("green"));
  }
  expect(protection.wouldBlock([path])).toBe(true);
  expect(protection.wouldBlock([path], "navigate")).toBe(false);
  await act(async () => { await navigate("/overview"); });
  const tabs = useWorkspaceTabsStore.getState();
  await act(() => tabs.splitTab(path, "down"));
  await act(() => setNativeWindowVisible(false));
  await act(() => setNativeWindowVisible(true));
  expect(protection.wouldBlock([path])).toBe(true);
  let choice!: Promise<boolean>;
  await act(async () => { choice = protection.request([path], () => tabs.closeTab(path)); });
  expect(prompt.open).toBe(true);
  await act(async () => { prompt.onOpenChange(false); expect(await choice).toBe(false); });
  if (path === "/ai/prompt") expect(promptText).toBe("local draft");
  expect(protection.wouldBlock([path])).toBe(true);
  expect(useWorkspaceTabsStore.getState().split?.path).toBe(path);
  await act(async () => { choice = protection.request([path], () => tabs.closeTab(path)); });
  await act(async () => { await prompt.onConfirm(); expect(await choice).toBe(true); });
  expect(useWorkspaceTabsStore.getState().tabPaths).not.toContain(path);
  expect(getWorkspaceResourceCounts()).toMatchObject({ dirty: 0, pending: 0, consumers: 0 });
  expect(save).not.toHaveBeenCalled();
});

it("keeps a pending native picker until cancellation and treats cancellation as clean", async () => {
  const path = "/ai/knowledge";
  await render(path);
  await act(() => pickCover!());
  expect(getWorkspaceResourceCounts().pending).toBe(1);
  await act(async () => { await navigate("/overview"); });
  await act(() => { input.dispatchEvent(new Event("cancel")); });
  expect(getWorkspaceResourceCounts().pending).toBe(0);
  expect(protection.wouldBlock([path])).toBe(false);
});

it("preserves a prior knowledge draft when the native file selector is cancelled offscreen", async () => {
  const path = "/ai/knowledge";
  await render(path);
  await act(() => removeCover());
  await act(() => pickCover!());
  expect(getWorkspaceResourceCounts()).toMatchObject({ pending: 1, dirty: 1 });
  await act(async () => { await navigate("/overview"); });
  await act(() => { input.dispatchEvent(new Event("cancel")); });
  expect(getWorkspaceResourceCounts()).toMatchObject({ pending: 0, dirty: 1 });
  expect(protection.wouldBlock([path])).toBe(true);
  expect(save).not.toHaveBeenCalled();
});

it("a restored prompt and an asset reset to its initial value can close without a discard prompt", async () => {
  const path = "/ai/prompt";
  await render(path);
  await act(() => changePrompt("modified"));
  await act(() => changePrompt(""));
  expect(protection.wouldBlock([path])).toBe(false);
  await act(async () => { await navigate("/terminal/local"); });
  await act(() => openAsset("directory"));
  await act(() => changeIcon("amber"));
  await act(() => changeIcon("default"));
  expect(protection.wouldBlock(["/terminal/local"])).toBe(false);
  expect(getWorkspaceResourceCounts().dirty).toBe(0);
  expect(save).not.toHaveBeenCalled();
});

it("does not expose a transient asset credential in the discard prompt or resource counters", async () => {
  const path = "/terminal/local";
  await render(path);
  await act(() => openAsset("ssh"));
  expect(protection.wouldBlock([path])).toBe(false);
  credential.value = "isolated-credential";
  expect(protection.wouldBlock([path])).toBe(true);
  let choice!: Promise<boolean>;
  await act(async () => { choice = protection.request([path], close); });
  expect(prompt.open).toBe(true);
  expect(JSON.stringify([prompt.description, getWorkspaceResourceCounts()])).not.toContain(credential.value);
  await act(async () => { prompt.onOpenChange(false); expect(await choice).toBe(false); });
  expect(credential.value).toBe("isolated-credential");
  credential.value = "";
  expect(protection.wouldBlock([path])).toBe(false);
  expect(close).not.toHaveBeenCalled();
});

it("keeps a pending asset mutation and an independent session until their own completions", async () => {
  const path = "/terminal/local";
  await render(path);
  let complete!: () => void;
  const mutation = vi.spyOn(commands, "mutateTerminalAsset").mockImplementation(() => new Promise(resolve => {
    complete = () => resolve({ status: "ok", data: { schemaVersion: 1, revision: 2, assets: [] } });
  }));
  let disconnect!: () => void;
  await act(async () => {
    disconnect = acquireWorkspaceLease(path, "consumer");
    assetActions.onClone({ id: "fixture", createdAt: "", updatedAt: "", input: {
      parentId: null, name: "Test", notes: "", expiresAt: null, target: { kind: "directory" },
    } });
  });
  try {
    await act(async () => { await navigate("/overview"); });
    await act(() => useWorkspaceTabsStore.getState().closeTab(path));
    expect(getWorkspaceResourceCounts()).toMatchObject({ pending: 1, consumers: 1 });
    await act(async () => { complete(); });
    expect(getWorkspaceResourceCounts()).toMatchObject({ pending: 0, consumers: 1 });
    expect(mutation).toHaveBeenCalledOnce();
  } finally {
    await act(() => disconnect());
  }
  expect(getWorkspaceResourceCounts()).toMatchObject({ pending: 0, consumers: 0 });
});

it.each(["/files/explorer", "/files/drafts", "/api"])("only forwards a changed flag when a name in %s is edited", async path => {
  await render(path);
  const original = displayedName;
  expect(protection.wouldBlock([path])).toBe(false);
  await act(() => changeName("isolated new name"));
  expect(protection.wouldBlock([path])).toBe(true);
  await act(() => changeName(original));
  expect(protection.wouldBlock([path])).toBe(false);
  await act(() => changeName("isolated new name"));
  await act(async () => { await navigate("/overview"); });
  const tabs = useWorkspaceTabsStore.getState();
  let decision!: Promise<boolean>;
  const requestClose = () => { decision = protection.request([path], () => tabs.closeTab(path)); };
  await act(async () => requestClose());
  expect(prompt.open).toBe(true);
  expect(prompt.description).not.toContain("isolated");
  await act(async () => { prompt.onOpenChange(false); expect(await decision).toBe(false); });
  expect(displayedName).toBe("isolated new name");
  await act(async () => requestClose());
  await act(async () => { await prompt.onConfirm(); expect(await decision).toBe(true); });
  expect(changed.mock.calls.every(args => args.length === 1 && typeof args[0] === "boolean")).toBe(true);
  expect(save).not.toHaveBeenCalled();
  expect(getWorkspaceResourceCounts()).toMatchObject({ consumers: 0, dirty: 0, pending: 0 });
});
