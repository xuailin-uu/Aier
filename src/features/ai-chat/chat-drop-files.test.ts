import { expect, it } from "vitest";
import { decodedFile, imageFile } from "./chat-drop-files";

it("preserves unrecognized binary files and distinguishes UTF-8 text", async () => {
  const file = decodedFile("影片.mp4", "Af8A");
  expect(file.type).toBe("application/x-toolbox-binary");
  expect(file.name).toBe("影片.mp4");
  expect([...new Uint8Array(await file.arrayBuffer())]).toEqual([1, 255, 0]);
  const text = decodedFile("说明", "5Lit5paH");
  expect(text.type).toBe("text/plain");
  expect(await text.text()).toBe("中文");
  expect(decodedFile("main.ts", "YQ==").type).toBe("application/typescript");
});

it("uses the image data type and rejects non-image URLs", async () => {
  const file = await imageFile("data:image/png;base64,iVBORw==", "/foo/图片.jpg");
  expect(file.name).toBe("图片.png");
  expect(file.type).toBe("image/png");
  await expect(imageFile("file:///local", "test")).rejects.toThrow("无法读取图片");
});
