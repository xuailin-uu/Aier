import {strict as assert} from "node:assert";
import {mkdir} from "node:fs/promises";
import {join} from "node:path";
import {pathToFileURL} from "node:url";
const { chromium }=await import(process.env.PLAYWRIGHT_MODULE||"playwright");
const base=process.argv[2],port=Number(process.argv[3]);
const uri="http://127.0.0.1:"+port+"/";
let browser;
try {
 browser=await chromium.launch({headless:true,args:["--disable-gpu"]});
 const errors=[];
 await mkdir(join(base,"inspection"),{recursive:true});
 for(const [kind,link] of [["loopback",uri],["file",pathToFileURL(join(base,"progress.html")).href]]){
  const context=await browser.newContext({viewport:{width:1440,height:1050},locale:"zh-CN",offline:kind==="file"});
  const page=await context.newPage();
  page.setDefaultTimeout(6000);
  page.on("pageerror",e=>errors.push(e.message));
  page.on("request",r=>{if(!r.url().startsWith(uri)&&!r.url().startsWith("file:"))errors.push(r.url())});
  const response=await page.goto(link);
  assert(response?.ok());
  await page.waitForSelector(".lane progress");
  assert.deepEqual(await page.locator(".lane progress").evaluateAll(arr=>arr.map(o=>o.max)),[560,8,600]);
  assert.equal(await page.locator(".stat").count(),4);
  if ((await page.innerText(".lead")).includes("路正在问答")) {
    assert.match(await page.innerText("#overview"), /有效吞吐\s+\d+\.\d{2} 组\/分钟/);
    assert.equal(await page.getByRole("heading",{name:"在途问答"}).count(),1);
    assert(await page.evaluate(()=>document.querySelector(".summary").getBoundingClientRect().bottom<innerHeight));
  }
  assert((await page.innerText("body")).includes("45.83%"));
  assert.equal(await page.evaluate(()=>document.documentElement.scrollWidth<=innerWidth),true);
  const sealed=await page.locator("#toggle").isDisabled();
  if(!sealed){
   await page.click("#toggle");assert.equal(await page.innerText("#state"),"已暂停");
   if(kind==="loopback"){
    const changed=page.waitForResponse(uri+"progress.html");
    await page.click("#toggle");await changed;
    const auto=page.waitForResponse(uri+"progress.html",{timeout:16000});
    await auto;await page.waitForFunction(()=>document.querySelector("#state").innerText.includes("10 秒"));
    const forbidden=await context.request.get(uri+"dataset/cases.jsonl");assert.equal(forbidden.status(),404);
   }
  }
  for (const scheme of ["light","dark"]){
   await page.emulateMedia({colorScheme:scheme});
   await page.waitForFunction(v=>document.documentElement.dataset.theme===v,scheme);
   if(kind==="loopback")await page.screenshot({path:join(base,"inspection","progress-"+scheme+".png")});
  }
  console.log(kind,await page.locator(".summary").innerText(),await page.locator("#state").innerText());
  await context.close();
 }
 assert.deepEqual(errors,[]);
 console.log("PASS");
}finally{await browser?.close()}
