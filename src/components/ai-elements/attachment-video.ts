import { useEffect, useEffectEvent, useRef, useState } from "react";

// Decode a still only. Keep the full source out of the DOM and release the decoder after capture.
export function captureAttachmentFrame(source: string, signal: AbortSignal): Promise<string> {
  return new Promise((resolve, reject) => {
    signal.throwIfAborted();
    const video = document.createElement("video");
    const finish = (frame?: string) => {
      clearTimeout(timeout);
      signal.removeEventListener("abort", fail);
      video.onloadeddata = video.onseeked = video.onerror = null;
      video.removeAttribute("src");
      video.load();
      if (frame) resolve(frame);
      else reject(new Error("无法提取视频帧"));
    };
    const fail = () => finish();
    // Only applies to the preview decoder, never the upload or the message.
    const timeout = setTimeout(fail, 30000);
    signal.addEventListener("abort", fail, { once: true });
    const capture = () => {
      const side = Math.min(video.videoWidth, video.videoHeight);
      if (!side) return fail();
      const canvas = document.createElement("canvas");
      canvas.width = canvas.height = 144;
      const context = canvas.getContext("2d");
      if (!context) return fail();
      try {
        context.drawImage(video, (video.videoWidth - side) / 2, (video.videoHeight - side) / 2,
          side, side, 0, 0, canvas.width, canvas.height);
        finish(canvas.toDataURL("image/jpeg", 0.88));
      } catch { fail(); }
    };
    video.muted = true;
    video.preload = "auto";
    video.onerror = fail;
    video.onloadeddata = () => {
      video.onloadeddata = null;
      if (!Number.isFinite(video.duration) || video.duration <= 0) return capture();
      video.onseeked = capture;
      video.currentTime = Math.min(1, video.duration / 4);
    };
    video.src = source;
  });
}

export function useAttachmentFrame(id: string, mime: string | undefined, read?: () => Promise<string>) {
  const ref = useRef<HTMLDivElement>(null);
  const [result, setResult] = useState<{ id: string; frame: string }>();
  const load = useEffectEvent(async () => read?.());
  const ready = Boolean(read);
  useEffect(() => {
    const target = ref.current;
    if (!mime || !ready || !target) return;
    const controller = new AbortController();
    const { signal } = controller;
    const observer = new IntersectionObserver(entries => {
      if (!entries.some(entry => entry.isIntersecting)) return;
      observer.disconnect();
      // One visible video at a time, including the IPC read, across chat panes.
      void navigator.locks.request("ai-attachment-frame", { signal }, async () => {
        const bytes = await load();
        if (!bytes || signal.aborted) return;
        const frame = await captureAttachmentFrame(`data:${mime};base64,${bytes}`, signal);
        if (!signal.aborted) setResult({ id, frame });
      }).catch(() => {
        if (!signal.aborted) setResult({ id, frame: "" });
      });
    });
    observer.observe(target);
    return () => {
      observer.disconnect();
      controller.abort();
    };
  }, [id, mime, ready]);
  return { ref, frame: result?.id === id ? result.frame : undefined };
}
