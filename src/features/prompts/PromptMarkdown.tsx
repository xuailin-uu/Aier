import type { SlashProviderOptions } from "@milkdown/kit/plugin/slash";
import type { Selection } from "@milkdown/kit/prose/state";
import type { EditorView } from "@milkdown/kit/prose/view";
import { Check, Copy, type LucideProps } from "lucide-react";
import { useEffect, useRef, useState } from "react";
import { toast } from "sonner";

import { MarkdownPreview } from "../../components/markdown";
import type {
  PromptBackgroundColor,
  PromptTextColor,
} from "../../components/markdown/promptMarkdownStyle";
import { activeOutlineIndexForScroll } from "./promptOutline";
import { bindPointerDragBridge } from "./promptBlockDrag";
import { PromptMarkdownStyleMenu } from "./PromptMarkdownStyleMenu";
import type { PromptStyleSelection } from "./PromptMarkdownStyleExtension";

import "@milkdown/crepe/theme/common/style.css";
import "@milkdown/crepe/theme/classic.css";

const promptContentMaxLength = 131_072;
const promptPreviewControls = {
  table: {
    copy: true,
    download: false,
    fullscreen: false,
  },
} as const;

const promptCodeCopyIcon = `
  <svg data-prompt-code-copy-icon="idle" viewBox="0 0 24 24" aria-hidden="true" fill="none" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round" stroke-width="2">
    <rect width="14" height="14" x="8" y="8" rx="2" ry="2" />
    <path d="M4 16c-1.1 0-2-.9-2-2V4c0-1.1.9-2 2-2h10c1.1 0 2 .9 2 2" />
  </svg>
`;

const promptCodeCopiedIcon = `
  <svg data-prompt-code-copy-icon="done" viewBox="0 0 24 24" aria-hidden="true" fill="none" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round" stroke-width="2">
    <path d="M20 6 9 17l-5-5" />
  </svg>
`;

function PromptCodeCopyIcon(props: LucideProps) {
  return <Copy {...props} data-prompt-code-copy-icon="idle" />;
}

function PromptCodeCopiedIcon(props: LucideProps) {
  return <Check {...props} data-prompt-code-copy-icon="done" />;
}

const promptPreviewIcons = {
  CheckIcon: PromptCodeCopiedIcon,
  CopyIcon: PromptCodeCopyIcon,
};

type CrepeModule = typeof import("@milkdown/crepe");
type MilkdownBlockModule = typeof import("@milkdown/kit/plugin/block");
type MilkdownCoreModule = typeof import("@milkdown/kit/core");
type MilkdownUtilsModule = typeof import("@milkdown/kit/utils");
type PromptStyleExtensionModule = typeof import("./PromptMarkdownStyleExtension");
type CrepeEditor = InstanceType<CrepeModule["Crepe"]>;
type SlashMenuMiddleware = NonNullable<SlashProviderOptions["middleware"]>[number];
type BlockDragService = {
  addEvent: (element: HTMLElement) => void;
  removeEvent: (element: HTMLElement) => void;
};

type PromptOutlineItem = {
  index: number;
  level: number;
  text: string;
};

let milkdownModulesPromise: Promise<{
  block: MilkdownBlockModule;
  core: MilkdownCoreModule;
  crepe: CrepeModule;
  style: PromptStyleExtensionModule;
  utils: MilkdownUtilsModule;
}> | null = null;

const promptStyleToolbarIcon = `
  <svg viewBox="0 0 24 24" aria-hidden="true">
    <g transform="translate(1.2 1.2) scale(0.9)">
      <path d="M5 19 12 4l7 15M8 13h8" fill="none" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round" stroke-width="2" />
    </g>
  </svg>
`;

const promptOutlineToolbarIcon = `
  <svg data-outline-toggle-icon="true" viewBox="0 0 24 24" aria-hidden="true">
    <path d="M4 5h10M4 12h7M4 19h10M18 4v16M21 9l-3 3 3 3" fill="none" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round" stroke-width="2" />
  </svg>
`;

