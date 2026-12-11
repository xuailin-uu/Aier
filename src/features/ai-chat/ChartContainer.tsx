// Adapted from shadcn/ui's MIT-licensed Chart component. Series colors are supplied by host tokens.
import type { ComponentProps } from "react";
import { ResponsiveContainer, Tooltip } from "recharts";

export function ChartContainer({ children, className, ...props }: ComponentProps<"div"> & {
  children: ComponentProps<typeof ResponsiveContainer>["children"];
}) {
  return (
    <div data-slot="chart" className={className} {...props}>
      <ResponsiveContainer width="100%" height="100%" initialDimension={{ width: 320, height: 200 }}>
        {children}
      </ResponsiveContainer>
    </div>
  );
}

export const ChartTooltip = Tooltip;
