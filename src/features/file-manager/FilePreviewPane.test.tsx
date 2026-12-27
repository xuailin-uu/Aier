import { defaultScheduler, notifyManager, QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { act, StrictMode, useLayoutEffect, useRef, type ComponentProps, type ReactNode } from "react";
import { MemoryRouter } from "react-router-dom";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { createCommitHost } from "../../../test/react-commit-host";
import type { TextCodeEditor } from "../../components/editors";
import { WorkspaceProtectionProvider, useWorkspaceProtection } from "../../components/shell/WorkspaceProtection";
import { commands, type DirectoryEntry, type FilePreview, type TextFileContent } from "../../lib/ipc/bindings";
import { getWorkspaceResourceCounts, setNativeWindowVisible } from "../../lib/workspace-resources";
import { useWorkspaceTabsStore } from "../../stores/workspace-tabs-store";
import { FilePreviewPane } from "./FilePreviewPane";
import { emptyExplorerPosition, explorerPath } from "./handoff";

type Editor = ComponentProps<typeof TextCodeEditor>;
type Prompt = { open: boolean; onOpenChange(open: boolean): void; onConfirm(): Promise<void> };
let editor: { identity: symbol; props: Editor } | undefined;
let prompt: Prompt;
let protection: ReturnType<typeof useWorkspaceProtection>;
let root: ReturnType<typeof createCommitHost>["root"];
let client: QueryClient;
let position: ReturnType<typeof emptyExplorerPosition>;
const saved = vi.fn();
const original: DirectoryEntry = {
  entryRef: "file-a", name: "a.txt", displayPath: "scope/a.txt", isDirectory: false,
  isSymlink: false, isHidden: false, sizeBytes: 5, modifiedAt: null, permissions: null, userId: null, groupId: null,
};
const preview: FilePreview = { kind: "text", text: "first", dataUrl: null, mimeType: "text/plain", truncated: false };
const text: TextFileContent = { content: "first", encoding: "utf8Bom", revision: "revision-a" };
const ok = <T,>(data: T) => ({ status: "ok", data } as const);

let canHibernate: () => boolean;
vi.mock("../../lib/window-residency", () => ({
  useWindowResidency: (_path: unknown, clear: () => boolean) => { canHibernate = clear; return vi.fn(); },
}));
vi.mock("../../components/ui/ConfirmDialog", () => ({
  ConfirmDialog: (next: Prompt) => { prompt = next; return null; },
}));
vi.mock("../../components/ui", () => ({
  Glimpse: ({ children }: { children: ReactNode }) => children,
  GlimpseTrigger: () => null, GlimpseContent: () => null,
  severeToastClassName: "severe", showSaveSuccessToast: vi.fn(),
}));
vi.mock("../../components/editors", () => ({
  FileContentPreview: () => null,
  TextCodeEditor(props: Editor) {
    const identity = useRef(Symbol());
    useLayoutEffect(() => {
      editor = { identity: identity.current, props };
      return () => { editor = undefined; };
    });
    return null;
  },
}));
vi.mock("../../components/editors/FileMarkupPreview", () => ({
  FileMarkupPreview: () => null, MarkupToggle: () => null, supportsMarkup: () => false,
}));
vi.mock("./WorkbookPreview", () => ({ WorkbookPreview: () => null }));
vi.mock("./FileManagerIcon", () => ({ FileManagerIcon: () => null }));
vi.mock("sonner", () => ({ toast: { error: vi.fn() } }));

function Consumer({ entry }: { entry: DirectoryEntry }) {
  protection = useWorkspaceProtection();
  return <FilePreviewPane entry={entry} position={position} onEntrySaved={saved} />;
}
const render = (entry = original) => act(async () => {
  root.render(<StrictMode><MemoryRouter initialEntries={[explorerPath]}>
    <QueryClientProvider client={client}>
      <WorkspaceProtectionProvider><Consumer entry={entry} /></WorkspaceProtectionProvider>
    </QueryClientProvider>
  </MemoryRouter></StrictMode>);
});
const show = (visible: boolean) => act(async () => setNativeWindowVisible(visible));
const key = ["file-preview", original.entryRef];
const blocked = () => !canHibernate();

beforeEach(() => {
  notifyManager.setScheduler(queueMicrotask);
  root = createCommitHost().root;
  client = new QueryClient();
  position = emptyExplorerPosition();
  useWorkspaceTabsStore.getState().openTab(explorerPath);
  client.setQueryData(key, preview);
  client.setQueryData(["file-text-editor", original.entryRef], text);
  vi.spyOn(commands, "readFilePreview").mockResolvedValue(ok(preview));
  vi.spyOn(commands, "readTextFile").mockResolvedValue(ok(text));
  vi.spyOn(commands, "saveTextFile").mockResolvedValue(ok({ revision: "saved", modifiedAt: null, sizeBytes: 5 }));
  saved.mockClear();
});
afterEach(async () => {
  await act(async () => root.unmount());
  client.clear();
  notifyManager.setScheduler(defaultScheduler);
  setNativeWindowVisible(true);
  useWorkspaceTabsStore.getState().closeAllTabs();
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
  expect(getWorkspaceResourceCounts()).toMatchObject({ consumers: 0, dirty: 0, pending: 0 });
});

it.each(["missing", "binary"])("retains the same dirty editor after a stale preview becomes %s", async failure => {
  await render();
  const mounted = editor!.identity;
  await act(() => editor!.props.onChange("my unsaved text"));
  expect(blocked()).toBe(true);
  await show(false);
  await show(true);
  expect(commands.readFilePreview).not.toHaveBeenCalled();
  await show(false);
  await act(async () => {
    client.setQueryData(key, preview, { updatedAt: Date.now() - 31_000 });
    client.setQueryData(["file-text-editor", original.entryRef], { ...text, revision: "external", content: "replacement" });
  });
  if (failure === "missing") vi.mocked(commands.readFilePreview).mockRejectedValueOnce(new Error("missing"));
  else vi.mocked(commands.readFilePreview).mockResolvedValueOnce(ok({ ...preview, kind: "unsupported" }));
  await show(true);
  expect(commands.readFilePreview).toHaveBeenCalledExactlyOnceWith({ entryRef: original.entryRef });
  expect(commands.readTextFile).not.toHaveBeenCalled();
  expect(editor?.identity).toBe(mounted);
  expect(position.editor?.revision).toBe(text.revision);
  expect(blocked()).toBe(true);
  expect(commands.saveTextFile).not.toHaveBeenCalled();

  vi.mocked(commands.saveTextFile).mockResolvedValueOnce({ status: "error", error: {
    code: "file.save_conflict", message: "changed", retryable: false, field: null, requestId: "local",
  } });
  await act(async () => editor!.props.onSave());
  expect(commands.saveTextFile).toHaveBeenCalledExactlyOnceWith({
    entryRef: original.entryRef, content: "my unsaved text", encoding: text.encoding, expectedRevision: text.revision,
  });
  expect(saved).not.toHaveBeenCalled();
  expect(editor?.identity).toBe(mounted);
  expect(blocked()).toBe(true);
  const close = vi.fn();
  await act(async () => { void protection.request([explorerPath], close); });
  expect(prompt.open).toBe(true);
  await act(async () => prompt.onOpenChange(false));
  expect(editor?.identity).toBe(mounted);
  expect(close).not.toHaveBeenCalled();
  await act(async () => { void protection.request([explorerPath], close); });
  await act(async () => prompt.onConfirm());
  expect(close).toHaveBeenCalledOnce();
  expect(editor).toBeUndefined();
  expect(commands.saveTextFile).toHaveBeenCalledOnce();
});

it("ignores stale callbacks after a new selection and never creates an editor from an old preview", async () => {
  await render();
  const mounted = editor!.identity;
  await act(() => editor!.props.onHistoryChange!(true, false));
  expect(getWorkspaceResourceCounts().consumers).toBe(1);
  await act(async () => { client.setQueryData(key, { ...preview, kind: "unsupported" }); });
  expect(editor?.identity).toBe(mounted);
  const second = { ...original, name: "b.txt", displayPath: "scope/b.txt", entryRef: "file-b" };
  vi.mocked(commands.readFilePreview).mockRejectedValueOnce(new Error("denied"));
  await render(second);
  expect(editor).toBeUndefined();
  expect(getWorkspaceResourceCounts().consumers).toBe(0);
  await act(async () => { client.setQueryData(key, preview); });
  expect(editor).toBeUndefined();
  expect(commands.readTextFile).not.toHaveBeenCalled();
  expect(commands.saveTextFile).not.toHaveBeenCalled();
  vi.mocked(commands.readTextFile).mockResolvedValueOnce(ok({ ...text, revision: "revision-b", content: "second" }));
  await act(async () => { client.setQueryData(["file-preview", second.entryRef], { ...preview, text: "second" }); });
  expect(editor?.identity).not.toBe(mounted);
  expect(editor?.props.initialValue).toBe("second");
  expect(position.editor).toMatchObject({ entryRef: "file-b", revision: "revision-b" });
  expect(blocked()).toBe(false);
});

it("retains concurrent typing and advances the expected revision only after each explicit save", async () => {
  await render();
  const mounted = editor!.identity;
  let complete!: () => void;
  vi.mocked(commands.saveTextFile).mockImplementationOnce(() => new Promise(resolve => {
    complete = () => resolve(ok({ revision: "saved-v1", modifiedAt: null, sizeBytes: 4 }));
  }));
  await act(() => editor!.props.onChange("edit"));
  await act(() => { editor!.props.onSave(); editor!.props.onSave(); });
  await act(() => editor!.props.onChange("later edit"));
  await show(false);
  await act(async () => { complete(); });
  expect(commands.saveTextFile).toHaveBeenCalledOnce();
  expect(blocked()).toBe(true);
  expect(position.editor?.revision).toBe("saved-v1");
  await show(true);
  expect(editor?.identity).toBe(mounted);
  await act(async () => editor!.props.onSave());
  expect(commands.saveTextFile).toHaveBeenLastCalledWith({
    entryRef: original.entryRef, encoding: text.encoding, content: "later edit", expectedRevision: "saved-v1",
  });
  expect(saved).toHaveBeenCalledTimes(2);
  expect(blocked()).toBe(false);
  await act(async () => { client.setQueryData(key, { ...preview, kind: "unsupported" }); });
  expect(editor).toBeUndefined();
});
