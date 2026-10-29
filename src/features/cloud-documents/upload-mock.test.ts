import { describe, expect, it } from "vitest";
import type { CloudUploadProgress, CloudUploadReport } from "../../lib/ipc/bindings";
import { createLibraryMock } from "./library-mock";

describe("cloud upload IPC fixture", () => {
  it("cancels without creating records or progress", () => {
    const library = createLibraryMock();
    const events: CloudUploadProgress[] = [];
    expect(library.invoke("upload_cloud_documents", { request: { parentId: null, directory: true }, onProgress: { onmessage: (event: CloudUploadProgress) => events.push(event) } })).toBeNull();
    expect(library.documents.size).toBe(0);
    expect(events).toEqual([]);
  });
  it("preserves nesting and raw file size and returns complete final results", () => {
    const library = createLibraryMock();
    library.selectUpload([
      { name: "文件夹", kind: "folder", content: "", parentIndex: null },
      { name: "空目录", kind: "folder", content: "", parentIndex: 0 },
      { name: "file.exe", kind: "binary", content: "AP8q", parentIndex: 0 },
    ]);
    const events: CloudUploadProgress[] = [];
    const result = library.invoke("upload_cloud_documents", { request: { parentId: null, directory: true }, onProgress: { onmessage: (event: CloudUploadProgress) => events.push(event) } }) as CloudUploadReport;
    expect(result.progress).toMatchObject({ total: 3, completed: 3, uploaded: 3, uploadedBytes: 3, failed: 0 });
    expect(events.map(event => event.completed)).toEqual([0, 1, 2, 3]);
    expect(result.items).toHaveLength(3);
    expect(result.items[2]?.document?.parentId).toBe(result.items[0]?.document?.id);
    expect(result.items[2]?.document?.contentBytes).toBe(3);
    expect(result.items[1]?.document?.kind).toBe("folder");
  });
});
