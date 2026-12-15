import type { ManualMcpInstallRequest, McpConfigField } from "../../lib/ipc/bindings";

export const manualNpmKind = "npm（自动安装）";

export const remoteAuth = {
  detect: "自动检测（无需凭据或浏览器授权）",
  bearer: "Bearer Token",
  apiKey: "API Key（X-API-Key）",
  custom: "自定义请求头",
} as const;

export const manifestKind = "发布者 server.json";
export const registryKind = "Official Registry";
export function manualInstallFields(kind: string, standalone = false, auth: string = remoteAuth.detect): McpConfigField[] {
  const field = (
    id: string,
    label: string,
    required: boolean,
    description: string | null = null,
    placeholder: string | null = null,
  ): McpConfigField => ({
    id, label, required, description, placeholder,
    kind: "text", secret: false, advanced: false,
    pathKind: null, defaultValue: null, choices: [],
  });
  const fields: McpConfigField[] = [
    { ...field("kind", "安装方式", true), kind: "choice", choices: [manualNpmKind, "Streamable HTTP", "SSE（兼容模式）", ...(standalone ? [registryKind, manifestKind] : [])] },
  ];
  if (standalone && kind === registryKind) return [...fields, field("registryName", "注册表完整名称", true, null, "io.example/calendar")];
  if (standalone && kind === manifestKind) return [...fields, field("manifestUrl", "公开清单地址", true, null, "https://example.com/server.json")];
  fields.push(field("name", "插件名称", true));
  if (kind === manualNpmKind) {
    fields.push(
      field("package", "npm 包名", true, "程序检测本机 Node.js/npm 后自动安装；不可用时自动准备运行时。", "@scope/mcp-server"),
      field("version", "固定版本", true, "填写仓库文档或 npm 发布页中的完整版本号。", "1.2.3"),
      field("entry", "包内启动入口", false, "留空时读取 package.json 的 bin 或 main；无法自动识别时填写包内相对文件路径。", "dist/index.js"),
      field("environment", "环境变量名称", false, "多个名称用逗号分隔；值和 API Key 在下一步填写。", "FIRECRAWL_API_KEY"),
      field("args", "启动参数", false, "JSON 字符串数组；敏感值请使用 {TOKEN} 等变量，在下一步填写。", '["--token", "{TOKEN}"]'),
    );
  } else {
    fields.push(
      field("url", "MCP 服务地址", true, "使用 HTTPS；地址中的密钥请写成 {API_KEY}，在下一步填写。", "https://mcp.example.com/mcp"),
      { ...field("auth", "访问方式", false, auth === remoteAuth.detect
          ? "先匿名测试，服务需要登录时再打开浏览器。"
          : "密钥在下一步填写，仅保存在本机加密凭据中。"),
        kind: "choice", choices: Object.values(remoteAuth), defaultValue: remoteAuth.detect },
    );
    if (auth === remoteAuth.custom) {
      fields.push(field("headers", "请求头名称", true, "多个名称用逗号分隔。Authorization 自动添加 Bearer 前缀。", "X-API-Key, X-Account-ID"));
    }
  }
  return fields;
}

export function manualInstallRequest(values: Record<string, string>): ManualMcpInstallRequest {
  for (const field of manualInstallFields(values.kind ?? manualNpmKind, false, values.auth)) {
    if (field.required && !values[field.id]?.trim()) throw new Error(`请填写“${field.label}”。`);
  }
  const names = (value: string | undefined) => (value ?? "").split(/[,，\n]/).map((name) => name.trim()).filter(Boolean);
  const displayName = (values.name ?? "").trim();
  if (values.kind === manualNpmKind) {
    let args: unknown;
    try {
      args = JSON.parse(values.args?.trim() || "[]");
    } catch {
      throw new Error("启动参数必须是 JSON 字符串数组。");
    }
    if (!Array.isArray(args) || args.length > 255 || !args.every((arg): arg is string => typeof arg === "string" && arg.length <= 4096)) {
      throw new Error("启动参数必须是最多 255 项的字符串数组，每项不超过 4096 字符。");
    }
    const entry = (values.entry ?? "").trim();
    return { displayName, config: {
      type: "npm", package: (values.package ?? "").trim(), version: (values.version ?? "").trim(),
      entry: entry || null, args, environmentNames: names(values.environment),
    } };
  }
  if (values.kind !== "Streamable HTTP" && values.kind !== "SSE（兼容模式）") {
    throw new Error("请选择支持的安装方式。");
  }
  const headerNames = values.auth === remoteAuth.apiKey ? ["X-API-Key"]
    : values.auth === remoteAuth.bearer ? ["Authorization"]
      : values.auth === remoteAuth.detect ? [] : names(values.headers);
  if (values.auth === remoteAuth.custom && !headerNames.length) throw new Error("请填写请求头名称。");
  return { displayName, config: {
    type: "remote", url: (values.url ?? "").trim(),
    transport: values.kind === "Streamable HTTP" ? "streamableHttp" : "legacySse",
    headerNames,
  } };
}
