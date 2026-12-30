import { codeDrag } from "../../lib/chat-drag";
import { stripUserSkillPrefix } from "../../lib/agent/skill-display";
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
  type ReactNode,
} from "react";

import { FileCode2 } from "lucide-react";
import { Table } from "../ui/Table";
import { languageIcon } from "./language-icon";
import { knowledgeCitationExtension, positionKnowledgeCitations } from "./knowledge-citation";
import { codeLineTone } from "../../lib/code-line";
import { ReplyLink, ReplySources, type LinkSource } from "./reply-link";
import { readReplyFileFragment, replyFileFragment, replyFilePath } from "../markdown/reply-file";
import { isRenderableImageUrl } from "../markdown/markdown-image-url";
import { promptStyleXMarkdownExtensions } from "../markdown/promptMarkdownStyle";

// Empty conversations and ordinary text do not need either rendering engine.
// Keep code readable while its optional highlighting/diagram module loads.
const CodeHighlighter = lazy(() => import("@ant-design/x/es/code-highlighter"));
const ActionsCopy = lazy(() => import("@ant-design/x/es/actions/ActionsCopy"));
const Mermaid = lazy(() => import("@ant-design/x/es/mermaid"));

const latexOptions = {
  katexOptions: { output: "htmlAndMathml" },
} as const;

export type MessageProps = HTMLAttributes<HTMLDivElement> & {
  sources?: readonly LinkSource[] | undefined;
  knowledgeCitation?: ((index: number, withWeb: boolean) => ReactNode) | undefined;
  from: "user" | "assistant" | "system";
};

const noSources: readonly LinkSource[] = [];

const KnowledgeCitation = createContext<MessageProps["knowledgeCitation"]>(undefined);

