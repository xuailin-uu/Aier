/// <reference types="node" />

import { readFileSync } from "node:fs";

import { describe, expect, it } from "vitest";

const environmentVariables = readFileSync(new URL("./environment-variables/EnvironmentVariablesPage.tsx", import.meta.url), "utf8");
const environmentVariableDialogs = readFileSync(new URL("./environment-variables/EnvironmentVariableDialogs.tsx", import.meta.url), "utf8");
const confirmDialog = readFileSync(new URL("../components/ui/ConfirmDialog.tsx", import.meta.url), "utf8");
const fileManagerDialogs = readFileSync(new URL("./file-manager/FileManagerDialogs.tsx", import.meta.url), "utf8");
const textEntryDialog = readFileSync(new URL("../components/ui/TextEntryDialog.tsx", import.meta.url), "utf8");
const networkPage = readFileSync(new URL("./network/NetworkPage.tsx", import.meta.url), "utf8");
const portProcessesPage = readFileSync(new URL("./port-processes/PortProcessesPage.tsx", import.meta.url), "utf8");
const promptLibrary = readFileSync(new URL("./prompts/PromptLibraryPage.tsx", import.meta.url), "utf8");
const promptMetadataTable = readFileSync(new URL("./prompts/PromptMetadataTable.tsx", import.meta.url), "utf8");
const promptPreviewDialog = readFileSync(new URL("./prompts/PromptPreviewDialog.tsx", import.meta.url), "utf8");
const quickDraftPage = readFileSync(new URL("./quick-drafts/QuickDraftPage.tsx", import.meta.url), "utf8");
const aiEntityIcon = readFileSync(new URL("./ai-settings/AiEntityIcon.tsx", import.meta.url), "utf8");
const appStyles = readFileSync(new URL("../styles/app.css", import.meta.url), "utf8");

describe("前台功能区弹窗操作按钮", () => {
  it("为功能内容页面的弹窗限定统一按钮样式作用域", () => {
    expect(appStyles).toContain(".dialog-content .dialog-actions .button,");
    expect(appStyles).toContain(".dialog-content .dialog-actions .settings-action.el-button");
    expect(appStyles).not.toContain(":is(.terminal-dialog, .ai-chat-dialog, .workspace-dialog)");
    expect(environmentVariables).toContain('contentClassName="workspace-dialog"');
    expect(environmentVariableDialogs).toContain('environment-scroll-surface workspace-dialog');
    expect(fileManagerDialogs.match(/workspace-dialog/g)).toHaveLength(1);
    expect(textEntryDialog).toContain('workspace-dialog text-entry-dialog');
    expect(networkPage.match(/workspace-dialog/g)).toHaveLength(5);
    expect(portProcessesPage.match(/workspace-dialog/g)).toHaveLength(1);
    expect(promptLibrary.match(/workspace-dialog/g)).toHaveLength(1);
    expect(promptMetadataTable).not.toMatch(/Dialog|workspace-dialog/);
    expect(promptPreviewDialog.match(/workspace-dialog/g)).toHaveLength(1);
    expect(quickDraftPage).toContain('contentClassName="workspace-dialog"');
    expect(aiEntityIcon).toContain('className="lobe-icon-dialog__footer dialog-actions"');
  });

  it("使用确认、取消和破坏性语义且不影响菜单", () => {
    expect(environmentVariables).toContain('<ConfirmDialog open={deleting !== null}');
    expect(environmentVariables).toContain('confirmLabel="确认删除"');
    expect(confirmDialog).toContain('confirmVariant = "destructive"');
    expect(confirmDialog).toContain('className={`button button--${confirmVariant}`}');
    expect(networkPage).toContain('<Dialog.Close className="button button--secondary">关闭</Dialog.Close>');
    expect(networkPage).toContain("commands.copySavedWifiPassword({ profileId })");
    expect(networkPage).not.toContain("acknowledged");
    expect(networkPage).not.toContain('className="button button--warning"');
    expect(appStyles).not.toMatch(/workspace-dialog[^\n]*menu/i);
  });
});
