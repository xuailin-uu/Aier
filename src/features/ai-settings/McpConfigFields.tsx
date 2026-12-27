import { runWorkspaceOperation, useSettingsPath, useSettingsResidency } from "../../lib/workspace-resources";
import { useState } from "react";
import { ChevronDown, FolderOpen, LoaderCircle } from "lucide-react";
import { Collapsible } from "radix-ui";

import {
  ElementButton as Button,
  SecretField,
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
  Switch,
} from "../../components/ui";
import { commands, type McpConfigField } from "../../lib/ipc/bindings";
import { commandData, errorMessage } from "./ipc";

type Props = {
  disabled?: boolean;
  fields: McpConfigField[];
  idPrefix: string;
  ownerId: string;
  pluginId?: string;
  secretConfigured?: Record<string, boolean>;
  secretPreviews?: Record<string, string>;
  values: Record<string, string>;
  onChange: (id: string, value: string) => void;
};

export function McpConfigFields({
  disabled = false,
  fields,
  idPrefix,
  ownerId,
  pluginId,
  secretConfigured = {},
  secretPreviews = {},
  values,
  onChange,
}: Props) {
  const [advancedOpen, setAdvancedOpen] = useState(false);
  const [pathBusy, setPathBusy] = useState<string | null>(null);
  const [pathError, setPathError] = useState<string | null>(null);
  const path = useSettingsPath("/settings/ai/plugins");
  useSettingsResidency(path, pathBusy ? "selecting" : null);
  const primary = fields.filter((field) => !field.advanced);
  const advanced = fields.filter((field) => field.advanced);

  const choosePath = async (field: McpConfigField) => {
    if (pathBusy) return;
    setPathBusy(field.id);
    setPathError(null);
    try {
      const selected = await runWorkspaceOperation(path, () => commandData(
        commands.selectMcpPluginPath({
          ownerId,
          kind: field.pathKind ?? "directory",
        }),
      ));
      if (selected) onChange(field.id, selected);
    } catch (error) {
      setPathError(errorMessage(error));
    } finally {
      setPathBusy(null);
    }
  };

  const renderField = (field: McpConfigField) => {
    const controlId = `${idPrefix}-${field.id.replace(/[^a-zA-Z0-9_-]/g, "-")}`;
    const value = values[field.id] ?? "";
    const password = /password|passwd|passphrase|pwd|密码|口令/i.test(field.id + " " + field.label);
    const saved = field.secret && secretConfigured[field.id];
    const hint = saved ? "留空保留当前凭据。" : field.description;
    const rawAuthorization = field.secret && field.id.toLowerCase() === "header.authorization";

    return (
      <div className="field-label settings-form-grid__wide" key={field.id}>
        <label className="field-label__text" htmlFor={controlId}>
          {field.label}
          {field.required && <span className="field-required" aria-hidden="true">*</span>}
        </label>
        {field.secret ? (
          <SecretField
            key={pluginId ?? ownerId}
            label={field.label}
            id={controlId}
            password={password}
            saved={pluginId && secretConfigured[field.id] ? { type: "mcp", pluginId, fieldId: field.id } : undefined}
            preview={secretPreviews[field.id]}
            aria-required={field.required}
            disabled={disabled}
            maxLength={32768}
            placeholder={field.placeholder ?? undefined}
            value={value}
            onChange={(event) => onChange(field.id, event.target.value)}
          />
        ) : field.kind === "choice" ? (
          <Select
            value={value}
            disabled={disabled}
            onValueChange={(next) => onChange(field.id, next)}
          >
            <SelectTrigger id={controlId} aria-required={field.required} className="w-full">
              <SelectValue placeholder={field.placeholder ?? "请选择"} />
            </SelectTrigger>
            <SelectContent>
              {(field.choices ?? []).map((choice) => (
                <SelectItem key={choice} value={choice}>{choice}</SelectItem>
              ))}
            </SelectContent>
          </Select>
        ) : field.kind === "boolean" ? (
          <div className="mcp-config-field__switch">
            <Switch
              id={controlId}
              checked={value === "true"}
              disabled={disabled}
              onCheckedChange={(checked) => onChange(field.id, String(checked))}
            />
            <span>{value === "true" ? "开启" : "关闭"}</span>
          </div>
        ) : (
          <div className={field.kind === "path" ? "mcp-config-field__path" : undefined}>
            <input
              aria-required={field.required}
              autoComplete="off"
              className="settings-field-control"
              disabled={disabled}
              id={controlId}
              maxLength={32768}
              readOnly={field.kind === "path"}
              placeholder={field.placeholder ?? undefined}
              type={field.kind === "number" ? "number" : "text"}
              value={value}
              onChange={(event) => onChange(field.id, event.target.value)}
            />
            {field.kind === "path" && (
              <Button
                aria-label={`选择${field.label}`}
                className="settings-action settings-action--quiet settings-action--icon"
                disabled={disabled || pathBusy !== null}
                nativeType="button"
                title="选择路径"
                onClick={() => void choosePath(field)}
              >
                {pathBusy === field.id
                  ? <LoaderCircle className="is-spinning" size={15} />
                  : <FolderOpen size={15} />}
              </Button>
            )}
          </div>
        )}
        {hint && <small>{hint}</small>}
        {rawAuthorization && !saved && (
          <small>请按服务商要求输入完整的 Authorization 值。使用 Bearer 时，在令牌前加上 Bearer 和一个空格。</small>
        )}
      </div>
    );
  };

  return (
    <>
      {primary.map(renderField)}
      {advanced.length > 0 && (
        <Collapsible.Root
          className="mcp-config-advanced settings-form-grid__wide"
          open={advancedOpen}
          onOpenChange={setAdvancedOpen}
        >
          <Collapsible.Trigger className="mcp-config-advanced__trigger" type="button">
            <ChevronDown size={15} aria-hidden="true" />
            高级配置
            <span>{advanced.length} 项</span>
          </Collapsible.Trigger>
          <Collapsible.Content className="mcp-config-advanced__content">
            {advanced.map(renderField)}
          </Collapsible.Content>
        </Collapsible.Root>
      )}
      {pathError && <p className="form-error settings-form-grid__wide" role="alert">{pathError}</p>}
    </>
  );
}
