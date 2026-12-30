import { renderToStaticMarkup } from "react-dom/server";
import { expect, it } from "vitest";
import type { ReleaseUpdateProgress } from "../../lib/ipc/bindings";
import { ReleaseInstallProgress } from "./ReleaseInstallProgress";

function render(progress: ReleaseUpdateProgress | null) {
  return renderToStaticMarkup(<ReleaseInstallProgress progress={progress} />);
}

it("shows an indeterminate bar without inventing a size before the response arrives", () => {
  const html = render(null);
  expect(html).toContain('data-state="indeterminate"');
  expect(html).not.toContain("aria-valuenow");
  expect(html).not.toContain("%");
});

it("uses written bytes and reaches 100% only on the last byte", () => {
  const total = 2 ** 20;
  const download = (downloaded: number) => render({ phase: "downloading", downloaded, total });
  expect(download(0)).toContain('aria-valuenow="0"');
  expect(download(total / 2)).toContain('aria-valuetext="50%，512.0 KiB / 1.0 MiB"');
  expect(download(total - 1)).toContain("width:99%");
  expect(download(total)).toContain('aria-valuenow="100"');
});

it("keeps verification and installation separate from download completion", () => {
  const verify = render({ phase: "verifying" });
  const prepare = render({ phase: "preparingInstall" });
  expect(verify).toContain("正在校验安装包");
  expect(prepare).toContain("正在准备安装并重启");
  expect(verify + prepare).not.toContain('role="progressbar"');
});
