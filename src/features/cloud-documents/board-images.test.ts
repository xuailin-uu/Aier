import { describe, expect, it } from "vitest";
import { boardImageType, normalizeBoardImages } from "./board-images";

describe("board image MIME metadata", () => {
  const png = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+aV1cAAAAASUVORK5CYII=";
  it("identifies allowed raster bytes independently of the filename and OS MIME", () => {
    expect(boardImageType(Uint8Array.from(atob(png), value => value.charCodeAt(0)))).toBe("image/png");
    expect(boardImageType(new Uint8Array([255, 216, 255, 224]))).toBe("image/jpeg");
    expect(boardImageType(new TextEncoder().encode("RIFF1234WEBP"))).toBe("image/webp");
    expect(() => boardImageType(new TextEncoder().encode("<svg/>"))).toThrow("实际内容");
    expect(() => boardImageType(new Uint8Array())).toThrow();
  });
  it("repairs already inserted standalone and mind-map images without changing their bytes", () => {
    const incorrect = `data:image/jpeg;base64,${png}`;
    const value = { elements: [{ type: "image", url: incorrect }, { type: "mind", data: { image: { url: incorrect } } }] };
    const result = normalizeBoardImages(value);
    expect(result.elements[0]?.url).toBe(`data:image/png;base64,${png}`);
    expect(result.elements[1]?.data?.image.url).toBe(`data:image/png;base64,${png}`);
    expect(normalizeBoardImages(result)).toEqual(result);
  });
  it("refuses unsupported or corrupt bytes instead of relabeling them as PNG", () => {
    for (const url of ["data:image/png;base64,PHN2Zz4=", "data:image/svg+xml;base64,PHN2Zz4=", "data:image/png;base64,!!!!"]) {
      expect(() => normalizeBoardImages({ url })).toThrow();
    }
  });
});
