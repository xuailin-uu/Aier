import { Eye, EyeOff, LoaderCircle } from "lucide-react";
import { useEffect, useImperativeHandle, useLayoutEffect, useRef, useState, type ComponentProps, type SyntheticEvent } from "react";
import { toast } from "sonner";
import { commands, type CredentialField } from "../../lib/ipc/bindings";
import { maskKeyPreview } from "./secret-preview";
import { CopyButton } from "./CopyButton";

type Props = Omit<ComponentProps<"input">, "type"> & {
  label: string;
  password?: boolean;
  saved?: CredentialField | undefined;
  preview?: string | null | undefined;
};

function preventTransfer(event: SyntheticEvent) {
  event.preventDefault();
  event.stopPropagation();
}

async function readField(field: CredentialField, preview: boolean) {
  const result = await commands.readCredentialField(field, preview);
  if (result.status !== "ok") throw new Error("无法读取凭据");
  return result.data;
}

// The saved value is shown in a separate read-only input. Form refs always
// point to the replacement draft, even while the saved value is visible.
export function SecretField({
  label, password = false, saved, preview, ref, onChange, disabled, placeholder,
  className = "settings-field-control", ...props
}: Props) {
  const draft = useRef<HTMLInputElement>(null);
  const viewer = useRef<HTMLInputElement>(null);
  const revision = useRef(0);
  const [visible, setVisible] = useState(false);
  const [reading, setReading] = useState(false);
  const [masked, setMasked] = useState("");
  const [draftMask, setDraftMask] = useState("");
  const [hasDraft, setHasDraft] = useState(Boolean(props.value));
  const identity = JSON.stringify(saved);
  useImperativeHandle(ref, () => draft.current!, []);

  useEffect(() => {
    const hide = () => {
      revision.current++;
      if (viewer.current) viewer.current.value = "";
      setVisible(false);
      setReading(false);
    };
    window.addEventListener("blur", hide);
    return () => {
      window.removeEventListener("blur", hide);
      revision.current++;
    };
  }, []);

  useLayoutEffect(() => {
    const field = viewer.current;
    setReading(false);
    if (!draft.current?.value) setVisible(false);
    return () => {
      revision.current++;
      if (field) field.value = "";
    };
  }, [identity]);

  useEffect(() => {
    let active = true;
    setMasked("");
    if (saved && !password && !preview) {
      void readField(saved, true).then((value) => {
        if (active) setMasked(value);
      }).catch(() => { /* Keep a fully masked placeholder if preview is unavailable. */ });
    }
    return () => { active = false; };
  }, [identity, password, preview]);

  const hasValue = props.value === undefined ? hasDraft : Boolean(props.value);
  const showSaved = visible && !!saved && !hasValue;
  const toggle = async () => {
    if (visible || hasValue || !saved) {
      if (viewer.current) viewer.current.value = "";
      setVisible(!visible);
      return;
    }
    const ticket = ++revision.current;
    setReading(true);
    try {
      const value = await readField(saved, false);
      if (ticket !== revision.current || !viewer.current || draft.current?.value) return;
      viewer.current.value = value;
      setVisible(true);
    } catch {
      if (ticket === revision.current) toast.error("无法查看" + label);
    } finally {
      if (ticket === revision.current) setReading(false);
    }
  };
  const copyValue = async () => {
    if (draft.current?.value) return draft.current.value;
    if (!saved) throw new Error("尚未填写");
    const ticket = revision.current;
    const value = await readField(saved, false);
    if (ticket !== revision.current || !draft.current) throw new Error("已关闭");
    return value;
  };
  const toggleLabel = (visible ? "隐藏" : "查看") + label;
  const mask = password ? "••••••" : preview || masked || "••••••";
  const copyLabel = label === "API Key" ? "复制 API Key" : "复制" + label;
  const guard = password ? preventTransfer : undefined;
  return (
    <span className="settings-password-field" data-password={password}
      onCopyCapture={guard} onCutCapture={guard} onDragStartCapture={guard}>
      <input
        autoComplete="new-password" spellCheck={false} {...props} ref={draft}
        className={className} type={visible && !showSaved ? "text" : "password"}
        hidden={showSaved} disabled={disabled} aria-label={props["aria-label"] ?? label}
        placeholder={saved ? mask : placeholder}
        onChange={(event) => {
          revision.current++;
          setReading(false);
          setHasDraft(Boolean(event.target.value));
          if (!password) setDraftMask(maskKeyPreview(event.target.value));
          if (!event.target.value) setVisible(false);
          onChange?.(event);
        }}
      />
      <input
        className={className} ref={viewer} hidden={!showSaved} disabled={disabled}
        type="text" readOnly spellCheck={false} autoComplete="off"
        aria-label={"已保存的" + label} title="隐藏后可输入新值"
      />
      {!password && !visible && hasValue && draftMask && (
        <span className="settings-password-field__preview" aria-hidden="true">{draftMask}</span>
      )}
      <span className="settings-password-field__actions">
        <button type="button" aria-label={toggleLabel} title={toggleLabel} aria-pressed={visible}
          className="settings-password-field__toggle" disabled={disabled || reading}
          onClick={() => void toggle()}>
          {reading ? <LoaderCircle className="is-spinning" size={16} /> : visible ? <EyeOff size={16} /> : <Eye size={16} />}
        </button>
        {!password && (
          <CopyButton iconOnly className="settings-password-field__toggle" animated={false}
            aria-label={copyLabel} title={copyLabel}
            text={copyValue} disabled={disabled || (!saved && !hasValue)}
            onCopyError={() => { if (draft.current) toast.error("无法复制" + label); }}
          />
        )}
      </span>
    </span>
  );
}
