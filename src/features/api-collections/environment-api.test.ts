import { describe, expect, it } from "vitest";
import { collectionSuggestions } from "./CollectionEnvironmentSelector";
import { GLOBAL_ENVIRONMENT } from "./environment-api";
import type { CollectionEnvironmentCatalog, CollectionKeyValue } from "../../lib/ipc/bindings";
const variable = (key: string, value: string, enabled = true, secret = false): CollectionKeyValue => ({ id: key, key, value, enabled, secret, hasSecret: secret, secretDraft: null });
const catalog: CollectionEnvironmentCatalog = { revision: 3, presets: [{ name: "$date", description: "当前日期", example: "2026-11-02" }], sets: [
  { id: GLOBAL_ENVIRONMENT, name: "全局环境变量", active: true, color: null, variables: [variable("host", "global"), variable("region", "cn")] },
  { id: "local", name: "本地", active: true, color: "blue", variables: [variable("host", "local"), variable("disabled", "hidden", false), variable("token", "", true, true)] },
  { id: "inactive", name: "停用", active: false, color: null, variables: [variable("inactive", "hidden")] },
] };
describe("环境变量作用域与联想", () => {
  it("按环境、预设顺序展示并应用所选集合覆盖全局的规则", () => {
    const values = collectionSuggestions(catalog, "local");
    expect(values.map(item => item.name)).toEqual(["host", "region", "token", "$date"]);
    expect(values[0]?.example).toBe("local"); expect(values[2]?.secret).toBe(true); expect(values[2]?.example).toBe("");
  });
  it("不设环境、停用或已删除的集合只提供预设", () => {
    for (const id of [null, "inactive", "missing"]) expect(collectionSuggestions(catalog, id).map(item => item.name)).toEqual(["$date"]);
  });
  it("全局集合只显示一次变量", () => { expect(collectionSuggestions(catalog, GLOBAL_ENVIRONMENT).map(item => item.name)).toEqual(["host", "region", "$date"]); });
});
