import type { MongoConnectionOptions } from "../../lib/ipc/bindings";

export function resolveMongoOptions(options: MongoConnectionOptions | null | undefined, hasPassword: boolean): MongoConnectionOptions {
  // Older connections can retain another engine's default username without a password.
  return options ?? { deployment: "standalone", authentication: hasPassword ? "password" : "none" };
}
