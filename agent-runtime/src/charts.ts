import { ToolMessage } from "@langchain/core/messages";
import { tool } from "langchain";
import { z } from "zod";
import type { RunControl } from "./protocol.js";

const label = z.string().trim().min(1).max(160);
const chart = z.strictObject({
  kind: z.enum(["line", "bar"]),
  title: label,
  unit: label.optional(),
  categories: z.array(label).min(1).max(120),
  series: z.array(z.strictObject({
    label,
    values: z.array(z.number().nullable()).min(1).max(120),
  })).min(1).max(4),
});

const receipt = z.union([z.object({ surfaceId: z.string() }), z.object({ code: z.string(), message: z.string() })]);

export function renderChartTool(control: RunControl) {
  return tool(async (data, context) => {
    const id = context.toolCall?.id ?? "";
    const reply = (content: string, status: "success" | "error") => new ToolMessage({
      tool_call_id: id, content, status,
    });
    if (data.series.some(series => series.values.length !== data.categories.length || series.values.every(value => value === null))) {
      return reply("Each series needs exactly one value per category and at least one numerical value. Use null only for missing values.", "error");
    }
    const surface = {
      version: "1.0",
      createSurface: {
        surfaceId: "chart",
        catalogId: "urn:tools-desktop:a2ui:charts:v1",
        components: [{ id: "root", component: "Chart", data: { "@path": "/chart" } }],
        dataModel: { chart: data },
      },
    };
    const result = receipt.parse(await control.storage({ op: "publishSurface", call: id, surface }));
    return "surfaceId" in result
      ? reply(JSON.stringify(result), "success")
      : reply(`${result.code}: ${result.message}`, "error");
  }, {
    name: "render_chart",
    description: "Display an interactive line or grouped bar chart directly in this reply. Use values from the user's data in the original category order. Pass null for missing values. At most two charts per reply, 120 categories and four series per chart. When a chart is requested, call this tool and follow the result with a brief written conclusion.",
    schema: chart,
  });
}
