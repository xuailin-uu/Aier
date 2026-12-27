import { useEffect, useMemo, useState, type ComponentType, type ReactNode } from "react";
import { useVirtualizer } from "@tanstack/react-virtual";
import { Bot, Check, Server } from "lucide-react";
import { Dialog } from "radix-ui";
import modelRules from "virtual:lobe-model-index";
import "./model-icon.css";

import { SearchField } from "../../components/ui/SearchField";
import { DialogCloseButton } from "../../components/ui/DialogCloseButton";
import { ElementButton as Button } from "../../components/ui/Element";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "../../components/ui/Select";
import type { AiIcon } from "../../lib/ipc/bindings";

type LobeIconProps = {
  "aria-hidden"?: boolean;
  className?: string;
  size?: number | string;
};

type LobeIconComponent = ComponentType<LobeIconProps>;
type LobeIconModule = { default: LobeIconComponent };
type LobeIconLoader = () => Promise<LobeIconModule>;

const lobeIconPrefix = "/node_modules/@lobehub/icons/es/";
const lobeAvatarIconSuffix = "/components/Avatar.js";
const lobeColorIconSuffix = "/components/Color.js";
const lobeAvatarIconModules = import.meta.glob<LobeIconModule>(
  "/node_modules/@lobehub/icons/es/*/components/Avatar.js",
);
const lobeColorIconModules = import.meta.glob<LobeIconModule>(
  "/node_modules/@lobehub/icons/es/*/components/Color.js",
);

function createLobeIconLoaders(
  modules: Record<string, LobeIconLoader>,
  suffix: string,
): Map<string, LobeIconLoader> {
  return new Map(
    Object.entries(modules).flatMap(([path, loader]) => {
      if (!path.startsWith(lobeIconPrefix) || !path.endsWith(suffix)) return [];
      const name = path.slice(lobeIconPrefix.length, -suffix.length);
      return [[name, loader] as const];
    }),
  );
}

const lobeAvatarIconLoaders = createLobeIconLoaders(
  lobeAvatarIconModules,
  lobeAvatarIconSuffix,
);
const lobeColorIconLoaders = createLobeIconLoaders(
  lobeColorIconModules,
  lobeColorIconSuffix,
);
const lobeIconLoaders = new Map<string, LobeIconLoader>(
  [...lobeAvatarIconLoaders].map(([name, avatarLoader]) => [
    name,
    lobeColorIconLoaders.get(name) ?? avatarLoader,
  ] as const),
);
const loadedLobeIcons = new Map<string, LobeIconComponent>();
const pendingLobeIcons = new Map<string, Promise<LobeIconComponent>>();

export const lobeIconOptions = [...lobeIconLoaders.keys()].sort((left, right) =>
  left.localeCompare(right, "en", { numeric: true }),
);

function brandKey(name: string) {
  return name.toLowerCase().replace(/[\s._-]+/g, "");
}

const brandsByName = new Map(lobeIconOptions.map((name) => [brandKey(name), name]));

export function serviceBrand(name: string, mcp = false): string | undefined {
  const label = mcp ? name.replace(/[\s._-]+mcp(?:[\s._-]+server)?$/i, "") : name;
  return brandsByName.get(brandKey(label)) ?? (mcp ? "MCP" : undefined);
}

const modelBrands = modelRules.map(([name, keywords]) => ({
  name,
  pattern: new RegExp(keywords.join("|"), "i"),
}));

export function modelIcon(modelId: string, saved?: AiIcon | null, provider?: AiIcon | null): AiIcon | null {
  if (saved) return saved;
  const parts = modelId.trim().split("/").reverse();
  // A router or vendor prefix must not mask the model family.
  for (const part of parts) {
    if (!part) continue;
    const brand = serviceBrand(part) ?? serviceBrand(part.split(/[-.:]/)[0] ?? "")
      ?? modelBrands.find(rule => rule.pattern.test(part))?.name;
    if (brand && lobeIconLoaders.has(brand)) return { source: "lobe", value: brand };
  }
  return provider ?? null;
}

export function lobeIconVariant(name: string): "avatar" | "color" | null {
  if (lobeColorIconLoaders.has(name)) return "color";
  if (lobeAvatarIconLoaders.has(name)) return "avatar";
  return null;
}

function loadLobeIcon(name: string): Promise<LobeIconComponent> | null {
  const loaded = loadedLobeIcons.get(name);
  if (loaded) return Promise.resolve(loaded);
  const pending = pendingLobeIcons.get(name);
  if (pending) return pending;
  const loader = lobeIconLoaders.get(name);
  if (!loader) return null;
  const request = loader()
    .then((module) => {
      loadedLobeIcons.set(name, module.default);
      pendingLobeIcons.delete(name);
      return module.default;
    })
    .catch((error: unknown) => {
      pendingLobeIcons.delete(name);
      throw error;
    });
  pendingLobeIcons.set(name, request);
  return request;
}

