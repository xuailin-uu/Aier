// Kibo UI Glimpse (https://www.kibo-ui.com/r/glimpse.json), adapted to Radix and project tokens.
import { clsx } from "clsx";
import { HoverCard } from "radix-ui";
import type { ComponentProps } from "react";

export const Glimpse = HoverCard.Root;
export const GlimpseTrigger = HoverCard.Trigger;

export function GlimpseContent({ className, ...props }: ComponentProps<typeof HoverCard.Content>) {
  return <HoverCard.Portal>
    <HoverCard.Content className={clsx("glimpse", className)} sideOffset={6} collisionPadding={8} {...props} />
  </HoverCard.Portal>;
}

export function GlimpseTitle({ className, ...props }: ComponentProps<"p">) {
  return <p className={clsx("glimpse__title", className)} {...props} />;
}

export function GlimpseDescription({ className, ...props }: ComponentProps<"p">) {
  return <p className={clsx("glimpse__description", className)} {...props} />;
}

export function GlimpseImage({ className, alt = "", ...props }: ComponentProps<"img">) {
  return <img className={clsx("glimpse__image", className)} alt={alt} {...props} />;
}
