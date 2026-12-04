import { afterEach, expect, it, vi } from "vitest";
import { readAgentMessageDelivery, saveAgentMessageDelivery } from "./agent-delivery-preference";

afterEach(() => vi.unstubAllGlobals());

it("defaults to queue, persists both modes and recovers invalid settings", () => {
  let value: string | null = null;
  vi.stubGlobal("localStorage", { getItem: () => value, setItem: (_key: string, raw: string) => { value = raw; } });
  vi.stubGlobal("window", new EventTarget());
  expect(readAgentMessageDelivery()).toBe("queue");
  saveAgentMessageDelivery("immediate");
  expect(readAgentMessageDelivery()).toBe("immediate");
  saveAgentMessageDelivery("queue");
  expect(readAgentMessageDelivery()).toBe("queue");
  for (const raw of ["{", '{"version":2,"mode":"immediate"}', '{"version":1,"mode":"immediate","unknown":true}']) {
    value = raw;
    expect(readAgentMessageDelivery()).toBe("queue");
  }
});
