import { useWorkspaceVisible } from "../../lib/workspace-resources";
import Skeleton from "antd/es/skeleton";
import { useEffect, useState, type ReactNode } from "react";
import { useQuery } from "@tanstack/react-query";
import { BookOpen, ImageOff } from "lucide-react";

import { commands, type KnowledgeBase } from "../../lib/ipc/bindings";
import { commandData } from "./ipc";
import { knowledgeCoverSource, knowledgeCoverTextTone } from "./knowledge-model";

export function KnowledgeCover({ base, source, background = false, children }: { base?: KnowledgeBase | undefined; source?: string | null | undefined; background?: boolean; children?: ReactNode }) {
  const visible = useWorkspaceVisible();
  const [loadedSource, setLoadedSource] = useState<string | null>(null);
  const [failedSource, setFailedSource] = useState<string | null>(null);
  const cover = useQuery({
    queryKey: ["knowledge", "cover", base?.id, base?.updatedAt],
    queryFn: () => base ? commandData(commands.readKnowledgeCover({ knowledgeBaseId: base.id })) : Promise.resolve(null),
    subscribed: visible,
    enabled: visible && source === undefined && base?.coverKind === "local",
    // Do not retain a page of base64 images after its cards unmount.
    gcTime: 0,
    staleTime: Infinity,
    retry: false,
  });
  const candidate = source !== undefined ? source : base?.coverUrl ?? cover.data;
  const url = visible ? knowledgeCoverSource(candidate) : null;
  const failed = cover.isError || Boolean(url && failedSource === url);
  const [sample, setSample] = useState<{ url: string; tone: "black" | "white" } | null>(null);
  useEffect(() => {
    if (!background || !url || failed) return;
    // One bounded 48×36 sample per visible cover. Cross-origin failures retain white text.
    const image = new Image();
    image.crossOrigin = "anonymous";
    image.referrerPolicy = "no-referrer";
    image.onload = () => {
      const canvas = document.createElement("canvas");
      canvas.width = 48; canvas.height = 36;
      const context = canvas.getContext("2d", { willReadFrequently: true });
      if (!context) return;
      try {
        const scale = Math.max(48 / image.naturalWidth, 36 / image.naturalHeight);
        context.drawImage(image, (48 - image.naturalWidth * scale) / 2, (36 - image.naturalHeight * scale) / 2, image.naturalWidth * scale, image.naturalHeight * scale);
        setSample({ url, tone: knowledgeCoverTextTone(context.getImageData(0, 6, 48, 18).data) });
      } catch { /* A protected image still displays with the default white text. */ }
    };
    image.src = url;
    return () => { image.onload = null; image.onerror = null; image.src = ""; };
  }, [background, url, failed]);
  const loading = background && !failed && ((base?.coverKind === "local" && cover.isPending && source === undefined) || Boolean(url && loadedSource !== url));
  const tone = url && !failed ? sample?.url === url ? sample.tone : "white" : "default";
  return (
    <span data-cover-tone={tone} className={`knowledge-cover${background ? " knowledge-cover--background" : ""}`} aria-label={failed ? "封面加载失败" : undefined}>
      {background && (url || base?.coverKind === "local") && <span className={`knowledge-cover-loading${loading ? " is-loading" : ""}`} aria-hidden="true"><Skeleton.Image active={loading} /></span>}
      {url && !failed ? (
        <img data-loaded={!background || loadedSource === url} onLoad={() => setLoadedSource(url)} src={url} alt="" loading="lazy" decoding="async" referrerPolicy="no-referrer" onError={() => setFailedSource(url)} />
      ) : failed ? <ImageOff size={28} aria-hidden="true" /> : <BookOpen size={28} aria-hidden="true" />}
      {failed && <small>封面不可用</small>}
      {children}
    </span>
  );
}
