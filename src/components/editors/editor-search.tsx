import { createRoot, type Root } from "react-dom/client";
import { CaseSensitive, Regex } from "lucide-react";
import { closeSearchPanel, getSearchQuery, openSearchPanel, searchPanelOpen, setSearchQuery } from "@codemirror/search";
import { EditorView, ViewPlugin, type ViewUpdate } from "@codemirror/view";
import "./editor-search.css";

export function openEditorSearch(view: EditorView) {
  const query = getSearchQuery(view.state);
  openSearchPanel(view);
  // CodeMirror otherwise rebuilds the query from the selected match and drops replacement text.
  if (query.search) view.dispatch({ effects: setSearchQuery.of(query) });
}

export function toggleEditorSearch(view: EditorView) {
  if (searchPanelOpen(view.state)) { closeSearchPanel(view); view.focus(); }
  else openEditorSearch(view);
}

/** A parent Radix dialog must dismiss the active search before dismissing itself. */
export function closeEditorSearchOnEscape(event: KeyboardEvent) {
  const editor = event.target instanceof Element ? event.target.closest<HTMLElement>(".cm-editor-search") : null;
  const view = editor ? EditorView.findFromDOM(editor) : null;
  if (view && searchPanelOpen(view.state)) {
    event.preventDefault();
    closeSearchPanel(view);
  }
}

/** Restyle CodeMirror's own controls, keeping its search, replacement and keyboard handling. */
export function editorSearchAppearance(onOpenChange?: (open: boolean) => void) {
  return [
    EditorView.editorAttributes.of({ class: "cm-editor-search" }),
    ViewPlugin.fromClass(class {
      private disposed = false;
      private queued = false;
      private panel: HTMLElement | null = null;
      private icons: Root[] = [];

      constructor(private view: EditorView) { this.schedule(); }

      update(update: ViewUpdate) {
        if (searchPanelOpen(update.startState) !== searchPanelOpen(update.state)
          || !getSearchQuery(update.startState).eq(getSearchQuery(update.state))) this.schedule();
      }

      private schedule() {
        if (this.queued) return;
        this.queued = true;
        // Panels update after view plugins; wait until CodeMirror has mounted its DOM.
        queueMicrotask(() => {
          this.queued = false;
          if (!this.disposed) this.sync();
        });
      }

      private onEscape = (event: KeyboardEvent) => {
        if (event.key !== "Escape" || !(event.target instanceof Node) || !this.view.dom.contains(event.target) || !searchPanelOpen(this.view.state)) return;
        // Run before Dialog's document capture handler, so Escape closes search first.
        event.preventDefault(); event.stopPropagation(); closeSearchPanel(this.view); this.view.focus();
      };

      private release() {
        window.removeEventListener("keydown", this.onEscape, true);
        const icons = this.icons;
        // A view may be destroyed during a React commit; dispose icon roots after it finishes.
        queueMicrotask(() => icons.forEach(root => root.unmount()));
        this.icons = [];
        this.panel = null;
      }

      private sync() {
        const open = searchPanelOpen(this.view.state);
        onOpenChange?.(open);
        const panel = open ? this.view.dom.querySelector<HTMLElement>(".cm-search") : null;
        if (panel !== this.panel) {
          this.release();
          this.panel = panel;
          if (panel) {
            window.addEventListener("keydown", this.onEscape, true);
            const input = panel.querySelector<HTMLInputElement>('input[name="search"]');
            if (!input) return;
            const focused = this.view.root.activeElement === input;
            const selection = [input.selectionStart, input.selectionEnd] as const;
            const field = document.createElement("div");
            field.className = "cm-search-field";
            input.before(field);
            field.append(input);
            for (const [name, title, Icon] of [
              ["case", "区分大小写", CaseSensitive],
              ["re", "使用正则表达式", Regex],
            ] as const) {
              const checkbox = panel.querySelector<HTMLInputElement>(`input[name="${name}"]`);
              const label = checkbox?.parentElement;
              if (!checkbox || !label) continue;
              label.className = "cm-search-option";
              label.title = title;
              checkbox.setAttribute("aria-label", title);
              // Keep the original checkbox and its change handler as the toggle owner.
              label.replaceChildren(checkbox);
              const icon = document.createElement("span");
              label.append(icon);
              const root = createRoot(icon);
              root.render(<Icon size={16} aria-hidden="true" />);
              this.icons.push(root);
              field.append(label);
            }
            if (focused) { input.focus(); input.setSelectionRange(...selection); }
            const message = document.createElement("span");
            message.className = "cm-search-error";
            message.setAttribute("role", "status");
            panel.append(message);
          }
        }
        if (!panel) return;
        const query = getSearchQuery(this.view.state);
        const invalid = query.regexp && !!query.search && !query.valid;
        panel.querySelector('input[name="search"]')?.setAttribute("aria-invalid", String(invalid));
        const message = panel.querySelector<HTMLElement>(".cm-search-error");
        if (message) { message.hidden = !invalid; message.textContent = invalid ? "正则表达式无效，请检查表达式" : ""; }
        panel.querySelectorAll<HTMLButtonElement>('button[name="prev"], button[name="next"], button[name="replace"], button[name="replaceAll"]').forEach(button => {
          button.disabled = !query.valid || (this.view.state.readOnly && button.name.startsWith("replace"));
        });
      }

      destroy() { this.disposed = true; this.release(); }
    }),
  ];
}
