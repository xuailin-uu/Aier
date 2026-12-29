import { describe, expect, it } from "vitest";
import type { KnowledgeDocument } from "../../lib/ipc/bindings";
import { documentFolderEntries, documentProcessingProgress, documentUploadAccept, uploadDocumentExtensions, emptyDocumentFilters, filterDocuments, folderContents, prepareDocuments, prepareRevision } from "./document-model";
const document = (path: string, extra: Partial<KnowledgeDocument> = {}): KnowledgeDocument => ({ id: path, knowledgeBaseId: "base", name: path.split("/").at(-1)!, relativePath: path, fileType: "md", tags: ["规范"], size: 10, status: "waiting", stage: "uploaded", engine: "markitdown", errorCode: null, errorMessage: null, chunkCount: 0, updatedAt: "2026-10-19T12:00:00+08:00", ...extra });
describe("knowledge document navigation and filters", () => {
  it("binds an update to the selected revision and keeps the old folder", () => {
    const doc = document("规范/指南.md", { status: "completed" });
    const file = new File(["abc"], "修订.MD");
    expect(prepareRevision(file, doc)).toMatchObject({ id: doc.id, path: doc.relativePath, previous: doc });
    expect(prepareDocuments([file])[0]?.previous).toBeUndefined();
    expect(() => prepareRevision(new File(["x"], "修订.pdf"), doc)).toThrow();
    expect(() => prepareRevision(file, document("草稿.md"))).toThrow();
  });
  it("keeps an uploaded folder as a navigable root and avoids prefix collisions", () => {
    const files = [document("文档/a.md"), document("文档/子目录/b.md"), document("文档2/c.md"), document("readme.md")];
    expect(folderContents(files, "").folders).toEqual(["文档", "文档2"]);
    expect(folderContents(files, "文档").files.map((file) => file.name)).toEqual(["a.md"]);
    expect(folderContents(files, "文档").folders).toEqual(["文档/子目录"]);
  });
  it("combines text, tag, type, status and inclusive local date filters", () => {
    const files = [document("设计.md", { status: "failed" }), document("其他.md"), document("设计旧版.md", { status: "failed", updatedAt: "2026-10-18T12:00:00+08:00" })];
    const result = filterDocuments(files, { search: "设计", tag: "规范", type: "md", status: "failed", start: "2026-10-19", end: "2026-10-19" });
    expect(result.map((file) => file.name)).toEqual(["设计.md"]);
    expect(filterDocuments(files, emptyDocumentFilters)).toHaveLength(3);
  });
  it("rejects empty and unsupported uploads before confirmation", () => {
    expect(() => prepareDocuments([new File([], "empty.txt")])).toThrow("非空");
    expect(() => prepareDocuments([new File(["test"], "run.exe")])).toThrow("不支持");
  });
});

describe("document processing progress and upload extensions", () => {
 it("uses terminal states for progress and reports failed and cancelled jobs separately", () => {
  const docs = [document("a.md",{status:"completed"}),document("b.md",{status:"failed"}),document("c.md",{status:"cancelled"}),document("d.md",{status:"processing"}),document("e.md")];
  expect(documentProcessingProgress(docs)).toEqual({total:5,completed:1,failed:1,cancelled:1,processing:1,waiting:1,ended:3,percent:60});
  expect(documentProcessingProgress([]).percent).toBe(0);
  expect(documentProcessingProgress([document("done.md",{status:"failed"})])).toMatchObject({ended:1,failed:1,completed:0,percent:100});
 });
 it("filters image suffixes separately despite the shared image parser type", () => {
  const docs=[document("scan.PNG",{fileType:"image"}),document("photo.jpg",{fileType:"image"}),document("scan.pdf",{fileType:"pdf"})];
  expect(filterDocuments(docs,{...emptyDocumentFilters,type:"png"}).map(doc=>doc.name)).toEqual(["scan.PNG"]);
  expect(filterDocuments(docs,{...emptyDocumentFilters,type:"jpg"}).map(doc=>doc.name)).toEqual(["photo.jpg"]);
 });
 it("keeps picker filters and allowed uploads aligned even before any document exists", () => {
  expect(documentUploadAccept.split(",")).toEqual(uploadDocumentExtensions.map(ext=>`.${ext}`));
  for (const extension of uploadDocumentExtensions) expect(prepareDocuments([new File(["content"],`test.${extension}`)])).toHaveLength(1);
 });
});

describe("cascading folder destinations", () => {
 it("expands only the requested directory and keeps adjacent prefixes separate", () => {
  const docs=[document("资料/产品/a.md"),document("资料/b.md"),document("资料2/c.md"),document("root.md")];
  expect(documentFolderEntries(docs,"")).toEqual([{name:"资料",path:"资料",hasChildren:true},{name:"资料2",path:"资料2",hasChildren:false}]);
  expect(documentFolderEntries(docs,"资料")).toEqual([{name:"产品",path:"资料/产品",hasChildren:false}]);
  expect(documentFolderEntries(docs,"资料/产品")).toEqual([]);
 });
});
