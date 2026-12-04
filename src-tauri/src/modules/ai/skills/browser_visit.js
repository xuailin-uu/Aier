const task = await taskSpace(__SPACE__);
try {
  const page = task.page("p1");
  await page.goto(__URL__, { timeout: 15000 });
  await page.waitForFunction(() => Boolean(document.body?.innerText.trim()), undefined, { timeout: 9000 }).catch(() => {});
  const screenshot = __SCREENSHOT__;
  if (screenshot) await page.screenshot({ path: screenshot });
  const observation = await page.evaluate(() => ({
    url: location.origin + location.pathname,
    title: document.title.slice(0, 180),
    text: (document.body?.innerText ?? "").trim().slice(0, 320),
  }));
  console.log("TOOLBOX_PAGE " + JSON.stringify(observation));
} finally {
  await task.finish({ keep: [] });
}
