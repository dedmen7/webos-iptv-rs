// Run after the webOS build. Both phone contexts connect to the packaged local service.
const assert = require("node:assert/strict");
const path = require("node:path");
const { chromium, webkit } = require("playwright");
const jsQR = require("jsqr");
const { PNG } = require("pngjs");
const { fixture, chooseViewer, origin } = require("./search.cjs");
const install = require("../target/phone-service/service.js");
const appId = require("../web/appinfo.json").id;
const { mock } = require("node:test");
const http = require("node:http");

function simulateNetwork(start) {
  const create = http.createServer;
  const server = mock.method(http, "createServer", handler => create((req,res) => {
    const peer = req.headers["x-fixture-network"];
    if (peer === "routed" || peer === "public") {
      Object.defineProperty(req.socket, "remoteAddress", {
        value: peer === "routed" ? "192.168.22.18" : "192.0.2.12", configurable:true
      });
    }
    handler(req,res);
  }));
  try { start(); } finally { server.mock.restore(); }
}

const movies = Array.from({length:18}, (_, i) => ({
  stream_id:100+i, name:"Story " + String.fromCharCode(65+i), category_id:"1",
  year:"2025", rating:"8.0", duration:i % 3 ? "01:40:00" : "00:43:00",
  genre:i % 2 ? "Drama" : "Comedy", container_extension:"mp4"
}));
const shows = movies.map(({stream_id, ...row}) => ({...row, series_id:stream_id+200, name:"Show " + stream_id}));
const takeShot = async (page,name) => {
  if (process.env.PREVIEW_DIR) await page.screenshot({path:path.join(process.env.PREVIEW_DIR,name+".png")});
};

async function oneProfile(browser) {
  const {page,errors} = await fixture(browser, {
    feeds:{get_vod_streams:movies}, settings:{viewers:{legacy:false,names:{}}}
  });
  try {
    await page.goto(origin);
    await chooseViewer(page);
    await page.click("#navigation [data-value=movies]");
    await page.waitForSelector(".poster-grid .tile");
    await page.click("#evening-open");
    await page.waitForSelector('#evening [data-cmd=tv-mood]:focus');
    await page.keyboard.press("Enter");
    await page.waitForSelector('#evening [data-cmd=toggle-pick]:focus');
    assert.match(await page.locator("#evening-heading").innerText(),/Viewer 1/);
    await page.click('#evening [data-cmd=finish-turn]');
    await page.keyboard.press("Enter");
    assert.match(await page.locator("#evening-heading").innerText(),/Viewer 2/);
    assert.deepEqual(errors,[]);
  } finally { await page.close(); }
}

async function sharedRemote(browser) {
  const {page,errors} = await fixture(browser, {feeds:{get_vod_streams:movies}});
  const press = key => page.keyboard.press(key);
  const control = name => page.locator('#evening [data-cmd="'+name+'"]');
  try {
    await page.addInitScript(()=>{ window.webOSSystem = {locale:"nl-NL"}; });
    await page.goto(origin);
    await chooseViewer(page);
    await page.click("#navigation [data-value=movies]");
    await page.waitForSelector(".poster-grid .tile");
    await page.click("#evening-open");
    await control("pair-viewers").click();
    await control("viewer").first().click();
    await control("viewer").last().click();
    assert.equal(await control("vote").count(),0);
    assert.equal(await control("tv-vote").innerText(),"Stem op tv");
    const title = await control("choose").nth(4).locator("strong").innerText();
    await press("Enter");
    for (let turn=0;turn<2;turn++) {
      if (turn) await press("Enter");
      const fits = await page.locator(".turn-panel").evaluate(p => {
        const grid = p.querySelector(".evening-results");
        return p.scrollHeight <= p.clientHeight && grid.scrollHeight <= grid.clientHeight;
      });
      assert.ok(fits,"all choices and the handover button fit at 720p");
      await press("ArrowDown");
      await press("ArrowRight");
      await press("Enter");
      if (!turn) await takeShot(page,"nl-tv");
      for (let i=0;i<3;i++) await press("ArrowDown");
      await press("Enter");
    }
    assert.equal(await control("choose").count(),1);
    await press("Enter");
    await page.waitForSelector(".detail #opinion-open:not([data-active])");
    assert.ok((await page.locator(".detail").innerText()).includes(title));
    assert.deepEqual(errors,[]);
  } finally { await page.close(); }
}

