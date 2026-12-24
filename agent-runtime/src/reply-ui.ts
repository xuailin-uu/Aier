import { ToolMessage } from "@langchain/core/messages";
import { tool } from "langchain";
import { z } from "zod";
import type { RunControl } from "./protocol.js";

const componentTypes = [
  "Row", "Column", "List", "Card", "Tabs", "Modal", "Divider",
  "Text", "Image", "Icon", "Video", "AudioPlayer",
  "Button", "TextField", "CheckBox", "ChoicePicker", "Slider", "DateTimeInput",
] as const;
const receipt = z.union([z.object({ surfaceId: z.string() }), z.object({ code: z.string(), message: z.string() })]);

const description = [
  "Place an interactive A2UI Basic Catalog view in this reply. Use it when the answer benefits from a form, a comparison with controls, or a choice the user can act on. Answer simple questions directly in text. Supply componentsJson as a JSON-encoded array of flat component objects, one with id 'root'. The optional dataModelJson is a JSON-encoded object for local bindings. All component ids must be unique. Follow the view with a brief written conclusion.",
  "Row, Column and List need children: ['child-id', ...]. Card needs child. Tabs needs tabs: [{title, child}]. Modal needs trigger and content ids. Divider may have axis horizontal or vertical.",
  "Text needs text and can use variant body or caption. Icon needs a named icon such as info, check, calendarToday or favorite. Image, Video and AudioPlayer use a literal HTTPS URL supplied with the task. Give images an accessible description.",
  "TextField needs label and value. CheckBox needs label and a boolean value. ChoicePicker needs options [{label,value}] and a string array value. Slider needs max and a number value, and can set min, label and steps. DateTimeInput needs a string value and enableDate and/or enableTime.",
  "An editable value should use {\u0022@path\u0022:\u0022/form/name\u0022} and have an initial value at that path in dataModel. Button needs a child id and action: {event:{name:'submit',context:{name:{'@path':'/form/name'}}}}. A click adds the action and selected values to the user's draft for review. A button can also open a user-supplied public HTTPS link using action: {functionCall:{'@call':'openUrl',args:{url:'https://example.com/'}}}.",
].join("\n");

const componentList = z.array(z.looseObject({
  id: z.string().min(1).max(64),
  component: z.enum(componentTypes),
})).min(1).max(48);
const dataObject = z.record(z.string(), z.json());

export function renderUiTool(control: RunControl) {
  return tool(async ({ componentsJson, dataModelJson }, context) => {
    const id = context.toolCall?.id ?? "";
    const reply = (content: string, status: "success" | "error") => new ToolMessage({ tool_call_id: id, status, content });
    let components: z.infer<typeof componentList>;
    let dataModel: z.infer<typeof dataObject>;
    try {
      components = componentList.parse(JSON.parse(componentsJson));
      dataModel = dataObject.parse(dataModelJson === undefined ? {} : JSON.parse(dataModelJson));
    } catch {
      return reply("Invalid Basic Catalog JSON. Supply a component array and an optional data object.", "error");
    }
    const [{ MessageProcessor, STRICT_VALIDATION }, { basicCatalog }, { CreateSurfaceMessageSchema }] = await Promise.all([
      import("@a2ui/web_core"), import("@a2ui/web_core/catalogs/basic/v1"), import("@a2ui/web_core/v1_0"),
    ]);
    const processor = new MessageProcessor([basicCatalog], undefined, { validationConfig: STRICT_VALIDATION });
    let surface;
    try {
      surface = CreateSurfaceMessageSchema.parse({
        version: "1.0",
        createSurface: { surfaceId: "view", catalogId: basicCatalog.id, components, dataModel },
      });
      processor.processMessages(surface);
    } catch (error) {
      const detail = error instanceof Error ? error.message.slice(0, 600) : "";
      return reply(`Invalid Basic Catalog view. Check the root, component ids, properties and bindings. ${detail}`, "error");
    } finally {
      processor.dispose();
    }
    const result = receipt.parse(await control.storage({ op: "publishSurface", call: id, surface }));
    return "surfaceId" in result
      ? reply(JSON.stringify(result), "success")
      : reply(`${result.code}: ${result.message}`, "error");
  }, {
    name: "render_ui",
    description,
    schema: z.strictObject({
      componentsJson: z.string().describe("JSON-encoded array of Basic Catalog component objects"),
      dataModelJson: z.string().optional().describe("JSON-encoded object for initial binding data"),
    }),
  });
}
