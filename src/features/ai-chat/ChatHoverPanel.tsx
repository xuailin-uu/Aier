import { useEffect, useRef, useState, type ReactElement, type ReactNode } from "react";
import { Popover, PopoverContent, PopoverTrigger } from "../../components/ui/Popover";

export function ChatHoverPanel({ button, label, className, children }: {
  button: ReactElement; label: string; className: string; children: ReactNode;
}) {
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
    // Leave enough time to cross the gap between the trigger and the portalled card.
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
      <PopoverTrigger asChild ref={trigger}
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
        {button}
      </PopoverTrigger>
      <PopoverContent ref={panel} className={className} aria-label={label} tabIndex={-1}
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
        {children}
      </PopoverContent>
    </Popover>
  );
}
