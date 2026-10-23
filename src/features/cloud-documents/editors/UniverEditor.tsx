import { useEffect, useImperativeHandle, useRef, type Ref } from "react";
import { CommandType, createUniver, LifecycleStages, LocaleType, type IWorkbookData } from "@univerjs/presets";
import { UniverSheetsCorePreset } from "@univerjs/preset-sheets-core";
import zhCN from "@univerjs/preset-sheets-core/locales/zh-CN";

import "@univerjs/preset-sheets-core/lib/index.css";
import "./editors.css";

export type UniverEditorHandle = { snapshot: () => IWorkbookData };
type Runtime = ReturnType<typeof createUniver>;
type Props = {
  initialSnapshot: Partial<IWorkbookData>;
  dark: boolean;
  onDirty: () => void;
  onReady?: (ready: boolean) => void;
  ref?: Ref<UniverEditorHandle>;
};

export function UniverEditor({ initialSnapshot, dark, onDirty, onReady, ref }: Props) {
  const hostRef = useRef<HTMLDivElement>(null);
  const runtimeRef = useRef<Runtime | null>(null);
  const initial = useRef(structuredClone(initialSnapshot));
  const callbacks = useRef({ onDirty, onReady });
  const darkRef = useRef(dark);
  callbacks.current = { onDirty, onReady };
  darkRef.current = dark;
  useImperativeHandle(ref, () => ({
    snapshot() {
      const workbook = runtimeRef.current?.univerAPI.getActiveWorkbook();
      if (!workbook) throw new Error("表格尚未就绪");
      return structuredClone(workbook.save());
    },
  }), []);
  useEffect(() => {
    const host = hostRef.current;
    if (!host) return;
    // Each generation owns its child container, including the delayed cleanup.
    // This is required by Univer's nested React root under React StrictMode.
    const container = document.createElement("div");
    container.className = "cloud-editor__univer-container";
    host.append(container);
    const runtime = createUniver({
      locale: LocaleType.ZH_CN,
      locales: { [LocaleType.ZH_CN]: zhCN },
      darkMode: darkRef.current,
      presets: [UniverSheetsCorePreset({ container })],
    });
    let rendered = false;
    const lifecycle = runtime.univerAPI.addEvent(runtime.univerAPI.Event.LifeCycleChanged, ({ stage }) => {
      if (stage >= LifecycleStages.Rendered && !rendered) {
        rendered = true;
        callbacks.current.onReady?.(true);
      }
    });
    try {
      runtime.univerAPI.createWorkbook(structuredClone(initial.current));
    } catch (error) {
      lifecycle.dispose();
      queueMicrotask(() => { runtime.univer.dispose(); container.remove(); });
      throw error;
    }
    runtimeRef.current = runtime;
    // Mutations change persisted workbook data; selection/viewport operations do not.
    const subscription = runtime.univerAPI.addEvent(runtime.univerAPI.Event.CommandExecuted, (event) => {
      if (rendered && event.type === CommandType.MUTATION) callbacks.current.onDirty();
    });
    return () => {
      lifecycle.dispose();
      subscription.dispose();
      if (runtimeRef.current === runtime) runtimeRef.current = null;
      callbacks.current.onReady?.(false);
      queueMicrotask(() => { runtime.univer.dispose(); container.remove(); });
    };
  }, []);
  useEffect(() => { runtimeRef.current?.univerAPI.toggleDarkMode(dark); }, [dark]);
  return <div className="cloud-editor cloud-editor--sheet" ref={hostRef} aria-label="表格编辑器" />;
}
