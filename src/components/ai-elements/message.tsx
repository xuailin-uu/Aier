import type { CodeHighlighterProps } from "@ant-design/x/es/code-highlighter";
import type { MermaidProps } from "@ant-design/x/es/mermaid";
import XMarkdown, {
  type ComponentProps as XMarkdownComponentProps,
  type XMarkdownProps,
} from "@ant-design/x-markdown";
import Latex from "@ant-design/x-markdown/plugins/Latex";
import antDesignTheme from "antd/es/theme";
import { clsx } from "clsx";
import {
  createContext,
  useContext,
  memo,
  lazy,
  Suspense,
  useEffect,
  useMemo,
  useState,
  type ComponentProps,
  type HTMLAttributes,
} from "react";

import { readReplyFileFragment, replyFileFragment, replyFilePath } from "../markdown/reply-file";
import { isRenderableImageUrl } from "../markdown/markdown-image-url";
import { promptStyleXMarkdownExtensions } from "../markdown/promptMarkdownStyle";

// Empty conversations and ordinary text do not need either rendering engine.
// Keep code readable while its optional highlighting/diagram module loads.
const CodeHighlighter = lazy(() => import("@ant-design/x/es/code-highlighter"));
const Mermaid = lazy(() => import("@ant-design/x/es/mermaid"));

const latexOptions = {
  katexOptions: { output: "htmlAndMathml" },
} as const;

export type MessageProps = HTMLAttributes<HTMLDivElement> & {
  from: "user" | "assistant" | "system";
};

export function Message({ className, from, ...props }: MessageProps) {
  return (
    <div
      className={clsx(
        "ai-element-message",
        from === "user" ? "ai-element-message--user" : "ai-element-message--assistant",
        className,
      )}
      data-role={from}
      {...props}
    />
  );
}

export type MessageContentProps = HTMLAttributes<HTMLDivElement>;

export function MessageContent({ className, ...props }: MessageContentProps) {
  return <div className={clsx("ai-element-message__content", className)} {...props} />;
}

export type MessageResponseProps = Omit<
  XMarkdownProps,
  "children" | "components" | "config" | "content" | "streaming"
> & {
  children?: string;
  isAnimating?: boolean;
  promptStyles?: boolean;
};

const markdownConfig: NonNullable<XMarkdownProps["config"]> = {
  extensions: Latex(latexOptions),
};
export const ReplyFileContext = createContext<((path: string) => void) | null>(null);
const replyMarkdownConfig: NonNullable<XMarkdownProps["config"]> = {
  ...markdownConfig,
  walkTokens(token) {
    if (token.type === "link") token.href = replyFileFragment(token.href) ?? token.href;
  },
};

const promptMarkdownConfig: NonNullable<XMarkdownProps["config"]> = {
  extensions: [...Latex(latexOptions), ...promptStyleXMarkdownExtensions],
};
const promptStyleDomPurifyConfig: NonNullable<XMarkdownProps["dompurifyConfig"]> = {
  ADD_ATTR: [
    "data-prompt-style",
    "data-prompt-text-color",
    "data-prompt-background-color",
  ],
};
const streamingEnabled: NonNullable<XMarkdownProps["streaming"]> = {
  enableAnimation: true,
  hasNextChunk: true,
};
const streamingComplete: NonNullable<XMarkdownProps["streaming"]> = {
  enableAnimation: false,
  hasNextChunk: false,
};
const disabledDefaultStyles: NonNullable<XMarkdownProps["disableDefaultStyles"]> = ["table"];
const codeHighlighterClassNames = {
  code: "ai-markdown-code__body",
  header: "ai-markdown-code__header",
  headerTitle: "ai-markdown-code__language",
  root: "ai-markdown-code",
} as const;
const syntaxHighlightStyle: NonNullable<
  NonNullable<CodeHighlighterProps["highlightProps"]>["style"]
