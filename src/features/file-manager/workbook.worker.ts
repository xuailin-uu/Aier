import { workbookPreview, type WorkbookPreviewSource } from "./workbook-preview";

self.onmessage = (event: MessageEvent<WorkbookPreviewSource>) => {
  try {
    self.postMessage(workbookPreview(event.data.content, event.data.format));
  } catch {
    self.postMessage(null);
  }
};
