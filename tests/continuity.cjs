const assert = require("node:assert/strict");
const { chromium } = require("playwright");
const { setup, feeds } = require("./family.cjs");
const { chooseViewer, origin } = require("./search.cjs");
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

async function stationFixture(browser, options = {}) {
  const entries = Array.from({ length: 28 }, (_, index) => ({
    stream_id: index + 1, category_id: "1", name: "Channel " + (index + 1), stream_type: "live",
  }));
  const stations = entries.map((row, i) => ({
    ...row, stream_type: "radio", name: "Station " + (i + 1), category_id: i % 2 ? "2" : "1",
  }));
  const { page, errors } = await setup(browser, {
    ...options,
    feeds: { ...feeds, get_live_streams: [...entries, ...stations] },
  });
  const key = name => page.keyboard.press(name);
  const media = keyCode => page.evaluate(keyCode => {
    window.dispatchEvent(new KeyboardEvent("keydown", { keyCode, cancelable: true }));
  }, keyCode);
  const selected = () => page.evaluate(() => document.activeElement.dataset.value);
  await page.evaluate(() => {
    const video = document.querySelector("#video");
    const play = video.play.bind(video);
    window.tunes = [];
    Object.defineProperty(video, "play", { value() {
      const title = document.querySelector("#player-title").textContent;
      window.tunes.push(title);
      if (title === window.waitingForStation) return new Promise(() => {});
      return play();
    } });
  });
  return { page, errors, key, media, selected };
}

async function stationReturn(browser) {
  const { page, errors, key, media, selected } = await stationFixture(browser);
  try {
    await page.click('.result-row[data-value="Live:24"]');
    await key("PageUp");
    assert.equal(await page.textContent("#player-title"), "Channel 25");
    await media(413);
    assert.equal(await selected(), "Live:25", "return to the playing channel across a page boundary");
    await open(page, "radio");
    assert.equal(await page.textContent('.radio-card[data-value="Radio:24"] .radio-number'), "24");
    await page.click('.radio-card[data-value="Radio:24"]');
    await page.keyboard.down("PageUp");
    await page.keyboard.down("PageUp");
    assert.equal(await page.textContent("#channel-zap-name"), "Station 26");
    assert.equal(await page.textContent("#channel-zap-number"), "26");
    assert.equal(await page.textContent("#radio-stage-title"), "Station 24");
    await page.keyboard.up("PageUp");
    assert.deepEqual(await page.evaluate(() => tunes.slice(-2)), ["Station 24", "Station 26"]);
    assert.equal(await page.isVisible("#channel-zap"), false);
    await key("0");
    assert.equal(await page.textContent("#radio-stage-title"), "Station 24");
    await key("0");
    assert.equal(await page.textContent("#radio-stage-title"), "Station 26");
    await key("PageDown");
    assert.equal(await page.textContent("#radio-stage-title"), "Station 25");
    await media(413);
    assert.equal(await selected(), "Radio:25");
    assert.equal(await page.textContent(".radio-card:focus .radio-number"), "25");
    await open(page, "live");
    await page.click('.result-row[data-value="Live:1"]');
    await key("0");
    assert.equal(await page.textContent("#player-title"), "Channel 25", "keep TV and radio history separate");
    assert.deepEqual(errors, []);
  } finally { await page.close(); }
}

async function radioKeys(browser) {
  const { page, errors, key, media } = await stationFixture(browser);
  try {
    await open(page, "radio");
    await page.click('.radio-card[data-value="Radio:1"]');
    await key("PageDown");
    assert.equal(await page.textContent("#radio-stage-title"), "Station 28", "wrap inside radio");
    await media(427);
    await page.waitForFunction(() => document.querySelector("#radio-stage-title").textContent === "Station 1");
    await key("1");
    await key("0");
    assert.equal(await page.textContent("#channel-zap-name"), "Station 10");
    await key("Enter");
    assert.equal(await page.textContent("#radio-stage-title"), "Station 10");
    await page.evaluate(() => { window.waitingForStation = "Station 11"; });
    await key("PageUp");
    assert.equal(await page.textContent("#radio-stage-title"), "Station 11");
    await key("0");
    assert.equal(await page.textContent("#radio-stage-title"), "Station 10", "recover the last audible station");
    await key("0");
    assert.equal(await page.textContent("#radio-stage-title"), "Station 1", "skip the failed attempt");
    await page.keyboard.down("PageUp");
    await media(413);
    await page.keyboard.up("PageUp");
    await page.waitForTimeout(720);
    assert.equal(await page.isVisible("#player"), false, "a pending tune cannot reopen a stopped player");
    assert.deepEqual(errors, []);
  } finally { await page.close(); }
}

