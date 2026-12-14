import type { CollectionNode, CollectionPlacement } from "../../lib/ipc/bindings";

type CollectionDragNode = Pick<CollectionNode, "id" | "collectionId" | "kind">;

export function collectionDropPlacement(
  source: CollectionDragNode,
  target: CollectionDragNode,
  targetAncestors: readonly string[],
  pointerRatio: number,
): CollectionPlacement | null {
  if (source.kind === "collection" || source.collectionId !== target.collectionId ||
      source.id === target.id || targetAncestors.includes(source.id)) {
    return null;
  }

  if (target.kind === "collection") return "inside";
  if (target.kind === "folder") {
    if (pointerRatio < 1 / 3) return "before";
    if (pointerRatio > 2 / 3) return "after";
    return "inside";
  }
  return pointerRatio < 0.5 ? "before" : "after";
}
