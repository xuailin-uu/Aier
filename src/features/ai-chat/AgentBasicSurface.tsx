import { MarkdownContext, type ReactCatalogComponent } from "@a2ui/react";
import { createFunctionImplementation } from "@a2ui/web_core";
import { basicCatalog, injectBasicCatalogStyles, OpenUrlApi } from "@a2ui/web_core/catalogs/basic/v1";
import DOMPurify from "dompurify";
import { marked } from "marked";
import { toast } from "sonner";
import { commands, type ReplySurface } from "../../lib/ipc/bindings";
import { AgentSurfaceView } from "./AgentSurfaceView";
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

const renderText = async (markdown: string) => DOMPurify.sanitize(marked.parseInline(markdown, { async: false }), {
  ALLOWED_TAGS: ["strong", "em", "code", "del", "br"],
  ALLOWED_ATTR: [],
});
const maxActionBytes = 4096;
injectBasicCatalogStyles();

export default function AgentBasicSurface({ message, onUiAction }: {
  message: ReplySurface;
  onUiAction?: ((text: string) => void) | undefined;
}) {
  return (
    <div className="ai-chat-basic-ui" aria-label="回复交互组件" role="group">
      <MarkdownContext.Provider value={renderText}>
        <AgentSurfaceView message={message} catalog={catalog} onAction={action => {
          const data = JSON.stringify({ action: action.name, values: action.context }, null, 2);
          if (new TextEncoder().encode(data).length > maxActionBytes) {
            toast.warning("表单内容超过 4 KiB，请缩短后再添加到对话。");
            return;
          }
          onUiAction?.(`我选择了回复中的操作，表单数据如下。\n\n\`\`\`json\n${data}\n\`\`\``);
        }} />
      </MarkdownContext.Provider>
    </div>
  );
}