function useLobeIcon(name: string | null): LobeIconComponent | null {
  const [loaded, setLoaded] = useState<{ name: string; icon: LobeIconComponent } | null>(null);

  useEffect(() => {
    if (!name || loadedLobeIcons.has(name)) return;
    let active = true;
    void loadLobeIcon(name)?.then(icon => {
      if (active) setLoaded({ name, icon });
    }).catch(() => {
      // Keep the model initial or provider fallback on load failure.
    });
    return () => { active = false; };
  }, [name]);

  if (!name) return null;
  return loaded?.name === name ? loaded.icon : loadedLobeIcons.get(name) ?? null;
}

function svgDataUrl(svg: string): string {
  return `data:image/svg+xml;charset=utf-8,${encodeURIComponent(svg)}`;
}

export function AiEntityIcon({
  icon: saved,
  kind,
  modelId,
  providerIcon,
  size = 18,
  fallbackBrand,
}: {
  icon: AiIcon | null | undefined;
  kind: "provider" | "model";
  size?: number;
  modelId?: string | undefined;
  providerIcon?: AiIcon | null | undefined;
  fallbackBrand?: string | undefined;
}) {
  const icon = kind === "model" && modelId ? modelIcon(modelId, saved, providerIcon) : saved;
  const [failedImage, setFailedImage] = useState<string | null>(null);
  const image = icon && icon.source !== "lobe" && icon.value !== failedImage ? icon : null;
  const brand = icon?.source === "lobe" && lobeIconLoaders.has(icon.value) ? icon.value : fallbackBrand;
  const LobeIcon = useLobeIcon(image ? null : brand ?? null);
  if (!image && brand && LobeIcon) {
    return (
      <LobeIcon
        aria-hidden={true}
        className="ai-entity-icon ai-entity-icon--brand"
        data-brand={brand}
        size={size}
      />
    );
  }
  if (image) {
    return (
      <img
        alt=""
        aria-hidden="true"
        className="ai-entity-icon ai-entity-icon--image"
        height={size}
        src={image.source === "svg" ? svgDataUrl(image.value) : image.value}
        onError={() => setFailedImage(image.value)}
        width={size}
      />
    );
  }
  if (kind === "model" && modelId) {
    const name = modelId.trim().split("/").filter(Boolean).at(-1) ?? "";
    return <span className="ai-entity-icon ai-entity-icon--initial" aria-hidden="true">{Array.from(name)[0]?.toUpperCase()}</span>;
  }
  const Fallback = kind === "provider" ? Server : Bot;
  return <Fallback aria-hidden="true" className="ai-entity-icon ai-entity-icon--fallback" size={size} />;
}

export function AiIconName({
  children,
  icon,
  kind,
  modelId,
  providerIcon,
}: {
  children: ReactNode;
  modelId?: string | undefined;
  providerIcon?: AiIcon | null | undefined;
  icon: AiIcon | null | undefined;
  kind: "provider" | "model";
}) {
  return (
    <span className="ai-icon-name">
      <AiEntityIcon icon={icon} kind={kind} modelId={modelId} providerIcon={providerIcon} />
      <span>{children}</span>
    </span>
  );
}