> = {
  'code[class*="language-"]': {
    background: "transparent",
    color: "var(--code-foreground)",
  },
  'pre[class*="language-"]': {
    background: "var(--code-background)",
    color: "var(--code-foreground)",
    margin: 0,
  },
  boolean: { color: "var(--primary)" },
  builtin: { color: "var(--success)" },
  char: { color: "var(--success)" },
  comment: { color: "var(--muted-foreground)" },
  constant: { color: "var(--destructive)" },
  deleted: { color: "var(--destructive)" },
  function: { color: "var(--primary)" },
  inserted: { color: "var(--success)" },
  keyword: { color: "var(--primary)" },
  number: { color: "var(--primary)" },
  operator: { color: "var(--foreground)" },
  property: { color: "var(--code-foreground)" },
  punctuation: { color: "var(--muted-foreground)" },
  string: { color: "var(--success)" },
  symbol: { color: "var(--destructive)" },
  tag: { color: "var(--destructive)" },
};
const codeHighlightProps: NonNullable<CodeHighlighterProps["highlightProps"]> = {
  style: syntaxHighlightStyle,
};
export function JsonCode({ children }: { children: string }) {
  return (
    <Suspense fallback={<pre>{children}</pre>}>
      <CodeHighlighter lang="json" header={false} highlightProps={codeHighlightProps} prismLightMode={false}>
        {children}
      </CodeHighlighter>
    </Suspense>
  );
}
const mermaidClassNames = {
  code: "ai-markdown-mermaid__code",
  graph: "ai-markdown-mermaid__graph",
  header: "ai-markdown-mermaid__header",
  root: "ai-markdown-mermaid",
} as const;

function MarkdownCode({
  domNode,
  block,
  children,
  className,
  lang,
  streamStatus,
}: XMarkdownComponentProps) {
  const { theme } = antDesignTheme.useToken();
  const isDark = theme.id !== 0;
  const mermaidConfig = useMemo<NonNullable<MermaidProps["config"]>>(
    () => ({
      securityLevel: "strict",
      theme: isDark ? "dark" : "default",
    }),
    [isDark],
  );

  const openFile = useContext(ReplyFileContext);
  if (!block || typeof children !== "string") {
    const parent = domNode?.parent;
    const nestedLink = parent && "name" in parent && parent.name === "a";
    const path = !nestedLink && openFile && typeof children === "string" && replyFilePath(children, true);
    if (path && openFile) {
      return <button type="button" className="ai-reply-file" title={path} onClick={() => openFile(path)}>{children}</button>;
    }
    return <code className={className}>{children}</code>;
  }

  const languageFromClass = className?.match(/(?:^|\s)language-([^\s]+)/)?.[1];
  const languageSource = lang ?? languageFromClass ?? "";
  const language = languageSource
    .trim()
    .split(/\s+/, 1)[0]
    ?.toLowerCase() ?? "";

  if (!language) {
    return <code className={clsx(className, "ai-markdown-plain-code")}>{children}</code>;
  }

  if (language === "mermaid") {
    if (streamStatus === "done") {
      return (
        <Suspense fallback={<code className={clsx(className, "ai-markdown-plain-code")}>{children}</code>}>
          <Mermaid classNames={mermaidClassNames} config={mermaidConfig}>
            {children}
          </Mermaid>
        </Suspense>
      );
    }

    return <code className={clsx(className, "ai-markdown-plain-code")}>{children}</code>;
  }

  return (
    <Suspense fallback={<code className={clsx(className, "ai-markdown-plain-code")}>{children}</code>}>
      <CodeHighlighter
        classNames={codeHighlighterClassNames}
        highlightProps={codeHighlightProps}
        lang={language}
      >
        {children}
      </CodeHighlighter>
    </Suspense>
  );
}