async function radioResults(browser) {
  const { page, errors, key, media, selected } = await stationFixture(browser);
  try {
    await open(page, "radio");
    await page.click('.radio-card[data-value="Radio:1"]');
    await media(413);
    await key("/");
    await page.keyboard.type("station 2");
    await page.click('[data-cmd=search-key][data-value=done]');
    const cards = page.locator(".radio-card");
    const names = await cards.locator(".radio-card-title").allTextContents();
    assert.ok(names.length > 2 && names.length < 24, "use a filtered result set");
    assert.deepEqual(await cards.locator(".radio-number").allTextContents(), names.map((_, i) => String(i + 1)));
    const last = await cards.last().getAttribute("data-value");
    await cards.first().click();
    await key("0");
    assert.equal(await page.textContent("#radio-stage-title"), "Station 1");
    await key("PageUp");
    assert.equal(await page.textContent("#radio-stage-title"), names[0], "rejoin the results after a previous station outside them");
    await key("PageUp");
    assert.equal(await page.textContent("#radio-stage-title"), names[1]);
    await key("1");
    await key("Enter");
    assert.equal(await page.textContent("#radio-stage-title"), names[0]);
    await key("PageDown");
    assert.equal(await page.textContent("#radio-stage-title"), names.at(-1));
    await media(413);
    assert.equal(await selected(), last);
    assert.deepEqual(await cards.locator(".radio-card-title").allTextContents(), names);
    assert.deepEqual(errors, []);
  } finally { await page.close(); }
}

async function radioHistory(browser) {
  const sources = ["fixture", "second"].map((username, index) => ({
    id: index + 1, name: "Source " + (index + 1),
    source: { server: origin, username, password: "fixture" },
  }));
  const { page, key, errors, media } = await stationFixture(browser, {
    settings: { active_source: 1, sources },
    library: { last_radio: { kind: "radio", id: "4", title: "Station 4" } },
  });
  const change = async id => {
    await open(page, "settings");
    await page.click('[data-cmd=source-switch][data-value="' + id + '"]');
    await page.waitForSelector(".result-row");
    await open(page, "radio");
    await page.waitForSelector(".radio-card");
  };
  const recent = () => page.locator(".radio-card[data-recent]").getAttribute("data-value");
  try {
    await open(page, "radio");
    assert.equal(await recent(), "Radio:4", "retain a station saved before per-source history");
    await change(2);
    await page.reload();
    await chooseViewer(page);
    await page.waitForSelector(".result-row");
    await open(page, "radio");
    await page.waitForSelector(".radio-card");
    assert.equal(await page.locator(".radio-card[data-recent]").count(), 0, "migrate once before changing source");
    await change(1);
    assert.equal(await recent(), "Radio:4");
    await page.click('.radio-card[data-value="Radio:23"]');
    await media(413);
    await change(2);
    assert.equal(await page.locator(".radio-card[data-recent]").count(), 0, "same IDs in a different playlist");
    await page.click('.radio-card[data-value="Radio:5"]');
    await key("0");
    assert.equal(await page.textContent("#radio-stage-title"), "Station 5");
    await media(413);
    await page.reload();
    await chooseViewer(page);
    await page.waitForSelector(".result-row");
    await open(page, "radio");
    assert.equal(await recent(), "Radio:5");
    await change(1);
    assert.equal(await recent(), "Radio:23");
    await page.click(".radio-card[data-recent]");
    await key("0");
    assert.equal(await page.textContent("#radio-stage-title"), "Station 4");
    assert.deepEqual(errors, []);
  } finally { await page.close(); }
}

async function cancelTuning(browser) {
  const { page, errors, key, media, selected } = await stationFixture(browser);
  try {
    await open(page, "radio");
    await page.click('.radio-card[data-value="Radio:1"]');
    await key("3");
    await key("Escape");
    assert.equal(await page.isVisible("#channel-zap"), false, "Back cancels digits before dismissing controls");
    await key("4");
    await page.evaluate(() => {
      for (const hidden of [true, false]) {
        Object.defineProperty(document, "hidden", { configurable: true, value: hidden });
        document.dispatchEvent(new Event("visibilitychange"));
      }
    });
    await page.waitForTimeout(1200);
    assert.deepEqual(await page.evaluate(() => tunes), ["Station 1"], "a quick app switch cancels numeric entry");
    await media(413);
    await key("/");
    await page.keyboard.type("station 2");
    await page.click('[data-cmd=search-key][data-value=done]');
    await page.locator(".radio-card").first().click();
    await key("0");
    await media(413);
    assert.equal(await selected(), "Radio:1", "reveal a previous station outside the active filter");
    assert.equal(await page.inputValue("#search"), "");
    await open(page, "live");
    await page.click('.result-row[data-value="Live:1"]');
    await page.keyboard.down("PageUp");
    await key("Escape");
    await page.keyboard.up("PageUp");
    assert.equal(await page.isVisible("#player"), true, "Back cancels a held preview without leaving live TV");
    assert.equal(await page.textContent("#player-title"), "Channel 1");
    assert.deepEqual(errors, []);
  } finally { await page.close(); }
}

(async()=>{
  const browser=await chromium.launch({channel:process.env.BROWSER_CHANNEL});
  try {
    for(const test of [preferences,episode,liveBuffer,channelShortcuts,stationReturn,radioKeys,radioResults,radioHistory,cancelTuning]) {
      try { await test(browser); console.log(test.name,"passed"); }
      catch(error) {console.error(test.name,error);process.exitCode=1;}
    }
  } finally {await browser.close();}
})();
