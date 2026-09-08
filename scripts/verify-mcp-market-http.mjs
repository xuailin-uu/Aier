// Live, read-only marketplace verification through the same direct HTTP protocol as Rust.
// Registration credentials and the access token remain in this process and are never printed.
import { createHash, createHmac, randomUUID } from "node:crypto";
import { hostname, platform, arch } from "node:os";

const baseUrl = "https://market.lobehub.com";
const maxBodyBytes = 16 * 1024 * 1024;
const report = {
  checkedAt: new Date().toISOString(),
  transport: "direct-http",
  checks: [],
};

function stableDeviceId() {
  const digest = createHash("sha256")
    .update(`${hostname()}\0${platform()}\0${arch()}`)
    .digest("hex")
    .slice(0, 16);
  return `device-${digest}`;
}

function clientAssertion(clientId, clientSecret) {
  const now = Math.floor(Date.now() / 1000);
  const header = Buffer.from(JSON.stringify({ alg: "HS256" })).toString(
    "base64url",
  );
  const payload = Buffer.from(
    JSON.stringify({
      iss: clientId,
      sub: clientId,
      aud: `${baseUrl}/oauth/token`,
      jti: randomUUID(),
      iat: now,
      exp: now + 300,
    }),
  ).toString("base64url");
  const signingInput = `${header}.${payload}`;
  const signature = createHmac("sha256", clientSecret)
    .update(signingInput)
    .digest("base64url");
  return `${signingInput}.${signature}`;
}

function stableError(status) {
  if (status === 401) return "auth_required";
  if (status === 403) return "forbidden";
  if (status === 404) return "not_found";
  if (status === 408) return "timeout";
  if (status === 429) return "rate_limited";
  if (status >= 500) return "unavailable";
  return "request_failed";
}

async function fetchJson(url, options = {}) {
  const started = performance.now();
  const response = await fetch(url, {
    ...options,
    redirect: "manual",
    signal: AbortSignal.timeout(30_000),
  });
  const headersMs = Math.round(performance.now() - started);
  if (response.status >= 300 && response.status < 400) {
    throw new Error("request_failed");
  }
  const declaredLength = Number(response.headers.get("content-length"));
  if (Number.isFinite(declaredLength) && declaredLength > maxBodyBytes) {
    throw new Error("response_too_large");
  }
  const chunks = [];
  let total = 0;
  if (response.body) {
    for await (const chunk of response.body) {
      total += chunk.byteLength;
      if (total > maxBodyBytes) throw new Error("response_too_large");
      chunks.push(chunk);
    }
  }
  if (!response.ok) throw new Error(stableError(response.status));
  try {
    return {
      data: JSON.parse(Buffer.concat(chunks, total).toString("utf8")),
      durationMs: Math.round(performance.now() - started),
      headersMs,
      bytes: total,
    };
  } catch {
    throw new Error("invalid_response");
  }
}

async function check(name, action) {
  try {
    report.checks.push({ name, status: "passed", ...(await action()) });
  } catch (error) {
    const allowed = new Set([
      "auth_required",
      "forbidden",
      "not_found",
      "rate_limited",
      "unavailable",
      "request_failed",
      "response_too_large",
      "invalid_response",
      "timeout",
    ]);
    report.checks.push({
      name,
      status: "failed",
      error: allowed.has(error?.message) ? error.message : "unavailable",
    });
  }
}

