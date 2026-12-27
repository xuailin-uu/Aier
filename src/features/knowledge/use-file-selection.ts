import { useLayoutEffect, useRef, useState } from "react";
import { acquireWorkspaceLease } from "../../lib/workspace-resources";

// React's input props don't expose the native file-picker cancel event.
// Keep the input and its owner until either terminal event, including cancel.
export function useFileSelection() {
  const [selecting, setSelecting] = useState(false);
  const close = useRef<(() => void) | null>(null);
  useLayoutEffect(() => () => close.current?.(), []);

  function selectFiles(input: HTMLInputElement | null) {
    if (!input || close.current || input.disabled) return;
    const release = acquireWorkspaceLease("/ai/knowledge", "pending");
    function detach() {
      input?.removeEventListener("change", finish);
      input?.removeEventListener("cancel", finish);
      close.current = null;
      release();
    }
    function finish() {
      detach();
      setSelecting(false);
    }
    close.current = detach;
    setSelecting(true);
    input.addEventListener("change", finish);
    input.addEventListener("cancel", finish);
    try { input.click(); }
    catch (error) { finish(); throw error; }
  }

  return { selecting, selectFiles };
}
