import { useEffect, useImperativeHandle, useRef, type Ref } from "react";
import { CommandType, createUniver, LifecycleStages, LocaleType, mergeLocales, type IWorkbookData } from "@univerjs/presets";
import { UniverSheetsCorePreset } from "@univerjs/preset-sheets-core";
import zhCN from "@univerjs/preset-sheets-core/locales/zh-CN";
import { UniverSheetsSortPreset } from "@univerjs/preset-sheets-sort";
import sortZhCN from "@univerjs/preset-sheets-sort/locales/zh-CN";
import { UniverSheetsFilterPreset } from "@univerjs/preset-sheets-filter";
import filterZhCN from "@univerjs/preset-sheets-filter/locales/zh-CN";
import { UniverSheetsConditionalFormattingPreset } from "@univerjs/preset-sheets-conditional-formatting";
import conditionalFormattingZhCN from "@univerjs/preset-sheets-conditional-formatting/locales/zh-CN";

import "@univerjs/preset-sheets-core/lib/index.css";
import "@univerjs/preset-sheets-sort/lib/index.css";
import "@univerjs/preset-sheets-filter/lib/index.css";
import "@univerjs/preset-sheets-conditional-formatting/lib/index.css";
import "./editors.css";

export type UniverEditorHandle = { activeSheetId: () => string | undefined; snapshot: () => IWorkbookData; flush: (commitEditing?: boolean) => Promise<IWorkbookData>; hasPendingChanges: () => boolean };
type Runtime = ReturnType<typeof createUniver>;
type Props = {
  initialSnapshot: Partial<IWorkbookData>;
  dark: boolean;
  readOnly?: boolean;
  onPending?: () => void;
  onSave?: () => void;
  onDirty: () => void;
  onReady?: (ready: boolean) => void;
  ref?: Ref<UniverEditorHandle>;
};

export function UniverEditor({ initialSnapshot, dark, onDirty, onReady, ref, readOnly = false, onPending, onSave }: Props) {
  const hostRef = useRef<HTMLDivElement>(null);
  const runtimeRef = useRef<Runtime | null>(null);
  const initial = useRef(structuredClone(initialSnapshot));
  const callbacks = useRef({ onDirty, onReady, readOnly, onPending, onSave });
  const darkRef = useRef(dark);
  callbacks.current = { onDirty, onReady, readOnly, onPending, onSave };
  darkRef.current = dark;
  useImperativeHandle(ref, () => ({
    activeSheetId: () => runtimeRef.current?.univerAPI.getActiveWorkbook()?.getActiveSheet().getSheetId(),
    async flush(commitEditing = true) {
      const workbook = runtimeRef.current?.univerAPI.getActiveWorkbook();
      if (!workbook) throw new Error("表格尚未就绪");
      if (commitEditing && workbook.isCellEditing()) {
        const ended = await workbook.endEditingAsync(true);
        if (!ended || workbook.isCellEditing()) throw new Error("当前单元格尚未提交，请确认输入后重试保存");
      }
      // XLS/CSV export cached values, so explicit saves must include applied formula results.
      if (commitEditing) await runtimeRef.current?.univerAPI.getFormula().onCalculationResultApplied(5_000);
      return structuredClone(workbook.save());
    },
    hasPendingChanges: () => runtimeRef.current?.univerAPI.getActiveWorkbook()?.isCellEditing() ?? false,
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
    let runtime: Runtime;
    try { runtime = createUniver({
      locale: LocaleType.ZH_CN,
      locales: { [LocaleType.ZH_CN]: mergeLocales(zhCN, sortZhCN, filterZhCN, conditionalFormattingZhCN) },
      darkMode: darkRef.current,
      presets: [
        UniverSheetsCorePreset({ container }),
        UniverSheetsSortPreset(),
        UniverSheetsFilterPreset(),
        UniverSheetsConditionalFormattingPreset(),
      ],
    }); } catch (error) { container.remove(); throw error; }
    let rendered = false;
    const lifecycle = runtime.univerAPI.addEvent(runtime.univerAPI.Event.LifeCycleChanged, ({ stage }) => {
      if (stage >= LifecycleStages.Rendered && !rendered) {
        rendered = true;
        runtime.univerAPI.getActiveWorkbook()?.setEditable(!callbacks.current.readOnly);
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
      if (rendered && event.type === CommandType.MUTATION) {
        if (runtime.univerAPI.getActiveWorkbook()?.isCellEditing()) callbacks.current.onPending?.();
        else callbacks.current.onDirty();
      }
    });
    const editing = runtime.univerAPI.addEvent(runtime.univerAPI.Event.SheetEditStarted, () => {
      if (rendered && !callbacks.current.readOnly) callbacks.current.onPending?.();
    });
    const editEnded = runtime.univerAPI.addEvent(runtime.univerAPI.Event.SheetEditEnded, () => {
      if (rendered && !callbacks.current.readOnly) callbacks.current.onDirty();
    });
    return () => {
      editEnded.dispose();
      editing.dispose();
      lifecycle.dispose();
      subscription.dispose();
      if (runtimeRef.current === runtime) runtimeRef.current = null;
      callbacks.current.onReady?.(false);
      queueMicrotask(() => { runtime.univer.dispose(); container.remove(); });
    };
  }, []);
  useEffect(() => { runtimeRef.current?.univerAPI.toggleDarkMode(dark); }, [dark]);
  useEffect(() => { runtimeRef.current?.univerAPI.getActiveWorkbook()?.setEditable(!readOnly); }, [readOnly]);
  return <div className="cloud-editor cloud-editor--sheet" ref={hostRef} aria-label="表格编辑器" onKeyDownCapture={event => {
    if ((event.ctrlKey || event.metaKey) && event.key.toLowerCase() === "s" && callbacks.current.onSave) {
      event.preventDefault(); event.stopPropagation();
      if (!readOnly) callbacks.current.onSave();
    }
  }} />;
}
