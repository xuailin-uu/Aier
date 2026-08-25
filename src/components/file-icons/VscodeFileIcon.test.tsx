import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";

import { FileManagerIcon } from "../../features/file-manager/FileManagerIcon";
import { FileTypeIcon } from "../../features/local-terminal/FileTypeIcon";

describe("共享 vscode-icons 文件图标", () => {
  it("终端文件树与文件管理器对同一文件渲染相同图标", () => {
    const terminalIcon = renderToStaticMarkup(
      <FileTypeIcon name="package.json" isDirectory={false} />,
    );
    const fileManagerIcon = renderToStaticMarkup(
      <FileManagerIcon entry={{ name: "package.json", isDirectory: false }} />,
    );

    expect(terminalIcon).toContain('data-vscode-icon="npm"');
    expect(fileManagerIcon).toContain('data-vscode-icon="npm"');
    expect(terminalIcon).toContain("<svg");
    expect(fileManagerIcon).toContain("<svg");
    expect(terminalIcon).toContain("<path");
    expect(fileManagerIcon).toContain("<path");
  });
});
