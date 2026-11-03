import { startCompletion } from "@codemirror/autocomplete";
import { createContext, useContext, useEffect, useMemo, useRef, type ComponentProps, type HTMLAttributes, type InputHTMLAttributes } from "react";
import { TextCodeEditor, type TextCodeEditorHandle } from "../../components/editors/TextCodeEditor";
import { collectionVariableExtension, type VariableSuggestion } from "./variable-completion";
export const CollectionVariablesContext = createContext<readonly VariableSuggestion[]>([]);
export function CollectionVariableEditor(props: ComponentProps<typeof TextCodeEditor>) {
  const items = useContext(CollectionVariablesContext);
  const editor = useRef<TextCodeEditorHandle>(null);
  useEffect(() => editor.current?.refresh(), [items]);
  const latest = useRef(items); latest.current = items;
  const extension = useMemo(() => collectionVariableExtension(() => latest.current), []);
  return <TextCodeEditor ref={editor} {...props} extensions={extension} onCompletionRequest={view => { startCompletion(view); }} />;
}
// Reuse the existing editor for consistent insertion, keyboard completion and token decoration.
export function CollectionVariableInput({ value, onValueChange, ...props }: Omit<InputHTMLAttributes<HTMLInputElement>, "onChange" | "value" | "onFocus" | "onBlur" | "onKeyDown"> & Pick<HTMLAttributes<HTMLDivElement>, "onFocus" | "onBlur" | "onKeyDown"> & { value: string; onValueChange: (value: string) => void }) {
  return <div className="collection-variable-input" data-disabled={props.disabled} title={props.title} onFocus={props.onFocus} onBlur={props.onBlur} onKeyDown={event => {
    props.onKeyDown?.(event);
    if (event.key === "Enter" && !event.defaultPrevented) { event.preventDefault(); event.currentTarget.closest("form")?.requestSubmit(); }
  }}>
    <CollectionVariableEditor singleLine placeholder={props.placeholder} appearance="document" ariaLabel={String(props["aria-label"] ?? "变量输入")} fileName="variable.txt" initialValue={value} value={value} maxLength={props.maxLength ?? 8192} readOnly={!!props.disabled || !!props.readOnly} onChange={onValueChange} onSave={() => undefined} />
  </div>;
}
