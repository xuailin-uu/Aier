/// <reference types="node" />

import { readFileSync } from "node:fs";

import { describe, expect, it } from "vitest";

const confirmDialog = readFileSync(new URL("../../components/ui/ConfirmDialog.tsx", import.meta.url), "utf8");
const terminalDialogs = readFileSync(new URL("./TerminalDialogs.tsx", import.meta.url), "utf8");
const assetEditor = readFileSync(new URL("./AssetEditor.tsx", import.meta.url), "utf8");
const fileTree = readFileSync(new URL("./FileTree.tsx", import.meta.url), "utf8");
const terminalAssets = readFileSync(new URL("./TerminalAssets.tsx", import.meta.url), "utf8");
const textEditorDialog = readFileSync(new URL("./TextEditorDialog.tsx", import.meta.url), "utf8");
const privateKeyPicker = readFileSync(new URL("./PrivateKeyPicker.tsx", import.meta.url), "utf8");
const privateKeyPickerStyles = readFileSync(new URL("./private-key-picker.css", import.meta.url), "utf8");
const aiChatSidebar = readFileSync(new URL("../ai-chat/AiChatSidebar.tsx", import.meta.url), "utf8");
const appStyles = readFileSync(new URL("../../styles/app.css", import.meta.url), "utf8");
const tokens = readFileSync(new URL("../../styles/tokens.css", import.meta.url), "utf8");

