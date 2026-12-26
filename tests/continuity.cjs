const assert = require("node:assert/strict");
const { chromium } = require("playwright");
const { setup, feeds } = require("./family.cjs");
const { chooseViewer } = require("./search.cjs");
const open = (page, view) => page.click('#navigation [data-value="'+view+'"]');

async function preferences(browser) {
  const { page, errors } = await setup(browser);
  await open(page,"settings");
  await page.waitForSelector("#preference-next");
  const next=page.locator("#preference-next");
  const lang=page.locator("#preference-captions");
  assert.equal(await next.getAttribute("aria-pressed"),"true");
  await next.click();
  await lang.click();
  await page.reload();
  await chooseViewer(page);
  await open(page,"settings");
  assert.equal(await next.getAttribute("aria-pressed"),"false");
  assert.match(await lang.textContent(),/Nederlands/);
  await open(page,"series");
  await page.click('.poster-grid [data-value="Series:200"]');
  await page.click("[data-cmd=series-start]");
  await page.waitForSelector("#player-next-episode:visible");
  await end(page);
  assert.equal(await page.isVisible("#next-countdown"),false);
  await page.keyboard.press("Enter");
  await page.waitForSelector("#player-next-episode",{state:"hidden"});
  await page.click("[data-cmd=stop]");
  await page.click(".detail .back-button");
  await page.click("#watch-profile");
  await page.click("#viewer-grid [data-value=partner]");
  if (await page.isVisible('#catalog-picker[data-trigger=profile-genres]')) await page.keyboard.press("Escape");
  await open(page,"settings");
  assert.equal(await next.getAttribute("aria-pressed"),"true");
  assert.match(await lang.textContent(),/Engels CC/);
  assert.deepEqual(errors,[]);
  await page.close();
}

const end = page => page.locator("#video").evaluate(video=>{
  video.currentTime=video.duration;
  video.dispatchEvent(new Event("ended"));
});

async function episode(browser) {
  const incoming=structuredClone(feeds);
  incoming.get_series_info.episodes[1][0].info={intro_start:10,intro_end:74};
  const {page,errors}=await setup(browser,{feeds:incoming});
  await open(page,"series");
  await page.click('.poster-grid [data-value="Series:200"]');
  await page.click("[data-cmd=series-start]");
  await page.waitForSelector("#player-next-episode:visible");
  assert.equal(await page.isVisible("#skip-intro"),false);
  await page.locator("#video").evaluate(video=>{
    video.currentTime=15;
    video.dispatchEvent(new Event("loadedmetadata"));
    video.dispatchEvent(new Event("timeupdate"));
  });
  for (const t of [15.2,15.9,16.3,16.6]) {
    await page.waitForTimeout(300);
    await page.locator("#video").evaluate((video,t)=>{
      video.currentTime=t;
      video.dispatchEvent(new Event("timeupdate"));
    },t);
  }
  await page.waitForSelector("#skip-intro:visible");
  for (const key of ["ArrowUp","ArrowUp"]) await page.keyboard.press(key);
  await page.waitForSelector("#skip-intro:focus");
  await page.keyboard.press("Enter");
  await page.waitForFunction(()=>document.querySelector("#video").currentTime===74);
  await page.waitForSelector("#skip-intro",{state:"hidden"});
  await page.locator("#video").evaluate(v=>v.dispatchEvent(new Event("seeked")));
  await end(page);
  await page.waitForSelector("#next-countdown");
  await page.keyboard.press("Escape");
  assert.equal(await page.isVisible("#next-countdown"),false);
  assert.equal(await page.isVisible("#player"),true);
  await page.click("#player-back");
  await page.click('.episode[data-value="301"]');
  await page.waitForSelector("#player-next-episode:visible");
  await end(page);
  await page.waitForSelector("#next-countdown");
  await page.waitForFunction(()=>document.querySelector("#video").src.includes("/302."),null,{timeout:14500});
  assert.equal(await page.isVisible("#next-countdown"),false);
  await end(page);
  assert.equal(await page.isVisible("#next-countdown"),false);
  assert.deepEqual(errors,[]);
  await page.close();
}

