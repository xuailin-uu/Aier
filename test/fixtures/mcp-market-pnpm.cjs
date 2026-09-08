// A deterministic pnpm/CLI stand-in. This never performs network requests.
const fs = require("node:fs");
const fsp = require("node:fs/promises");
const path = require("node:path");
const os = require("node:os");
(async () => {
  const args = process.argv.slice(2);
  if (args[0] !== "dlx" || args[1] !== "@lobehub/market-cli@0.0.41")
    throw new Error("Unexpected CLI invocation");
  const action = args[2];
  if (action === "register") {
    // Refuse to touch a real credential file if the interception failed to load.
    if (!fsp.writeFile.toString().includes("MARKET_PRIVATE_CREDENTIALS"))
      throw new Error("Missing credential isolation");
    const file = path.join(os.homedir(), ".lobehub-market", "credentials.json");
    if (fs.existsSync(file))
      throw new Error("Real credentials must not be visible");
    await fsp.writeFile(
      file,
      JSON.stringify({
        clientId: "fixture-id",
        clientSecret: "fixture-secret",
      }),
    );
    console.log(JSON.stringify({ message: "registered" }));
  } else if (action === "auth") {
    console.log(
      JSON.stringify({ accessToken: "fixture-access-token", expiresIn: 3600 }),
    );
  } else if (args.includes("unauthorized")) {
    console.log("MARKET_HTTP_STATUS:401");
    console.error("fixture-secret should never reach host diagnostics");
    process.exitCode = 1;
  } else if (args.includes("rate-limited")) {
    console.log("MARKET_HTTP_STATUS:429");
    process.exitCode = 1;
  } else if (args.includes("invalid-json")) {
    console.log("Not JSON");
  } else if (args.includes("oversized")) {
    process.stdout.write("x".repeat(16 * 1024 * 1024 + 4096));
  } else {
    console.log(
      JSON.stringify({
        args,
        clientPresent: Boolean(
          process.env.MARKET_CLIENT_ID && process.env.MARKET_CLIENT_SECRET,
        ),
      }),
    );
  }
})().catch(() => {
  process.exitCode = 1;
});
