import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it, vi } from "vitest";
import { act, StrictMode } from "react";
import { createCommitHost } from "../../../test/react-commit-host";
import { Star } from "lucide-react";

import { SettingsEntry, SettingsGroup, SettingsNumberRow, useSettingsNumberDraft } from "./Settings";

describe("设置列表与偏好", () => {
  it("单一配置只显示配置入口，多操作才显示更多按钮", () => {
    const props = { name: "研发库", detail: "未配置", icon: <Star />, onEdit: () => undefined };
    const single = renderToStaticMarkup(<SettingsEntry {...props} />);
    expect(single).toContain('aria-label="配置 研发库"');
    expect(single).not.toContain("更多操作");
    const multiple = renderToStaticMarkup(
      <SettingsEntry {...props} isDefault actions={[{ label: "设为默认", icon: Star, run: props.onEdit }]} />,
    );
    expect(multiple).toContain('aria-label="研发库 更多操作"');
    expect(multiple).toContain("默认");
    expect(multiple).toContain('data-slot="context-menu-trigger"');
  });

  it("数值偏好带有边界和可访问名称，禁用时不暴露额外保存按钮", () => {
    const markup = renderToStaticMarkup(
      <SettingsGroup title="搜索偏好">
        <SettingsNumberRow title="保留结果数" description="最多 20 条" min={1} max={20}
          value={8} disabled onCommit={() => undefined} />
      </SettingsGroup>,
    );
    expect(markup).toContain('aria-label="保留结果数"');
    expect(markup).toContain('min="1"');
    expect(markup).toContain('max="20"');
    expect(markup).toContain('value="8"');
    expect(markup).toContain("disabled");
    expect(markup).not.toContain("<button");
  });
});

it("失焦提交失败时保留数字草稿，允许重试或撤销，旧提交不覆盖新输入", async () => {
  const { root } = createCommitHost();
  const save = vi.fn<(value: string) => Promise<boolean>>();
  const dirty = vi.fn();
  let editor!: ReturnType<typeof useSettingsNumberDraft>;
  function Editor() {
    editor = useSettingsNumberDraft(8, save, dirty);
    return null;
  }
  try {
    await act(() => root.render(<StrictMode><Editor /></StrictMode>));
    await act(() => editor.change("0"));
    expect(dirty).toHaveBeenLastCalledWith(true);
    save.mockResolvedValueOnce(false);
    await act(async () => editor.commit());
    expect(save).toHaveBeenCalledWith("0");
    expect(editor.value).toBe("0");
    expect(dirty).toHaveBeenLastCalledWith(true);
    let resolve!: (value: boolean) => void;
    save.mockImplementationOnce(() => new Promise<boolean>(done => { resolve = done; }));
    const pending = editor.commit();
    await act(() => editor.change("10"));
    await act(async () => { resolve(true); await pending; });
    expect(editor.value).toBe("10");
    expect(dirty).toHaveBeenLastCalledWith(true);
    save.mockResolvedValueOnce(true);
    await act(async () => editor.commit());
    expect(dirty).toHaveBeenLastCalledWith(false);
    await act(() => editor.change(""));
    await act(() => editor.change(null));
    expect(editor.value).toBe(8);
    expect(dirty).toHaveBeenLastCalledWith(false);
    expect(save).toHaveBeenCalledTimes(3);
  } finally {
    await act(() => root.unmount());
    vi.unstubAllGlobals();
  }
});
