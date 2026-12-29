// Run with the project's existing Playwright or a pnpm-provisioned ESM path.
import assert from "node:assert/strict";
import { readFile, mkdir } from "node:fs/promises";
import { resolve, join } from "node:path";
import { pathToFileURL } from "node:url";

const { chromium } = await import(process.env.PLAYWRIGHT_MODULE || "playwright");
const directory = resolve(process.argv[2]);
const screenshots = join(directory, "inspection");
await mkdir(screenshots, {recursive:true});
const browser = await chromium.launch({headless:true, args:["--disable-gpu"]});
const bad = [], external = [];
try {
  const page = await browser.newPage({viewport:{width:1440,height:986}, offline:true, colorScheme:"light", locale:"zh-CN"});
  page.setDefaultTimeout(6000);
  page.on("pageerror", error => {bad.push(error.message); console.error(error)});
  page.on("request", r => {if (!r.url().startsWith("file:")) external.push(r.url())});
  const response=await page.goto(pathToFileURL(join(directory,"report.html")).href);
  assert.ok(response?.ok());
  await page.waitForSelector("#cards > *");
  await page.evaluate(() => document.fonts.ready);
  const magnitude=await page.evaluate(()=> {
    const dataset=JSON.parse(document.querySelector("#evidence").textContent);
    const order=dataset.meta.phases;
    const {previousProtocol,cpuDiagnostic}=dataset.meta.tests;
    const seen=new Set([...previousProtocol?.records||[],...cpuDiagnostic?.records||[]].map(o=>o.q));
    const fresh=Object.fromEntries(order.map(phase=>[phase,Object.entries(dataset.cases)
       .filter(([q,row])=>(phase==="full"||!row.requiresPdf)&&row.split==="holdout"&&!seen.has(q)).length*5]));
    return {fresh,rows: dataset.runs.length, phases: order, sample:dataset.runs.find(r=>r.status!=="notRun"&&"BCD".includes(r.g)),
       questions:Object.keys(dataset.cases).length,sources:Object.keys(dataset.docs).length,
       expected:order.map(phase=>Object.values(dataset.cases).filter(q=>phase==="full"||!q.requiresPdf).length*5)};
  });
  const {rows,phases,sample,questions,sources,expected}=magnitude;
  assert.equal(questions,120);assert.equal(sources,100);assert.equal(rows,expected.reduce((a,b)=>a+b,0));
  assert.ok(sample);
  console.log("inventory",questions,sources,phases,rows);
  for(const mode of ["light","dark","auto"]){
    await page.selectOption("#theme",mode);
    if(mode==="auto")await page.emulateMedia({colorScheme:"dark"});
    await page.waitForFunction(value=>document.documentElement.dataset.theme===value,mode==="auto"?"dark":mode);
    assert.equal(await page.evaluate(()=>document.documentElement.scrollWidth<=window.innerWidth),true);
    if(mode!=="auto")await page.screenshot({path:join(screenshots,mode+".png")});
  }
  await page.emulateMedia({colorScheme:"light"});
  await page.selectOption("#split","all");
  const count=async()=>Number((await page.innerText("#paging")).match(/[\d,]+/)[0].replaceAll(",",""));
  for(let i=0;i<phases.length;i++){
    await page.selectOption("#phase",phases[i]);assert.equal(await count(),expected[i]);
    for(const split of ["holdout","dev","all"]){
      await page.selectOption("#split",split);
      assert.equal(await count(),split==="all"?expected[i]:phases[i]==="full"?(split==="dev"?200:400):(split==="dev"?185:375));
    }
  }
  if(await page.locator('#split option[value="fresh"]').count()){
    for(const phase of phases){
      await page.selectOption("#phase",phase);await page.selectOption("#split","fresh");
      assert.equal(await count(),magnitude.fresh[phase]);
      await page.fill("#search","Q001");assert.equal(await count(),0);
      await page.fill("#search","");await page.selectOption("#split","all");
    }
  }
  await page.locator('#paging button[data-page="1"]').click();
  assert.ok(await page.locator('#paging button[data-page="-1"]').isEnabled());
  for(const id of ["scheme","library","domain","formatSelect","kind","difficulty","issue"]){
    const options=await page.locator("#"+id+" option").evaluateAll(els=>els.map(v=>v.value));
    assert.ok(options.length>=2);
    await page.selectOption("#"+id,options[1]);
    assert.ok(await count()<=expected.at(-1));
    await page.selectOption("#"+id,"");
    assert.equal(await count(),expected.at(-1));
  }
  for (const value of await page.locator("#curve option").evaluateAll(els=>els.map(v=>v.value))){
    await page.selectOption("#curve",value);
    assert.ok(await page.locator("#quality svg").count()>0);
  }
  await page.selectOption("#phase",sample.id.split(".")[0]);
  await page.selectOption("#scheme",sample.g);
  await page.fill("#search",sample.q);
  assert.equal(await count(),1);
  const button=page.locator("#questions button[data-id]").first();
  assert.equal(await button.getAttribute("data-id"),sample.id);
  await button.focus();await page.keyboard.press("Enter");await page.locator("dialog[open]").waitFor();
  assert.ok((await page.innerText("#details")).length>130);
  await page.screenshot({path:join(screenshots,"detail.png")});
  assert.equal(await page.locator("#rating").inputValue(),"");
  await page.selectOption("#rating","4");
  assert.ok((await page.innerText("#feedback")).includes("1 条人工反馈"));
  await page.selectOption("#rating","");
  assert.ok((await page.innerText("#feedback")).includes("0 条人工反馈"));
  const ref=page.locator("#details button[data-left]").first();
  if(await ref.count()){
    await ref.click();
    assert.ok((await page.innerText("#details")).includes("解析原文"));
    assert.ok((await page.locator("#details mark").count())>0);
    await page.screenshot({path:join(screenshots,"evidence.png")});
    await page.locator("#details button[data-id]").first().click();
  }else{ throw new Error("No evidence pointer found in the selected real run"); }
  await page.keyboard.press("Escape");
  const download=page.waitForEvent("download");await page.locator("#save").click();
  const csv=await download;
  const selected=await readFile(await csv.path(),"utf8");
  assert.ok(selected.includes(sample.q));assert.ok(!selected.includes("Q999"));
  await page.locator("#reset").click();assert.ok(await count()>1);
  const audits = await page.evaluate(() => JSON.parse(document.querySelector("#evidence").textContent)
     .runs.filter(r=>r.audit).map(r=>({id:r.id,issue:r.audit.finding,blocked:r.m.confirmedFault})));
  assert.equal(await page.locator("#checks button[data-id]").count(),audits.length);
  const problem=audits.find(r=>r.blocked);
  if(problem){
    await page.locator('#checks button[data-id="'+problem.id+'"]').click();
    await page.locator("dialog[open]").waitFor();
    const detail=await page.innerText("#details");
    assert.ok(detail.includes(problem.issue)&&detail.includes("复核不通过")&&detail.includes("AI 定向复核"));
    await page.click("#dismiss");
    console.log("checked audit notes",audits.length,"known fault",problem.id);
  }
  await page.fill("#search","Q999");
  assert.equal(await page.locator("#questions button[data-id]").count(),0);
  assert.deepEqual(external,[]);assert.deepEqual(bad,[]);
  console.log("PASS offline, counts, light/dark/system, seven filters, pagination, curve, keyboard, detail, highlighted passage, CSV, clear, empty, CSP");
} finally {await browser.close()}
