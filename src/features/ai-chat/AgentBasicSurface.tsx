import { A2uiSurface, MarkdownContext, type ReactCatalogComponent } from "@a2ui/react";
import { MessageProcessor, STRICT_VALIDATION, createFunctionImplementation, type SurfaceModel } from "@a2ui/web_core";
import { OpenUrlApi, basicCatalog, injectBasicCatalogStyles } from "@a2ui/web_core/catalogs/basic/v1";
import { CreateSurfaceMessageSchema } from "@a2ui/web_core/v1_0";
import DOMPurify from "dompurify";
import { marked } from "marked";
import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { toast } from "sonner";
import { stripUserSkillPrefix } from "../../lib/agent/skill-display";
import { commands, type BasicSurface, type JsonValue } from "../../lib/ipc/bindings";
import "./agent-basic-ui.css";

const openLink = createFunctionImplementation({ ...OpenUrlApi, allowedCallers: "rendererOnly" }, ({ url }) => {
  if (typeof url !== "string") return;
  void commands.openAiMessageLink(url)
    .then(result => { if (result.status === "error") toast.error("无法打开链接"); })
    .catch(() => toast.error("无法打开链接"));
});
const catalog = basicCatalog.copyWith<ReactCatalogComponent>({
  functions: [...basicCatalog.functions.values()].map(fn => fn.name === openLink.name ? openLink : fn),
});

const renderText = async (markdown: string) => DOMPurify.sanitize(
  marked.parseInline(stripUserSkillPrefix(markdown), { async: false }),
  { ALLOWED_TAGS: ["strong", "em", "code", "del", "br"], ALLOWED_ATTR: [] },
);
const displayProperties = new Set(["text", "title", "label", "description", "placeholder", "value"]);

function displayJson(value: JsonValue, visible: boolean): JsonValue {
  if (typeof value === "string") return visible ? stripUserSkillPrefix(value) : value;
  if (Array.isArray(value)) return value.map(item => displayJson(item, visible));
  if (value && typeof value === "object") {
    return Object.fromEntries(Object.entries(value).map(([key, entry]) => [
      key, key.startsWith("@") ? entry : displayJson(entry, visible || displayProperties.has(key)),
    ]));
  }
  return value;
}

export default function AgentBasicSurface({ message, onUiAction }: {
  message: BasicSurface;
  onUiAction?: ((text: string) => void) | undefined;
}) {
  const [result, setResult] = useState<{
    message: BasicSurface;
    surface: SurfaceModel<ReactCatalogComponent> | null;
  }>();
  const actionRef = useRef(onUiAction);
  useLayoutEffect(() => {
    actionRef.current = onUiAction;
  }, [onUiAction]);

  useEffect(() => {
    injectBasicCatalogStyles();
    const processor = new MessageProcessor([catalog], action => {
      const data = stripUserSkillPrefix(JSON.stringify({ action: action.name, values: action.context }, null, 2));
      actionRef.current?.("我选择了回复中的操作，表单数据如下。\n\n```json\n" + data + "\n```");
    }, { validationConfig: STRICT_VALIDATION });
    try {
      const { createSurface } = message;
      const payload = CreateSurfaceMessageSchema.parse({
        ...message,
        createSurface: {
          ...createSurface,
          components: createSurface.components.map(component => displayJson(component, false)),
          dataModel: displayJson(createSurface.dataModel, true),
        },
      });
      processor.processMessages(payload);
      setResult({ message, surface: processor.getSurfaces().get(payload.createSurface.surfaceId) ?? null });
    } catch {
      setResult({ message, surface: null });
    }
    return () => processor.dispose();
  }, [message]);

  if (!result || result.message !== message) return null;
  if (!result.surface) return <p role="status">回复组件无法显示</p>;
  return (
    <div className="ai-chat-basic-ui" aria-label="回复交互组件" role="group">
      <MarkdownContext.Provider value={renderText}>
        <A2uiSurface surface={result.surface} />
      </MarkdownContext.Provider>
    </div>
  );
}