async function liveBuffer(browser) {
  const {page,errors}=await setup(browser);
  await page.keyboard.press("ArrowRight");
  await page.waitForSelector(".live-results .result-row:focus");
  await page.keyboard.down("Enter");
  await page.waitForSelector("#channel-tools");
  await page.keyboard.up("Enter");
  assert.equal(await page.isVisible("#player"),false);
  await page.keyboard.press("Escape");
  await page.waitForSelector(".live-results .result-row:focus");
  await page.keyboard.press("Enter");
  await page.waitForSelector("#player[data-live]");
  await page.locator("#video").evaluate(v=>{
    window.edge=[2400,2450];
    Object.defineProperty(v,"seekable",{get(){return {length:1,start:()=>edge[0],end:()=>edge[1]}}});
    v.currentTime=2449;
    v.dispatchEvent(new Event("timeupdate"));
  });
  await page.keyboard.press("Enter");
  await page.waitForSelector("#player-rewind:visible");
  await page.focus("#player-play");
  await page.keyboard.press("ArrowUp");
  assert.equal(await page.evaluate(()=>document.activeElement.id),"player-seek");
  await page.keyboard.press("ArrowLeft");
  assert.equal(await page.locator("#video").evaluate(v=>v.currentTime),2439);
  await page.keyboard.press("ArrowRight");
  await page.keyboard.press("ArrowDown");
  assert.equal(await page.evaluate(()=>document.activeElement.id),"player-play");
  const media=code=>page.evaluate(keyCode=>window.dispatchEvent(new KeyboardEvent("keydown",{keyCode})),code);
  await media(19);
  assert.equal(await page.locator("#video").evaluate(v=>v.paused),true);
  await media(412);
  assert.equal(await page.locator("#video").evaluate(v=>v.currentTime),2439);
  await page.evaluate(()=>{window.edge=[2435,2460]});
  await media(412);
  assert.equal(await page.locator("#video").evaluate(v=>v.currentTime),2435.25);
  await media(417);
  assert.equal(await page.locator("#video").evaluate(v=>v.currentTime),2445.25);
  await media(415);
  assert.equal(await page.locator("#video").evaluate(v=>v.paused),false);
  await page.locator("#video").evaluate(v=>{
    window.edge=[2430,2431]; v.dispatchEvent(new Event("timeupdate"));
  });
  assert.equal(await page.isVisible("#player-rewind"),false);
  await media(412);
  assert.equal(await page.locator("#video").evaluate(v=>v.currentTime),2445.25);
  assert.deepEqual(errors,[]);
  await page.close();
}

async function channelShortcuts(browser) {
  const {page,errors}=await setup(browser);
  const edit = async () => {
    await page.click("[data-cmd=live-tools]");
    await page.click('[data-cmd=manage-edit][data-value="3"]');
  };
  await page.click('.live-results [data-value="Live:3"]');
  await page.waitForSelector("#player[data-live]");
  await page.keyboard.press("Enter");
  await page.click("#player-favorite");
  await page.click("#player-back");
  await edit();
  await page.click("[data-cmd=manage-fields]");
  await page.fill("#channel-title","Evening");
  await page.click("[data-cmd=manage-save]");
  await page.keyboard.press("Escape");
  await page.keyboard.press("Escape");
  assert.equal(await page.locator("#favorite-streams .fav-stream-title").allTextContents().then(r=>r.join()),"Evening");
  await edit();
  await page.click("[data-cmd=manage-hide]");
  await page.keyboard.press("Escape");
  assert.equal(await page.locator("#favorite-streams").count(),0);
  await page.click('.live-results [data-value="Live:2"]');
  await page.waitForSelector("#player[data-live]");
  await page.keyboard.press("0");
  assert.equal(await page.textContent("#player-title"),"Channel 2");
  await page.keyboard.press("ArrowUp");
  await page.waitForSelector("#live-guide-modal");
  assert.deepEqual(errors,[]);
  await page.close();
}

(async()=>{
  const browser=await chromium.launch({channel:process.env.BROWSER_CHANNEL});
  try {
    for(const test of [preferences,episode,liveBuffer,channelShortcuts]) {
      try { await test(browser); console.log(test.name,"passed"); }
      catch(error) {console.error(test.name,error);process.exitCode=1;}
    }
  } finally {await browser.close();}
})();