function loadMilkdownModules() {
  if (!milkdownModulesPromise) {
    milkdownModulesPromise = Promise.all([
      import("@milkdown/crepe"),
      import("@milkdown/kit/plugin/block"),
      import("@milkdown/kit/core"),
      import("@milkdown/kit/utils"),
      import("./PromptMarkdownStyleExtension"),
    ]).then(([crepe, block, core, utils, style]) => ({
      block,
      core,
      crepe,
      style,
      utils,
    })).catch((error: unknown) => {
      milkdownModulesPromise = null;
      throw error;
    });
  }

  return milkdownModulesPromise;
}

export async function preloadPromptMarkdownEditor(): Promise<void> {
  await loadMilkdownModules();
}

function readImage(file: File, currentLength: number): Promise<string> {
  if (!file.type.startsWith("image/")) {
    return Promise.reject(new Error("仅支持插入图片文件"));
  }

  const remainingLength = promptContentMaxLength - currentLength;
  const estimatedDataUrlLength = Math.ceil(file.size / 3) * 4 + file.type.length + 16;
  if (estimatedDataUrlLength + file.name.length + 8 > remainingLength) {
    return Promise.reject(new Error("图片过大，插入后将超过提示词内容上限"));
  }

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

async function copyLink(link: string): Promise<void> {
  try {
    await navigator.clipboard.writeText(link);
    toast.success("链接已复制");
  } catch (error) {
    toast.error("复制链接失败", {
      description: error instanceof Error ? error.message : "无法访问剪贴板",
    });
  }
}

function createToolbarAvoidanceMiddleware(root: HTMLElement): SlashMenuMiddleware {
  return {
    name: "prompt-editor-toolbar-avoidance",
    fn: ({ elements, y }) => {
      const toolbar = root.querySelector<HTMLElement>(".milkdown-top-bar");
      const floating = elements.floating;
      const offsetParent = floating instanceof HTMLElement ? floating.offsetParent : null;
      if (!toolbar || !(offsetParent instanceof HTMLElement)) return {};

      const toolbarRect = toolbar.getBoundingClientRect();
      const offsetParentRect = offsetParent.getBoundingClientRect();
      const minimumY = toolbarRect.bottom - offsetParentRect.top + 8;

      return y < minimumY ? { y: minimumY } : {};
    },
  };
}

function outlinesEqual(current: PromptOutlineItem[], next: PromptOutlineItem[]) {
  return current.length === next.length
    && current.every((item, index) => {
      const candidate = next[index];
      return candidate
        && item.index === candidate.index
        && item.level === candidate.level
        && item.text === candidate.text;
    });
}

function activeHeadingIndex(selection: Selection): number | null {
  let activeIndex: number | null = null;
  let headingIndex = -1;

  selection.$from.doc.descendants((node, position) => {
    if (node.type.name !== "heading") return true;
    headingIndex += 1;
    if (position <= selection.from) activeIndex = headingIndex;
    return false;
  });

  return activeIndex;
}

function editorScrollContainer(proseMirror: HTMLElement, boundary: HTMLElement): HTMLElement {
  let candidate: HTMLElement | null = proseMirror;

  while (candidate && boundary.contains(candidate)) {
    const overflowY = window.getComputedStyle(candidate).overflowY;
    if (overflowY === "auto" || overflowY === "scroll" || overflowY === "overlay") {
      return candidate;
    }
    if (candidate === boundary) break;
    candidate = candidate.parentElement;
  }

  return proseMirror;
}

type PromptMarkdownEditorProps = {
  disabled: boolean;
  onChange: (value: string) => void;
  onSave: () => void;
  value: string;
};

export function PromptMarkdownEditor({
  disabled,
  onChange,
  onSave,
  value,
}: PromptMarkdownEditorProps) {
  const rootRef = useRef<HTMLDivElement>(null);
  const outlineNavRef = useRef<HTMLElement>(null);
  const editorRef = useRef<CrepeEditor | null>(null);
  const styleExtensionRef = useRef<PromptStyleExtensionModule | null>(null);
  const replaceAllRef = useRef<MilkdownUtilsModule["replaceAll"] | null>(null);
  const valueRef = useRef(value);
  const onChangeRef = useRef(onChange);
  const onSaveRef = useRef(onSave);
  const disabledRef = useRef(disabled);
  const syncOutlineFromScrollRef = useRef<() => void>(() => undefined);
  const [loading, setLoading] = useState(true);
  const [outline, setOutline] = useState<PromptOutlineItem[]>([]);
  const [activeOutlineIndex, setActiveOutlineIndex] = useState<number | null>(null);
  const [outlineCollapsed, setOutlineCollapsed] = useState(true);
  const [styleMenuAnchor, setStyleMenuAnchor] = useState<HTMLElement | null>(null);
  const [styleMenuOpen, setStyleMenuOpen] = useState(false);
  const [styleSelection, setStyleSelection] = useState({
    backgroundColor: null,
    color: null,
  } as PromptStyleSelection);

  valueRef.current = value;
  onChangeRef.current = onChange;
  onSaveRef.current = onSave;
  disabledRef.current = disabled;

  useEffect(() => {
    const root = rootRef.current;
    if (!root) return;

    let disposed = false;
    let createdEditor: CrepeEditor | null = null;
    let pendingEditor: CrepeEditor | null = null;
    let blockHandleObserver: MutationObserver | null = null;
    let outlineFrame: number | null = null;
    let outlineScrollFrame: number | null = null;
    let outlineObserver: MutationObserver | null = null;
    let outlineResizeObserver: ResizeObserver | null = null;
    let proseMirrorContent: HTMLElement | null = null;
    let proseMirrorScroller: HTMLElement | null = null;
    let blockDragCleanup: (() => void) | null = null;
    let handleStyleToolbarPointerOver: ((event: PointerEvent) => void) | null = null;
    let pendingCodeCopyButton: HTMLButtonElement | null = null;
    const codeCopyResetTimers = new Map<HTMLButtonElement, number>();

    const setCodeCopyButtonState = (
      button: HTMLButtonElement,
      state: "idle" | "done",
    ) => {
      const icon = button.querySelector<HTMLElement>(".milkdown-icon");
      const label = state === "done" ? "已复制" : "复制";
      if (icon) icon.innerHTML = state === "done" ? promptCodeCopiedIcon : promptCodeCopyIcon;
      const labelNode = Array.from(button.childNodes).find(
        (node) => node.nodeType === Node.TEXT_NODE,
      );
      if (labelNode) labelNode.textContent = label;
      button.dataset.copyState = state;
      button.setAttribute("aria-label", label);
      button.title = label;
    };

    const showCodeCopySuccess = () => {
      const button = pendingCodeCopyButton;
      pendingCodeCopyButton = null;
      if (!button || !root.contains(button)) return;

      const currentTimer = codeCopyResetTimers.get(button);
      if (currentTimer !== undefined) window.clearTimeout(currentTimer);
      setCodeCopyButtonState(button, "done");
      const timer = window.setTimeout(() => {
        codeCopyResetTimers.delete(button);
        if (root.contains(button)) setCodeCopyButtonState(button, "idle");
      }, 1_500);
      codeCopyResetTimers.set(button, timer);
    };

    const handleCodeCopyClick = (event: MouseEvent) => {
      const target = event.target;
      if (!(target instanceof Element)) return;
      const button = target.closest<HTMLButtonElement>(
        ".milkdown-code-block .tools-button-group > .copy-button",
      );
      if (!button || !root.contains(button)) return;
      pendingCodeCopyButton = button;
    };

    const updateActiveOutlineFromScroll = () => {
      if (disposed || !proseMirrorScroller) return;
      const scrollerRect = proseMirrorScroller.getBoundingClientRect();
      const headings = Array.from(
        proseMirrorContent?.querySelectorAll<HTMLHeadingElement>("h1, h2, h3, h4, h5, h6") ?? [],
      );
      const activationLine = scrollerRect.top
        + Math.min(64, Math.max(24, scrollerRect.height * 0.12));
      const nextIndex = activeOutlineIndexForScroll(
        headings.map((heading) => heading.getBoundingClientRect().top),
        activationLine,
      );
      setActiveOutlineIndex((current) => current === nextIndex ? current : nextIndex);
    };

    const scheduleOutlineScrollSync = () => {
      if (outlineScrollFrame !== null) return;
      outlineScrollFrame = window.requestAnimationFrame(() => {
        outlineScrollFrame = null;
        updateActiveOutlineFromScroll();
      });
    };
    syncOutlineFromScrollRef.current = scheduleOutlineScrollSync;

    const updateOutline = () => {
      if (disposed) return;
      const headings = Array.from(
        root.querySelectorAll<HTMLHeadingElement>(
          ".ProseMirror h1, .ProseMirror h2, .ProseMirror h3, .ProseMirror h4, .ProseMirror h5, .ProseMirror h6",
        ),
      );
      const next = headings.flatMap<PromptOutlineItem>((heading, index) => {
        const text = heading.textContent?.trim();
        if (!text) return [];
        return [{
          index,
          level: Number(heading.tagName.slice(1)),
          text,
        }];
      });
      setOutline((current) => outlinesEqual(current, next) ? current : next);
      scheduleOutlineScrollSync();
    };

    const scheduleOutlineUpdate = () => {
      if (outlineFrame !== null) window.cancelAnimationFrame(outlineFrame);
      outlineFrame = window.requestAnimationFrame(() => {
        outlineFrame = null;
        updateOutline();
      });
    };

    const configureBlockHandle = (service: BlockDragService, view: EditorView): boolean => {
      if (disposed || blockDragCleanup) return false;
      const handle = root.querySelector<HTMLElement>(".milkdown-block-handle");
      const dragControl = handle?.lastElementChild;
      if (handle && dragControl instanceof HTMLElement) {
        service.removeEvent(handle);
        handle.draggable = false;
        dragControl.draggable = false;
        dragControl.dataset.dragControl = "true";
        dragControl.setAttribute("aria-label", "拖拽调整区块顺序");
        dragControl.title = "拖拽调整区块顺序";
        service.addEvent(dragControl);
        const unbindPointerDrag = bindPointerDragBridge({
          control: dragControl,
          editor: view.dom,
          isDisabled: () => disabledRef.current,
          isDragging: () => view.dragging !== null,
        });
        blockDragCleanup = () => {
          unbindPointerDrag();
          service.removeEvent(dragControl);
        };
        return true;
      }
      return false;
    };

    const handleSaveShortcut = (event: KeyboardEvent) => {
      if (
        !disabledRef.current
        && (event.ctrlKey || event.metaKey)
        && event.key.toLowerCase() === "s"
      ) {
        event.preventDefault();
        onSaveRef.current();
      }
    };
    root.addEventListener("keydown", handleSaveShortcut);
    root.addEventListener("click", handleCodeCopyClick, true);
    root.addEventListener("scroll", scheduleOutlineScrollSync, { capture: true, passive: true });
    window.addEventListener("resize", scheduleOutlineScrollSync, { passive: true });

    void loadMilkdownModules().then(async ({
      block,
      core,
      crepe: { Crepe },
      style,
      utils: { replaceAll },
    }) => {
      const uploadImage = async (file: File) => {
        try {
          return await readImage(file, valueRef.current.length);
        } catch (error) {
          toast.error("图片插入失败", {
            description: error instanceof Error ? error.message : "无法读取所选图片",
          });
          throw error;
        }
      };

      const editor = new Crepe({
        root,
        defaultValue: valueRef.current,
        features: {
          [Crepe.Feature.BlockEdit]: true,
          [Crepe.Feature.Placeholder]: false,
          [Crepe.Feature.TopBar]: true,
        },
        featureConfigs: {
          [Crepe.Feature.CodeMirror]: {
            copyIcon: promptCodeCopyIcon,
            copyText: "复制",
            noResultText: "未找到语言",
            onCopy: showCodeCopySuccess,
            previewToggleText: (previewOnlyMode) => previewOnlyMode ? "编辑" : "隐藏预览",
            searchPlaceholder: "搜索代码语言",
            theme: [],
          },
          [Crepe.Feature.BlockEdit]: {
            slashMenu: {
              middleware: [createToolbarAvoidanceMiddleware(root)],
            },
          },
          [Crepe.Feature.ImageBlock]: {
            blockCaptionPlaceholderText: "图片说明",
            blockConfirmButton: "确认",
            blockOnUpload: uploadImage,
            blockUploadButton: "上传图片",
            blockUploadPlaceholderText: "或粘贴图片链接",
            inlineOnUpload: uploadImage,
            inlineUploadButton: "上传图片",
            inlineUploadPlaceholderText: "或粘贴图片链接",
            onImageLoadError: () => {
              toast.error("图片加载失败", { description: "请检查图片地址是否有效" });
            },
          },
          [Crepe.Feature.LinkTooltip]: {
            inputPlaceholder: "粘贴链接…",
            onCopyLink: (link) => {
              void copyLink(link);
            },
          },
          [Crepe.Feature.Toolbar]: {
            buildToolbar: (builder) => {
              builder.getGroup("formatting").addItem("prompt-style", {
                active: style.hasPromptStyleSelection,
                icon: promptStyleToolbarIcon,
                label: "字体颜色与背景颜色",
                onRun: (ctx) => {
                  const anchor = root.querySelector<HTMLElement>(
                    '[data-toolbar-item="prompt-style"]',
                  );
                  if (!anchor) return;
                  setStyleSelection(style.getPromptStyleSelection(ctx));
                  setStyleMenuAnchor(anchor);
                  setStyleMenuOpen(true);
                },
              });
            },
          },
          [Crepe.Feature.TopBar]: {
            buildTopBar: (builder) => {
              builder.addGroup("outline", "Outline").addItem("outline-toggle", {
                active: () => false,
                icon: promptOutlineToolbarIcon,
                onRun: () => setOutlineCollapsed((current) => !current),
              });
            },
          },
        },
      });
      editor.addFeature(style.promptStyleFeature);
      pendingEditor = editor;

      editor.setReadonly(disabledRef.current);
      editor.on((listener) => {
        listener.selectionUpdated((ctx, selection) => {
          const nextIndex = activeHeadingIndex(selection);
          setActiveOutlineIndex((current) => current === nextIndex ? current : nextIndex);
          if (selection.empty) {
            setStyleMenuOpen(false);
            setStyleMenuAnchor(null);
          } else {
            setStyleSelection(style.getPromptStyleSelection(ctx));
          }
        });
        listener.markdownUpdated((_ctx, markdown, previousMarkdown) => {
          if (markdown.length > promptContentMaxLength) {
            toast.error("提示词内容过长", {
              description: `Markdown 内容不能超过 ${promptContentMaxLength.toLocaleString()} 个字符`,
            });
            queueMicrotask(() => {
              if (editorRef.current === editor) {
                valueRef.current = previousMarkdown;
                editor.editor.action(replaceAll(previousMarkdown, true));
              }
            });
            return;
          }

          if (markdown === valueRef.current) return;
          valueRef.current = markdown;
          onChangeRef.current(markdown);
        });
      });

      replaceAllRef.current = replaceAll;
      await editor.create();
      if (disposed) {
        await editor.destroy();
        return;
      }

      createdEditor = editor;
      editorRef.current = editor;
      styleExtensionRef.current = style;
      if (editor.getMarkdown() !== valueRef.current) {
        editor.editor.action(replaceAll(valueRef.current, true));
      }
      const service = editor.editor.action(
        (ctx) => ctx.get(block.blockServiceInstance.key),
      ) as BlockDragService;
      const view = editor.editor.action((ctx) => ctx.get(core.editorViewCtx));
      if (!configureBlockHandle(service, view)) {
        blockHandleObserver = new MutationObserver(() => {
          if (!configureBlockHandle(service, view)) return;
          blockHandleObserver?.disconnect();
          blockHandleObserver = null;
        });
        blockHandleObserver.observe(root, { childList: true, subtree: true });
      }
      const proseMirror = root.querySelector<HTMLElement>(".ProseMirror");
      if (proseMirror) {
        proseMirrorContent = proseMirror;
        proseMirrorScroller = editorScrollContainer(proseMirror, root);
        outlineObserver = new MutationObserver(scheduleOutlineUpdate);
        outlineObserver.observe(proseMirror, {
          characterData: true,
          childList: true,
          subtree: true,
        });
        outlineResizeObserver = new ResizeObserver(scheduleOutlineScrollSync);
        outlineResizeObserver.observe(proseMirrorScroller);
      }
      const outlineToggleIcon = root.querySelector<SVGElement>(
        '[data-outline-toggle-icon="true"]',
      );
      const outlineToggle = outlineToggleIcon?.closest<HTMLButtonElement>("button");
      if (outlineToggle) {
        outlineToggle.dataset.outlineToggle = "true";
        outlineToggle.setAttribute("aria-controls", "prompt-markdown-outline-navigation");
        outlineToggle.setAttribute("aria-expanded", "false");
        outlineToggle.setAttribute("aria-label", "展开内容大纲");
        outlineToggle.title = "展开内容大纲";
      }
      scheduleOutlineUpdate();
      handleStyleToolbarPointerOver = (event) => {
        const target = event.target;
        if (!(target instanceof Element)) return;
        const anchor = target.closest<HTMLElement>('[data-toolbar-item="prompt-style"]');
        if (!anchor || !root.contains(anchor)) return;
        const currentEditor = editorRef.current;
        if (!currentEditor) return;
        const currentStyle = currentEditor.editor.action((ctx) => (
          style.getPromptStyleSelection(ctx)
        ));
        setStyleSelection(currentStyle);
        setStyleMenuAnchor(anchor);
        setStyleMenuOpen(true);
      };
      root.addEventListener("pointerover", handleStyleToolbarPointerOver);
      setLoading(false);
      if (!disabledRef.current) {
        root.querySelector<HTMLElement>(".ProseMirror")?.focus();
      }
    }).catch((error: unknown) => {
      if (pendingEditor && pendingEditor !== createdEditor) {
        void pendingEditor.destroy().catch(() => undefined);
      }
      if (disposed) return;
      setLoading(false);
      toast.error("Markdown 编辑器加载失败", {
        description: error instanceof Error ? error.message : "无法初始化 Milkdown",
      });
    });

    return () => {
      disposed = true;
      root.removeEventListener("keydown", handleSaveShortcut);
      root.removeEventListener("click", handleCodeCopyClick, true);
      root.removeEventListener("scroll", scheduleOutlineScrollSync, true);
      window.removeEventListener("resize", scheduleOutlineScrollSync);
      codeCopyResetTimers.forEach((timer) => window.clearTimeout(timer));
      codeCopyResetTimers.clear();
      if (outlineFrame !== null) window.cancelAnimationFrame(outlineFrame);
      if (outlineScrollFrame !== null) window.cancelAnimationFrame(outlineScrollFrame);
      blockHandleObserver?.disconnect();
      outlineObserver?.disconnect();
      outlineResizeObserver?.disconnect();
      blockDragCleanup?.();
      if (handleStyleToolbarPointerOver) {
        root.removeEventListener("pointerover", handleStyleToolbarPointerOver);
      }
      editorRef.current = null;
      styleExtensionRef.current = null;
      replaceAllRef.current = null;
      syncOutlineFromScrollRef.current = () => undefined;
      if (createdEditor) {
        void createdEditor.destroy().catch(() => undefined);
      }
    };
  }, []);

  useEffect(() => {
    const outlineToggle = rootRef.current?.querySelector<HTMLButtonElement>(
      '[data-outline-toggle="true"]',
    );
    if (!outlineToggle) return;
    const expanded = !outlineCollapsed;
    const label = expanded ? "折叠内容大纲" : "展开内容大纲";
    outlineToggle.setAttribute("aria-expanded", String(expanded));
    outlineToggle.setAttribute("aria-label", label);
    outlineToggle.title = label;

    if (expanded) {
      const frame = window.requestAnimationFrame(() => syncOutlineFromScrollRef.current());
      return () => window.cancelAnimationFrame(frame);
    }
  }, [outlineCollapsed]);

  useEffect(() => {
    if (outlineCollapsed || activeOutlineIndex === null) return;
    const nav = outlineNavRef.current;
    const activeItem = nav?.querySelector<HTMLElement>(
      `[data-outline-index="${activeOutlineIndex}"]`,
    );
    if (!nav || !activeItem) return;

    const navRect = nav.getBoundingClientRect();
    const itemRect = activeItem.getBoundingClientRect();
    const edgePadding = 8;
    if (itemRect.top < navRect.top + edgePadding) {
      nav.scrollTop -= navRect.top + edgePadding - itemRect.top;
    } else if (itemRect.bottom > navRect.bottom - edgePadding) {
      nav.scrollTop += itemRect.bottom - (navRect.bottom - edgePadding);
    }
  }, [activeOutlineIndex, outline, outlineCollapsed]);

  useEffect(() => {
    editorRef.current?.setReadonly(disabled);
    if (disabled) {
      setStyleMenuOpen(false);
      setStyleMenuAnchor(null);
    }
  }, [disabled]);

  useEffect(() => {
    const editor = editorRef.current;
    const replaceAll = replaceAllRef.current;
    if (!editor || !replaceAll || editor.getMarkdown() === value) return;
    editor.editor.action(replaceAll(value, true));
  }, [value]);

  const scrollToHeading = (item: PromptOutlineItem) => {
    const root = rootRef.current;
    const proseMirror = root?.querySelector<HTMLElement>(".ProseMirror");
    const heading = proseMirror?.querySelectorAll<HTMLHeadingElement>(
      "h1, h2, h3, h4, h5, h6",
    )[item.index];
    if (!root || !proseMirror || !heading) return;
    const scroller = editorScrollContainer(proseMirror, root);

    const targetTop = scroller.scrollTop
      + heading.getBoundingClientRect().top
      - scroller.getBoundingClientRect().top
      - 8;
    const behavior = window.matchMedia("(prefers-reduced-motion: reduce)").matches
      ? "auto"
      : "smooth";
    scroller.scrollTo({ behavior, top: Math.max(0, targetTop) });
  };

  const applyTextColor = (color: PromptTextColor | null) => {
    const editor = editorRef.current;
    const extension = styleExtensionRef.current;
    if (!editor || !extension) return;
    extension.applyPromptStyle(editor.editor, "color", color);
    setStyleSelection((current) => ({ ...current, color }));
  };

  const applyBackgroundColor = (backgroundColor: PromptBackgroundColor | null) => {
    const editor = editorRef.current;
    const extension = styleExtensionRef.current;
    if (!editor || !extension) return;
    extension.applyPromptStyle(editor.editor, "backgroundColor", backgroundColor);
    setStyleSelection((current) => ({ ...current, backgroundColor }));
  };

  const resetStyle = () => {
    const editor = editorRef.current;
    const extension = styleExtensionRef.current;
    if (!editor || !extension) return;
    extension.resetPromptStyle(editor.editor);
    setStyleSelection({ backgroundColor: null, color: null });
  };

  return (
    <>
      <div
        className="prompt-markdown-workspace"
        data-outline-collapsed={outlineCollapsed ? "true" : "false"}
      >
        <div
          className="prompt-milkdown-editor"
          data-disabled={disabled ? "true" : "false"}
          aria-busy={loading}
        >
          {loading && (
            <div className="prompt-markdown-loading" role="status">
              正在加载 Milkdown 编辑器…
            </div>
          )}
          <div ref={rootRef} aria-label="提示词 Markdown 内容" role="group" />
        </div>
        <aside
          className="prompt-markdown-outline"
          aria-label="内容大纲"
          hidden={outlineCollapsed}
        >
          <nav
            ref={outlineNavRef}
            id="prompt-markdown-outline-navigation"
            aria-label="提示词标题导航"
          >
            <ol>
              {outline.map((item) => (
                <li key={`${item.index}-${item.level}-${item.text}`}>
                  <button
                    type="button"
                    aria-current={activeOutlineIndex === item.index ? "location" : undefined}
                    data-level={item.level}
                    data-outline-index={item.index}
                    title={item.text}
                    onClick={() => scrollToHeading(item)}
                  >
                    {item.text}
                  </button>
                </li>
              ))}
            </ol>
          </nav>
        </aside>
      </div>
      <PromptMarkdownStyleMenu
        anchor={styleMenuAnchor}
        onBackgroundColorChange={applyBackgroundColor}
        onOpenChange={(open) => {
          setStyleMenuOpen(open);
          if (!open) setStyleMenuAnchor(null);
        }}
        onReset={resetStyle}
        onTextColorChange={applyTextColor}
        open={styleMenuOpen}
        selection={styleSelection}
      />
    </>
  );
}

type PromptMarkdownPreviewProps = {
  id: string;
  value: string;
};

export function PromptMarkdownPreview({ id, value }: PromptMarkdownPreviewProps) {
  return (
    <div className="prompt-md-preview" id={id}>
      <MarkdownPreview
        content={value}
        controls={promptPreviewControls}
        icons={promptPreviewIcons}
        promptStyles
      />
    </div>
  );
}
