import { strict as assert } from "node:assert";
import { join, resolve } from "node:path";
import { writeFile, mkdir, stat } from "node:fs/promises";
import { pathToFileURL, fileURLToPath } from "node:url";
import { createRequire } from "node:module";

const { chromium } = createRequire(import.meta.url)(process.env.P || "playwright");
const root = resolve(process.argv[2]);
const destination = join(root, process.argv[3] || "report-preview");
await mkdir(destination, { recursive: true });
const log = { errors:[], tests:[], sources:0 };
const browser = await chromium.launch({headless:true});
const record = (name, ok, data) => {
  log.tests.push({ name, ok, data });
  assert.ok(ok,name+JSON.stringify(data));
};
try {
  const page = await browser.newPage({viewport:{width:1470,height:940},locale:"zh-CN"});
  page.on("pageerror",e=>log.errors.push(String(e)));
  page.on("requestfailed",r=>log.errors.push(r.url()));
  page.setDefaultTimeout(6000);
  await page.goto(pathToFileURL(join(root,"群组协作验收报告.html")).href);
  await page.locator("#current").evaluate(image=>image.decode());
  record("完整报告无重复用例", await page.locator("#cases > details").count()===27);
  record("实施阶段",await page.locator("#phases > details").count()===14);
  await page.screenshot({path:join(destination,"overview.png")});
  for(let i=0;i<14;i++) {
    const select=page.locator("#picker button").nth(i);
    await select.click();
    for(let mode=0;mode<4;mode++) {
      await page.locator("#modes button").nth(mode).click();
      const data=await page.evaluate(async()=>{
        const top=document.querySelector("#current");
        const overlay=document.querySelector("#overlay");
        await Promise.all([top.decode(),overlay.decode()]);
        return [top.naturalWidth,top.naturalHeight,overlay.hidden,top.src.split("/").at(-1)];
      });
      record("视图 "+(i+1)+" 版本 "+(mode+1),data[0]>0&&data[1]>0&&data[2]===(mode!==3),data);
    }
  }
  await page.locator("#slide").focus();
  await page.keyboard.press("ArrowRight");
  record("滑动对照可键盘调节",await page.locator("#slide").inputValue()==="51");
  await page.locator("#zoom").click();
  record("放大",await page.locator("#large").isVisible());
  await page.keyboard.press("Escape");
  for (const button of await page.locator("#native button").all()) {
    await button.click();
    await page.locator("#large img").evaluate(img=>img.decode());
    record("实机截图 "+await button.innerText(),await page.locator("#large").isVisible());
    await page.locator("#close").click();
  }
  await page.locator("#theme").selectOption("dark");
  await page.locator("a[href='#results']").first().click();
  await page.locator("#query").fill("A14");
  record("精确检索",await page.locator("#cases details:visible").count()===1);
  await page.locator("#toggle").click();
  record("展开结果",await page.locator("#A14").evaluate(el=>el.open));
  await page.screenshot({path:join(destination,"detail.png")});
  for(const [code,n] of [["A04",6],["A06",9],["A08",3],["A10",3],["A14",5],["A15",5],["A18",5],["A19",19],["A22",4],["A25",7]]){
    await page.locator("#query").fill(code);
    const card=page.locator("#"+code);
    if (!await card.evaluate(el=>el.open)) await card.locator("summary").click();
    record(code+" 逐条对照",await card.locator("tbody tr").count()===n);
    if(code==="A04")record("明确保留 false 与零值",await card.locator("tbody").innerText().then(s=>s.includes("false")&&s.includes("0")&&s.includes("省略")));
    if(code==="A06") {
      const first = await card.locator("tbody tr").first().locator("td").allTextContents();
      record("致谢只发一句，零任务、零工具", first[0]==="干得不错" && first[1].endsWith("谢谢认可！") && first[2]==="0" && first[3]==="0");
      await page.screenshot({path:join(destination,"dialogue.png")});
    }
    if(code==="A22")record("修改决定后仅两次带入新版本，删除后两次均不带入",await card.locator("tbody tr td:nth-child(5)").allTextContents().then(v=>v.join("")==="包含包含未带入未带入"));
    if(code==="A10") record("定位偏移来自实测原值", await card.locator("tbody").innerText().then(s=>s.includes("0.333")));
    if(code==="A14") record("首次读入凭证重启对账",await card.locator("tbody tr").filter({hasText:"同一回执"}).count()===5);
    if(code==="A15") record("跳读和重开保留空洞", await card.locator("tbody tr td:nth-child(2)").allTextContents().then(v=>v.join("")==="32220"));
    if(code==="A18") record("未知价格与零费用区分", await card.locator("tbody").innerText().then(s=>s.includes("未知")&&s.includes("0.38")));
    if(code==="A19")await page.screenshot({path:join(destination,"attachments.png")});
  }
  await page.locator("#query").fill("");
  for(const button of await page.locator("#kinds button").all()) {
    await button.click();
    const n=await page.locator("#cases > details:visible").count();
    record("按状态筛选 "+await button.innerText(), await button.evaluate((el,n)=>el.textContent.includes(String(n)),n));
  }
  await page.locator("#query").fill("应该找不到这个条目");
  record("无结果不可展开",await page.locator("#toggle").isDisabled());
  await page.evaluate(()=>{ location.hash="A09" });
  await page.waitForSelector("#A09[open]");
  await page.locator("#throughput summary").click();
  record("双群三轮吞吐指标",await page.locator("#throughput tbody tr").count()===12);
  await page.locator("#raw").check();
  record("吞吐明细保留原值",await page.locator("#throughput tbody td code").count()===24 &&
    await page.locator("#throughput summary").isVisible());
  await page.locator("#raw").uncheck();
  await page.locator("#throughput summary").click();
  const labels=await page.locator("#workload option").allTextContents();
  for (const [i,label] of labels.entries()) {
    await page.locator("#workload").selectOption(String(i));
    await page.locator("#raw").check();
    record(label,await page.locator("#measures table td code").count()>0);
    await page.locator("#raw").uncheck();
  }
  await page.locator("a[href='#speed']").click();
  await page.screenshot({path:join(destination,"metrics.png")});
  await page.locator("#theme").selectOption("system");
  for (const colorScheme of ["light","dark"]) {
    await page.emulateMedia({ colorScheme });
    await page.waitForFunction(want=>document.documentElement.dataset.theme===want,colorScheme);
    record("系统跟随 "+colorScheme,true);
  }
  for(const width of [1440,1050,820,680,400]){
    await page.setViewportSize({width,height:780});
    const overflow=await page.evaluate(()=>document.documentElement.scrollWidth-innerWidth);
    record("页面无横向外溢 "+width,overflow===0,overflow);
  }
  const local=await page.locator("a[href]").evaluateAll(links=>Array.from(new Set(links.filter(a=>!a.getAttribute("href").startsWith("#")).map(a=>a.href))));
  for (const url of local) {
    if(!(await stat(fileURLToPath(url))).isFile())throw new Error(url);
  }
  log.sources=local.length;
  await page.evaluate(()=>window.scrollTo(0,0));
  await page.screenshot({path:join(destination,"compact.png")});
  record("无脚本和本地资源错误",log.errors.length===0,log.errors);
} finally {
  await browser.close();
  await writeFile(join(destination,"verification.json"),JSON.stringify(log,null,2));
  console.log({tests:log.tests.length,failed:log.tests.filter(t=>!t.ok),sources:log.sources,errors:log.errors});
}
