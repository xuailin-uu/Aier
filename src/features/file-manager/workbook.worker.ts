import { workbookPreview } from "./workbook-preview";

self.onmessage = (event: MessageEvent<string>) => {
  try {
    self.postMessage(workbookPreview(event.data));
  } catch {
    self.postMessage(null);
  }
};
