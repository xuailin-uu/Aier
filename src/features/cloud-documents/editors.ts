// Import these modules dynamically: each engine owns a separate lazy bundle.
export type { BoardSnapshot, DrawnixEditorHandle } from "./editors/DrawnixEditor";
export type { UniverEditorHandle } from "./editors/UniverEditor";
export const loadBoardEditor = () => import("./editors/DrawnixEditor");
export const loadSheetEditor = () => import("./editors/UniverEditor");

export type { DrawnixHostActions } from "./editors/drawnix-host";
