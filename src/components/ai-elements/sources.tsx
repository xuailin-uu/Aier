import { clsx } from "clsx";
import { ChevronDown, Globe2 } from "lucide-react";
import { Collapsible } from "radix-ui";
import type { ComponentProps, ReactNode } from "react";

export function Sources({ className, ...props }: ComponentProps<typeof Collapsible.Root>) {
  return (
    <Collapsible.Root
      className={clsx("ai-element-sources", className)}
      data-slot="sources"
      {...props}
    />
  );
}

export function SourcesTrigger({
  children,
  className,
  count,
  icon,
  ...props
}: ComponentProps<typeof Collapsible.Trigger> & { count: number; icon?: ReactNode }) {
  return (
    <Collapsible.Trigger
      className={clsx("ai-element-sources__trigger", className)}
      data-slot="sources-trigger"
      {...props}
    >
      {children ?? (
        <>
          {icon ?? <Globe2 aria-hidden="true" size={15} />}
          <span>已检索 {count} 个网页来源</span>
          <ChevronDown
            aria-hidden="true"
            className="ai-element-sources__chevron"
            size={15}
          />
        </>
      )}
    </Collapsible.Trigger>
  );
}

export function SourcesContent({
  className,
  ...props
}: ComponentProps<typeof Collapsible.Content>) {
  return (
    <Collapsible.Content
      className={clsx("ai-element-sources__content", className)}
      data-slot="sources-content"
      {...props}
    />
  );
}

export function Source({ className, ...props }: ComponentProps<"a">) {
  return (
    <a
      {...props}
      className={clsx("ai-element-source", className)}
      data-slot="source"
      rel="noreferrer noopener"
      target="_blank"
    />
  );
}
