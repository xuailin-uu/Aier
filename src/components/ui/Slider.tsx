import { Slider as SliderPrimitive } from "radix-ui";
import type { ComponentProps } from "react";

import { cn } from "../../lib/cn";

export function Slider({
  className,
  defaultValue,
  value,
  ...props
}: ComponentProps<typeof SliderPrimitive.Root>) {
  const thumbCount = value?.length ?? defaultValue?.length ?? 1;
  const controlledValue = value === undefined ? {} : { value };
  const uncontrolledValue = defaultValue === undefined ? {} : { defaultValue };

  return (
    <SliderPrimitive.Root
      className={cn("ui-slider", className)}
      data-slot="slider"
      {...uncontrolledValue}
      {...controlledValue}
      {...props}
    >
      <SliderPrimitive.Track className="ui-slider__track" data-slot="slider-track">
        <SliderPrimitive.Range className="ui-slider__range" data-slot="slider-range" />
      </SliderPrimitive.Track>
      {Array.from({ length: thumbCount }, (_, index) => (
        <SliderPrimitive.Thumb
          aria-label={thumbCount === 1 ? props["aria-label"] : undefined}
          className="ui-slider__thumb"
          data-slot="slider-thumb"
          key={index}
        />
      ))}
    </SliderPrimitive.Root>
  );
}
