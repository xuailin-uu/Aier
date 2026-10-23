import type { PlaitBoard } from "@plait/core";

/** File actions are supplied by the cloud document owner, never by browser-fs-access. */
export type DrawnixHostActions = {
  save: () => Promise<void>;
  open?: () => Promise<void>;
  exportImage?: (format: "png" | "jpg") => Promise<void>;
  prepareImage: (file: File) => Promise<File | null>;
  onError: (error: unknown) => void;
};
export type DrawnixHost = DrawnixHostActions & { readOnly: boolean; disposed: boolean; readonly canOpen: boolean; readonly canExport: boolean };
const hostKey = Symbol.for("developer-toolbox.drawnix-host");
const disposeKey = Symbol.for("developer-toolbox.drawnix-dispose");

export function installDrawnixHost(board: PlaitBoard, host: DrawnixHost | undefined) {
  if (host) Reflect.set(board, hostKey, host);
  else Reflect.deleteProperty(board, hostKey);
}
export function disposeDrawnixResources(board: PlaitBoard) {
  const dispose: unknown = Reflect.get(board, disposeKey);
  if (typeof dispose === "function") dispose();
}
