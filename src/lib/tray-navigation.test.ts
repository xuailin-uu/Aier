import { afterEach, expect, it, vi } from "vitest";
import { listenTrayNavigation, trayDestination, trayNavigationKey } from "./tray-navigation";

afterEach(() => vi.unstubAllGlobals());

it("accepts only tray targets and reuses the conversation link", () => {
  expect(trayDestination("settings")).toBe("/settings");
  expect(trayDestination("new")).toBe("/ai/chat?trayNew=1");
  expect(trayDestination("conversation:chat-1")).toBe("/ai/chat?notificationConversation=chat-1");
  for (const value of ["exit", "open", "conversation:", "conversation:a?x=y", "/settings", null]) {
    expect(trayDestination(value)).toBeNull();
  }
});

it("consumes the hibernated action once and stops listening after unmount", () => {
  const storage = new Map([[trayNavigationKey, "new"]]);
  vi.stubGlobal("localStorage", {
    getItem: (key: string) => storage.get(key),
    removeItem: (key: string) => storage.delete(key),
  });
  vi.stubGlobal("window", new EventTarget());
  const navigate = vi.fn();
  const notify = () => window.dispatchEvent(Object.assign(new Event("storage"), { key: trayNavigationKey }));
  listenTrayNavigation(navigate)();
  const stop = listenTrayNavigation(navigate);
  notify();
  expect(navigate).toHaveBeenCalledExactlyOnceWith("/ai/chat?trayNew=1");
  storage.set(trayNavigationKey, "settings");
  notify();
  expect(navigate).toHaveBeenLastCalledWith("/settings");
  stop();
  storage.set(trayNavigationKey, "new");
  notify();
  expect(navigate).toHaveBeenCalledTimes(2);
});