async function test(browser, phones) {
  const handlers = {};
  install({register:(method,handler)=>{handlers[method]=handler;}},()=> "127.0.0.1");
  const calls = [];
  const {page,errors} = await fixture(browser, {
    feeds:{get_vod_streams:movies, get_series:shows}, settings:{
      watch_genres:{tom:["comedy"],partner:["comedy"]},
    }
  });
  page.on("pageerror",error=>console.error(error.message.slice(0,200)));
  const cmd = name => page.locator('#evening [data-cmd="'+name+'"]');
  const press = key => page.keyboard.press(key);
  const close = async () => {
    await press("Escape");
    await page.waitForSelector("#evening[hidden]",{state:"attached"});
  };
  await page.setViewportSize({width:1920,height:1080});
  await page.exposeFunction("luna", (uri,payload) => new Promise(resolve=>{
    const method = uri.split("/").pop();
    const input=JSON.parse(payload);
    calls.push(method);
    if (method === "begin") {
      assert.match(input.data,/^match:/);
      assert.doesNotMatch(input.data,/fixture|https?:|Movie:|Series:|password|username/);
    }
    const invoke = () => handlers[method]({payload:input,sender:appId,respond:resolve});
    if (method === "begin") simulateNetwork(invoke);
    else invoke();
  }));
  await page.addInitScript(()=>{
    window.PalmServiceBridge=class{
      call(uri,data){window.luna(uri,data).then(value=>this.onservicecallback?.(JSON.stringify(value)));}
      cancel(){}
    };
  });
  const a=await phones.newPage({viewport:{width:390,height:844},locale:"nl",isMobile:true});
  const b=await phones.newPage({viewport:{width:375,height:720},locale:"en",isMobile:true});
  const c=await phones.newPage({viewport:{width:360,height:740},locale:"fr",isMobile:true});
  for (const phone of [a,b,c]) {
    phone.setDefaultTimeout(5000);
    phone.on("pageerror",error=>errors.push(error));
  }
  try{
    await page.goto(origin);
    await chooseViewer(page);
    await page.click("#navigation [data-value=movies]");
    await page.waitForSelector(".poster-grid .tile");
    await page.focus("#evening-open");
    await press("Enter");
    await page.waitForSelector("#evening [data-cmd=pair-viewers]:focus");
    await takeShot(page,"evening");
    await press("ArrowUp");
    await press("ArrowRight");
    await press("Enter");
    await page.waitForSelector('#evening [data-cmd=time][data-value="45"][aria-pressed=true]');
    await cmd("mood").nth(1).click();
    assert.equal(await cmd("choose").count(),3);
    await press("Escape");
    await cmd("time").first().click();
    await cmd("pair-viewers").click();
    await cmd("viewer").nth(1).click();
    assert.equal(await cmd("viewer").count(),2);
    await cmd("viewer").last().click();
    assert.equal(await cmd("choose").count(),12);
    assert.match(await cmd("choose").first().innerText(),/both like Comedy/);
    assert.equal(calls.length,0);
    await takeShot(page,"picks");
    const title = await cmd("choose").first().locator("strong").innerText();
    const voted = cmd("toggle-pick");
    const onTv = cmd("tv-vote");
    const focused = async item => assert.ok(await item.evaluate(button=>button === document.activeElement));
    const finish = async () => {
      for (let i=0;i<4;i++) await press("ArrowDown");
      await focused(cmd("finish-turn"));
      await press("Enter");
    };
    await focused(onTv);
    await press("Enter");
    assert.equal(await voted.count(),12);
    await focused(voted.first());
    await press("Enter");
    await press("Enter");
    assert.equal(await voted.first().getAttribute("aria-pressed"),"false");
    await press("Enter");
    await press("ArrowRight");
    await press("Enter");
    await press("ArrowDown");
    await press("ArrowUp");
    await focused(voted.nth(1));
    await takeShot(page,"tv-ballot");
    await finish();
    await focused(cmd("accept-remote"));
    assert.equal(await voted.count(),0);
    await takeShot(page,"handover");
    await press("Enter");
    assert.equal(await voted.count(),12);
    assert.equal(await page.locator('#evening [aria-pressed=true]').count(),0);
    await press("Enter");
    await finish();
    assert.equal(await cmd("choose").count(),1);
    assert.equal(await cmd("choose").first().locator("strong").innerText(),title);
    await focused(cmd("choose").first());
    await takeShot(page,"tv-match");
    await press("Escape");
    await focused(onTv);
    await press("Enter");
    assert.equal(await page.locator('#evening [aria-pressed=true]').count(),0);
    await press("Enter");
    await finish();
    await press("Enter");
    await press("ArrowRight");
    await press("Enter");
    await finish();
    assert.equal(await cmd("choose").count(),0);
    await focused(cmd("retry-vote"));
    await press("Enter");
    await focused(voted.first());
    await press("Escape");
    assert.equal(calls.length,0,"TV voting never opens a phone session");
    await press("ArrowRight");
    await page.waitForSelector('#evening [data-cmd=vote]:focus');
    await press("Enter");
    const png=PNG.sync.read(await page.locator("#match-code svg").screenshot());
    const code=jsQR(new Uint8ClampedArray(png.data),png.width,png.height);
    assert.ok(code,"decode QR from TV pixels");
    const url=new URL(code.data);
    assert.equal(url.hostname,"127.0.0.1");
    const headers = {"x-fixture-network":"routed"};
    const landing = await fetch(url,{headers});
    assert.equal(landing.status,200,"phone on second home network can open Match");
    assert.match(landing.headers.get("content-type"),/^text\/html/);
    assert.equal(landing.headers.get("content-disposition"),"inline");
    assert.match(url.pathname,/\/index\.html$/);
    assert.match(url.hash,/^#[a-f0-9]{32}$/);
    const markup = await landing.text();
    assert.ok(markup.includes("SIERUS Match") && !markup.includes(url.hash.slice(1)) && !markup.includes(title));
    const head = await fetch(url,{headers,method:"HEAD"});
    assert.equal(head.status,200);
    assert.match(head.headers.get("content-type"),/^text\/html/);
    assert.equal(await head.text(),"");
    const blocked = await fetch(url,{headers:{"x-fixture-network":"public"}});
    assert.equal(blocked.status,403);
    assert.match(blocked.headers.get("content-type"),/^text\/html/);
    assert.match(await blocked.text(),/SIERUS Match/);
    const missing = await fetch(new URL("missing",url));
    assert.equal(missing.status,404);
    assert.equal(missing.headers.get("content-disposition"),"inline");
    for (const ticket of [undefined, "invalid"]) {
      const denied = await fetch(new URL("vote",url),{
        method:"POST",headers:{...headers,"Content-Type":"application/json",Origin:url.origin},
        body:JSON.stringify({type:"join",ticket})
      });
      assert.equal(denied.status,403);
      assert.equal(denied.headers.get("set-cookie"),null);
    }
    await a.setExtraHTTPHeaders(headers);
    await c.setExtraHTTPHeaders(headers);
    const downloads = [];
    for (const phone of [a,b,c]) phone.on("download",()=>downloads.push(true));
    assert.equal((await fetch(new URL("form.js",url))).status,404);
    assert.equal((await fetch(new URL("vote",url),{method:"POST",headers:{"Content-Type":"application/json"},body:"{}"})).status,403);
    for(const phone of [a,b,c]){
      await phone.goto(url.href);
      if (phone === a) await phone.reload();
      await phone.click("#join");
    }
    await c.waitForSelector("#status:has-text('déjà')");
    assert.deepEqual(downloads,[]);
    assert.equal(new URL(a.url()).hash,"");
    await page.waitForSelector("#match-status:has-text('2/2')");
    await takeShot(page,"room");
    await takeShot(a,"ballot");
    assert.equal(await a.locator("#title").innerText(),title);
    // A background status request must not swallow a tap on a slow network.
    let resume;
    const held = new Promise(resolve => { resume = resolve; });
    await a.route("**/vote", async route => {
      if (route.request().postDataJSON().type === "poll") await held;
      await route.continue();
    });
    try {
      await a.waitForRequest(req => req.url().endsWith("/vote") && req.postDataJSON().type === "poll");
      await a.click("#like");
    } finally { resume(); }
    await a.waitForSelector("#number:has-text('2 /')");
    await a.reload();
    await a.click("#join");
    await a.waitForSelector("#number:has-text('2 /')");
    assert.equal(await cmd("choose").count(),0);
    await b.click("#pass");
    await b.waitForSelector("#number:has-text('2 /')");
    await page.waitForSelector("#match-status:has-text('2 of')");
    assert.equal(await cmd("choose").count(),0);
    await b.click("#again");
    await b.click("#like");
    await page.waitForSelector("#match-list button");
    assert.equal(await cmd("choose").first().innerText(),title);
    await a.waitForSelector("#results li");
    assert.equal(await a.locator("#results li").innerText(),title);
    await takeShot(page,"matched");
    await press("ArrowDown");
    await press("Enter");
    await page.waitForSelector(".detail #opinion-open");
    assert.ok((await page.locator(".detail").innerText()).includes(title));
    await page.waitForTimeout(300);
    assert.ok(calls.includes("stop"));
    assert.equal(await fetch(url).then(()=>true,()=>false),false);
    await page.click("#opinion-open");
    await takeShot(page,"rating");
    await press("ArrowRight");
    await press("Enter");
    await page.waitForSelector("#opinion-open[data-active]:focus");
    assert.equal(await page.locator("#opinion-open").getAttribute("aria-label"),"Love it");
    await page.reload();
    await page.click("#viewer-grid [data-value=partner]");
    await page.click("#navigation [data-value=movies]");
    await page.locator(".poster-grid .tile").filter({hasText:title}).first().click();
    await page.waitForSelector("#opinion-open:not([data-active])");
    await page.reload();
    await page.click("#viewer-grid [data-value=together]");
    await page.click("#navigation [data-value=movies]");
    await page.waitForSelector("#recommended-titles");
    await page.locator(".poster-grid .tile").filter({hasText:title}).first().click();
    await page.waitForSelector("#opinion-open[data-active]");
    await page.click("#opinion-open");
    await cmd("rate").last().click();
    await page.waitForSelector("#opinion-open:not([data-active])");
    await page.click(".detail .back-button");
    await page.click("#navigation [data-value=series]");
    await page.waitForSelector(".poster-grid .tile");
    await page.setViewportSize({width:1280,height:720});
    await page.click("#evening-open");
    await cmd("mood").first().click();
    assert.equal(await cmd("choose").count(),12);
    await onTv.click();
    await voted.nth(10).click();
    await takeShot(page,"series-ballot");
    await cmd("finish-turn").click();
    await cmd("accept-remote").click();
    await voted.nth(10).click();
    const selected = await voted.nth(10).locator("strong").innerText();
    await cmd("finish-turn").click();
    assert.equal(await cmd("choose").count(),1);
    assert.equal(await cmd("choose").first().locator("strong").innerText(),selected);
    await press("Escape");
    await cmd("vote").click();
    await page.waitForSelector("#match-code svg");
    await press("Escape");
    await page.waitForSelector("#evening .evening-card");
    await press("Escape");
    await close();
    await page.waitForSelector("#evening-open:focus");
    await page.locator(".poster-grid .tile").first().click();
    await page.waitForSelector(".episode");
    await page.click("#opinion-open");
    await cmd("rate").first().click();
    await page.waitForSelector("#opinion-open[data-active]");
    assert.equal(await page.locator("#opinion-open").getAttribute("aria-label"),"Not for me");
    assert.deepEqual(errors,[]);
    console.log("TV profiles, preferences, runtime filters, shared remote, two phones, mutual match, cancel and resume passed");
  } finally {
    await page.evaluate(()=>document.querySelector("#evening [data-cmd=dismiss]")?.click()).catch(()=>{});
    await Promise.all([a,b,c,page].map(p=>p.close()));
  }
}
(async()=>{
  const browser=await chromium.launch({channel:process.env.BROWSER_CHANNEL});
  const phones=process.env.PHONE_BROWSER==="webkit" ? await webkit.launch() : browser;
  try {await oneProfile(browser);await sharedRemote(browser);await test(browser,phones);}
  finally {if(phones!==browser)await phones.close();await browser.close();}
})().catch(error=>{console.error(error);process.exitCode=1;});