let credentials;
let accessToken;
try {
  const registration = await fetchJson(`${baseUrl}/api/v1/clients/register`, {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: JSON.stringify({
      clientName: "Developer Toolbox MCP Market",
      clientType: "cli",
      description: "Direct marketplace pagination verification",
      deviceId: stableDeviceId(),
      metadata: { runtime: `node/${process.versions.node}` },
      platform: arch(),
      source: "developer-toolbox",
      version: "0.1.0",
    }),
  });
  credentials = registration.data;
  if (!credentials?.client_id || !credentials?.client_secret) {
    throw new Error("invalid_response");
  }
  const assertion = clientAssertion(
    credentials.client_id,
    credentials.client_secret,
  );
  const token = await fetchJson(`${baseUrl}/oauth/token`, {
    method: "POST",
    headers: { "content-type": "application/x-www-form-urlencoded" },
    body: new URLSearchParams({
      grant_type: "client_credentials",
      client_assertion_type:
        "urn:ietf:params:oauth:client-assertion-type:jwt-bearer",
      client_assertion: assertion,
    }),
  });
  accessToken = token.data?.access_token;
  if (!accessToken) throw new Error("invalid_response");
  report.authentication = {
    registrationMs: registration.durationMs,
    tokenMs: token.durationMs,
  };

  const search = async (parameters) => {
    const url = new URL("/api/v1/plugins", baseUrl);
    url.search = new URLSearchParams({ locale: "zh-CN", ...parameters });
    return fetchJson(url, {
      headers: { authorization: `Bearer ${accessToken}` },
    });
  };
  const summary = ({ data, durationMs, headersMs, bytes }) => ({
    durationMs,
    headersMs,
    bytes,
    currentPage: data.currentPage,
    totalPages: data.totalPages,
    totalCount: data.totalCount,
    count: data.items?.length,
  });
  let first;
  await check("all-categories-page-1", async () => {
    first = await search({ page: "1", pageSize: "20" });
    if (
      first.data.currentPage !== 1 ||
      !first.data.items?.length ||
      !Array.isArray(first.data.categories)
    ) {
      throw new Error("invalid_response");
    }
    return { ...summary(first), categories: first.data.categories };
  });
  await check("consecutive-page-2", async () => {
    const second = await search({ page: "2", pageSize: "20" });
    if (second.data.currentPage !== 2 || !second.data.items?.length) {
      throw new Error("invalid_response");
    }
    const firstIds = new Set(first?.data.items.map((item) => item.identifier));
    return {
      ...summary(second),
      overlapWithFirstPage: second.data.items.filter((item) =>
        firstIds.has(item.identifier),
      ).length,
    };
  });
  await check("actual-category", async () => {
    const category = first?.data.items.find((item) =>
      first.data.categories.includes(item.category),
    )?.category;
    if (!category) throw new Error("invalid_response");
    const result = await search({ category, page: "1", pageSize: "20" });
    if (
      !result.data.items?.length ||
      result.data.items.some((item) => item.category !== category)
    ) {
      throw new Error("invalid_response");
    }
    return { category, ...summary(result) };
  });
  await check("page-size-one-and-keyword", async () => {
    const result = await search({
      q: "playwright",
      page: "1",
      pageSize: "1",
    });
    if (result.data.pageSize !== 1 || result.data.items?.length !== 1) {
      throw new Error("invalid_response");
    }
    return summary(result);
  });
  if (process.argv.includes("--profile")) {
    for (const pageSize of ["1", "20", "1", "20"]) {
      await check(`developer-page-2-size-${pageSize}`, async () => {
        const result = await search({ category: "developer", page: "2", pageSize });
        if (result.data.currentPage !== 2 || result.data.items?.length !== Number(pageSize)) {
          throw new Error("invalid_response");
        }
        return summary(result);
      });
    }
  }
  await check("service-detail", async () => {
    const identifier = first?.data.items[0]?.identifier;
    if (!identifier) throw new Error("invalid_response");
    const url = new URL(
      `/api/v1/plugins/${encodeURIComponent(identifier)}`,
      baseUrl,
    );
    url.searchParams.set("locale", "zh-CN");
    const result = await fetchJson(url);
    if (result.data.identifier !== identifier) {
      throw new Error("invalid_response");
    }
    return { identifier, durationMs: result.durationMs };
  });
} catch (error) {
  report.checks.push({
    name: "registration-or-token",
    status: "failed",
    error: error?.message === "invalid_response" ? error.message : "unavailable",
  });
} finally {
  credentials = undefined;
  accessToken = undefined;
  console.log(JSON.stringify(report, null, 2));
  if (report.checks.some((entry) => entry.status === "failed")) {
    process.exitCode = 1;
  }
}
