import {
  Boot,
  DomEditor,
  type IDomEditor,
  type IEditorConfig,
  type IToolbarConfig,
} from "@wangeditor/editor";
import { Editor, Toolbar } from "@wangeditor/editor-for-react";
import markdownModule from "@wangeditor/plugin-md";
import { createPortal } from "react-dom";
import {
  forwardRef,
  useCallback,
  useEffect,
  useId,
  useImperativeHandle,
  useMemo,
  useRef,
  useState,
  type KeyboardEvent as ReactKeyboardEvent,
} from "react";
import { ListTree, Maximize2, Minimize2 } from "lucide-react";
import { toast } from "sonner";
import tocbot from "tocbot";

import { finishNativeDrag, indicateNativeFileDrop, leaveNativeDrop, previewNativeDrag } from "../../lib/native-drag";
import { markdownToWangEditorHtml, wangEditorHtmlToMarkdown } from "./wang-markdown";

import "@wangeditor/editor/dist/css/style.css";
import "./wang-markdown-editor.css";

const markdownRegistration = globalThis as typeof globalThis & {
  __TOOLS_DESKTOP_WANG_MARKDOWN_REGISTERED__?: boolean;
};

if (!markdownRegistration.__TOOLS_DESKTOP_WANG_MARKDOWN_REGISTERED__) {
  Boot.registerModule(markdownModule);
  markdownRegistration.__TOOLS_DESKTOP_WANG_MARKDOWN_REGISTERED__ = true;
}

const defaultMaxLength = 2 * 1024 * 1024;
const markdownUpdateDelay = 120;
const outlineClickScrollSuppression = 160;
const outlineScrollSyncDelay = 80;
const outlineUpdateDelay = 160;

type InsertImage = (url: string, alt?: string, href?: string) => void;

export type WangMarkdownEditorHandle = {
  deleteSelection: () => void;
  flush: () => string;
  hasPendingChanges: () => boolean;
  focus: () => void;
  insertText: (text: string) => void;
  redo: () => void;
  selectAll: () => void;
  undo: () => void;
};

export type WangMarkdownEditorProps = {
  ariaLabel?: string;
  className?: string;
  disabled: boolean;
  maxLength?: number;
  onChange: (markdown: string) => void;
  onPending?: () => void;
  onSave?: () => void;
  /** Optional library-owned attachment writer; quick drafts keep data URLs. */
  uploadImage?: (file: File) => Promise<string>;
  placeholder?: string;
  value: string;
};

function fileAsDataUrl(file: File): Promise<string> {
  return new Promise((resolve, reject) => {
    const reader = new FileReader();
    reader.onload = () => {
      if (typeof reader.result === "string") resolve(reader.result);
      else reject(new Error("无法读取图片"));
    };
    reader.onerror = () => reject(reader.error ?? new Error("无法读取图片"));
    reader.readAsDataURL(file);
  });
}

function isEditorContent(target: EventTarget): boolean {
  return target instanceof Element && !!target.closest('[data-slate-editor="true"]');
}

