import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { renderToStaticMarkup } from "react-dom/server";
import { afterEach, describe, expect, it, vi } from "vitest";
import { developerLogKey, resolveDeveloperStack } from "../lib/developer-log";
import { commands, type DeveloperLogPage, type DiagnosticEntry } from "../lib/ipc/bindings";
import { WorkspacePaneContext } from "../lib/workspace-resources";
import DeveloperSettingsPage from "./DeveloperSettingsPage";

vi.mock("../features/schedule", () => ({
  selectSource: vi.fn(),
  useScheduleSource: () => "personal",
}));
vi.mock("@tauri-apps/api/core", async importOriginal => ({
  ...await importOriginal<typeof import("@tauri-apps/api/core")>(),
  isTauri: () => true,
}));

const key = [...developerLogKey, null];
const pending: DiagnosticEntry = {
  id: 42, time: "2026-12-26T10:00:00Z", level: "ERROR", target: "app::error",
  location: "fixture.rs:9", fields: { code: "fixture.test" },
  stackState: "pending", stackError: null, stack: [],
};
const resolved: DiagnosticEntry = {
  ...pending, stackState: "resolved", stack: ["example::caller", "example::main"],
};
const failed: DiagnosticEntry = {
  ...pending, stackState: "failed", stackError: "缺少匹配符号",
};

function page(entries: DiagnosticEntry[]): DeveloperLogPage {
  return {
    enabled: true, os: "windows", arch: "x86_64", debug: true, processId: 2,
    version: "0.1.2", omitted: 0, nextBefore: null, entries,
  };
}

const client = new QueryClient();
function render(entries: DiagnosticEntry[], hidden = false) {
  client.setQueryData(key, page(entries));
  return renderToStaticMarkup(
    <QueryClientProvider client={client}>
      <WorkspacePaneContext.Provider value={{ path: "/settings/developer", pane: hidden ? "retained" : "settings" }}>
        <DeveloperSettingsPage />
      </WorkspacePaneContext.Provider>
    </QueryClientProvider>,
  );
}

afterEach(() => {
  client.clear();
  vi.restoreAllMocks();
});

describe("开发者日志按需解析", () => {
  it("列表刷新显示待解析入口、失败原因和原调用点，不为无栈记录显示入口", () => {
    const resolve = vi.spyOn(commands, "developerLogResolveStack");
    expect(render([pending])).toContain("<summary>错误栈</summary>");
    expect(render([{ ...pending, stackState: "resolving" }])).toContain("正在解析错误栈");
    expect(render([failed])).toContain("缺少匹配符号");
    expect(render([failed])).toContain("fixture.rs:9");
    expect(render([resolved])).toContain("example::caller\nexample::main");
    expect(render([{ ...pending, stackState: "none" }])).not.toContain("<summary>");
    expect(render([resolved], true)).not.toContain("example::caller");
    expect(resolve).not.toHaveBeenCalled();
  });

  it("同一记录并发展开只请求一次，按 ID 补齐仍保留的行", async () => {
    const read = vi.spyOn(commands, "developerLogResolveStack").mockResolvedValue({ status: "ok", data: resolved });
    client.setQueryData(key, page([pending]));
    const first = resolveDeveloperStack(client, pending);
    const second = resolveDeveloperStack(client, pending);
    const newer = { ...pending, id: 43 };
    client.setQueryData(key, page([newer, pending]));
    await Promise.all([first, second]);
    expect(read).toHaveBeenCalledExactlyOnceWith(42);
    expect(client.getQueryData(key)).toEqual(page([newer, resolved]));
    await resolveDeveloperStack(client, resolved);
    await resolveDeveloperStack(client, failed);
    expect(read).toHaveBeenCalledTimes(1);
  });

  it("在途回执不恢复已淘汰记录，不覆盖同编号的新事件", async () => {
    vi.spyOn(commands, "developerLogResolveStack").mockResolvedValue({ status: "ok", data: resolved });
    const replacement = { ...pending, time: "2026-12-26T10:01:00Z" };
    client.setQueryData(key, page([pending]));
    const first = resolveDeveloperStack(client, pending);
    client.setQueryData(key, page([replacement]));
    await first;
    expect(client.getQueryData(key)).toEqual(page([replacement]));
    const second = resolveDeveloperStack(client, pending);
    client.removeQueries({ queryKey: key });
    await second;
    expect(client.getQueryData(key)).toBeUndefined();
  });

  it("拒绝错误事件的结果，过期错误不重试", async () => {
    const error = { code: "developer.entry_expired", requestId: "test", message: "已淘汰", field: null, retryable: false };
    const read = vi.spyOn(commands, "developerLogResolveStack")
      .mockResolvedValueOnce({ status: "ok", data: { ...resolved, id: 43 } })
      .mockResolvedValueOnce({ status: "error", error });
    client.setQueryData(key, page([pending]));
    await expect(resolveDeveloperStack(client, pending)).rejects.toThrow("已过期");
    await expect(resolveDeveloperStack(client, pending)).rejects.toMatchObject({ code: error.code });
    expect(read).toHaveBeenCalledTimes(2);
    expect(client.getQueryData(key)).toEqual(page([pending]));
  });
});
