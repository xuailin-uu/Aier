import { AIMessage, HumanMessage } from "@langchain/core/messages";
import { createMiddleware } from "langchain";
import { z } from "zod";
import type { RunControl } from "./protocol.js";

const updates = z.array(z.tuple([z.uuid(), z.string()])).max(32);

export function steeringMiddleware(control: RunControl) {
  async function receive(seen: number, finish: boolean) {
    const rows = updates.parse(await control.storage({ op: "steering", seen, finish }));
    if (!rows.length) return;
    return {
      desktopSteeringSeen: seen + rows.length,
      messages: rows.map(([id, content]) => new HumanMessage({ id: "steer:" + id, content })),
    };
  }

  return createMiddleware({
    name: "DesktopSteering",
    stateSchema: z.object({ desktopSteeringSeen: z.uint32().optional() }),
    beforeModel: state => {
      const last = state.messages.at(-1);
      // An after-model jump already installed one page. Let the model apply it
      // before admitting the next page, including after checkpoint recovery.
      if (HumanMessage.isInstance(last) && last.id?.startsWith("steer:")) return;
      return receive(state.desktopSteeringSeen ?? 0, false);
    },
    afterModel: {
      canJumpTo: ["model"],
      async hook(state) {
        const last = state.messages.at(-1);
        // Resolve every outstanding tool call before adding a human message.
        if (!AIMessage.isInstance(last) || last.tool_calls?.length) return;
        const next = await receive(state.desktopSteeringSeen ?? 0, true);
        if (next) return { ...next, jumpTo: "model" };
      },
    },
  });
}
