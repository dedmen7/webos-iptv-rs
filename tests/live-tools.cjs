const { chromium } = require("playwright");
const assert = require("node:assert/strict");
const { fixture, chooseViewer, origin } = require("./search.cjs");

const feeds = {
  get_live_streams: ["Alpha HD", "Alpha FHD", "Bravo", "Charlie", "Delta", "Echo", "Foxtrot",
    "Golf", "Hotel", "India", "Juliet", "Kilo", "Alpha HD"].map((name, i) => ({
      name, stream_id: i + 1, epg_channel_id: i < 2 ? "ch1" : "ch" + (i + 1),
      stream_type: "live", category_id: "1",
    })),
};
const row = id => '.live-results .result-row[data-value="Live:' + id + '"]';
const cmd = (name, value) => '[data-cmd="' + name + '"]' +
  (value == null ? "" : '[data-value="' + value + '"]');
const press = async (page, ...keys) => {
  for (const key of keys) await page.keyboard.press(key);
};
const ready = async page => {
  await page.goto(origin);
  await chooseViewer(page);
  await page.waitForSelector(row(3));
};
const order = page => page.locator(".live-results .result-row").evaluateAll(
  rows => rows.map(row => Number(row.dataset.value.slice(5)))
);
async function channels(browser) {
  const { page, errors } = await fixture(browser, { feeds });
  await ready(page);
  await press(page, "ArrowRight", "ArrowUp");
  await page.waitForSelector(cmd("open-guide") + ":focus");
  await press(page, "ArrowLeft", "Enter");
  await page.waitForSelector(cmd("manage-tab","all") + ":focus");
  await press(page, "PageDown");
  await page.waitForSelector(cmd("manage-edit", 9) + ":focus");
  await press(page, "ArrowUp");
  await page.waitForSelector(cmd("manage-edit", 8) + ":focus");
  await page.click(cmd("manage-merge"));
  assert.equal(await page.getAttribute(cmd("manage-merge"),"aria-pressed"),"true");
  await press(page, "ArrowDown", "ArrowDown", "Enter");
  await page.waitForSelector(cmd("manage-play", 1) + ":focus");
  assert.deepEqual((await order(page)).slice(0, 3), [1,3,4]);
  assert.ok((await order(page)).includes(13), "an unrelated EPG ID must stay separate");
  await page.click(cmd("manage-quality"));
  assert.equal(await page.locator(cmd("manage-feed")).count(), 3);
  await press(page,"ArrowDown","ArrowDown","Enter");
  assert.deepEqual((await order(page)).slice(0, 3), [2,3,4]);
  await page.click(cmd("manage-shift","down"));
  assert.deepEqual((await order(page)).slice(0, 3), [3,2,4]);
  await page.click(cmd("manage-fields"));
  await page.fill("#channel-title","Evening");
  await page.fill("#channel-guide","ch-a");
  await page.fill("#channel-logo","not a URL");
  await page.click(cmd("manage-save"));
  assert.ok(await page.textContent("#channel-notice"));
  await page.fill("#channel-logo", origin + "/sample.png");
  await page.click(cmd("manage-save"));
  await page.waitForSelector(cmd("manage-fields") + ":focus");
  assert.equal(await page.textContent(row(2)+" .tile-title"),"Evening");
  assert.equal(await page.getAttribute(row(2),"data-epg-id"),"ch-a");
  await press(page, "Escape", "Escape");
  await page.waitForSelector(cmd("live-tools") + ":focus");
  await ready(page);
  assert.equal(await page.textContent(row(2)+" .tile-title"),"Evening");
  await page.click(cmd("live-tools"));
  await page.click(cmd("manage-edit",2));
  await page.click(cmd("manage-fields"));
  await page.fill("#channel-title","");
  await page.fill("#channel-guide","");
  await page.fill("#channel-logo","");
  await page.click(cmd("manage-save"));
  assert.equal(await page.textContent(row(2)+" .tile-title"), "Alpha FHD");
  await page.click(cmd("manage-hide"));
  assert.ok(!(await order(page)).includes(2));
  await page.click(cmd("manage-tab","hidden"));
  await page.click(cmd("manage-edit",2));
  await page.click(cmd("manage-hide"));
  assert.ok((await order(page)).includes(2));
  await press(page,"Escape");
  await ready(page);
  assert.deepEqual((await order(page)).slice(0,3),[3,2,4]);
  assert.deepEqual(errors,[]);
  await page.close();
}

