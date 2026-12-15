import { describe, expect, it } from "vitest";
import { manualInstallFields, manualInstallRequest, manualNpmKind, remoteAuth } from "./mcp-manual-install";

describe("手动配置后自动安装 MCP", () => {
  const npmValues = { kind: manualNpmKind, name: "Firecrawl", package: "firecrawl-mcp", version: "3.24.0" };

  it("仅收集包信息和变量名称，交给现有安装向导填写凭据", () => {
    expect(manualInstallRequest({ ...npmValues, environment: "API_KEY， TOKEN", args: '["--token","{TOKEN}"]' })).toEqual({
      displayName: "Firecrawl",
      config: { type: "npm", package: "firecrawl-mcp", version: "3.24.0", entry: null, environmentNames: ["API_KEY", "TOKEN"], args: ["--token", "{TOKEN}"] },
    });
    expect(manualInstallFields(manualNpmKind).some((field) => field.id === "command")).toBe(false);
  });

  it("允许按仓库文档补充包内启动入口", () => {
    expect(manualInstallRequest({ ...npmValues, entry: "  dist/server.js  " }).config)
      .toMatchObject({ entry: "dist/server.js" });
  });

  it.each(['npm install firecrawl-mcp', '{}', '[1]', '[["arg"]]', JSON.stringify(Array(256).fill("arg"))])("拒绝非字符串数组或超限启动参数 %s", (args) => {
    expect(() => manualInstallRequest({ ...npmValues, args })).toThrow("启动参数");
  });

  it("需要包名和固定版本，但允许空参数和环境变量", () => {
    expect(() => manualInstallRequest({ ...npmValues, version: " " })).toThrow("固定版本");
    expect(manualInstallRequest(npmValues).config).toMatchObject({ entry: null, args: [], environmentNames: [] });
  });

  it.each([
    [remoteAuth.detect, []],
    [remoteAuth.bearer, ["Authorization"]],
    [remoteAuth.apiKey, ["X-API-Key"]],
    [remoteAuth.custom, ["Account", "Token"]],
  ] as const)("切换至 %s 只发送当前选中的请求头", (auth, headerNames) => {
    const request = manualInstallRequest({ kind: "Streamable HTTP", name: "Demo", url: "https://mcp.test", auth, headers: "Account, Token" });
    expect(request.config).toMatchObject({ headerNames });
  });

  it("自定义方式拒绝空请求头", () => {
    expect(() => manualInstallRequest({ kind: "Streamable HTTP", name: "Demo", url: "https://mcp.test", auth: remoteAuth.custom, headers: "," })).toThrow("请求头名称");
  });

  it.each(["Streamable HTTP", "SSE（兼容模式）"])("支持 %s 地址和自定义认证请求头", (kind) => {
    expect(manualInstallRequest({ kind, name: "Remote", url: "https://example.com/{API_KEY}/mcp", headers: "Authorization, X-API-Key" }).config).toEqual({
      type: "remote", url: "https://example.com/{API_KEY}/mcp",
      transport: kind === "Streamable HTTP" ? "streamableHttp" : "legacySse", headerNames: ["Authorization", "X-API-Key"],
    });
  });
});
