import { clsx } from "clsx";
import { HoverCard } from "radix-ui";
import type { ComponentProps } from "react";
import { createContext, useContext, useMemo } from "react";

const percentMax = 100;
const iconRadius = 10;
const iconViewBox = 24;
const iconCenter = 12;
const iconStrokeWidth = 2;

export interface ContextUsage {
  inputTokens?: number | null;
  outputTokens?: number | null;
}

interface ContextSchema {
  usedTokens: number;
  maxTokens?: number | null | undefined;
  usage?: ContextUsage | undefined;
  trimmedTurns?: number | undefined;
}

const ContextValue = createContext<ContextSchema | null>(null);

function useContextValue() {
  const value = useContext(ContextValue);
  if (!value) throw new Error("Context components must be used within Context");
  return value;
}

function contextPercent(usedTokens: number, maxTokens?: number | null) {
  if (!maxTokens) return null;
  return Math.min(1, Math.max(0, usedTokens / maxTokens));
}

function formatTokens(tokens: number) {
  return new Intl.NumberFormat("en-US", {
    maximumFractionDigits: 1,
    notation: "compact",
  }).format(tokens);
}

export type ContextProps = ComponentProps<typeof HoverCard.Root> & ContextSchema;

export function Context({
  usedTokens,
  maxTokens,
  usage,
  trimmedTurns = 0,
  ...props
}: ContextProps) {
  const value = useMemo(
    () => ({ maxTokens, trimmedTurns, usage, usedTokens }),
    [maxTokens, trimmedTurns, usage, usedTokens],
  );

  return (
    <ContextValue.Provider value={value}>
      <HoverCard.Root closeDelay={80} openDelay={120} {...props} />
    </ContextValue.Provider>
  );
}

function ContextIcon() {
  const { usedTokens, maxTokens } = useContextValue();
  return <UsageRing percent={(contextPercent(usedTokens, maxTokens) ?? 0) * 100} label="模型上下文用量" className="ai-element-context__icon" />;
}

/** Shared ring geometry used by context usage and bounded task progress. */
export function UsageRing({ percent, label, className, size = 20 }: { percent: number; label: string; className?: string; size?: number }) {
  const circumference = 2 * Math.PI * iconRadius;
  const dashOffset = circumference * (1 - Math.max(0, Math.min(100, percent)) / 100);
  return (
    <svg
      aria-label={label}
      className={className}
      height={size}
      role="img"
      viewBox={`0 0 ${iconViewBox} ${iconViewBox}`}
      width={size}
    >
      <circle
        cx={iconCenter}
        cy={iconCenter}
        fill="none"
        opacity="0.25"
        r={iconRadius}
        stroke="currentColor"
        strokeWidth={iconStrokeWidth}
      />
      <circle
        cx={iconCenter}
        cy={iconCenter}
        fill="none"
        opacity="0.7"
        r={iconRadius}
        stroke="currentColor"
        strokeDasharray={`${circumference} ${circumference}`}
        strokeDashoffset={dashOffset}
        strokeLinecap="round"
        strokeWidth={iconStrokeWidth}
      />
    </svg>
  );
}

export type ContextTriggerProps = ComponentProps<"button">;

export function ContextTrigger({ children, className, type = "button", ...props }: ContextTriggerProps) {
  return (
    <HoverCard.Trigger asChild>
      <button className={clsx("ai-element-context__trigger", className)} type={type} {...props}>
        {children ?? <ContextIcon />}
      </button>
    </HoverCard.Trigger>
  );
}

export type ContextContentProps = ComponentProps<typeof HoverCard.Content>;

export function ContextContent({ className, sideOffset = 8, ...props }: ContextContentProps) {
  return (
    <HoverCard.Portal>
      <HoverCard.Content
        className={clsx("ai-element-context__content", className)}
        sideOffset={sideOffset}
        {...props}
      />
    </HoverCard.Portal>
  );
}

export type ContextContentHeaderProps = ComponentProps<"div">;

export function ContextContentHeader({
  children,
  className,
  ...props
}: ContextContentHeaderProps) {
  const { usedTokens, maxTokens } = useContextValue();
  const usedPercent = contextPercent(usedTokens, maxTokens);
  const displayPercent = new Intl.NumberFormat("en-US", {
    maximumFractionDigits: 1,
    style: "percent",
  }).format(usedPercent ?? 0);

  return (
    <div className={clsx("ai-element-context__header", className)} {...props}>
      {children ?? (
        <>
          <div className="ai-element-context__summary">
            <span>{displayPercent}</span>
            <span>
              {formatTokens(usedTokens)} / {maxTokens ? formatTokens(maxTokens) : "—"}
            </span>
          </div>
          {maxTokens != null && maxTokens > 0 && (
            <span>剩余 {formatTokens(Math.max(0, maxTokens - usedTokens))} Tokens</span>
          )}
          {usedPercent !== null && (
            <div
              aria-label={`上下文已使用 ${displayPercent}`}
              aria-valuemax={percentMax}
              aria-valuemin={0}
              aria-valuenow={usedPercent * percentMax}
              className="ai-element-context__progress"
              role="progressbar"
            >
              <span style={{ width: `${usedPercent * percentMax}%` }} />
            </div>
          )}
        </>
      )}
    </div>
  );
}

export type ContextContentBodyProps = ComponentProps<"div">;

export function ContextContentBody({
  children,
  className,
  ...props
}: ContextContentBodyProps) {
  return (
    <div className={clsx("ai-element-context__body", className)} {...props}>
      {children}
    </div>
  );
}

function UsageRow({
  children,
  className,
  label,
  tokens,
  ...props
}: {
  label: string;
  tokens?: number | null | undefined;
} & ComponentProps<"div">) {
  if (children) return children;
  if (tokens === null || tokens === undefined) return null;
  return (
    <div className={clsx("ai-element-context__usage-row", className)} {...props}>
      <span>{label}</span>
      <span>{formatTokens(tokens)}</span>
    </div>
  );
}

export type ContextInputUsageProps = ComponentProps<"div">;

export function ContextInputUsage(props: ContextInputUsageProps) {
  const { usage } = useContextValue();
  return <UsageRow label="Input" tokens={usage?.inputTokens} {...props} />;
}

export type ContextOutputUsageProps = ComponentProps<"div">;

export function ContextOutputUsage(props: ContextOutputUsageProps) {
  const { usage } = useContextValue();
  return <UsageRow label="Output" tokens={usage?.outputTokens} {...props} />;
}

export type ContextContentFooterProps = ComponentProps<"div">;

export function ContextContentFooter({
  children,
  className,
  ...props
}: ContextContentFooterProps) {
  const { trimmedTurns } = useContextValue();
  if (!children && trimmedTurns === 0) return null;

  return (
    <div className={clsx("ai-element-context__footer", className)} {...props}>
      {children ?? `已裁剪 ${trimmedTurns} 轮较早对话`}
    </div>
  );
}