export function AiIconField({
  label = "图标",
  value,
  modelId,
  providerIcon,
  onChange,
}: {
  label?: string;
  modelId?: string;
  providerIcon?: AiIcon | null | undefined;
  value: AiIcon | null;
  onChange: (value: AiIcon | null) => void;
}) {
  const [lobePickerOpen, setLobePickerOpen] = useState(false);
  const source = value?.source ?? "none";
  const changeSource = (nextSource: string) => {
    if (nextSource === "none") {
      onChange(null);
    } else if (nextSource === "lobe") {
      onChange({
        source: "lobe",
        value: lobeIconLoaders.has("OpenAI") ? "OpenAI" : lobeIconOptions[0] ?? "",
      });
    } else {
      onChange({ source: nextSource as "url" | "svg", value: "" });
    }
  };

  return (
    <div className="field-label settings-form-grid__wide ai-icon-field">
      <span>{label}</span>
      <div className="ai-icon-field__controls">
        <span className="ai-icon-field__preview" title="图标预览">
          <AiEntityIcon icon={value} kind="model" modelId={modelId} providerIcon={providerIcon} size={22} />
        </span>
        <Select value={source} onValueChange={changeSource}>
          <SelectTrigger aria-label={`${label}来源`}><SelectValue /></SelectTrigger>
          <SelectContent>
            <SelectItem value="none">{modelId === undefined ? "默认图标" : "按模型 ID 自动匹配"}</SelectItem>
            <SelectItem value="lobe">LobeHub Icons</SelectItem>
            <SelectItem value="url">网络图片</SelectItem>
            <SelectItem value="svg">SVG 源码</SelectItem>
          </SelectContent>
        </Select>
        {source === "lobe" && (
          <Button
            className="settings-action settings-action--quiet ai-icon-field__lobe-trigger"
            onClick={() => setLobePickerOpen(true)}
          >
            <AiIconName icon={value} kind="model">{value?.value || "选择图标"}</AiIconName>
          </Button>
        )}
      </div>
      {source === "url" && (
        <input
          className="settings-field-control"
          maxLength={2048}
          placeholder="https://example.com/icon.svg"
          type="url"
          value={value?.value ?? ""}
          onChange={(event) => onChange({ source: "url", value: event.target.value })}
        />
      )}
      {source === "svg" && (
        <textarea
          className="ai-icon-field__svg"
          maxLength={32 * 1024}
          placeholder={'<svg xmlns="http://www.w3.org/2000/svg" ...>...</svg>'}
          rows={4}
          value={value?.value ?? ""}
          onChange={(event) => onChange({ source: "svg", value: event.target.value })}
        />
      )}
      <small>
        支持 HTTPS 图片、受限 SVG 源码或全部 {lobeIconOptions.length} 个 LobeHub 图标。
      </small>
      {lobePickerOpen && (
        <LobeIconPickerDialog
          selected={value?.source === "lobe" ? value.value : null}
          onClose={() => setLobePickerOpen(false)}
          onSelect={(iconName) => {
            onChange({ source: "lobe", value: iconName });
            setLobePickerOpen(false);
          }}
        />
      )}
    </div>
  );
}

function LobeIconPickerDialog({
  selected,
  onClose,
  onSelect,
}: {
  selected: string | null;
  onClose: () => void;
  onSelect: (iconName: string) => void;
}) {
  const [search, setSearch] = useState("");
  const [scrollElement, setScrollElement] = useState<HTMLDivElement | null>(null);
  const filteredIcons = useMemo(() => {
    const term = search.trim().toLocaleLowerCase();
    return term
      ? lobeIconOptions.filter((iconName) => iconName.toLocaleLowerCase().includes(term))
      : lobeIconOptions;
  }, [search]);
  const virtualizer = useVirtualizer({
    count: filteredIcons.length,
    getScrollElement: () => scrollElement,
    estimateSize: () => 42,
    overscan: 8,
  });

  return (
    <Dialog.Root open onOpenChange={(open) => !open && onClose()}>
      <Dialog.Portal>
        <Dialog.Overlay className="dialog-overlay" />
        <Dialog.Content className="dialog-content dialog-content--small lobe-icon-dialog">
          <div className="dialog-heading">
            <div>
              <Dialog.Title>选择 LobeHub 图标</Dialog.Title>
              <Dialog.Description>
                已读取当前安装版本中的全部 {lobeIconOptions.length} 个彩色品牌图标。
              </Dialog.Description>
            </div>
            <DialogCloseButton aria-label="关闭" title="关闭" />
          </div>
          <SearchField
            className="lobe-icon-dialog__search"
            aria-label="搜索 LobeHub 图标"
            autoFocus
            placeholder="搜索图标名称"
            value={search}
            onValueChange={setSearch}
          />
          <div className="lobe-icon-list" ref={setScrollElement}>
            {filteredIcons.length === 0 ? (
              <div className="settings-state">没有匹配的图标。</div>
            ) : (
              <div className="lobe-icon-list__canvas" style={{ height: virtualizer.getTotalSize() }}>
                {virtualizer.getVirtualItems().map((item) => {
                  const iconName = filteredIcons[item.index];
                  if (!iconName) return null;
                  const isSelected = iconName === selected;
                  return (
                    <button
                      aria-pressed={isSelected}
                      className={`lobe-icon-row${isSelected ? " is-selected" : ""}`}
                      key={iconName}
                      style={{ transform: `translateY(${item.start}px)` }}
                      title={iconName}
                      type="button"
                      onClick={() => onSelect(iconName)}
                    >
                      <AiEntityIcon icon={{ source: "lobe", value: iconName }} kind="model" />
                      <span>{iconName}</span>
                      {isSelected && <Check size={15} aria-hidden="true" />}
                    </button>
                  );
                })}
              </div>
            )}
          </div>
          <div className="lobe-icon-dialog__footer dialog-actions">
            <span>{filteredIcons.length} 个结果</span>
            <Dialog.Close className="el-button settings-action settings-action--quiet">取消</Dialog.Close>
          </div>
        </Dialog.Content>
      </Dialog.Portal>
    </Dialog.Root>
  );
}
