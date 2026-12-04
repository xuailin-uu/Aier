import { FileArchive } from "lucide-react";
import { useEffect, useRef, useState } from "react";
import {
  Context, ContextContent, ContextContentBody, ContextContentHeader,
  ContextInputUsage, ContextOutputUsage, ContextTrigger,
} from "../../components/ai-elements";
import { UsageRing } from "../../components/ai-elements/context";
import { ContextMeter, meterTotal } from "../../components/ai-elements/ContextMeter";
import type { AiChatUsage } from "../../lib/ipc/bindings";
import { Popover, PopoverContent, PopoverTrigger } from "../../components/ui/Popover";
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
  const [open, setOpen] = useState(false);
  const trigger = useRef<HTMLButtonElement>(null);
  const panel = useRef<HTMLDivElement>(null);
  const closeTimer = useRef<ReturnType<typeof setTimeout> | null>(null);
  const focusPanelOnOpen = useRef(false);

  function cancelClose() {
    if (closeTimer.current !== null) clearTimeout(closeTimer.current);
    closeTimer.current = null;
  }
  useEffect(() => cancelClose, []);
  function scheduleClose() {
    cancelClose();
    // Leave enough time to cross the gap between the ring and the portalled card.
    closeTimer.current = setTimeout(() => {
      closeTimer.current = null;
      if (!panel.current?.contains(document.activeElement) && document.activeElement !== trigger.current) setOpen(false);
    }, 160);
  }

  function enterPanel() {
    cancelClose();
    if (panel.current) (panel.current.querySelector<HTMLElement>("button:enabled") ?? panel.current).focus();
    else {
      focusPanelOnOpen.current = true;
      setOpen(true);
    }
  }

  return (
    <Popover open={open} onOpenChange={setOpen}>
      <PopoverTrigger asChild>
        <button ref={trigger} type="button" className="ai-element-context__trigger" aria-label="查看当前上下文用量"
          onPointerEnter={event => { if (event.pointerType !== "touch") { cancelClose(); setOpen(true); } }}
          onPointerLeave={scheduleClose}
          onFocus={() => setOpen(true)}
          onClick={event => { event.preventDefault(); enterPanel(); }}
          onKeyDown={event => {
            if (event.key === "ArrowDown" || (open && event.key === "Tab" && !event.shiftKey)) {
              event.preventDefault();
              enterPanel();
            }
          }}>
          <UsageRing className="ai-element-context__icon" label="模型上下文用量"
            percent={maxTokens ? 100 * (total ?? 0) / maxTokens : 0} />
        </button>
      </PopoverTrigger>
      <PopoverContent ref={panel} className="context-meter-popover" aria-label="上下文窗口用量" tabIndex={-1}
        align="end" side="top" collisionPadding={8}
        onPointerEnter={cancelClose} onPointerLeave={scheduleClose} onFocusCapture={cancelClose}
        onOpenAutoFocus={event => {
          if (!focusPanelOnOpen.current) event.preventDefault();
          focusPanelOnOpen.current = false;
        }}
        onCloseAutoFocus={event => event.preventDefault()}
        onEscapeKeyDown={() => {
          // Return focus before the portal unmounts. A pointer-only preview leaves focus in the editor.
          if (panel.current?.contains(document.activeElement)) trigger.current?.focus();
        }}>
        <ContextMeter usedTokens={usedTokens} maxTokens={maxTokens} retained={retained} breakdown={usage?.breakdown}
          inputTokens={usage?.inputTokens} outputTokens={usage?.outputTokens} action={<CompactButton {...action} />} />
      </PopoverContent>
    </Popover>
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