export function Message({ className, from, sources, knowledgeCitation, children, ...props }: MessageProps) {
  return (
    <div
      className={clsx(
        "ai-element-message",
        from === "user" ? "ai-element-message--user" : "ai-element-message--assistant",
        className,
      )}
      data-role={from}
      {...props}
    >
      <ReplySources.Provider value={from === "assistant" ? sources ?? noSources : null}>
        <KnowledgeCitation.Provider value={from === "assistant" ? knowledgeCitation : undefined}>
          {children}
        </KnowledgeCitation.Provider>
      </ReplySources.Provider>
    </div>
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
  walkTokens(token) {
    if (token.type === "text" && typeof token.text === "string") {
      token.text = stripUserSkillPrefix(token.text);
    }
  },
};
export const ReplyFileContext = createContext<{
  check: (path: string) => Promise<boolean>;
  openFile: (path: string) => void;
} | null>(null);

function useReplyFile(path: string | null) {
  const context = useContext(ReplyFileContext);
  const check = context?.check;
  const [verified, setVerified] = useState<{ path: string; check: typeof check }>();
  useEffect(() => {
    if (!check || !path) return;
    let current = true;
    void check(path).then(ok => {
      if (current) setVerified(ok ? { path, check } : undefined);
    });
    return () => { current = false; };
  }, [check, path]);
  if (!context || !check || !path || verified?.path !== path || verified.check !== check) return;
  return async () => {
    // A file may have been removed since this reply was rendered.
    if (await check(path)) context.openFile(path);
    else setVerified(undefined);
  };
}
const replyMarkdownConfig: NonNullable<XMarkdownProps["config"]> = {
  ...markdownConfig,
  walkTokens(token) {
    markdownConfig.walkTokens?.(token);
    if (token.type === "link") token.href = replyFileFragment(token.href) ?? token.href;
  },
};

const citationConfig: NonNullable<XMarkdownProps["config"]> = {
  ...replyMarkdownConfig,
  extensions: [...Latex(latexOptions), {
    name: "sourceNumber",
    level: "inline",
    start(source) {
      const at = source.search(/\[\d/u);
      return at < 0 ? undefined : at;
    },
    tokenizer(source) {
      const match = /^\[(\d+(?:\s*[,，、]\s*\d+)*)\](?!\()/u.exec(source);
      if (!match || this.lexer.state.inLink) return;
      return { type: "sourceNumber", raw: match[0], text: match[1] };
    },
    renderer(token) {
      return '<a href="#source-number">' + token.raw + '</a>';
    },
  }],
};

const knowledgeConfig: NonNullable<XMarkdownProps["config"]> = {
  ...replyMarkdownConfig,
  walkTokens(token) {
    replyMarkdownConfig.walkTokens?.(token);
    positionKnowledgeCitations(token);
  },
  extensions: [...Latex(latexOptions), knowledgeCitationExtension],
};
const combinedCitationConfig: NonNullable<XMarkdownProps["config"]> = {
  ...knowledgeConfig,
  extensions: [...(citationConfig.extensions ?? []), knowledgeCitationExtension],
};

const promptMarkdownConfig: NonNullable<XMarkdownProps["config"]> = {
  ...markdownConfig,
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
  function: { color: "var(--editor-code-call)" },
  inserted: { color: "var(--success)" },
  keyword: { color: "var(--editor-code-keyword)" },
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
  showLineNumbers: true,
  wrapLines: true,
  lineNumberStyle: { color: "var(--code-line-number)", minWidth: "var(--code-line-gutter-width)" },
  lineProps: { className: "code-block-line" },
};
export function JsonCode({ children }: { children: string }) {
  const text = stripUserSkillPrefix(children);
  return (
    <Suspense fallback={<pre>{text}</pre>}>
      <CodeHighlighter lang="json" classNames={codeHighlighterClassNames} header={false} highlightProps={codeHighlightProps} prismLightMode={false}>
        {text}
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

  const assistant = useContext(ReplySources) !== null;
  const parent = domNode?.parent;
  const nestedLink = parent && "name" in parent && parent.name === "a";
  const path = !block && !nestedLink && typeof children === "string" ? replyFilePath(children, true) : null;
  const openFile = useReplyFile(path);
  if (!block || typeof children !== "string") {
    const displayCode = typeof children === "string" ? stripUserSkillPrefix(children) : children;
    if (path && openFile) {
      return <button type="button" className="ai-reply-file" draggable data-reply-path={path} title={stripUserSkillPrefix(path)} onClick={() => void openFile()}>{displayCode}</button>;
    }
    return <code className={className}>{displayCode}</code>;
  }
  const displayCode = stripUserSkillPrefix(children);

  const languageFromClass = className?.match(/(?:^|\s)language-([^\s]+)/)?.[1];
  const languageSource = lang ?? languageFromClass ?? "";
  const language = languageSource
    .trim()
    .split(/\s+/, 1)[0]
    ?.toLowerCase() ?? "";

  if (language === "mermaid") {
    if (streamStatus === "done") {
      return (
        <Suspense fallback={<code className={clsx(className, "ai-markdown-plain-code")}>{displayCode}</code>}>
          <Mermaid classNames={mermaidClassNames} config={mermaidConfig}>
            {displayCode}
          </Mermaid>
        </Suspense>
      );
    }

    return <code className={clsx(className, "ai-markdown-plain-code")}>{displayCode}</code>;
  }

  const icon = assistant ? languageIcon(language) : undefined;
  const diff = language === "diff" || language === "patch";
  const lines = displayCode.split("\n");
  return (
    <Suspense fallback={<code className={clsx(className, "ai-markdown-plain-code")}>{displayCode}</code>}>
      <CodeHighlighter
        classNames={codeHighlighterClassNames}
        {...(assistant ? { header: (
          <div className="ai-markdown-code__header">
            <span className="ai-markdown-code__language" title="拖到输入面板作为代码文件" {...codeDrag(language, children)}>
              {icon ? <img draggable={false} src={icon} alt="" aria-hidden="true" data-language-icon={language} />
                : <FileCode2 aria-hidden="true" />}
              {language || "text"}
            </span>
            <ActionsCopy text={children} />
          </div>
        ) } : {})}
        highlightProps={{
          ...codeHighlightProps,
          lineProps: (number: number) => ({
            className: "code-block-line",
            "data-code-tone": codeLineTone(lines[number - 1] ?? "", diff),
          }),
        }}
        lang={language || "text"}
      >
        {displayCode}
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
  const sources = useContext(ReplySources);
  const knowledge = useContext(KnowledgeCitation);
  const [imageLoadFailed, setImageLoadFailed] = useState(false);
  const href = typeof rawProps.href === "string" ? rawProps.href : undefined;
  const title = typeof rawProps.title === "string" ? stripUserSkillPrefix(rawProps.title) : undefined;

  useEffect(() => setImageLoadFailed(false), [href]);

  const fileContext = useContext(ReplyFileContext);
  const path = fileContext && href ? readReplyFileFragment(href) ?? replyFilePath(href) : null;
  const openFile = useReplyFile(path);
  const label = Array.isArray(children) ? children.join("") : String(children);
  if (href === "#knowledge-number") {
    const index = /^\[K([1-9]\d*)\]$/u.exec(label)?.[1];
    return (index && knowledge?.(Number(index), !!sources?.length)) ?? <span>{children}</span>;
  }
  const numbers = href === "#source-number" ? label.slice(1, -1).split(/[,，、]/u)
    : /^\[?\d+\]?$/u.test(label) ? [label.replace(/\D/gu, "")] : [];
  if (numbers.length && sources?.length) {
    const matched = numbers.map(n => sources.find(row => row.index === Number(n)
      && (href === "#source-number" || href === row.url)));
    if (matched.every(row => row !== undefined)) return <sup className="ai-chat-citation">
      {matched.map((row, i) => <ReplyLink key={i} href={row.url} source={row}>
        <a href={row.url} aria-label={"来源 " + row.index + " " + stripUserSkillPrefix(row.title)} rel="noopener noreferrer" target="_blank">{row.index}</a>
      </ReplyLink>)}
    </sup>;
  }
  if (href === "#source-number") return <span>{children}</span>;
  if (openFile && path) {
    return <button type="button" className="ai-reply-file" draggable data-reply-path={path} title={stripUserSkillPrefix(path)} onClick={() => void openFile()}>{children}</button>;
  }
  // Rejected local paths must never fall through to native WebView navigation.
  if ((fileContext || sources) && (path || !href || !/^(?:https?:\/\/|#)/iu.test(href))) {
    return <span>{children}</span>;
  }
  const preview = sources && href && /^https?:\/\//iu.test(href);
  const image = isRenderableImageUrl(href) && !imageLoadFailed;
  const alt = typeof children === "string" && children.trim() ? children : title ?? "回复中的图片";
  const anchor = (
    <a
      className={clsx(className, image && "ai-markdown-linked-image")}
      href={href}
      rel="noopener noreferrer"
      target="_blank"
      title={preview ? undefined : title}
    >
      {image ? <img
        alt={alt}
        decoding="async"
        loading="lazy"
        onError={() => setImageLoadFailed(true)}
        referrerPolicy="no-referrer"
        src={href}
      /> : children}
    </a>
  );
  return preview && href ? <ReplyLink href={href} label={title}>{anchor}</ReplyLink> : anchor;
}

function MarkdownImage({
  className,
  domNode: _domNode,
  streamStatus: _streamStatus,
  ...rawProps
}: XMarkdownComponentProps) {
  const alt = typeof rawProps.alt === "string" ? stripUserSkillPrefix(rawProps.alt) : "回复中的图片";
  const src = typeof rawProps.src === "string" ? rawProps.src : undefined;
  const title = typeof rawProps.title === "string" ? stripUserSkillPrefix(rawProps.title) : undefined;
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

const replyComponents: NonNullable<XMarkdownProps["components"]> = {
  ...markdownComponents,
  table: ({ children }) => (
    <div className="ai-reply-table" tabIndex={0} role="region" aria-label="回复表格">
      <Table>{children}</Table>
    </div>
  ),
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
    const sources = useContext(ReplySources);
    const assistant = sources !== null;
    const knowledge = useContext(KnowledgeCitation);
    const config = knowledge ? (sources?.length ? combinedCitationConfig : knowledgeConfig)
      : sources?.length ? citationConfig : openFile ? replyMarkdownConfig : markdownConfig;
    return (
      <XMarkdown
        className={clsx("ai-element-message__response", className)}
        components={assistant ? replyComponents : markdownComponents}
        config={promptStyles ? promptMarkdownConfig : config}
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
