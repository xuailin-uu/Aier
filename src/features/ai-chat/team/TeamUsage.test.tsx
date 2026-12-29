import { describe, expect, it } from "vitest";
import { priceFieldsOf, priceFromDraft } from "./TeamUsage";

const fields = { currency: "  测试单位  ", unit: "1000", input: "1", output: "2", cacheRead: "", cacheCreation: "" };

describe("群组模型计价", () => {
  it("无单价时保持未知，缓存价格可单独不设", () => {
    expect(priceFromDraft({ currency: "", unit: "", input: "", output: "", cacheRead: "", cacheCreation: "" })).toBeNull();
    expect(priceFromDraft(fields)).toEqual({
      currency: "测试单位", unit: 1000, input: 1, output: 2, cacheRead: null, cacheCreation: null,
    });
  });

  it("显式 0 和缺省有别，保留小额单价和宿主单位上界", () => {
    expect(priceFromDraft({
      ...fields, unit: "4294967295", input: "0", output: "0.0000001", cacheRead: "0", cacheCreation: "0.01",
    })).toEqual({
      currency: "测试单位", unit: 4294967295, input: 0, output: 1e-7, cacheRead: 0, cacheCreation: 0.01,
    });
  });

  it("价格回显区分生成契约的空单价和显式零，缺必填值不能提交", () => {
    const zero = { currency: "测试单位", unit: 1000, input: 0, output: 0, cacheRead: 0, cacheCreation: 0 };
    expect(priceFromDraft(priceFieldsOf(zero))).toEqual(zero);
    const missing = priceFieldsOf({ ...zero, input: null, output: null });
    expect(missing).toMatchObject({ input: "", output: "", cacheRead: "0", cacheCreation: "0" });
    expect(priceFromDraft(missing)).toBeNull();
  });

  it.each([
    ["currency", "   "], ["currency", "U\nSD"], ["unit", ""], ["unit", "0"], ["unit", "-1"],
    ["unit", "1.5"], ["unit", "4294967296"], ["input", ""], ["output", ""], ["input", "-0.01"],
    ["output", "NaN"], ["cacheRead", "-1"], ["cacheCreation", "Infinity"],
  ])("%s 填入 %j 时不能生成保存内容", (name, value) => {
    expect(priceFromDraft({ ...fields, [name]: value })).toBeNull();
  });
});
