import { clsx } from "clsx";
import {
  useEffect,
  useRef,
  type HTMLAttributes,
  type PointerEvent as ReactPointerEvent,
} from "react";

export type GlowCardGridProps = HTMLAttributes<HTMLDivElement>;

export function GlowCardGrid({ className, ...props }: GlowCardGridProps) {
  return <div className={clsx("glow-card-grid", className)} {...props} />;
}

const glowVariants = ["aurora", "lagoon", "citrus", "sunset", "nebula", "orchid"] as const;

export type GlowCardVariant = (typeof glowVariants)[number];

export function glowVariantForSeed(seed: string): GlowCardVariant {
  let hash = 2_166_136_261;
  for (let index = 0; index < seed.length; index += 1) {
    hash ^= seed.charCodeAt(index);
    hash = Math.imul(hash, 16_777_619);
  }
  return glowVariants[(hash >>> 0) % glowVariants.length] ?? "aurora";
}

export type GlowCardProps = HTMLAttributes<HTMLElement> & {
  glowSeed?: string;
};

export function GlowCard({ className, glowSeed, onPointerMove, ...props }: GlowCardProps) {
  const frameRef = useRef<number | null>(null);

  useEffect(
    () => () => {
      if (frameRef.current !== null) window.cancelAnimationFrame(frameRef.current);
    },
    [],
  );

  const handlePointerMove = (event: ReactPointerEvent<HTMLElement>) => {
    onPointerMove?.(event);
    const card = event.currentTarget;
    const clientX = event.clientX;
    const clientY = event.clientY;
    if (frameRef.current !== null) window.cancelAnimationFrame(frameRef.current);
    frameRef.current = window.requestAnimationFrame(() => {
      frameRef.current = null;
      const bounds = card.getBoundingClientRect();
      card.style.setProperty("--glow-x", `${clientX - bounds.left}px`);
      card.style.setProperty("--glow-y", `${clientY - bounds.top}px`);
    });
  };

  return (
    <article
      className={clsx("glow-card", className)}
      data-slot="glow-card"
      data-glow-variant={glowSeed ? glowVariantForSeed(glowSeed) : undefined}
      onPointerMove={handlePointerMove}
      {...props}
    />
  );
}