async function shiftAfterHide(browser) {
  const { page, errors } = await fixture(browser, {
    feeds: { get_live_streams: feeds.get_live_streams.slice(0, 5) },
  });
  await ready(page);
  await page.click(cmd("live-tools"));
  await page.click(cmd("manage-edit", 2));
  await page.click(cmd("manage-shift", "down"));
  await page.click(cmd("manage-shift", "down"));
  assert.deepEqual(await order(page), [1,3,4,2,5]);
  await press(page, "Escape");
  await page.click(cmd("manage-edit", 1));
  await page.click(cmd("manage-hide"));
  assert.deepEqual(await order(page), [3,4,2,5]);
  await page.click(cmd("manage-edit", 2));
  await page.click(cmd("manage-shift", "up"));
  assert.deepEqual(await order(page), [3,2,4,5]);
  await ready(page);
  assert.deepEqual(await order(page), [3,2,4,5]);
  assert.deepEqual(errors, []);
  await page.close();
}

async function automaticFeed(browser) {
  const { page, errors } = await fixture(browser, { feeds });
  await mockPlayer(page);
  await ready(page);
  await page.click(cmd("live-tools"));
  await page.click(cmd("manage-merge"));
  await page.click(cmd("manage-edit", 1));
  await page.click(cmd("manage-quality"));
  await page.click(cmd("manage-feed", 2));
  assert.deepEqual((await order(page)).slice(0, 3), [2,3,4]);
  await page.click(cmd("manage-quality"));
  await page.click(cmd("manage-feed", ""));
  assert.deepEqual((await order(page)).slice(0, 3), [1,3,4]);
  assert.equal(await page.getAttribute(cmd("manage-play"), "data-value"), "1");
  await page.click(cmd("manage-play", 1));
  await page.waitForSelector("#player:not([hidden])");
  assert.equal(await page.textContent("#player-title"), "Alpha HD");
  assert.deepEqual(errors, []);
  await page.close();
}

async function shortTimeline(browser) {
  const {page, errors} = await fixture(browser, {feeds});
  const now = Math.floor(Date.now()/1000);
  const requests = [];
  await page.route("**/player_api.php?*action=get_short_epg*", route => {
    const id = new URL(route.request().url()).searchParams.get("stream_id");
    requests.push(Number(id));
    const epg_listings = ["Current", "Later"].map((name, i) => ({
      start_timestamp: now - 300 + 900*i,
      stop_timestamp: now + 600 + 900*i,
      title: Buffer.from(name + " " + id).toString("base64"),
    }));
    return route.fulfill({ json:{epg_listings} });
  });
  const stamp = time => new Date(time*1000).toISOString().slice(0,19).replace(/[^0-9]/g, "")+" +0000";
  const xml = '<tv><programme channel="ch1" start="' + stamp(now-600) +
    '" stop="' + stamp(now+600) + '"><title>Primary</title></programme></tv>';
  await page.route("**/xmltv.php?*", route => route.fulfill({contentType:"application/xml",body:xml}));
  await mockPlayer(page);
  await ready(page);
  await page.waitForFunction(() => document.querySelector(".live-results").textContent.includes("Current 3"));
  await page.click(cmd("open-guide"));
  const titles = (id,root=page) => root.locator('.guide-channel[data-value="'+id+'"] + .guide-track strong');
  await titles(1).filter({hasText:"Primary"}).waitFor();
  assert.deepEqual(await titles(1).allTextContents(), ["Primary","Later 1"]);
  assert.deepEqual(await titles(3).allTextContents(), ["Current 3","Later 3"]);
  await titles(3).last().click();
  assert.equal(await page.textContent(".guide-detail h2"), "Later 3");
  await page.click(cmd("live-guide-reminder"));
  assert.equal(await page.getAttribute(cmd("live-guide-reminder"), "aria-pressed"), "true");
  await press(page,"Escape");
  requests.length = 0;
  await press(page,"PageDown");
  await titles(12).last().waitFor({timeout:4000});
  assert.deepEqual(await titles(12).allTextContents(), ["Current 12","Later 12"]);
  assert.ok(requests.length <= 6 && requests.every(id=>id>=7 && id<=12));
  await page.click('.guide-channel[data-value="12"]');
  await page.waitForSelector("#player[data-live]");
  await press(page,"ArrowUp");
  await page.click("#live-guide-switch");
  const overlay = page.locator("#live-guide-content");
  await overlay.locator(".guide-programme").first().waitFor();
  assert.deepEqual(await titles(12,overlay).allTextContents(), ["Current 12","Later 12"]);
  assert.deepEqual(errors,[]);
  await page.close();
}

