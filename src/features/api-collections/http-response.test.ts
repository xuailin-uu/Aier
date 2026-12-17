import { describe, expect, it } from "vitest";
import { formatResponseJson, responseBody, responseStatusGroup } from "./http-response";
import { matchingTree } from "./ResponseJsonTree";

const sample = { body: '{"ok":true}', headers: [], encoding: "text" as const, execution: { truncated: false } };

describe("collection HTTP response", () => {
  it.each([100, 204, 302, 404, 503])("uses the HTTP class of %i", status => {
    expect(responseStatusGroup(status)).toBe(Math.floor(status / 100));
  });
  it.each([null, 99, 600])("leaves %s neutral", status => {
    expect(responseStatusGroup(status)).toBeUndefined();
  });
  it("highlights compact JSON in Text and formats JSON without rewriting values or keys", () => {
    const body = String.raw` {"id":9007199254740993,"id":-1.23e+4, "2": ["a, \"{ }\" \\:b", { }, [ ]]} `;
    expect(responseBody({ ...sample, body }).fileName).toBe("response.json");
    expect(formatResponseJson(body)).toBe(String.raw`{
  "id": 9007199254740993,
  "id": -1.23e+4,
  "2": [
    "a, \"{ }\" \\:b",
    {},
    []
  ]
}`);
  });
  it("keeps a JSON scalar visible as a tree leaf", () => {
    expect(responseBody({ ...sample, body: "null" }).tree).toEqual({ root: null });
  });
  it("does not offer parsed views for invalid, truncated or hex responses", () => {
    expect(responseBody({ ...sample, body: '{"x":' }).tree).toBeUndefined();
    expect(responseBody({ ...sample, execution: { truncated: true } }).tree).toBeUndefined();
    expect(responseBody({ ...sample, encoding: "hex" })).toEqual({ fileName: "response.txt" });
  });
  it("reads a declared HTML language including charset", () => {
    expect(responseBody({ ...sample, body: "<p>Test</p>", headers: [{ name: "CONTENT-TYPE", value: "text/html; charset=utf-8" }] }).fileName).toBe("response.html");
  });
  it("finds nested keys and values while preserving array indexes and source", () => {
    const original = [{ name: "Other" }, { name: "Example", ok: false }];
    expect(Object.keys(matchingTree(original, "example") ?? {})).toEqual(["1"]);
    expect(matchingTree(original, "ok")).toMatchObject([, { ok: false }]);
    expect(matchingTree(original, "absent")).toBeUndefined();
    expect(matchingTree(original, "")).toBe(original);
    expect(original[1]?.name).toBe("Example");
  });
});
