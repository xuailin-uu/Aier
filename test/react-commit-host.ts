import { createRoot } from "react-dom/client";
import { vi } from "vitest";

// Exercise React's real commit/cleanup cycle in the project's Node test runner.
// No layout, browser scheduling or native window behavior is simulated here.
class Host extends EventTarget {
  clientWidth = 0;
  clientHeight = 0;
  nodeType = 1;
  children: Host[] = [];
  attributes = new Map<string, string>();
  style = { setProperty: vi.fn() };
  constructor(readonly tagName: string, readonly ownerDocument: EventTarget) { super(); }
  appendChild(child: Host) { this.children.push(child); }
  removeChild(child: Host) { this.children.splice(this.children.indexOf(child), 1); }
  insertBefore(child: Host, next: Host) {
    if (this.children.includes(child)) this.removeChild(child);
    this.children.splice(this.children.indexOf(next), 0, child);
  }
  setAttribute(name: string, value: string) { this.attributes.set(name, value); }
  removeAttribute(name: string) { this.attributes.delete(name); }
}

export function createCommitHost() {
  vi.stubGlobal("IS_REACT_ACT_ENVIRONMENT", true);
  const doc = new EventTarget();
  const slot = new Host("DIV", doc);
  const view = Object.assign(new EventTarget(), { document: doc, HTMLIFrameElement: Host });
  vi.stubGlobal("window", view);
  vi.stubGlobal("document", Object.assign(doc, {
    defaultView: view, visibilityState: "visible", hidden: false,
    getElementById: () => slot,
    createElement: (name: string) => new Host(name, doc),
    createElementNS: (_namespace: string, name: string) => new Host(name, doc),
    createTextNode: () => new Host("#text", doc),
  }));
  const container = new Host("DIV", doc);
  return { container, root: createRoot(container as unknown as HTMLElement) };
}