async function overlappingProgrammes(browser) {
  const {page,errors} = await fixture(browser, {feeds});
  const now = Math.floor(Date.now()/1000);
  const records = [
    ["Opening",-900,600], ["Opening",-780,720],
    ["Second",600,2000], ["Second",720,2700],
    ["Second",2700,3400], ["Second",2700,3400],
    ["Third",3300,4200],
  ];
  await page.route("**/player_api.php?*action=get_short_epg*", route => {
    const epg_listings = records.map(([title,start,stop])=>({
      title:Buffer.from(title).toString("base64"), start_timestamp:now+start, stop_timestamp:now+stop,
    }));
    return route.fulfill({json:{epg_listings}});
  });
  const stamp = offset => new Date((now+offset)*1000).toISOString().slice(0,19).replace(/[^0-9]/g, "")+" +0000";
  const xml = records.map(([title,start,stop]) => '<programme channel="ch1" start="' + stamp(start) +
    '" stop="' + stamp(stop) + '"><title>Full ' + title + '</title></programme>').join("");
  await page.route("**/xmltv.php?*", route=>route.fulfill({contentType:"application/xml",body:"<tv>"+xml+"</tv>"}));
  await ready(page);
  await page.waitForFunction(()=>document.querySelector(".live-results").textContent.includes("Opening"));
  await page.click(cmd("open-guide"));
  await page.getByText("Full Opening",{exact:true}).first().waitFor();
  for (const [id,prefix] of [[1,"Full "],[3,""]]) {
    const track = page.locator('.guide-channel[data-value="'+id+'"] + .guide-track');
    await track.locator("strong").first().waitFor();
    assert.equal(await track.locator("[aria-current=time]").count(),1);
    assert.deepEqual(await track.locator("strong").allTextContents(),
      ["Opening","Second","Second","Third"].map(name=>prefix+name));
    const slots = await track.locator("button").evaluateAll(tiles=>tiles.map(t=>({
      key:t.dataset.value, start:parseFloat(t.style.left), width:parseFloat(t.style.width),
    })));
    assert.deepEqual(slots.map(s=>s.key),[-780,720,2700,3300].map(offset=>id+":"+(now+offset)));
    assert.ok(slots.slice(1).every((s,i)=>s.start+0.002 >= slots[i].start+slots[i].width));
    await track.locator("[aria-current=time]").focus();
    await press(page,"ArrowRight","ArrowRight");
    assert.equal(await track.locator("button:focus").getAttribute("data-value"),slots[2].key);
  }
  assert.deepEqual(errors,[]);
  await page.close();
}

