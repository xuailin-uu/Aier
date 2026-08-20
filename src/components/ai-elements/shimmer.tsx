import { clsx } from "clsx";
import type { MotionProps } from "motion/react";
import { motion } from "motion/react";
import type { ComponentType, ElementType, JSX } from "react";
import { memo, useMemo } from "react";

type MotionHtmlProps = MotionProps & Record<string, unknown>;

const motionComponentCache = new Map<
  keyof JSX.IntrinsicElements,
  ComponentType<MotionHtmlProps>
>();

function getMotionComponent(element: keyof JSX.IntrinsicElements) {
  let component = motionComponentCache.get(element);
  if (!component) {
    component = motion.create(element) as ComponentType<MotionHtmlProps>;
    motionComponentCache.set(element, component);
  }
  return component;
}

export interface ShimmerProps {
  children: string;
  as?: ElementType;
  className?: string;
  duration?: number;
  spread?: number;
}

function ShimmerComponent({
  children,
  as: Component = "p",
  className,
  duration = 2,
  spread = 2,
}: ShimmerProps) {
  const MotionComponent = getMotionComponent(Component as keyof JSX.IntrinsicElements);
  const dynamicSpread = useMemo(() => children.length * spread, [children, spread]);

  return (
    <MotionComponent
      animate={{ backgroundPosition: "0% center" }}
      className={clsx("ai-element-shimmer", className)}
      initial={{ backgroundPosition: "100% center" }}
      style={
        {
          "--ai-shimmer-spread": `${dynamicSpread}px`,
        } as NonNullable<MotionProps["style"]>
      }
      transition={{
        duration,
        ease: "linear",
        repeat: Number.POSITIVE_INFINITY,
      }}
    >
      {children}
    </MotionComponent>
  );
}

export const Shimmer = memo(ShimmerComponent);

Shimmer.displayName = "Shimmer";