describe("通用弹窗操作按钮", () => {
  it("使用统一的弹窗操作按钮尺寸", () => {
    expect(appStyles).toMatch(/\.dialog-content \.dialog-actions \.button,\s*\.dialog-content \.dialog-actions \.settings-action\.el-button \{[^}]*min-width: 80px;[^}]*height: 32px;[^}]*padding: 4px 11px;[^}]*border-radius: 6px;[^}]*font-size: 14px;[^}]*line-height: 22px;/s);
  });

  it("在所有弹窗操作区应用确认、取消和删除配色", () => {
    expect(appStyles).toMatch(/\.dialog-content \.dialog-actions \.button--primary,[^{]*\{[^}]*color: var\(--dialog-action-foreground\);[^}]*background: var\(--primary\);/s);
    expect(appStyles).toMatch(/\.dialog-content \.dialog-actions \.button--secondary,[^{]*\{[^}]*border-color: var\(--dialog-cancel-border\);[^}]*color: var\(--dialog-cancel-foreground\);[^}]*background: var\(--dialog-cancel-background\);/s);
    expect(appStyles).toMatch(/\.dialog-content \.dialog-actions \.button--destructive,[^{]*\{[^}]*color: var\(--dialog-action-foreground\);[^}]*background: var\(--dialog-delete-background\);/s);
    expect(tokens).toContain("--dialog-action-foreground: #ffffff;");
    expect(tokens).toMatch(/:root,[\s\S]*?--dialog-cancel-border: #d0d7de;/);
    expect(tokens).toMatch(/\[data-theme="dark"\][\s\S]*?--dialog-cancel-border: #505050;/);
    expect(tokens.match(/--dialog-cancel-background: transparent;/g)).toHaveLength(2);
    expect(tokens).toMatch(/:root,[\s\S]*?--dialog-cancel-foreground: #000000;/);
    expect(tokens).toMatch(/\[data-theme="dark"\][\s\S]*?--dialog-cancel-foreground: #ffffff;/);
    expect(tokens).toContain("--dialog-delete-background: #e7594a;");
  });

  it("普通确认使用蓝色按钮，破坏性确认使用删除按钮", () => {
    expect(terminalDialogs).not.toContain("button button--warning");
    expect(terminalDialogs.match(/button button--primary/g)).toHaveLength(2);
    expect(assetEditor).toContain('className="button button--primary" type="submit"');
    expect(confirmDialog).toContain('confirmVariant = "destructive"');
  });

  it("终端弹窗显式限定样式范围且不修改右键菜单", () => {
    expect(terminalDialogs.match(/terminal-dialog/g)).toHaveLength(2);
    expect(terminalDialogs).not.toContain("NewSessionDialog");
    expect(assetEditor).toContain("terminal-asset-editor terminal-dialog");
    expect(fileTree.match(/contentClassName="terminal-dialog"/g)).toHaveLength(2);
    expect(terminalAssets).toContain('contentClassName="terminal-dialog"');
    expect(textEditorDialog.match(/terminal-dialog/g)).toHaveLength(2);
    expect(appStyles).not.toMatch(/terminal-dialog[^\n]*menu/i);
  });

  it("AI 对话页所有带操作区的弹窗使用统一样式且不修改菜单", () => {
    expect(aiChatSidebar.match(/dialog-content dialog-content--small ai-chat-dialog/g)).toHaveLength(3);
    expect(aiChatSidebar.match(/className="button button--primary"/g)).toHaveLength(2);
    expect(aiChatSidebar).toContain('className="button button--destructive"');
    expect(appStyles).not.toMatch(/ai-chat-dialog[^\n]*menu/i);
  });

  it("私钥选择弹窗复用通用右键菜单并在列表内滚动", () => {
    expect(privateKeyPicker).toContain("{keys.map((key) => <ContextMenu");
    expect(privateKeyPicker).toContain('<ContextMenuContent className="terminal-scroll-surface">');
    expect(privateKeyPicker).not.toMatch(/terminal-key-menu|currentPage|pageCount|setPage/);
    expect(privateKeyPickerStyles).not.toMatch(/terminal-key-menu|terminal-key-picker__pagination/);
    expect(privateKeyPickerStyles).toMatch(/\.terminal-key-picker__table \{[^}]*max-height: 22rem;[^}]*overflow: auto;/s);
  });

  it("私钥指纹与弹窗操作按钮保持水平对齐", () => {
    expect(privateKeyPicker).toContain('className="terminal-key-picker__footer"');
    expect(privateKeyPickerStyles).toMatch(/\.terminal-key-picker__footer \{[^}]*display: flex;[^}]*align-items: center;/s);
    expect(privateKeyPickerStyles).toMatch(/\.terminal-key-picker__footer > \.dialog-actions \{[^}]*margin: 0 0 0 auto;/s);
    expect(privateKeyPickerStyles).toMatch(/\.terminal-key-picker__fingerprint \{[^}]*flex: 1;[^}]*margin: 0;/s);
  });

  it("文件树右键菜单只保留自动处理冲突的粘贴操作", () => {
    expect(fileTree).toContain('conflictStrategy: "keepBoth" as const');
    expect(fileTree).toContain('className="file-tree-context-menu__shortcuts"');
    expect(fileTree).toContain("<ContextMenuSub>");
    expect(fileTree).not.toMatch(/粘贴（冲突时保留两份）|粘贴（跳过冲突）|粘贴并替换冲突项|replaceTarget/);
    expect(appStyles).toMatch(/\.file-tree-context-menu__shortcuts \{[^}]*grid-template-columns: repeat\(4, minmax\(0, 1fr\)\);/s);
  });

  it("SSH 文件树菜单提供原生选择器驱动的传输与归档操作", () => {
    for (const label of ["下载到", "上传文件", "上传文件夹", "SCP下载", "SCP文件上传", "压缩", "解压"]) {
      expect(fileTree).toContain(label);
    }
    expect(fileTree).toContain("commands.downloadRemoteEntry");
    expect(fileTree).toContain("commands.uploadRemoteFiles");
    expect(fileTree).toContain("commands.uploadRemoteDirectory");
    expect(fileTree).toContain("commands.scpDownloadRemoteEntry");
    expect(fileTree).toContain("commands.scpUploadRemoteFile");
    expect(fileTree).toContain("commands.compressRemoteEntry");
    expect(fileTree).toContain("commands.extractRemoteArchive");
  });

  it("SSH 文件树继承本地右键菜单并使用对应的远程文件操作", () => {
    for (const label of ["打开", "编辑", "刷新", "重命名", "删除", "复制路径", "新建文件夹", "新建文件"]) {
      expect(fileTree).toContain(label);
    }
    expect(fileTree).toContain('className="file-tree-context-menu__shortcuts"');
    expect(fileTree).toContain("commands.copyRemoteEntry");
    expect(fileTree).toContain("commands.moveRemoteEntry");
    expect(fileTree).toContain("commands.createRemoteEntry");
    expect(fileTree).toContain("commands.renameRemoteEntry");
    expect(fileTree).toContain("commands.deleteRemoteEntry");
    expect(fileTree).toContain("remote ? sessionId : undefined");
    expect(textEditorDialog).toContain("commands.readRemoteTextFile");
    expect(textEditorDialog).toContain("commands.saveRemoteTextFile");
  });

  it("SSH 当前目录操作仅保留在快捷列且删除项位于菜单底部", () => {
    const contextMenuStart = fileTree.indexOf("const contextContent");
    const contextMenu = fileTree.slice(contextMenuStart, fileTree.indexOf("const parentCell", contextMenuStart));

    expect(contextMenu).toContain('title={remote ? "设为当前目录" : "在资源管理器中定位"}');
    expect(contextMenu).toContain("commands.changeTerminalDirectory");
    expect(contextMenu).not.toContain(">\n            设为当前目录\n");
    expect(contextMenu.lastIndexOf("destructive")).toBeGreaterThan(contextMenu.lastIndexOf("</ContextMenuSub>"));
  });

  it("文件树更多菜单支持隐藏文件开关和远程显示列多选", () => {
    const topMoreMenuStart = fileTree.indexOf('title="更多操作"');
    const topMoreMenu = fileTree.slice(
      topMoreMenuStart,
      fileTree.indexOf('<div className="file-tree__summary"', topMoreMenuStart),
    );
    expect(fileTree).toContain("显示隐藏文件");
    expect(fileTree).toContain("远程显示列");
    expect(fileTree.match(/DropdownMenuCheckboxItem/g)?.length).toBeGreaterThanOrEqual(3);
    expect(topMoreMenu).toContain('className="file-tree__visibility-option"');
    expect(topMoreMenu).not.toMatch(/新建文件|新建目录|粘贴到当前目录/);
    for (const label of ["名称", "修改时间", "大小", "权限", "用户组"]) {
      expect(fileTree).toContain(`label: \"${label}\"`);
    }
    expect(fileTree).toContain("remoteVisibleColumns.size === 1");
  });
});