export const WangMarkdownEditor = forwardRef<WangMarkdownEditorHandle, WangMarkdownEditorProps>(
  function WangMarkdownEditor({
    ariaLabel = "Markdown 编辑器",
    className,
    disabled,
    maxLength = defaultMaxLength,
    onChange,
    onPending,
    onSave,
    uploadImage,
    placeholder = "输入 Markdown 内容…",
    value,
  }, ref) {
    const reactId = useId();
    const editorDomId = `quick-draft-wang-${reactId.replace(/[^a-zA-Z0-9_-]/gu, "")}`;
    const editorRef = useRef<IDomEditor | null>(null);
    const editorContainerRef = useRef<HTMLDivElement>(null);
    const outlineRef = useRef<HTMLElement>(null);
    const onChangeRef = useRef(onChange);
    const onPendingRef = useRef(onPending);
    const onSaveRef = useRef(onSave);
    const uploadImageRef = useRef(uploadImage);
    uploadImageRef.current = uploadImage;
    const valueRef = useRef(value);
    const lastEmittedMarkdownRef = useRef<string | null>(null);
    const pendingHtmlRef = useRef<string | null>(null);
    const updateTimerRef = useRef<number | null>(null);
    const [editor, setEditor] = useState<IDomEditor | null>(null);
    const [fullScreenButton, setFullScreenButton] = useState<HTMLButtonElement | null>(null);
    const [html, setHtml] = useState(() => markdownToWangEditorHtml(value));
    const [isFullScreen, setIsFullScreen] = useState(false);

    onChangeRef.current = onChange;
    onPendingRef.current = onPending;
    onSaveRef.current = onSave;
    valueRef.current = value;

    const emitMarkdown = useCallback((nextHtml: string): string => {
      if (updateTimerRef.current !== null) {
        window.clearTimeout(updateTimerRef.current);
        updateTimerRef.current = null;
      }
      pendingHtmlRef.current = null;
      const markdown = wangEditorHtmlToMarkdown(nextHtml);
      lastEmittedMarkdownRef.current = markdown;
      if (markdown === valueRef.current) return markdown;
      valueRef.current = markdown;
      onChangeRef.current(markdown);
      return markdown;
    }, []);

    const flush = useCallback((): string => {
      const pendingHtml = pendingHtmlRef.current;
      return pendingHtml !== null ? emitMarkdown(pendingHtml) : valueRef.current;
    }, [emitMarkdown]);

    const handleKeyDownCapture = useCallback((event: ReactKeyboardEvent<HTMLDivElement>) => {
      if (disabled || !(event.ctrlKey || event.metaKey) || event.key.toLowerCase() !== "s") return;
      event.preventDefault();
      flush();
      onSaveRef.current?.();
    }, [disabled, flush]);

    useImperativeHandle(ref, () => ({
      deleteSelection: () => {
        editorRef.current?.focus();
        editorRef.current?.deleteFragment();
      },
      flush,
      hasPendingChanges: () => pendingHtmlRef.current !== null,
      focus: () => editorRef.current?.focus(),
      insertText: (text) => {
        editorRef.current?.focus();
        editorRef.current?.insertText(text);
      },
      redo: () => {
        editorRef.current?.focus();
        editorRef.current?.redo?.();
      },
      selectAll: () => {
        editorRef.current?.focus();
        editorRef.current?.selectAll();
      },
      undo: () => {
        editorRef.current?.focus();
        editorRef.current?.undo?.();
      },
    }), [flush]);

    useEffect(() => {
      if (value === lastEmittedMarkdownRef.current) return;
      pendingHtmlRef.current = null;
      if (updateTimerRef.current !== null) {
        window.clearTimeout(updateTimerRef.current);
        updateTimerRef.current = null;
      }
      setHtml(markdownToWangEditorHtml(value));
    }, [value]);

    useEffect(() => {
      const currentEditor = editorRef.current;
      if (!currentEditor) return;
      if (disabled) currentEditor.disable();
      else currentEditor.enable();
    }, [disabled, editor]);

    useEffect(() => {
      if (!editor) return;

      let active = true;
      const syncFullScreenButton = (fullScreen: boolean) => {
        if (!active) return;
        const button = editorContainerRef.current?.querySelector<HTMLButtonElement>(
          'button[data-menu-key="fullScreen"]',
        );
        if (!button) return;

        const label = fullScreen ? "取消全屏" : "全屏";
        button.dataset.tooltip = label;
        button.setAttribute("aria-label", label);
        button.setAttribute("aria-pressed", fullScreen ? "true" : "false");
        setFullScreenButton(button);
        setIsFullScreen(fullScreen);
      };
      const handleFullScreen = () => syncFullScreenButton(true);
      const handleUnFullScreen = () => syncFullScreenButton(false);
      const initializeFrame = window.requestAnimationFrame(() => {
        syncFullScreenButton(editor.isFullScreen);
      });

      editor.on("fullScreen", handleFullScreen);
      editor.on("unFullScreen", handleUnFullScreen);

      return () => {
        active = false;
        window.cancelAnimationFrame(initializeFrame);
        editor.off("fullScreen", handleFullScreen);
        editor.off("unFullScreen", handleUnFullScreen);
      };
    }, [editor]);

    useEffect(() => {
      if (!editor) return;

      let observer: MutationObserver | null = null;
      let editorScrollHandler: (() => void) | null = null;
      let editorScrollElement: HTMLElement | null = null;
      let outlineScrollTimer: number | null = null;
      let outlineSyncSuppressedUntil = 0;
      let outlineTimer: number | null = null;
      let outlineClickHandler: ((event: MouseEvent) => void) | null = null;
      let outlineElement: HTMLElement | null = null;
      let initialized = false;
      const previousHashChange = window.onhashchange;
      const previousScrollEnd = window.onscrollend;
      const initializeFrame = window.requestAnimationFrame(() => {
        const region = editorContainerRef.current;
        const outline = outlineRef.current;
        const content = region?.querySelector<HTMLElement>("[data-slate-editor]");
        const scrollContainer = region?.querySelector<HTMLElement>(".w-e-scroll");
        if (!content || !outline || !scrollContainer) return;

        const refreshOutline = () => {
          outlineTimer = null;
          if (!content.isConnected || !outline.isConnected) return;
          tocbot.refresh();
        };
        const scheduleOutlineRefresh = () => {
          if (outlineTimer !== null) window.clearTimeout(outlineTimer);
          outlineTimer = window.setTimeout(refreshOutline, outlineUpdateDelay);
        };
        const centerActiveOutlineLink = () => {
          outlineScrollTimer = null;
          if (performance.now() < outlineSyncSuppressedUntil) return;

          const activeLink = outline.querySelector<HTMLElement>("a.toc-link.is-active-link");
          if (!activeLink) return;
          const activeRect = activeLink.getBoundingClientRect();
          const outlineRect = outline.getBoundingClientRect();
          const centeredOutlineTop = outline.scrollTop
            + activeRect.top
            - outlineRect.top
            - (outline.clientHeight - activeRect.height) / 2;
          outline.scrollTo({
            behavior: "auto",
            top: Math.max(0, centeredOutlineTop),
          });
        };
        const scheduleOutlineScrollSync = () => {
          if (outlineScrollTimer !== null) window.clearTimeout(outlineScrollTimer);
          if (performance.now() < outlineSyncSuppressedUntil) {
            outlineScrollTimer = null;
            return;
          }
          outlineScrollTimer = window.setTimeout(
            centerActiveOutlineLink,
            outlineScrollSyncDelay,
          );
        };

        outlineElement = outline;
        outlineClickHandler = (event) => {
          const target = event.target;
          const anchor = target instanceof Element
            ? target.closest<HTMLAnchorElement>("a.toc-link")
            : null;
          if (!anchor || !outline.contains(anchor) || !anchor.hash) return;

          const headingId = decodeURIComponent(anchor.hash.slice(1));
          const heading = content.querySelector<HTMLElement>(`#${CSS.escape(headingId)}`);
          if (!heading) return;

          event.preventDefault();
          if (outlineScrollTimer !== null) {
            window.clearTimeout(outlineScrollTimer);
            outlineScrollTimer = null;
          }
          outlineSyncSuppressedUntil = performance.now() + outlineClickScrollSuppression;
          const nextTop = scrollContainer.scrollTop
            + heading.getBoundingClientRect().top
            - scrollContainer.getBoundingClientRect().top
            - 8;
          scrollContainer.scrollTo({
            behavior: "auto",
            top: Math.max(0, nextTop),
          });
        };
        outline.addEventListener("click", outlineClickHandler);

        tocbot.init({
          activeLinkClass: "is-active-link",
          activeListItemClass: "is-active-li",
          bottomModeThreshold: 16,
          collapseDepth: 6,
          contentElement: content,
          // Nested list items expose a local offsetTop, so scroll syncing is handled from real rectangles.
          disableTocScrollSync: true,
          enableUrlHashUpdateOnScroll: false,
          hasInnerContainers: false,
          headingSelector: "h1, h2, h3, h4, h5",
          headingsOffset: 8,
          includeTitleTags: true,
          orderedList: false,
          scrollContainer: `#${editorDomId} .w-e-scroll`,
          scrollHandlerTimeout: 60,
          scrollHandlerType: "debounce",
          scrollSmooth: false,
          throttleTimeout: 60,
          tocElement: outline,
        });
        initialized = true;

        editorScrollElement = scrollContainer;
        editorScrollHandler = scheduleOutlineScrollSync;
        scrollContainer.addEventListener("scroll", editorScrollHandler, { passive: true });

        observer = new MutationObserver(scheduleOutlineRefresh);
        observer.observe(content, {
          characterData: true,
          childList: true,
          subtree: true,
        });
      });

      return () => {
        window.cancelAnimationFrame(initializeFrame);
        observer?.disconnect();
        if (outlineElement && outlineClickHandler) {
          outlineElement.removeEventListener("click", outlineClickHandler);
        }
        if (editorScrollElement && editorScrollHandler) {
          editorScrollElement.removeEventListener("scroll", editorScrollHandler);
        }
        if (outlineScrollTimer !== null) window.clearTimeout(outlineScrollTimer);
        if (outlineTimer !== null) window.clearTimeout(outlineTimer);
        if (initialized) {
          tocbot.destroy();
          window.onhashchange = previousHashChange;
          window.onscrollend = previousScrollEnd;
        }
      };
    }, [editor, editorDomId]);

    useEffect(() => () => {
      flush();
      if (updateTimerRef.current !== null) window.clearTimeout(updateTimerRef.current);
      const currentEditor = editorRef.current;
      editorRef.current = null;
      if (currentEditor && !currentEditor.isDestroyed) {
        // wangEditor 5.1.23 removes the selectionchange listener on destroy,
        // but leaves its 100 ms debounce queued. Rapid document switches would
        // then read an already destroyed editor. Keep this version-specific
        // workaround here until upstream exposes/cancels the pending callback.
        const pending: unknown = Reflect.get(DomEditor.getTextarea(currentEditor), "onDOMSelectionChange");
        if (typeof pending === "function" && "cancel" in pending && typeof pending.cancel === "function") {
          pending.cancel();
        }
        currentEditor.destroy();
      }
    }, [flush]);

    const toolbarConfig = useMemo<Partial<IToolbarConfig>>(() => ({}), []);
    const editorConfig = useMemo<Partial<IEditorConfig>>(() => ({
      autoFocus: true,
      customAlert: (info, type) => {
        if (type === "error") toast.error(info);
        else if (type === "warning") toast.warning(info);
        else if (type === "success") toast.success(info);
        else toast.info(info);
      },
      maxLength,
      MENU_CONF: {
        uploadImage: {
          allowedFileTypes: ["image/*"],
          async customUpload(file: File, insertImage: InsertImage) {
            const estimatedDataUrlLength = Math.ceil(file.size / 3) * 4 + file.type.length + 16;
            if (!uploadImageRef.current && estimatedDataUrlLength + valueRef.current.length > maxLength) {
              toast.error("图片过大，插入后将超过内容上限");
              return;
            }
            try {
              const dataUrl = await (uploadImageRef.current?.(file) ?? fileAsDataUrl(file));
              if (editorRef.current && !editorRef.current.isDestroyed) insertImage(dataUrl, file.name, "");
            } catch (error) {
              toast.error(error instanceof Error ? error.message : "无法读取图片");
            }
          },
          maxFileSize: maxLength,
          maxNumberOfFiles: 20,
        },
      },
      placeholder,
      readOnly: disabled,
      scroll: true,
    }), [disabled, maxLength, placeholder]);

    const handleCreated = useCallback((createdEditor: IDomEditor) => {
      editorRef.current = createdEditor;
      setEditor(createdEditor);
    }, []);

    const handleChange = useCallback((changedEditor: IDomEditor) => {
      const nextHtml = changedEditor.getHtml();
      setHtml(nextHtml);
      pendingHtmlRef.current = nextHtml;
      onPendingRef.current?.();
      if (updateTimerRef.current !== null) window.clearTimeout(updateTimerRef.current);
      updateTimerRef.current = window.setTimeout(() => emitMarkdown(nextHtml), markdownUpdateDelay);
    }, [emitMarkdown]);

    return (
      <div
        ref={editorContainerRef}
        id={editorDomId}
        className={["quick-draft-wang-editor", className].filter(Boolean).join(" ")}
        data-disabled={disabled ? "true" : "false"}
        aria-label={ariaLabel}
        onKeyDownCapture={handleKeyDownCapture}
        onDragStart={event => {
          if (disabled || !isEditorContent(event.target)) return;
          const label = event.dataTransfer.getData("text/plain").trimStart().slice(0, 120).split(/\r?\n/u, 1)[0];
          previewNativeDrag(event, label || "移动编辑器内容");
        }}
        onDragOver={event => indicateNativeFileDrop(event, !disabled && isEditorContent(event.target))}
        onDragLeave={leaveNativeDrop}
        onDragEnd={finishNativeDrag}
        onDrop={finishNativeDrag}
        role="group"
      >
        <Toolbar
          className="quick-draft-wang-editor__toolbar"
          editor={editor}
          defaultConfig={toolbarConfig}
          mode="default"
        />
        <Editor
          className="quick-draft-wang-editor__content"
          defaultConfig={editorConfig}
          value={html}
          onCreated={handleCreated}
          onChange={handleChange}
          mode="default"
        />
        <aside className="quick-draft-wang-editor__outline" aria-label="Markdown 大纲">
          <header className="quick-draft-wang-editor__outline-header">
            <ListTree size={14} aria-hidden="true" />
            <strong>大纲</strong>
          </header>
          <nav
            ref={outlineRef}
            className="quick-draft-wang-editor__toc"
            aria-label="Markdown 标题导航"
          />
          <p className="quick-draft-wang-editor__outline-empty">暂无标题</p>
        </aside>
        {fullScreenButton
          ? createPortal(
              isFullScreen
                ? <Minimize2 className="quick-draft-wang-editor__fullscreen-icon" aria-hidden="true" />
                : <Maximize2 className="quick-draft-wang-editor__fullscreen-icon" aria-hidden="true" />,
              fullScreenButton,
            )
          : null}
      </div>
    );
  },
);
