import { createComponentImplementation, type ReactCatalogComponent } from "@a2ui/react";
import { Catalog } from "@a2ui/web_core";
import { DynamicValueSchema } from "@a2ui/web_core/v1_0";
import { Bar, BarChart, CartesianGrid, Legend, Line, LineChart, XAxis, YAxis } from "recharts";
import { z } from "zod";
import { ChartContainer, ChartTooltip } from "./ChartContainer";
import type { ReplySurface } from "../../lib/ipc/bindings";
import { AgentSurfaceView } from "./AgentSurfaceView";
import "./agent-chart.css";

const chartData = z.object({
  kind: z.enum(["line", "bar"]),
  title: z.string(),
  unit: z.string().nullish(),
  categories: z.array(z.string()),
  series: z.array(z.object({ label: z.string(), values: z.array(z.number().nullable()) })),
});

const labelFormat = (label: string) => Array.from(label).length > 16
  ? Array.from(label).slice(0, 15).join("") + "…"
  : label;

function Plot({ chart }: { chart: z.infer<typeof chartData> }) {
  const { kind, title, unit, categories, series } = chart;
  const rows = categories.map((category, index) => ({
    category,
    ...Object.fromEntries(series.map(({ values }, seriesIndex) => [`series-${seriesIndex}`, values[index] ?? null])),
  }));
  const common = <>
    <CartesianGrid vertical={false} stroke="var(--border-subtle)" />
    <XAxis dataKey="category" tickFormatter={labelFormat} tickMargin={8} minTickGap={18}
      tick={{ fill: "var(--muted-foreground)" }} />
    <YAxis width="auto" tick={{ fill: "var(--muted-foreground)" }} />
    <ChartTooltip isAnimationActive={false} cursor={{ fill: "var(--muted)", stroke: "var(--border)" }}
      contentStyle={{ background: "var(--popover)", color: "var(--popover-foreground)", borderColor: "var(--border)" }} />
    <Legend />
  </>;
  const keys = series.map(({ label }, index) => ({
    label,
    key: `series-${index}`,
    color: `var(--ai-chat-chart-series-${index + 1})`,
  }));

  return (
    <figure className="ai-chat-chart" aria-label={title} data-chart-kind={kind}>
      <figcaption>
        {title}{unit && <span className="ai-chat-chart__unit">（{unit}）</span>}
      </figcaption>
      <ChartContainer className="ai-chat-chart__plot">
        {kind === "line" ? (
          <LineChart data={rows} accessibilityLayer aria-label={title}>
            {common}
            {keys.map(({ key, label, color }) => (
              <Line key={key} dataKey={key} name={label} stroke={color} strokeWidth={2}
                {...(unit && { unit: ` ${unit}` })} dot={rows.length <= 12} isAnimationActive={false} />
            ))}
          </LineChart>
        ) : (
          <BarChart data={rows} accessibilityLayer aria-label={title}>
            {common}
            {keys.map(({ key, label, color }) => (
              <Bar key={key} dataKey={key} name={label} fill={color} {...(unit && { unit: ` ${unit}` })} isAnimationActive={false} />
            ))}
          </BarChart>
        )}
      </ChartContainer>
    </figure>
  );
}

const chart = createComponentImplementation({
  name: "Chart",
  schema: z.object({ data: DynamicValueSchema }),
}, ({ props }) => {
  const data = chartData.safeParse(props.data);
  return data.success ? <Plot chart={data.data} /> : <p role="status">图表数据无法显示</p>;
});
const catalog = new Catalog<ReactCatalogComponent>("urn:tools-desktop:a2ui:charts:v1", "1.0", [chart]);

export default function AgentChartSurface({ message }: { message: ReplySurface }) {
  return <AgentSurfaceView message={message} catalog={catalog} />;
}
