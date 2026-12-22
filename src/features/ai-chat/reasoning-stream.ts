export type ReasoningPosition = {
  toolCount: number;
  textOffsetUtf16: number;
};

export type ReasoningSegment = {
  id: string;
  raw: string;
  toolCount: number;
  textOffsetUtf16: number;
};

export type ReasoningStream = {
  raw: string;
  draft: boolean;
  boundary: boolean;
  pendingMarker?: string;
  segments?: ReasoningSegment[];
};

export function appendReasoning(
  previous: ReasoningStream | undefined,
  delta: string,
  draft: boolean,
  position: ReasoningPosition = { toolCount: 0, textOffsetUtf16: 0 },
): ReasoningStream {
  const prior = previous?.draft === draft ? previous.raw : "";
  if (previous?.boundary && draft) {
    // An opening Markdown marker may arrive several frames before the new label.
    if (!delta.trim()) return previous;
    const next = (previous.pendingMarker ?? "") + delta;
    if (/^\*{1,2}$/.test(next.trim())) return { ...previous, pendingMarker: next.trim() };
    return { raw: next, draft, boundary: false };
  }
  const raw = prior + delta;
  if (draft) {
    return { raw, draft, boundary: false };
  }
  const prevSegments = previous?.draft === false && previous.segments ? previous.segments : [];
  let segments: ReasoningSegment[];
  if (prevSegments.length === 0) {
    if (!delta.trim()) return previous ?? { raw, draft, boundary: false, segments: [] };
    segments = [{ id: "r-0", raw: delta, toolCount: position.toolCount, textOffsetUtf16: position.textOffsetUtf16 }];
  } else if (previous?.boundary) {
    if (!delta.trim()) return previous;
    segments = [
      ...prevSegments,
      { id: `r-${prevSegments.length}`, raw: delta, toolCount: position.toolCount, textOffsetUtf16: position.textOffsetUtf16 },
    ];
  } else {
    const last = prevSegments[prevSegments.length - 1]!;
    segments = [
      ...prevSegments.slice(0, -1),
      { ...last, raw: last.raw + delta },
    ];
  }
  return { raw, draft, boundary: false, segments };
}

export function reasoningBoundary(stream: ReasoningStream | undefined) {
  return stream && !stream.boundary ? { ...stream, boundary: true } : stream;
}

export function planningLabel(raw: string) {
  // Some gateways concatenate successive bold summary headings without a tool event.
  const sections = raw.split(/(?:\n[ \t]*|(?<=\*\*)[ \t]*)(?=\*\*[^*\s])/);
  return (sections.at(-1) ?? "").replaceAll("**", "").trim();
}
