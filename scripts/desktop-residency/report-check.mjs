import {dirname,join} from 'node:path';
import {fileURLToPath,pathToFileURL} from 'node:url';
import assert from 'node:assert/strict';
const {chromium}=await import(pathToFileURL(process.argv[2]));
const lab=dirname(fileURLToPath(import.meta.url)),url=pathToFileURL(join(lab,'report','index.html')).href;
const browser=await chromium.launch({headless:true});
try{
  for(const theme of ['light','dark','no-preference']){
    const p=await browser.newPage({colorScheme:theme,viewport:{width:1300,height:920},acceptDownloads:true});
    const issues=[];
    p.on('pageerror',err=>issues.push(err.message));
    p.on('request',req=>{if(!req.url().startsWith('file:'))issues.push(req.url().split(':')[0])});
    await p.goto(url);
    assert.equal(issues.length,0,issues.toString());
    const summary=await p.evaluate(()=>[document.querySelector('h1')?.textContent,document.querySelector('#stats')?.innerText,document.querySelectorAll('#bars .row').length,document.querySelectorAll('#units tbody tr').length,document.documentElement.scrollWidth]);
    console.log(theme,summary);
    assert(summary[2]>=5&&summary[3]===16&&summary[4]===1300);
    await p.screenshot({path:join(lab,'report-'+theme+'.png')});
    for(const key of ['privateWs','host','views','handles','cpuRate','hostRate','tree']){
      const btn=p.locator('#metrics button[data-key="'+key+'"]');
      await btn.hover();await btn.focus();await p.keyboard.press('Enter');
      assert.equal(await btn.getAttribute('aria-pressed'),'true');
    }
    assert(await p.locator('#indexWork').isVisible());
    assert(await p.locator('#gpuWork').isVisible());
    assert.equal(await p.locator('#gpuDetails tbody tr').count(),6);
    assert.equal(await p.locator('#portDetails tbody tr').count(),14);
    assert((await p.locator('#progress').innerText()).includes('90'));
    assert.equal(await p.locator('#indexResults tbody tr').count(),4);
    assert((await p.locator('#indexResults').innerText()).includes('32.93'));
    const groups=p.locator('#timingGroup button');
    for(const item of await groups.all()){
      await item.click();
      assert(await p.locator('#timings tbody tr').count()>0);
    }
    for(const item of await p.locator('details summary').all())await item.click();
    assert(await p.locator('#failed tbody tr').count()>0);
    const opts=p.locator('#runFilter button');
    for(const btn of await opts.all())await btn.click();
    const downloading=p.waitForEvent('download',{timeout:5000});
    await p.locator('#export').click();
    const download=await downloading;
    assert.equal(await download.failure(),null);
    assert.deepEqual(issues,[]);
    await p.close();
  }
}finally{await browser.close()}
