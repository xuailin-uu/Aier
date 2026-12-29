import { expect, it } from "vitest";
import { version } from "../../../package.json";
import { installedNote, mergeHistory } from "./release-history";

it("bundles release notes matching the version being built", () => {
  const current = installedNote(version);
  expect(current?.version).toBe(version);
  expect(current?.body).toBeTruthy();
  expect(mergeHistory(current, [])).toEqual([current]);
});

it("matches the exact installed version and strips just the changelog heading", () => {
  const source = "# Aier 1.2.3\r\n\r\n## 本次更新\r\n- 修复\r\n";
  expect(installedNote("v1.2.3", source)?.body).toBe("## 本次更新\n- 修复");
  expect(installedNote("1.2.3-beta.1", source)).toBeNull();
  expect(installedNote("1.2.30", source)).toBeNull();
  expect(installedNote("1.2.3", "# Aier 1.2.3\n ")).toBeNull();
});

it("keeps the installed notes first and deduplicates release tags across pages", () => {
  const current = installedNote("1.2.3", "# Aier 1.2.3\n本地日志");
  const remote = ["v1.2.4", "v1.2.3", "1.2.3-beta.1", "1.2.4", "v1.2.2"]
    .map(version => ({ version, body: "线上日志", publishedAt: null }));
  const merged = mergeHistory(current, remote);
  expect(merged.map(note => note.version)).toEqual(["1.2.3", "1.2.4", "1.2.3-beta.1", "1.2.2"]);
  expect(merged[0]?.body).toBe("本地日志");
  expect(mergeHistory(null, remote)[1]?.body).toBe("线上日志");
});
