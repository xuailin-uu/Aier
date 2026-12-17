import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";

import { VscodeFileIcon } from "./VscodeFileIcon";
import { FileManagerIcon } from "../../features/file-manager/FileManagerIcon";
import { FileTypeIcon } from "../../features/local-terminal/FileTypeIcon";

describe("共享 vscode-icons 文件图标", () => {
  it.each(["data.csv", "data.xls", "data.XLSX", "data.univer.json", "report.doc", "report.docx", "report.univer-docs.json", "deck.ppt", "deck.pptx", "deck.univer-slides.json"])("uses packaged PNG for %s", name => {
    const icon = renderToStaticMarkup(<VscodeFileIcon name={name} isDirectory={false} />);
    expect(icon).toContain("<img");
    expect(icon).toContain(".png");
    expect(icon).not.toContain("<svg");
    const fileManager = renderToStaticMarkup(<FileManagerIcon entry={{ name, isDirectory: false }} />);
    expect(fileManager).toContain("data-office-icon=");
    expect(fileManager).not.toContain("<svg");
  });
  it("文件管理保留目录映射，终端使用线性文件夹", () => {
    const manager = renderToStaticMarkup(<FileManagerIcon entry={{ name: "src", isDirectory: true }} />);
    const folder = renderToStaticMarkup(<FileTypeIcon name="src" isDirectory />);
    const parent = renderToStaticMarkup(<FileTypeIcon name=".." isDirectory />);
    expect(manager).toContain("data-vscode-icon=");
    expect(folder).not.toContain("data-vscode-icon=");
    expect(folder).toContain('fill="none"');
    expect(folder).toContain("lucide-folder");
    expect(parent).toContain("lucide-folder-open");
  });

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
