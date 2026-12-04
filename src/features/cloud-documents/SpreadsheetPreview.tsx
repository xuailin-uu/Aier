import { CloudCsvEditor } from "./CloudCsvEditor";

const ignore = () => undefined;

export function SpreadsheetPreview({ name, content }: { name: string; content: string }) {
  return <CloudCsvEditor name={name} content={content} binary readOnly interactiveReadOnly
    disabled={false} onDirty={ignore} onSave={async () => undefined} onError={ignore} onStatus={ignore} />;
}
