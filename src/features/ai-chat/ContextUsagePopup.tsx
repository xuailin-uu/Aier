import { FileArchive } from "lucide-react";
import { useState } from "react";
import {
  Context, ContextContent, ContextContentBody, ContextContentHeader,
  ContextInputUsage, ContextOutputUsage, ContextTrigger,
} from "../../components/ai-elements";
import { UsageRing } from "../../components/ai-elements/context";
import { ContextMeter, meterTotal } from "../../components/ai-elements/ContextMeter";
import type { AiChatUsage } from "../../lib/ipc/bindings";
import { ChatHoverPanel } from "./ChatHoverPanel";
import { useContextPopupStyle } from "../../stores/context-popup-style";

interface Props {
  maxTokens: number | null;
  usedTokens: number | null;
  usage?: AiChatUsage | undefined;
  retained?: boolean | undefined;
  onCompact?: () => void;
  compactDisabled?: boolean | undefined;
}

function CompactButton({ onCompact, compactDisabled }: Pick<Props, "onCompact" | "compactDisabled">) {
  if (!onCompact) return null;
  return (
    <button className="ai-element-context__compress" type="button" disabled={compactDisabled} onClick={onCompact}>
      <FileArchive aria-hidden="true" size={13} />压缩上下文
    </button>
  );
}

function ColorfulPopup({ maxTokens: selectedLimit, usedTokens, usage, retained, ...action }: Props) {
  // A saved receipt describes the model that actually received that request.
  const maxTokens = usage?.contextLimit ?? selectedLimit;
  const total = meterTotal({ usedTokens, breakdown: usage?.breakdown, outputTokens: usage?.outputTokens, retained });
  return (
    <ChatHoverPanel className="context-meter-popover" label="上下文窗口用量" button={
      <button type="button" className="ai-element-context__trigger" aria-label="查看当前上下文用量">
        <UsageRing className="ai-element-context__icon" label="模型上下文用量"
          percent={maxTokens ? 100 * (total ?? 0) / maxTokens : 0} />
      </button>
    }>
      <ContextMeter usedTokens={usedTokens} maxTokens={maxTokens} retained={retained} breakdown={usage?.breakdown}
        inputTokens={usage?.inputTokens} outputTokens={usage?.outputTokens} action={<CompactButton {...action} />} />
    </ChatHoverPanel>
  );
}

function DefaultPopup({ maxTokens, usedTokens, usage, retained, onCompact, compactDisabled }: Props) {
  const [open, setOpen] = useState(false);
  return (
    <Context maxTokens={maxTokens} usedTokens={usedTokens ?? 0} usage={usage} open={open} onOpenChange={setOpen}>
      <ContextTrigger aria-label="查看当前上下文用量" />
      <ContextContent align="end">
        <ContextContentHeader title={retained ? "压缩后保留的摘要和对话原文的估算用量" : undefined} />
        {usage && !retained && (
          <ContextContentBody><ContextInputUsage /><ContextOutputUsage /></ContextContentBody>
        )}
        {onCompact && <div className="ai-element-context__action">
          <CompactButton compactDisabled={compactDisabled} onCompact={() => { setOpen(false); onCompact(); }} />
        </div>}
      </ContextContent>
    </Context>
  );
}

export function ContextUsagePopup(props: Props) {
  const popupStyle = useContextPopupStyle();
  return popupStyle === "colorful" ? <ColorfulPopup {...props} /> : <DefaultPopup {...props} />;
}