async function guide(browser) {
  const {page, errors} = await fixture(browser, {feeds});
  const now = Math.floor(Date.now()/1000);
  const stamp = time => new Date(time*1000).toISOString().slice(0,19).replace(/[^0-9]/g, "")+" +0000";
  const xml = Array.from({length: 10}, (_,i) =>
    '<programme channel="ch1" start="' + stamp(now-600 + i*900) + '" stop="' + stamp(now+300+i*900) +
    '"><title>Wave ' + i + '</title></programme>').join("");
  await page.route("**/xmltv.php?*",route => route.fulfill({ contentType:"application/xml",body:"<tv>"+xml+"</tv>" }));
  await ready(page);
  await page.click(cmd("open-guide"));
  await page.waitForSelector('.guide-programme[aria-current=time]');
  const clearance = await page.locator(".guide-track").first().evaluate(track => {
    const marker = track.querySelector(".guide-now-marker").getBoundingClientRect();
    const label = track.querySelector(".guide-programme[aria-current=time] .live-programme-time").getBoundingClientRect();
    return marker.height > 0 && marker.bottom <= label.top;
  });
  assert.ok(clearance, "the current time marker must not cover program text");
  await page.locator(".guide-programme[aria-current=time]").first().focus();
  await press(page,"ArrowRight","Enter");
  await page.waitForSelector(cmd("live-guide-reminder")+":focus");
  assert.equal(await page.textContent(".guide-detail h2"),"Wave 1");
  await press(page,"Enter");
  assert.equal(await page.getAttribute(cmd("live-guide-reminder"), "aria-pressed"),"true");
  await press(page,"Escape");
  await page.waitForSelector(".guide-programme[data-reminder]:focus");
  await press(page,"ArrowRight","ArrowRight","ArrowRight","ArrowRight","ArrowRight","ArrowRight","ArrowRight");
  await page.waitForSelector(".guide-programme:focus");
  assert.equal(await page.textContent(".guide-programme:focus strong"), "Wave 8");
  await press(page,"Escape");
  await page.click(cmd("live-tools"));
  await page.click(cmd("manage-tab","alerts"));
  const alert = n => cmd("manage-remove", "1:"+(now-600+n*900));
  assert.match(await page.textContent(alert(1)),/Wave 1/);
  await page.click(alert(1));
  assert.equal(await page.locator(cmd("manage-remove")).count(),0);
  await press(page,"Escape");
  await page.click(cmd("open-guide"));
  await page.waitForSelector(".guide-programme[aria-current=time]");
  await page.locator(".guide-programme[aria-current=time]").first().focus();
  for (let n = 1; n <= 3; n++) await press(page,"ArrowRight","Enter","Enter","Escape");
  await press(page,"Escape");
  await ready(page);
  await page.click(cmd("live-tools"));
  await page.click(cmd("manage-tab","alerts"));
  await press(page,"ArrowDown","ArrowDown");
  await page.waitForSelector(alert(2)+":focus");
  await page.evaluate(now => { Date.now=()=>(now+303)*1000; },now);
  await page.waitForSelector(".channel-alert",{timeout:8500});
  assert.match(await page.textContent(".channel-alert"), /Wave 1/);
  assert.equal(await page.locator(alert(1)).count(), 0, "expired alert leaves the open list");
  await page.waitForSelector(alert(2)+":focus");
  await press(page,"Enter");
  await page.waitForSelector(alert(3)+":focus");
  assert.equal(await page.locator(alert(2)).count(),0);
  assert.match(await page.textContent(alert(3)),/Wave 3/);
  await press(page, "Escape");
  await page.waitForSelector(".channel-alert");
  await page.locator("#sidebar-profile").evaluate(button => button.click());
  await page.waitForSelector("#viewer-screen");
  assert.equal(await page.locator(".channel-alert").count(), 0, "alerts do not leak across profiles");
  assert.deepEqual(errors,[]);
  await page.close();
}

async function mockPlayer(page) {
  await page.addInitScript(()=>{
    Object.defineProperties(HTMLVideoElement.prototype,{
      videoWidth:{get(){return 1280;}},videoHeight:{get(){return 720;}}
    });
    Object.defineProperties(HTMLMediaElement.prototype,{
      src:{get(){return this.testUrl || "";}, set(url){this.testUrl=url;}},
      currentSrc:{get(){return this.src;}},
      readyState:{get(){return 4;}},
      paused:{get(){return false;}},
      play:{value:async function(){await Promise.resolve();this.dispatchEvent(new Event("playing"));}},
      load:{value(){}},pause:{value(){}}
    });
  });
}

async function recent(browser) {
  const {page, errors} = await fixture(browser,{feeds});
  await mockPlayer(page);
  await ready(page);
  await page.click(row(3));
  await page.waitForSelector("#player:not([hidden])");
  await press(page,"PageUp");
  await page.waitForFunction(()=>document.querySelector("#player-title").textContent==="Charlie");
  await page.evaluate(() => window.dispatchEvent(new KeyboardEvent("keydown", { keyCode:413 })));
  await page.waitForSelector(row(3));
  await ready(page);
  await page.click(cmd("live-tools"));
  await page.click(cmd("manage-tab","recent"));
  assert.deepEqual(await page.locator("#channel-tools .channel-option").evaluateAll(
    list=>list.map(el=>el.dataset.value)
  ),["4","3"]);
  await press(page,"ArrowDown","ArrowDown","Enter");
  await page.waitForFunction(()=>document.querySelector("#player-title").textContent==="Bravo");
  assert.deepEqual(errors,[]);
  await page.close();
}

(async()=>{
  const browser=await chromium.launch({channel:process.env.BROWSER_CHANNEL});
  try {
    for(const test of [channels,shiftAfterHide,automaticFeed,guide,recent,shortTimeline,overlappingProgrammes]) {
      try { await test(browser); console.log(test.name,"passed"); }
      catch(error){console.error(test.name,error);process.exitCode=1;}
    }
  } finally {await browser.close();}
})();
