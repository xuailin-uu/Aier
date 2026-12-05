const task = await taskSpace(__SPACE__);
try {
  const page = task.page("p1");
  await page.goto(__URL__, { timeout: 15000 });
  await page.waitForFunction(() => Boolean(document.body?.innerText.trim()), undefined, { timeout: 9000 }).catch(() => {});
  const observation = await page.evaluate(() => ({
    url: location.origin + location.pathname,
    title: document.title.slice(0, 180),
    text: (document.body?.innerText ?? "").trim().slice(0, 320),
  }));
  const screenshot = __SCREENSHOT__;
  if (screenshot) {
    try {
      await page.screenshot({ path: screenshot });
    } catch (error) {
      // This page answered DOM queries, but its Chromium surface did not produce pixels.
      if (error?.code !== "EGO_PAGE_UNRESPONSIVE" && error?.code !== "EGO_CDP_REQUEST_TIMEOUT"
        && !String(error?.message).includes("Cannot capture a screenshot while the window is minimized")) throw error;
      observation.captureUnavailable = true;
    }
  }
  console.log("TOOLBOX_PAGE " + JSON.stringify(observation));
} finally {
  await task.finish({ keep: [] });
}
