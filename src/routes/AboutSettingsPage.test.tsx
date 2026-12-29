import { renderToStaticMarkup } from "react-dom/server";
import { expect, it, vi } from "vitest";
import { ReleaseUpdateContext, ReleaseUpdateControl } from "../features/release-updates";
import AboutSettingsPage from "./AboutSettingsPage";

it("keeps manual checks in About and only shows the navigation icon for an update", () => {
  const show = vi.fn();
  const icon = (available: boolean) => renderToStaticMarkup(
    <ReleaseUpdateControl available={available} label="检查更新" className="icon-button" show={show} />,
  );
  expect(icon(false)).toBe("");
  expect(icon(true)).toContain("release-update-trigger");

  const about = (enabled: boolean) => renderToStaticMarkup(
    <ReleaseUpdateContext.Provider value={{
      desktop: true, statusError: null, show,
      status: { currentVersion: "0.1.2-beta.1", enabled, available: null },
    }}>
      <AboutSettingsPage />
    </ReleaseUpdateContext.Provider>,
  );
  const installed = about(true);
  expect(installed).toContain("0.1.2-beta.1");
  expect(installed).toContain("检查更新");
  expect(installed).toContain("更新日志");
  expect(installed).toContain("每 12 小时检查一次");
  expect(installed).not.toContain("配置读取权限");
  expect(installed).not.toContain("disabled");
  expect(about(false)).toContain("disabled");
  expect(show).not.toHaveBeenCalled();
});
