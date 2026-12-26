import { Dialog } from "radix-ui";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";

import { CopyButton } from "./CopyButton";
import { DialogCloseButton } from "./DialogCloseButton";
import { PageControls } from "./PageControls";
import * as Tabs from "./ResponsiveTabs";
import { SearchField } from "./SearchField";
import { Table } from "./Table";

describe("共享控件", () => {
  it("图标复制保留读屏反馈，文字复制仍显示标签", () => {
    const icon = renderToStaticMarkup(<CopyButton iconOnly text="内容" idleLabel="复制主机" />);
    expect(icon).toContain('class="sr-only" aria-live="polite">复制主机');
    expect(icon).not.toContain("内容");
    const full = renderToStaticMarkup(<CopyButton text="内容" />);
    expect(full).toContain('class="copy-button__label" aria-live="polite">复制');
  });

  it("有内容时显示清空操作，禁用态跟随输入框", () => {
    const search = (value: string) => renderToStaticMarkup(
      <SearchField disabled value={value} aria-label="搜索文档" onValueChange={() => {}} />,
    );
    expect(search("")).not.toContain("<button");
    expect(search("资料")).toMatch(/<button[^>]*aria-label="清空搜索"[^>]*disabled/);
  });

  it("关闭按钮保留对话框的禁用态和可访问名称", () => {
    const html = renderToStaticMarkup(<Dialog.Root><DialogCloseButton aria-label="关闭编辑" disabled /></Dialog.Root>);
    expect(html).toContain('aria-label="关闭编辑"');
    expect(html).toContain("disabled");
    expect(html).toContain('aria-hidden="true"');
  });

  it("翻页分别控制前后边界并保留页码", () => {
    const html = renderToStaticMarkup(
      <PageControls previous={{ disabled: true, onClick() {} }} next={{ disabled: false, onClick() {} }}>1 / 3</PageControls>,
    );
    expect(html).toMatch(/aria-label="上一页"[^>]*disabled/);
    expect(html).not.toMatch(/aria-label="下一页"[^>]*disabled/);
    expect(html).toContain("1 / 3");
  });

  it("水平页签默认内嵌，蓝色下划线独立保留选中和禁用语义", () => {
    const tabs = (variant?: "underline") => renderToStaticMarkup(
      <Tabs.Root defaultValue="request">
        <Tabs.List {...(variant && { variant })} aria-label="接口配置">
          <Tabs.Trigger value="request">请求</Tabs.Trigger>
          <Tabs.Trigger value="response" disabled>响应</Tabs.Trigger>
        </Tabs.List>
      </Tabs.Root>,
    );
    expect(tabs()).toContain("ui-segments");
    const underline = tabs("underline");
    expect(underline).toContain("ui-tabs-underline");
    expect(underline).not.toContain("ui-segments");
    expect(underline).toMatch(/<button[^>]*aria-selected="true"[^>]*>请求/);
    expect(underline).toMatch(/<button[^>]*disabled[^>]*>响应/);
  });

  it("列表默认吸顶，普通表格和显式关闭吸顶的列表不吸顶", () => {
    expect(renderToStaticMarkup(<Table variant="list" />)).toContain("ui-table-sticky");
    expect(renderToStaticMarkup(<Table />)).not.toContain("ui-table-sticky");
    expect(renderToStaticMarkup(<Table variant="list" stickyHeader={false} />)).not.toContain("ui-table-sticky");
  });
});
