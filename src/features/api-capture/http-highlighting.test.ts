import { describe, expect, it } from "vitest";
import { httpTokenPattern, httpTokenRanges } from "./http-highlighting";
function tokens(text: string) {
  return [...text.matchAll(new RegExp(httpTokenPattern.source, httpTokenPattern.flags))]
    .flatMap(match => httpTokenRanges(match).map(token => ({ text: text.slice(token.from, token.to), className: token.className })));
}
describe("capture raw HTTP highlighting", () => {
  it.each(["HTTP/1.0", "HTTP/1.1", "HTTP/2", "HTTP/3"])("colors method, target and %s without including spaces", protocol => {
    expect(tokens(`PATCH /api/items?q=one ${protocol}`)).toEqual([
      { text: "PATCH", className: "capture-http-method" },
      { text: "/api/items?q=one", className: "capture-http-path" },
      { text: protocol, className: "capture-http-protocol" },
    ]);
  });
  it("colors headers, escaped JSON keys and response protocol names", () => {
    const text = 'HTTP/2 200\ncontent-type: application/json\nx-test-key: value\n\n{"name":"one", "escaped\\"key":2}';
    expect(tokens(text)).toEqual([
      { text: "HTTP/2", className: "capture-http-protocol" },
      { text: "content-type", className: "capture-http-key" },
      { text: "x-test-key", className: "capture-http-key" },
      { text: '"name"', className: "capture-http-key" },
      { text: '"escaped\\"key"', className: "capture-http-key" },
    ]);
  });
  it("keeps unusual valid methods and absolute targets intact", () => {
    expect(tokens("M-SEARCH https://example.test:8443/a%20b HTTP/1.1")[0]?.text).toBe("M-SEARCH");
    expect(tokens("M-SEARCH https://example.test:8443/a%20b HTTP/1.1")[1]?.text).toBe("https://example.test:8443/a%20b");
  });
});
