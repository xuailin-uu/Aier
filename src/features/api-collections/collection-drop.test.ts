import { describe, expect, it } from "vitest";
import { collectionDropPlacement } from "./collection-drop";

const root = { id: "collection", collectionId: "collection", kind: "collection" } as const;
const folder = { id: "folder", collectionId: root.id, kind: "folder" } as const;
const request = { id: "request", collectionId: root.id, kind: "http" } as const;

describe("collection drag placement", () => {
  it("distinguishes folder drop gaps from dropping into the folder", () => {
    expect(collectionDropPlacement(request, folder, [root.id], 0.1)).toBe("before");
    expect(collectionDropPlacement(request, folder, [root.id], 0.5)).toBe("inside");
    expect(collectionDropPlacement(request, folder, [root.id], 0.9)).toBe("after");
  });

  it("only inserts into a collection root and places requests next to other requests", () => {
    expect(collectionDropPlacement(folder, root, [], 0.1)).toBe("inside");
    expect(collectionDropPlacement(folder, request, [root.id], 0.3)).toBe("before");
    expect(collectionDropPlacement(folder, request, [root.id], 0.7)).toBe("after");
  });

  it("rejects moving a root or dropping onto itself, a descendant or another collection", () => {
    expect(collectionDropPlacement(root, folder, [root.id], 0.5)).toBeNull();
    expect(collectionDropPlacement(folder, folder, [root.id], 0.5)).toBeNull();
    expect(collectionDropPlacement(folder, request, [root.id, folder.id], 0.3)).toBeNull();
    expect(collectionDropPlacement(request, { ...folder, collectionId: "other" }, [], 0.5)).toBeNull();
  });
});
