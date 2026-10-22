import { describe, expect, it } from "vitest";
import { resolveMongoOptions } from "./mongo-options";

describe("MongoDB authentication compatibility", () => {
  it("defaults connections without a saved password to None", () => {
    expect(resolveMongoOptions(null, false)).toEqual({ deployment: "standalone", authentication: "none" });
    expect(resolveMongoOptions(undefined, false).authentication).toBe("none");
  });
  it("keeps password authentication for legacy connections with a saved password", () => {
    expect(resolveMongoOptions(null, true).authentication).toBe("password");
  });
  it("honors explicit choices even when credential presence differs", () => {
    expect(resolveMongoOptions({ deployment: "replicaSet", authentication: "none" }, true)).toEqual({ deployment: "replicaSet", authentication: "none" });
    expect(resolveMongoOptions({ deployment: "shardCluster", authentication: "password" }, false)).toEqual({ deployment: "shardCluster", authentication: "password" });
  });
});
