import { useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { BookOpen, ImageOff } from "lucide-react";

import { commands, type KnowledgeBase } from "../../lib/ipc/bindings";
import { commandData } from "./ipc";
import { knowledgeCoverSource } from "./knowledge-model";

export function KnowledgeCover({ base, source }: { base?: KnowledgeBase | undefined; source?: string | null | undefined }) {
  const [failedSource, setFailedSource] = useState<string | null>(null);
  const cover = useQuery({
    queryKey: ["knowledge", "cover", base?.id, base?.updatedAt],
    queryFn: () => base ? commandData(commands.readKnowledgeCover({ knowledgeBaseId: base.id })) : Promise.resolve(null),
    enabled: source === undefined && base?.coverKind === "local",
    // Do not retain a page of base64 images after its cards unmount.
    gcTime: 0,
    staleTime: Infinity,
    retry: false,
  });
  const candidate = source !== undefined ? source : base?.coverUrl ?? cover.data;
  const url = knowledgeCoverSource(candidate);
  const failed = cover.isError || Boolean(url && failedSource === url);
  return (
    <span className="knowledge-cover" aria-label={failed ? "封面加载失败" : undefined}>
      {url && !failed ? (
        <img src={url} alt="" loading="lazy" decoding="async" referrerPolicy="no-referrer" onError={() => setFailedSource(url)} />
      ) : failed ? <ImageOff size={28} aria-hidden="true" /> : <BookOpen size={28} aria-hidden="true" />}
      {failed && <small>封面不可用</small>}
    </span>
  );
}
