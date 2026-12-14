import type { SelectionRange } from "@codemirror/state";
import { createRoot, type Root } from "react-dom/client";
import {
  AlignLeft, ArrowDown, ArrowUp, CaseSensitive, CaseUpper, ChevronRight, Regex,
  Replace, ReplaceAll, WholeWord, X, type LucideIcon,
} from "lucide-react";
import { closeSearchPanel, getSearchQuery, openSearchPanel, searchPanelOpen, setSearchQuery } from "@codemirror/search";
import { EditorView, ViewPlugin, type ViewUpdate } from "@codemirror/view";
import {
  preserveCase, searchMatches, searchOptions, searchScope, setPreserveCase, setSearchScope,
} from "./editor-search-options";
import "./editor-search.css";

export function openEditorSearch(view: EditorView) {
  const query = getSearchQuery(view.state);
  openSearchPanel(view);
  // CodeMirror otherwise rebuilds the query from the selected match and drops replacement text.
  if (query.search || query.replace) view.dispatch({ effects: setSearchQuery.of(query) });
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

function labelControl(control: HTMLElement, title: string) {
  control.title = title;
  control.setAttribute("aria-label", title);
}

/** Restyle CodeMirror's own controls, keeping its search, replacement and keyboard handling. */
function styleControls(panel: HTMLElement, view: EditorView, toggleScope: () => void) {
  const icons: Root[] = [];
  const icon = (parent: HTMLElement, Icon: LucideIcon) => {
    const host = document.createElement("span");
    parent.append(host);
    const root = createRoot(host);
    root.render(<Icon size={20} strokeWidth={1.65} aria-hidden="true" />);
    icons.push(root);
  };
  const button = (name: string, title: string, Icon: LucideIcon, onClick?: () => void) => {
    const control = panel.querySelector<HTMLButtonElement>(`button[name="${name}"]`) ?? document.createElement("button");
    control.name = name;
    control.type = "button";
    control.classList.add("cm-button");
    labelControl(control, title);
    control.replaceChildren();
    if (onClick) control.onclick = onClick;
    icon(control, Icon);
    return control;
  };
  const field = (input: HTMLInputElement) => {
    const wrapper = document.createElement("div");
    wrapper.className = "cm-search-field";
    wrapper.append(input);
    // The native panel listens for keyup/change. Include paste, clear and IME completion.
    input.oninput = event => {
      if (!(event instanceof InputEvent && event.isComposing)) input.dispatchEvent(new Event("change"));
    };
    return wrapper;
  };

  const input = panel.querySelector<HTMLInputElement>('input[name="search"]')!;
  const focused = view.root.activeElement === input;
  const selection = [input.selectionStart, input.selectionEnd] as const;
  const find = field(input);
  for (const [name, title, Icon] of [
    ["case", "区分大小写", CaseSensitive],
    ["word", "全字匹配", WholeWord],
    ["re", "使用正则表达式", Regex],
  ] as const) {
    const checkbox = panel.querySelector<HTMLInputElement>(`input[name="${name}"]`)!;
    const label = checkbox.parentElement!;
    label.className = "cm-search-option";
    label.title = title;
    checkbox.setAttribute("aria-label", title);
    label.replaceChildren(checkbox);
    icon(label, Icon);
    find.append(label);
  }

  const status = document.createElement("span");
  status.className = "cm-search-status";
  status.setAttribute("role", "status");
  const previous = button("prev", "上一个（Shift+Enter）", ArrowUp);
  const next = button("next", "下一个（Enter）", ArrowDown);
  const scope = button("scope", "在选定内容中查找", AlignLeft, toggleScope);
  const close = button("close", "关闭搜索（Esc）", X);
  const navigation = document.createElement("div");
  navigation.className = "cm-search-navigation";
  navigation.append(status, previous, next, scope, close);
  const replacement = panel.querySelector<HTMLInputElement>('input[name="replace"]');
  const actions = [previous, next];
  if (replacement) {
    const replaceField = field(replacement);
    const preserve = button("preserve", "保留大小写", CaseUpper, () =>
      view.dispatch({ effects: setPreserveCase.of(!view.state.field(preserveCase)) }));
    replaceField.append(preserve);
    const replace = button("replace", "替换", Replace);
    const replaceAll = button("replaceAll", "全部替换", ReplaceAll);
    const replacements = document.createElement("div");
    replacements.className = "cm-search-replacements";
    replacements.append(replace, replaceAll);
    actions.push(replace, replaceAll);
    const expand = button("expand", "展开替换", ChevronRight, () => {
      const expanded = replaceField.hidden;
      replaceField.hidden = replacements.hidden = !expanded;
      expand.setAttribute("aria-expanded", String(expanded));
      labelControl(expand, expanded ? "收起替换" : "展开替换");
      (expanded ? replacement : input).focus();
    });
    expand.setAttribute("aria-expanded", "false");
    replaceField.hidden = replacements.hidden = true;
    panel.replaceChildren(expand, find, navigation, replaceField, replacements);
  } else {
    panel.replaceChildren(find, navigation);
  }
  if (focused) { input.focus(); input.setSelectionRange(...selection); }
  return {
    input, replacement, status, scope, actions,
    preserve: panel.querySelector<HTMLButtonElement>('button[name="preserve"]'),
    destroy() {
      // A view may be destroyed during a React commit.
      queueMicrotask(() => icons.forEach(root => root.unmount()));
    },
  };
}

export function editorSearchAppearance(onOpenChange?: (open: boolean) => void) {
  return [
    searchOptions,
    EditorView.editorAttributes.of({ class: "cm-editor-search" }),
    ViewPlugin.fromClass(class {
      private disposed = false;
      private queued = false;
      private controls?: ReturnType<typeof styleControls> | undefined;
      private matches?: ReturnType<typeof searchMatches> | undefined;
      private candidate: SelectionRange;
      private selectMatch = false;

      constructor(private view: EditorView) {
        this.candidate = view.state.selection.main;
        this.schedule();
      }

      update(update: ViewUpdate) {
        const { state, startState } = update;
        const open = searchPanelOpen(state);
        if (open !== searchPanelOpen(startState)) {
          this.candidate = state.selection.main;
          this.schedule();
        }
        if (!open) return;
        if (update.selectionSet && update.transactions.some(tr => tr.isUserEvent("select") && !tr.isUserEvent("select.search"))) {
          this.candidate = state.selection.main;
        } else if (update.docChanged) {
          this.candidate = this.candidate.map(update.changes);
        }
        const before = getSearchQuery(startState), after = getSearchQuery(state);
        const changed = before.search !== after.search || before.regexp !== after.regexp
          || before.caseSensitive !== after.caseSensitive || before.wholeWord !== after.wholeWord
          || before.test !== after.test;
        if (changed || update.docChanged) this.matches = undefined;
        if (changed) this.selectMatch = true;
        if (changed || update.docChanged || update.selectionSet || state.field(preserveCase) !== startState.field(preserveCase)) {
          this.schedule();
        }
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
        if (event.key !== "Escape" || event.isComposing || !(event.target instanceof Node) || !this.view.dom.contains(event.target)) return;
        event.preventDefault();
        event.stopPropagation();
        closeSearchPanel(this.view);
        this.view.focus();
      };

      private release() {
        window.removeEventListener("keydown", this.onEscape, true);
        this.controls?.destroy();
        this.controls = undefined;
        this.matches = undefined;
        this.selectMatch = false;
      }

      private toggleScope = () => {
        const range = this.view.state.field(searchScope) ? null : this.candidate;
        this.view.dispatch({ effects: setSearchScope.of(range) });
      };

      private sync() {
        const { state } = this.view;
        if (!searchPanelOpen(state)) {
          this.release();
          onOpenChange?.(false);
          return;
        }
        if (!this.controls) {
          const panel = this.view.dom.querySelector<HTMLElement>(".cm-search");
          if (!panel) return;
          this.controls = styleControls(panel, this.view, this.toggleScope);
          window.addEventListener("keydown", this.onEscape, true);
          onOpenChange?.(true);
        }
        const { input, replacement, status, actions, scope, preserve } = this.controls;
        const query = getSearchQuery(state);
        const invalid = !!query.search && !query.valid;
        input.setAttribute("aria-invalid", String(invalid));
        scope.setAttribute("aria-pressed", String(!!state.field(searchScope)));
        scope.disabled = !state.field(searchScope) && this.candidate.empty;
        preserve?.setAttribute("aria-pressed", String(state.field(preserveCase)));
        const { ranges, truncated } = this.matches ??= searchMatches(state);
        const current = state.selection.main;
        let index = ranges.findIndex(range => range.from === current.from && range.to === current.to);
        if (this.selectMatch && index < 0 && ranges.length && !truncated) {
          index = ranges.findIndex(range => range.from >= current.from);
          if (index < 0) index = 0;
          const match = ranges[index]!;
          this.view.dispatch({
            selection: { anchor: match.from, head: match.to },
            scrollIntoView: true,
            userEvent: "select.search",
          });
        }
        this.selectMatch = false;
        const count = ranges.length + (truncated ? "+" : "");
        const ordinal = index < 0 ? "" : `第 ${index + 1} 项，`;
        status.textContent = invalid ? "正则表达式无效" : !query.search ? "" : !ranges.length ? "无结果" : `${ordinal}共 ${count} 项`;
        status.title = status.textContent;
        for (const button of actions) {
          // Disabling the focused button sends focus to the document. Keep Esc
          // inside search after replacing the last match in a Radix dialog.
          if (!ranges.length && button === this.view.root.activeElement) {
            (button.name.startsWith("replace") && replacement ? replacement : input).focus();
          }
          button.disabled = !ranges.length;
        }
      }

      destroy() { this.disposed = true; this.release(); }
    }),
  ];
}