function MarkdownLink({
  children,
  className,
  domNode: _domNode,
  streamStatus: _streamStatus,
  ...rawProps
}: XMarkdownComponentProps) {
  const [imageLoadFailed, setImageLoadFailed] = useState(false);
  const href = typeof rawProps.href === "string" ? rawProps.href : undefined;
  const title = typeof rawProps.title === "string" ? rawProps.title : undefined;

  useEffect(() => setImageLoadFailed(false), [href]);

  const openFile = useContext(ReplyFileContext);
  const path = openFile && href && (readReplyFileFragment(href) ?? replyFilePath(href));
  if (openFile && path) {
    return <button type="button" className="ai-reply-file" title={path} onClick={() => openFile(path)}>{children}</button>;
  }
  // Rejected local paths must never fall through to native WebView navigation.
  if (openFile && (!href || !/^(?:https?:\/\/|#)/iu.test(href))) {
    return <span>{children}</span>;
  }
  if (!isRenderableImageUrl(href) || imageLoadFailed) {
    return (
      <a
        className={className}
        href={href}
        rel="noopener noreferrer"
        target="_blank"
        title={title}
      >
        {children}
      </a>
    );
  }

  const alt = typeof children === "string" && children.trim() ? children : title ?? "回复中的图片";
  return (
    <a
      className={clsx(className, "ai-markdown-linked-image")}
      href={href}
      rel="noopener noreferrer"
      target="_blank"
      title={title}
    >
      <img
        alt={alt}
        decoding="async"
        loading="lazy"
        onError={() => setImageLoadFailed(true)}
        referrerPolicy="no-referrer"
        src={href}
      />
    </a>
  );
}

function MarkdownImage({
  className,
  domNode: _domNode,
  streamStatus: _streamStatus,
  ...rawProps
}: XMarkdownComponentProps) {
  const alt = typeof rawProps.alt === "string" ? rawProps.alt : "回复中的图片";
  const src = typeof rawProps.src === "string" ? rawProps.src : undefined;
  const title = typeof rawProps.title === "string" ? rawProps.title : undefined;
  return (
    <img
      alt={alt}
      className={clsx(className, "ai-markdown-image")}
      decoding="async"
      loading="lazy"
      referrerPolicy="no-referrer"
      src={src}
      title={title}
    />
  );
}

const markdownComponents: NonNullable<XMarkdownProps["components"]> = {
  a: MarkdownLink,
  code: MarkdownCode,
  img: MarkdownImage,
};

export const MessageResponse = memo(
  ({
    children = "",
    className,
    isAnimating = false,
    promptStyles = false,
    ...props
  }: MessageResponseProps) => {
    const openFile = useContext(ReplyFileContext);
    return (
      <XMarkdown
        className={clsx("ai-element-message__response", className)}
        components={markdownComponents}
        config={promptStyles ? promptMarkdownConfig : openFile ? replyMarkdownConfig : markdownConfig}
        disableDefaultStyles={disabledDefaultStyles}
        {...(promptStyles ? { dompurifyConfig: promptStyleDomPurifyConfig } : {})}
        streaming={isAnimating ? streamingEnabled : streamingComplete}
        {...props}
      >
        {children}
      </XMarkdown>
    );
  },
);

MessageResponse.displayName = "MessageResponse";

export type MessageToolbarProps = ComponentProps<"div">;

export function MessageToolbar({ className, ...props }: MessageToolbarProps) {
  return <div className={clsx("ai-element-message__toolbar", className)} {...props} />;
}

export type MessageActionsProps = ComponentProps<"div">;

export function MessageActions({ className, ...props }: MessageActionsProps) {
  return <div className={clsx("ai-element-message__actions", className)} {...props} />;
}

export type MessageActionProps = ComponentProps<"button"> & {
  tooltip?: string;
  label?: string;
};

export function MessageAction({
  className,
  tooltip,
  label,
  type = "button",
  ...props
}: MessageActionProps) {
  return (
    <button
      aria-label={label ?? tooltip}
      className={clsx("ai-element-message__action", className)}
      title={tooltip}
      type={type}
      {...props}
    />
  );
}
