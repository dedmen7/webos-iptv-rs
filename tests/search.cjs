// Run after the web build with Playwright available to Node: node tests/search.cjs
const assert = require("node:assert/strict");
const path = require("node:path");
const { chromium } = require("playwright");

const origin = "https://host";
const categories = [{ category_id: "1", category_name: "Group A" }];
const titles = ["Orbit", "Orbit Two", "Orbit Three", "Orbit Four", "Orbit Five", "Orbit Six", "Orbit Seven"];
const movies = titles.map((name, index) => ({
  name,
  stream_id: 100 + index,
  category_id: "1",
  genre: index % 2 ? "Drama" : "Thriller",
  year: "2025",
  rating: "8.0",
  container_extension: "mp4",
}));
const responses = {
  get_live_categories: categories,
  get_live_streams: [{ stream_id: 1, name: "Wave 1", epg_channel_id: "ch1", category_id: "1", stream_type: "live" }],
  get_vod_categories: categories,
  get_vod_streams: [...movies, { ...movies[0], stream_id: 170, name: "Dutch - Drift" }],
  get_vod_info: { info: { plot: "A test story." } },
  get_series_categories: categories,
  get_series_info: { episodes: { "1": [{ id: "301", episode_num: 1 }] } },
  get_series: [{ series_id: 200, name: "Dutch - Orbit Again", category_id: "1" }],
};

async function fixture(browser, { beforeFeed, library, feeds = {}, settings = {}, locale } = {}) {
  const page = await browser.newPage({ viewport: { width: 1280, height: 720 }, locale });
  page.setDefaultTimeout(5000);
  const errors = [];
  page.on("pageerror", error => errors.push(error));
  await page.route("**/*", async route => {
    const url = new URL(route.request().url());
    if (url.origin !== origin) return route.abort();
    if (url.pathname === "/xmltv.php") {
      const now = Date.now();
      const stamp = offset => new Date(now + offset).toISOString().slice(0, 19).replace(/[^0-9]/g, "") + " +0000";
      return route.fulfill({
        contentType: "application/xml",
        body: `<tv><programme channel="ch1" start="${stamp(-60000)}" stop="${stamp(3600000)}">
          <title>Solar Garden</title></programme></tv>`,
      });
    }
    if (url.pathname === "/player_api.php") {
      const action = url.searchParams.get("action");
      if (beforeFeed) await beforeFeed(action, url);
      return route.fulfill({ json: feeds[action] || responses[action] || {} });
    }
    const filename = path.basename(url.pathname) || "index.html";
    if (!/^[\w.-]+\.(html|css|js|png|svg)$/.test(filename)) return route.abort();
    return route.fulfill({ path: path.join(__dirname, "..", "dist", filename) });
  });
  await page.addInitScript(({ server, library, settings }) => {
    if (library && !localStorage.getItem("iptv-rs.library")) localStorage.setItem("iptv-rs.library", JSON.stringify(library));
    if (!localStorage.getItem("iptv-rs.settings")) localStorage.setItem("iptv-rs.settings", JSON.stringify({
      ...settings, source: { server, username: "fixture", password: "fixture" },
    }));
  }, { server: origin, library, settings });
  return { page, errors };
}

async function chooseViewer(page) {
  await page.waitForSelector("#viewer-grid [aria-pressed=true]:focus");
  await page.keyboard.press("Enter");
  await page.waitForSelector("#viewer-screen", { state: "hidden" });
}

async function checkViewers(browser) {
  const filmKey = "f39a210b5d1ac46b:Movie:100";
  const requests = [];
  const { page, errors } = await fixture(browser, {
    library: {
      positions: { [filmKey]: 90 },
      recent: { [filmKey]: { kind: "movie", id: "100", title: "Orbit" } },
    },
    beforeFeed: action => requests.push(action),
  });
  const selected = () => page.evaluate(() => document.activeElement.dataset.value || document.activeElement.id);
  const press = async (...keys) => {
    for (const key of keys) await page.keyboard.press(key);
  };
  const names = page.locator("#viewer-grid [data-cmd=viewer-select]");
  const profile = page.locator("#watch-profile");
  const field = page.locator("#viewer-name");
  const movies = () => page.click('#navigation [data-value=movies]');
  const continueCards = page.locator('[data-cmd=continue-item]');
  await page.goto(origin);
  await page.waitForSelector("#viewer-grid [data-value=together]:focus");
  assert.equal(await page.title(), "SIERUS");
  const logos = page.locator(".viewer-brand img, #sidebar .brand img");
  assert.equal(await logos.evaluateAll(images => images.filter(img => img.naturalWidth > 0).length), 6);
  assert.deepEqual(await names.allTextContents(), ["Together", "Tom", "Partner"]);
  await press("/", "PageDown", "ArrowRight", "ArrowRight", "ArrowRight");
  assert.equal(await selected(), "kids");
  assert.equal(await page.textContent("#viewer-grid #viewer-kids"), "Kids");
  await press("ArrowRight");
  assert.equal(await selected(), "viewer-add");
  assert.equal(await page.isVisible("#search-keyboard"), false);
  assert.equal(await page.isVisible("#sidebar"), false);
  await press("Enter");
  await field.fill("Alpha");
  await press("Escape");
  assert.equal(await selected(), "viewer-add");
  await press("Enter");
  assert.equal(await field.inputValue(), "");
  for (const invalid of ["   ", " together ", "TOM", "Kids", " kinderen ", "Kinder", "ENFANTS"]) {
    await field.fill(invalid);
    await press("Enter");
    assert.ok(await page.isVisible("#viewer-error"));
    assert.equal(await selected(), "viewer-name");
  }
  assert.equal(await names.count(), 3);
  assert.deepEqual(requests, []);
  await field.fill("Alpha");
  await page.evaluate(() => {
    window.normalSet = Storage.prototype.setItem;
    Storage.prototype.setItem = function(key, data) {
      if (key === "iptv-rs.settings") throw new Error("storage full");
      return window.normalSet.call(this, key, data);
    };
  });
  await press("ArrowDown");
  assert.equal(await page.evaluate(() => document.activeElement.dataset.cmd), "viewer-save");
  await press("Enter");
  assert.equal(await field.inputValue(), "Alpha");
  assert.ok(await page.isVisible("#viewer-error"));
  assert.equal(await names.count(), 3);
  await page.evaluate(() => { Storage.prototype.setItem = window.normalSet; });
  await press("Enter");
  await page.waitForSelector(".result-row");
  const stored = await page.evaluate(() => localStorage.getItem("iptv-rs.settings"));
  assert.match(stored, /^sealed:/);
  assert.ok(!stored.includes("Alpha"));
  await movies();
  await profile.waitFor();
  assert.equal(await profile.textContent(), "Alpha");
  assert.equal(await continueCards.count(), 0);
  const loads = () => requests.filter(action => action === "get_vod_streams").length;
  const before = loads();
  await profile.click();
  await press("ArrowLeft", "ArrowLeft", "ArrowLeft", "Enter");
  assert.equal(await profile.textContent(), "Together");
  assert.equal(await continueCards.count(), 1);
  await profile.click();
  await page.click('#viewer-grid [data-value=local-1] .viewer-art');
  await page.click('[data-cmd=picker-select][data-value="Thriller"]');
  await page.click('[data-cmd=picker-select][data-value=save-genres]');
  assert.equal(await continueCards.count(), 0);
  assert.equal(loads(), before);
  const badge = page.locator("#recommended-titles .shelf-tag");
  await badge.waitFor();
  await profile.click();
  await page.click("#viewer-rename");
  await page.click("#viewer-grid [data-value=local-1]");
  await field.fill("Delta");
  await press("Enter","Escape");
  assert.match(await badge.textContent(), /Delta/);
  await profile.click();
  await page.click("#viewer-rename");
  await page.click("#viewer-grid [data-value=local-1]");
  await field.fill("Alpha");
  await press("Enter","Escape");
  assert.equal(loads(), before);
  await page.reload();
  await page.waitForSelector("#viewer-grid [data-value=local-1]:focus");
  assert.deepEqual(await names.allTextContents(), ["Together", "Tom", "Partner", "Alpha"]);
  await chooseViewer(page);
  await page.waitForSelector(".result-row");
  await movies();
  await profile.click();
  await page.click('[data-cmd=viewer-genres]');
  assert.equal(await page.getAttribute('#catalog-picker-options [data-value="Thriller"]', "aria-pressed"), "true");
  await press("Escape");
  await profile.click();
  assert.equal(await names.count(), 4);
  assert.equal(await page.locator("#viewer-add").count(), 0);
  assert.equal(await page.locator("#viewer-grid .viewer-tile").count(), 5);
  await press("ArrowRight", "ArrowRight");
  assert.equal(await selected(), "kids");
  await press("Escape");
  assert.equal(await selected(), "watch-profile");
  assert.deepEqual(errors, []);
  await page.close();
}

async function checkAddFromCatalog(browser) {
  const { page, errors } = await fixture(browser, {
    settings: { viewers: { legacy: false, names: {1: "Delta", 2: "Alpha"} } },
  });
  const selected = () => page.evaluate(() => document.activeElement.dataset.value || document.activeElement.id);
  const press = async (...keys) => { for (const key of keys) await page.keyboard.press(key); };
  const names = page.locator("#viewer-grid [data-cmd=viewer-select]");
  const profile = page.locator("#watch-profile");
  const field = page.locator("#viewer-name");
  const movies = () => page.click('#navigation [data-value=movies]');
  await page.goto(origin);
  await chooseViewer(page);
  await page.waitForSelector(".result-row");
  await movies();
  await profile.click();
  await page.click("#viewer-add");
  await field.fill("Beta");
  await page.evaluate(() => document.dispatchEvent(new CustomEvent("keyboardStateChange", {detail:{visibility:true}})));
  await press("ArrowDown","Enter");
  assert.equal(await selected(), "viewer-name");
  await page.evaluate(() => document.dispatchEvent(new CustomEvent("keyboardStateChange", {detail:{visibility:false}})));
  await page.click('[data-cmd=viewer-save]');
  await page.waitForSelector('#catalog-picker [data-value=save-genres]');
  await press("Escape");
  assert.equal(await profile.textContent(), "Beta");
  await profile.click();
  assert.equal(await names.count(), 4);
  assert.equal(await page.locator("#viewer-grid .viewer-tile").count(), 5);
  assert.equal(await page.locator("#viewer-add").count(), 0);
  await press("ArrowRight");
  assert.equal(await selected(), "kids");
  await press("Escape");
  assert.equal(await selected(), "watch-profile");
  await page.reload();
  await page.waitForSelector("#viewer-grid [data-value=local-3]:focus");
  assert.deepEqual(await names.allTextContents(), ["Together", "Delta", "Alpha", "Beta"]);
  assert.equal(await page.locator("#viewer-kids").count(), 1);
  assert.equal(await page.locator("#viewer-add").count(), 0);
  await press("ArrowLeft", "Enter");
  await page.waitForSelector(".result-row");
  await movies();
  assert.equal(await profile.textContent(), "Alpha");
  assert.deepEqual(errors, []);
  await page.close();
}

async function checkAccountMenu(browser) {
  const filmKey = "f39a210b5d1ac46b:Movie:100";
  const { page, errors } = await fixture(browser, {
    settings: { viewers: { legacy: true, names: {1: "Alex", 2: "Sam"} } },
    library: { positions: { [filmKey]: 90 }, recent: { [filmKey]: { kind: "movie", id: "100", title: "Orbit" } } },
  });
  const press = async (...keys) => { for (const key of keys) await page.keyboard.press(key); };
  const names = page.locator("#viewer-grid [data-cmd=viewer-select]");
  const input = page.locator("#viewer-name");
  await page.goto(origin);
  await page.waitForSelector("#viewer-grid [aria-pressed=true]:focus");
  await press("ArrowDown", "Enter", "Enter");
  await input.waitFor();
  assert.equal(await input.inputValue(), "Together");
  await input.fill("alex");
  await press("Enter");
  assert.ok(await page.isVisible("#viewer-error"));
  await input.fill("Group");
  await press("Enter");
  assert.deepEqual(await names.allTextContents(), ["Group", "Tom", "Partner", "Alex", "Sam"]);
  await page.click("[data-cmd=viewer-settings]");
  await page.waitForSelector("#source-name");
  await press("Escape");
  await page.waitForSelector("#viewer-grid [data-value=together]:focus");
  await chooseViewer(page);
  await page.waitForSelector(".result-row");
  await page.click("#sidebar-profile");
  await page.click("[data-cmd=viewer-rename]");
  await page.click("#viewer-grid [data-value=local-1]");
  assert.equal(await input.inputValue(), "Alex");
  await input.fill("Avery");
  await press("Enter", "Escape");
  await page.waitForSelector("#sidebar-profile:focus");
  assert.equal(await page.textContent("#sidebar-profile-name"), "Group");
  await press("Enter", "ArrowRight", "ArrowRight", "ArrowRight", "Enter");
  assert.equal(await page.textContent("#sidebar-profile-name"), "Avery");
  await page.click("#navigation [data-value=movies]");
  await page.waitForSelector("#watch-profile");
  assert.equal(await page.locator("[data-cmd=continue-item]").count(), 0);
  await page.click("#sidebar-profile");
  await page.click("#viewer-grid [data-value=together]");
  await page.waitForSelector("[data-cmd=continue-item]");
  await page.reload();
  await page.waitForSelector("#viewer-grid [data-value=together]:focus");
  assert.deepEqual(await names.allTextContents(), ["Group", "Tom", "Partner", "Avery", "Sam"]);
  assert.deepEqual(errors, []);
  await page.close();
}

async function checkBackupHistory(browser) {
  const large = await fixture(browser);
  await large.page.addInitScript(() => {
    const chunks = [];
    for (let n = 0; n < 26; n++) {
      const bytes = crypto.getRandomValues(new Uint8Array(65535));
      chunks.push(btoa(String.fromCharCode(...bytes)));
    }
    localStorage.setItem("iptv-rs.library",JSON.stringify({positions:{[chunks.join("")]:30}}));
  });
  await large.page.goto(origin);
  await large.page.click("#viewer-settings");
  assert.equal(await large.page.locator("#direct-send, #direct-receive").count(),0);
  await large.page.click("#backup-export");
  await large.page.waitForFunction(() => document.getElementById("phone-help").textContent !== "Preparing backup…");
  assert.match(await large.page.textContent("#phone-help"),/too large/i);
  assert.deepEqual(large.errors,[]);
  await large.page.close();
  const filmKey = "f39a210b5d1ac46b.local-1:Movie:100";
  const source = await fixture(browser, {
    settings: { viewers:{legacy:false,names:Object.fromEntries(Array.from({length:18},(_,i)=>[i+1, "Group " + (i+1)]))},
      watch_profile:"local-1", subdl:"fixture-source" },
    library: {
      positions: { [filmKey]: 90 },
      recent: { [filmKey]: { kind:"movie", id:"100", title:"Orbit" } },
      episode_subtitles: { [filmKey]: {external:{
        subtitle:{name:"Track 1 CC", language:"english",cc:true,download:{sidecar:origin+"/restored.srt"}},
        timing:{offset:1.5,auto:false,manual_choice:true},
      }} },
    }
  });
  const receiver = await fixture(browser, {settings:{subdl:"fixture-destination"}});
  const tv = receiver.page;
  await source.page.goto(origin);
  await source.page.click("#viewer-settings");
  const download = source.page.waitForEvent("download");
  await source.page.click("#backup-export");
  const file = await (await download).path();
  const recovery = await source.page.textContent("#phone-origin");
  await tv.addInitScript(() => {
    window.webOSSystem = {};
    Object.defineProperties(HTMLMediaElement.prototype,{
      canPlayType: { value: () => "" },
      src:{ get(){return this.testUrl || "";}, set(url){this.testUrl = url;} },
      readyState:{ get(){return 4;} }, duration:{get(){return 600;}},
      currentTime:{get(){return this.resumePoint || 0;}, set(time){this.resumePoint = time;}},
      play:{value:async function(){await Promise.resolve();this.dispatchEvent(new Event("playing"));}},
    });
  });
  await tv.route("**/restored.srt",route => route.fulfill({body:"1\n00:00:02,000 --> 00:00:06,000\nSaved line\n"}));
  await tv.goto(origin);
  await tv.click("#viewer-settings");
  const chooser = tv.waitForEvent("filechooser");
  await tv.click("#backup-import");
  await (await chooser).setFiles(file);
  await tv.fill("#backup-code",recovery);
  await tv.keyboard.press("Enter");
  await tv.waitForSelector("#phone-cancel:focus", {timeout: 1500});
  await tv.keyboard.press("ArrowRight");
  await tv.keyboard.press("Enter");
  await tv.waitForSelector("#viewer-grid [data-value=local-1]:focus");
  assert.equal(await tv.locator("[data-cmd=viewer-select]").count(),19,"older viewers are preserved on transfer");
  assert.equal(await tv.locator("#viewer-add").count(),0);
  await tv.click("#viewer-settings");
  assert.equal(await tv.inputValue("#source-subdl"),"fixture-destination");
  await tv.keyboard.press("Escape");
  await chooseViewer(tv);
  await tv.click("#navigation [data-value=movies]");
  await tv.waitForSelector("[data-cmd=continue-item]");
  await tv.click(".poster-grid > .tile");
  await tv.waitForSelector(".detail .plot");
  await tv.click("[data-cmd=watch]");
  await tv.evaluate(() => document.querySelector("video").dispatchEvent(new Event("loadedmetadata")));
  await tv.waitForFunction(() => document.querySelector("video").textTracks[0]?.cues?.length);
  assert.deepEqual(await tv.evaluate(() => {
    const video = document.querySelector("video");
    return [video.currentTime,video.textTracks[0].cues[0].startTime,video.textTracks[0].mode];
  }),[90,3.5,"showing"]);
  assert.deepEqual([...source.errors,...receiver.errors],[]);
  await source.page.close();
  await tv.close();
}

async function checkViewerRows(browser) {
  const names = Object.fromEntries(Array.from({ length: 18 }, (_, i) => [i+1, "Group " + (i+1)]));
  const { page, errors } = await fixture(browser, {
    settings: { viewers: { legacy: false, names }, watch_profile: "local-18" },
  });
  const selected = () => page.evaluate(() => document.activeElement.dataset.value || document.activeElement.id);
  const press = async (...keys) => {
    for (const key of keys) await page.keyboard.press(key);
  };
  await page.goto(origin);
  await page.waitForSelector("#viewer-grid [data-value=local-18]:focus");
  assert.equal(await page.locator("#viewer-grid [data-cmd=viewer-select]").count(), 19);
  assert.equal(await page.locator("#viewer-add").count(), 0);
  await press("ArrowRight");
  assert.equal(await selected(), "kids");
  await press("ArrowLeft");
  assert.equal(await selected(), "local-18");
  await press("Enter");
  await page.waitForSelector(".result-row");
  await page.click('#navigation [data-value=movies]');
  await page.click('#watch-profile');
  await press("ArrowUp","ArrowUp","ArrowUp");
  assert.ok(["together", "local-1","local-2", "local-3", "local-4", "local-5"].includes(await selected()));
  await press("ArrowDown","ArrowDown","ArrowDown");
  assert.equal(await selected(), "local-18");
  await press("ArrowDown");
  assert.equal(await page.locator("#viewer-tools button:focus").count(), 1);
  await press("ArrowUp", "ArrowRight");
  assert.equal(await selected(), "kids");
  await press("ArrowLeft");
  assert.equal(await selected(), "local-18");
  assert.equal(await page.locator("#viewer-add").count(), 0);
  await press("Escape");
  assert.equal(await selected(), "watch-profile");
  assert.deepEqual(errors, []);
  await page.close();
}

async function checkViewerWhileResuming(browser) {
  let release;
  const waiting = new Promise(resolve => { release = resolve; });
  const series = {kind:"series",id:"200",title:"Orbit Again"};
  const {page,errors} = await fixture(browser, {
    library: {series:{"f39a210b5d1ac46b:Series:200":{series,episode_id:"301",season:1,episode:1,finished:false}}},
    beforeFeed: action => action === "get_series_info" ? waiting : undefined,
  });
  await page.goto(origin);
  await chooseViewer(page);
  await page.click("#navigation [data-value=series]");
  await page.click("[data-cmd=continue-item]");
  await page.waitForSelector(".detail");
  await page.click("#sidebar-profile");
  const ready = page.waitForResponse(response => new URL(response.url()).searchParams.get("action") === "get_series_info");
  release();
  await ready;
  await page.waitForTimeout(300);
  assert.ok(await page.isVisible("#viewer-screen"),"late episode data must not start playback behind the chooser");
  assert.equal(await page.isVisible("#player"),false);
  await page.keyboard.press("Escape");
  await page.waitForSelector("#sidebar-profile:focus");
  await page.keyboard.press("ArrowRight");
  await page.waitForSelector("[data-cmd=episode]");
  assert.deepEqual(errors,[]);
  await page.close();
}

async function checkHeldChannel(browser) {
  const channels = Array.from({length: 18}, (_, i) => ({
    ...responses.get_live_streams[0], stream_id: i + 1, name: "Wave " + (i + 1), epg_channel_id: "ch" + (i + 1),
  }));
  const { page, errors } = await fixture(browser, { feeds: { get_live_streams: channels } });
  // Leave the decoder waiting for data while the viewer changes channels.
  const opened = [];
  await page.route("**/live/**", route => {
    opened.push(Number(path.basename(route.request().url()).split(".")[0]));
  });
  const press = key => page.keyboard.press(key);
  await page.goto(origin);
  await chooseViewer(page);
  await page.click('.result-row[data-value="Live:1"]');
  await page.waitForTimeout(100);
  assert.deepEqual(opened.splice(0), [1]);
  for (let i = 0; i < 8; i++) {
    await page.keyboard.down("PageUp");
    await page.waitForTimeout(i === 0 ? 420 : 60);
  }
  assert.equal(await page.textContent("#channel-zap-name"), "Wave 9");
  await page.keyboard.up("PageUp");
  await page.waitForTimeout(330);
  assert.deepEqual(opened.splice(0), [9], "only tune the final channel");
  await page.keyboard.down("PageDown");
  await press("ArrowUp");
  await page.keyboard.up("PageDown");
  await page.waitForSelector(".quick-channel:focus");
  await press("Escape");
  await page.waitForTimeout(720);
  assert.deepEqual(opened, [], "opening the guide cancels the queued switch");
  await page.evaluate(() => window.dispatchEvent(new KeyboardEvent("keydown", { keyCode: 428 })));
  await page.waitForFunction(() => document.getElementById("player-title").textContent === "Wave 8");
  await page.waitForTimeout(70);
  assert.deepEqual(opened.splice(0), [8], "remotes without keyup still work");
  await press("Escape");
  await page.waitForSelector("#app:not([hidden])");
  await page.waitForTimeout(650);
  assert.deepEqual(opened, [], "Back must not reopen the stopped stream");
  await page.focus('.result-row[data-value="Live:7"]');
  await page.waitForTimeout(650);
  assert.deepEqual(opened, [7], "new focus enables preloading again");
  assert.deepEqual(errors, []);
  await page.close();
}

async function checkCatalogRecovery(browser) {
  for (const [view, action] of [["movies", "get_vod_streams"], ["series", "get_series"]]) {
    const { page, errors } = await fixture(browser);
    let attempts = 0;
    await page.route("**/player_api.php?*", route => {
      const params = new URL(route.request().url()).searchParams;
      if (params.get("action") === action && !params.has("category_id") && ++attempts === 1) {
        return view === "movies" ? route.fulfill({ status: 503 }) : route.abort();
      }
      return route.fallback();
    });
    await page.goto(origin);
    await chooseViewer(page);
    await page.click('#navigation [data-value="' + view + '"]');
    await page.waitForSelector(".poster-grid .tile", {timeout: 3000});
    assert.equal(attempts, 2, "recover without changing tabs");
    assert.deepEqual(errors, []);
    await page.close();
  }
}

async function checkCatalogInterrupted(browser) {
  const key = "f39a210b5d1ac46b:Movie:100";
  const { page, errors } = await fixture(browser, {
    library: {
      positions: { [key]: 90 },
      recent: { [key]: { kind: "movie", id: "100", title: "Orbit", extension: "mp4" } },
    },
  });
  const partial = Array.from({length: 1000}, (_, i) => ({...movies[0], stream_id: 500 + i, name: "Partial " + i}));
  let release, attempts = 0;
  const waiting = new Promise(resolve => { release = resolve; });
  await page.route("**/player_api.php?*", async route => {
    const params = new URL(route.request().url()).searchParams;
    if (params.get("action") !== "get_vod_streams") return route.fallback();
    if (params.has("category_id")) return route.fulfill({ json: [] });
    if (++attempts === 1) return route.fulfill({ body: JSON.stringify(partial).slice(0, -1) });
    await waiting;
    return route.fallback();
  });
  await page.goto(origin);
  await chooseViewer(page);
  await page.click('#navigation [data-value=movies]');
  await page.click('[data-cmd=catalog-section][data-value=all]');
  const stale = page.locator('.tile[data-value="Movie:500"]');
  await stale.waitFor();
  await stale.waitFor({state: "detached", timeout: 2500});
  release();
  await page.waitForSelector('.tile[data-value="Movie:100"]');
  assert.equal(attempts, 2);
  assert.equal(await stale.count(), 0);
  assert.deepEqual(errors, []);
  await page.close();
}

async function checkCatalogRejected(browser) {
  for (const status of [403, 429]) {
    const { page, errors } = await fixture(browser);
    let attempts = 0;
    await page.route("**/player_api.php?*", route => {
      const params = new URL(route.request().url()).searchParams;
      if (params.get("action") === "get_series" && !params.has("category_id") && ++attempts === 1) {
        return route.fulfill({ status });
      }
      return route.fallback();
    });
    await page.goto(origin);
    await chooseViewer(page);
    await page.click('#navigation [data-value=series]');
    await page.waitForSelector('[data-cmd=catalog-retry]');
    assert.equal(attempts, 1, "do not retry HTTP " + status);
    await page.click('#navigation [data-value=live]');
    await page.click('#navigation [data-value=series]');
    await page.waitForSelector(".poster-grid .tile");
    assert.equal(attempts, 2);
    assert.deepEqual(errors, []);
    await page.close();
  }
}

function fullCatalogRequest(page, action) {
  return page.waitForRequest(request => {
    const params = new URL(request.url()).searchParams;
    return params.get("action") === action && !params.has("category_id");
  });
}

async function checkResumeDuringLoad(browser) {
  for (const [view, action] of [["movies", "get_vod_streams"], ["series", "get_series"]]) {
    const movieKey = "f39a210b5d1ac46b:Movie:100";
    const seriesKey = "f39a210b5d1ac46b:Series:200";
    let release;
    const pending = new Promise(resolve => { release = resolve; });
    let requests = 0;
    const { page, errors } = await fixture(browser, {
      library: {
        positions: { [movieKey]: 90, "f39a210b5d1ac46b:Episode:301": 110 },
        recent: { [movieKey]: { kind: "movie", id: "100", title: "Orbit", extension: "mp4" } },
        series: { [seriesKey]: { series: {kind: "series", id: "200", title: "Orbit Again"}, episode_id: "301", season: 1, episode: 1, finished: false } },
      },
      beforeFeed: (name, url) => {
        if (name === action && !url.searchParams.has("category_id") && ++requests === 1) return pending;
      },
    });
    await page.addInitScript(() => {
      Object.defineProperties(HTMLMediaElement.prototype, {
        play: { value: async function () { await Promise.resolve(); this.dispatchEvent(new Event("playing")); } },
        load: { value() {} }, duration: { get() { return 600; } },
        currentTime: { get() { return this.pos || 0; }, set(value) { this.pos = value; } },
      });
    });
    await page.goto(origin);
    await chooseViewer(page);
    const requested = fullCatalogRequest(page, action);
    await page.click('#navigation [data-value="' + view + '"]');
    await requested;
    const card = page.locator('#continue-watching [data-cmd=continue-item]').first();
    await card.waitFor({ timeout: 1500 });
    await page.keyboard.press("ArrowRight");
    await page.keyboard.press("ArrowDown");
    assert.ok(await card.evaluate(node => document.activeElement === node));
    await page.keyboard.press("Enter");
    await page.waitForSelector("#player:visible");
    await page.evaluate(() => document.querySelector("video").dispatchEvent(new Event("loadedmetadata")));
    assert.equal(await page.evaluate(() => document.querySelector("video").currentTime), view === "movies" ? 90 : 110);
    await page.click("#player-back");
    await page.waitForSelector(".poster-grid .tile");
    release();
    await page.waitForTimeout(150);
    assert.equal(requests, 2);
    assert.equal(await page.locator('#continue-watching [data-cmd=continue-item]:focus').count(), 1);
    assert.deepEqual(errors, []);
    await page.close();
  }
}

async function checkResumeRail(browser) {
  const library = { recent: {}, positions: {} };
  for (let i = 0; i < 16; ++i) {
    const key = "f39a210b5d1ac46b:Movie:" + (100 + i);
    library.recent[key] = { kind: "movie", id: String(100 + i), title: "Orbit " + (100 + i), extension: "mp4" };
    library.positions[key] = 90;
  }
  let release;
  const gate = new Promise(resolve => { release = resolve; });
  const { page, errors } = await fixture(browser, {
    library, settings: { watch_genres: { partner: [], together: [] } },
    beforeFeed: action => action === "get_vod_streams" ? gate : undefined,
  });
  const cards = page.locator("#continue-watching [data-cmd=continue-item]");
  await page.goto(origin);
  await chooseViewer(page);
  await page.click('#navigation [data-value=movies]');
  await page.click('#navigation [data-value=movies]');
  const visible = await cards.count();
  assert.ok(visible > 0 && visible < 16);
  await cards.last().focus();
  await page.keyboard.press("ArrowRight");
  assert.equal(await page.evaluate(() => document.activeElement.dataset.value), "Movie:" + (100 + visible));
  for (const profile of ["partner", "together"]) {
    await page.click("#sidebar-profile");
    await page.click('#viewer-grid [data-value=' + profile + ']');
    assert.equal(await cards.count(), profile === "partner" ? 0 : visible);
  }
  release();
  await page.waitForSelector("#search-results .pagination");
  assert.deepEqual(errors, []);
  await page.close();
}

async function checkResumeCache(browser) {
  const key = "f39a210b5d1ac46b:Movie:100";
  const { page, errors } = await fixture(browser, {
    library: {
      positions: { [key]: 90 },
      recent: { [key]: { kind: "movie", id: "100", title: "Orbit", extension: "mp4" } },
    },
  });
  await page.addInitScript(() => {
    const encrypt = SubtleCrypto.prototype.encrypt;
    SubtleCrypto.prototype.encrypt = async function (params, ...args) {
      if (params.additionalData && new TextDecoder().decode(params.additionalData).endsWith(":batch-index")) {
        await new Promise(resolve => { window.releaseIndex = resolve; });
      }
      return encrypt.call(this, params, ...args);
    };
    const put = IDBObjectStore.prototype.put;
    IDBObjectStore.prototype.put = function (value, key) {
      if (String(key).endsWith(":batch-index")) {
        this.transaction.addEventListener("complete", () => { window.indexSaved = true; });
      }
      return put.call(this, value, key);
    };
  });
  await page.route("**/movie/**", () => {});
  await page.goto(origin);
  await chooseViewer(page);
  await page.click('#navigation [data-value=movies]');
  await page.waitForFunction(() => !!window.releaseIndex);
  await page.click("#continue-watching [data-cmd=continue-item]");
  await page.waitForSelector("#player:visible");
  await page.evaluate(() => window.releaseIndex());
  await page.waitForFunction(() => window.indexSaved, null, {timeout: 1500});
  assert.deepEqual(errors, []);
  await page.close();
}

async function checkDashboard(browser) {
  const film = { kind: "movie", id: "100", title: "Orbit" };
  const series = { kind: "series", id: "200", title: "Orbit Again" };
  // Stable source fingerprint of the synthetic account above.
  const key = "f39a210b5d1ac46b";
  const movieKey = key + ":Movie:100";
  const seriesKey = key + ":Series:200";
  const releases = {};
  const wait = new Map(["get_vod_streams", "get_series", "get_series_info"].map(action =>
    [action, new Promise(resolve => { releases[action] = resolve; })]));
  const { page, errors } = await fixture(browser, {
    library: {
      positions: { [movieKey]: 90 },
      recent: { [movieKey]: film },
      series: { [seriesKey]: { series, episode_id: "301", season: 1, episode: 1, finished: true } },
    },
    beforeFeed: (action, url) => !url.searchParams.has("category_id") && wait.get(action),
  });
  const tab = name => page.locator('#navigation [data-value="' + name + '"]');
  const loader = page.locator("#catalog-loading");
  const cards = page.locator("#content .continue-card:not([data-cmd=continue-item]), #content .tile, #hero-spotlight");
  await page.goto(origin);
  await chooseViewer(page);
  await page.locator('[data-value="Live:1"]').first().waitFor();
  for (const [view, action] of [["movies", "get_vod_streams"], ["series", "get_series"]]) {
    const requested = fullCatalogRequest(page, action);
    await tab(view).click();
    await requested;
    assert.equal(await cards.count(), 0, "no temporary rows before " + view + " is ready");
    const resume = page.locator("#continue-watching [data-cmd=continue-item]").first();
    assert.equal(await resume.count(), 1, "local progress is available while waiting for " + view);
    assert.ok(await loader.isVisible());
    assert.equal(await loader.getAttribute("role"), "status");
    assert.equal(await page.evaluate(() => document.activeElement.dataset.value), view);
    if (view === "movies") {
      await page.keyboard.press("/");
      await page.keyboard.type("orbi");
      await page.locator("#search-keyboard-results button").first().waitFor();
      await page.keyboard.press("Escape");
      await page.evaluate(() => new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve))));
      assert.equal(await page.locator("#sidebar[data-open]").count(), 0, "a stationary pointer must not reopen the sidebar");
      await page.keyboard.press("Escape");
      assert.ok(await loader.isVisible());
      await tab("live").click();
      assert.equal(await loader.count(), 0);
      await tab(view).click();
      assert.ok(await loader.isVisible());
    }
    await resume.focus();
    const before = await resume.boundingBox();
    releases[action]();
    await page.waitForSelector("#search-results .pagination");
    assert.equal(await resume.evaluate(card => card === document.activeElement), true);
    assert.equal((await resume.boundingBox()).y, before.y, "the focused row stays still when titles arrive");
    assert.equal(await loader.count(), 0);
    assert.equal(await page.locator("#search-results > :first-child [data-cmd=continue-item]").count(), 1);
  }
  // An episode check may finish after the viewer has selected a card.
  const card = page.locator('[data-cmd=continue-item]').first();
  await card.focus();
  const saved = await page.evaluate(() => localStorage.getItem("iptv-rs.library"));
  releases.get_series_info();
  await page.waitForFunction(before => localStorage.getItem("iptv-rs.library") !== before, saved);
  assert.ok(await page.evaluate(() => document.activeElement.dataset.cmd === "continue-item"));
  await tab("movies").click();
  assert.equal(await loader.count(), 0);
  await tab("series").click();
  assert.equal(await loader.count(), 0);
  assert.equal(await card.count(), 0);
  assert.deepEqual(errors, []);
  await page.close();
}

async function checkDashboardError(browser) {
  const { page, errors } = await fixture(browser);
  let failed = true, attempts = 0;
  await page.route("**/player_api.php?*", route => {
    const params = new URL(route.request().url()).searchParams;
    if (params.get("action") === "get_vod_streams") {
      if (!params.has("category_id")) attempts++;
      if (failed) return route.fulfill({ status: 503, body: "" });
    }
    return route.fallback();
  });
  await page.goto(origin);
  await chooseViewer(page);
  await page.locator('[data-value="Live:1"]').first().waitFor();
  await page.click('#navigation [data-value="movies"]');
  await page.waitForSelector("#search-results .empty");
  assert.equal(await page.locator("#catalog-loading").count(), 0);
  const failure = await page.textContent("#search-results .empty");
  for (const section of ["all", "latest", "top-rated", "home"]) {
    await page.click('[data-cmd=catalog-section][data-value="' + section + '"]');
    assert.deepEqual(await page.locator("#search-results .empty").allTextContents(), [failure]);
  }
  assert.equal(attempts, 2);
  failed = false;
  await page.focus('[data-cmd=catalog-retry]');
  await page.keyboard.press("Enter");
  await page.waitForSelector(".poster-grid .tile");
  assert.equal(attempts, 3);
  assert.equal(await page.locator("[data-cmd=catalog-retry]").count(), 0);
  await page.keyboard.press("Escape");
  await page.locator('[data-value="Live:1"]').first().waitFor();
  assert.deepEqual(errors, []);
  await page.close();
}

async function checkSearch(browser) {
  let feeds = 0;
  let releaseSeries;
  const loading = new Promise(resolve => { releaseSeries = resolve; });
  const { page, errors } = await fixture(browser, {
    beforeFeed: async action => {
      if (action === "get_series" || action === "get_vod_streams") feeds++;
      if (action === "get_series") await loading;
    },
  });
  const keys = async (...sequence) => {
    for (const key of sequence) await page.keyboard.press(key);
  };
  const focus = () => page.evaluate(() => {
    const active = document.activeElement;
    return active.id || active.dataset.value || active.dataset.cmd;
  });
  const results = page.locator("#search-keyboard-results button");
  const visible = page.locator("#search-results .tile");
  const right = "ArrowRight";
  const up = "ArrowUp";
  const down = "ArrowDown";
  const back = "Escape";
  const ok = "Enter";

  await page.goto(origin);
  await chooseViewer(page);
  await page.locator('[data-value="Live:1"]').first().waitFor();
  await page.click('#navigation [data-value="movies"]');
  await page.waitForSelector("#category");
  assert.equal(await page.locator(".shelf-more, [data-cmd=open-collection]").count(), 0);
  await keys(down);
  assert.equal(await focus(), "home");
  await keys(right);
  assert.equal(await focus(), "evening-open");
  await keys(right);
  assert.equal(await focus(), "category");
  await keys(ok, right);
  assert.equal(await page.locator("#catalog-picker-options [aria-pressed=true]").count(), 1);
  await keys(back, "/");
  assert.equal(await focus(), "A");
  await keys("ArrowLeft");
  assert.equal(await focus(), "A");
  await keys(down, down, down, down, down, down, down);
  assert.equal(await focus(), "done");
  await keys(up, up, up, up, up, up, up, up, down);
  assert.equal(await focus(), "A");
  await page.evaluate(() => {
    window.updates = 0;
    new MutationObserver(list => { window.updates += list.length; })
      .observe(document.querySelector("#content"), { childList: true, subtree: true });
  });
  await page.keyboard.type("orbi");
  assert.equal(await page.evaluate(() => window.updates), 0);
  assert.equal(await results.count(), 6);
  await keys(right, right, right, right, right, right, down);
  assert.equal(await focus(), "Movie:101");
  await keys(right);
  assert.equal(await focus(), "Movie:101");
  await keys("ArrowLeft");
  assert.equal(await focus(), "F");
  await keys(up, right, ok);
  assert.equal(await focus(), "series");
  assert.equal(await results.count(), 0);
  await keys("t");
  releaseSeries();
  await results.first().waitFor();
  assert.equal(await results.count(), 1);
  assert.equal(await results.first().getAttribute("data-value"), "Series:200");
  assert.equal(await focus(), "series");
  assert.equal(await page.inputValue("#search"), "orbit");
  await keys("ArrowLeft", ok);
  await results.first().waitFor();
  await page.click('[data-cmd=search-key][data-value=done]');
  assert.equal(await visible.count(), 7);
  assert.equal(await focus(), "Movie:100");
  await keys(ok);
  await page.waitForSelector(".detail");
  await keys(back);
  assert.equal(await focus(), "Movie:100");
  await keys(back);
  await page.click('[data-cmd=catalog-section][data-value="top-rated"]');
  await page.waitForSelector(".collection-bar");
  await page.click("#category");
  await page.click('[data-cmd=picker-select][data-value="genre:Thriller"]');
  assert.match(await page.textContent(".collection-title"), /Thriller/);
  assert.equal(await page.getAttribute('[data-cmd=catalog-section][data-value="top-rated"]', "aria-pressed"), "true");
  assert.equal(await visible.count(), 4);
  await keys(back);
  assert.equal(await page.locator(".collection-bar").count(), 0);
  assert.equal(await visible.count(), 4);
  await keys("/");
  await page.keyboard.type("orbit");
  assert.equal(await results.count(), 4);
  await page.keyboard.type("xyz");
  assert.equal(await results.count(), 0);
  await keys(back, back, back);
  await page.waitForSelector("#hero-spotlight");
  // Switching between two complete catalogs must not read the encrypted batches again.
  await page.evaluate(() => {
    window.catalogReads = 0;
    const get = IDBObjectStore.prototype.get;
    IDBObjectStore.prototype.get = function (key) {
      if (String(key).includes(":batch")) window.catalogReads++;
      return get.apply(this, arguments);
    };
  });
  const switchTab = async (tab, id) => {
    await page.click('#navigation [data-value="' + tab + '"]');
    await page.waitForSelector('#search-results .tile[data-value="' + id + '"]');
    await page.waitForSelector("#search-results .pagination");
  };
  await switchTab("series", "Series:200");
  await switchTab("movies", "Movie:100");
  assert.equal(await page.evaluate(() => window.catalogReads), 0);
  assert.equal(await visible.count(), 7);

  // Dropping the warm catalogs must preserve the language fallback and all source titles.
  const before = feeds;
  await page.click('#navigation [data-value="live"]');
  await switchTab("series", "Series:200");
  assert.equal(await visible.count(), 1);
  await switchTab("movies", "Movie:100");
  assert.equal(await visible.count(), 7);
  assert.ok(await page.evaluate(() => window.catalogReads > 0));
  // Enter settings before the filtered catalog has finished restoring in the background.
  await page.click('#navigation [data-value="live"]');
  await page.evaluate(() => {
    const decrypt = crypto.subtle.decrypt;
    crypto.subtle.decrypt = async function (algorithm, ...args) {
      const data = await decrypt.call(this, algorithm, ...args);
      if (new TextDecoder().decode(algorithm.additionalData).includes(":batch:")) {
        crypto.subtle.decrypt = decrypt;
        requestAnimationFrame(() => { window.restored = true; });
      }
      return data;
    };
    document.querySelector('#navigation [data-value="movies"]').click();
    document.querySelector('#navigation [data-value="settings"]').click();
  });
  await page.waitForFunction(() => window.restored);
  await page.click('[data-cmd=english-vod][aria-pressed=true]');
  await page.waitForSelector('[data-cmd=english-vod][aria-pressed=false]');
  await switchTab("movies", "Movie:170");
  assert.equal(await visible.count(), 8);
  assert.equal(feeds, before);

  await page.click('#navigation [data-value="live"]');
  await page.click('[data-cmd="open-guide"]');
  await page.waitForSelector(".guide-programme");
  await keys("/");
  await page.keyboard.type("solar");
  assert.equal(await results.count(), 1);
  assert.match(await results.first().textContent(), /Solar Garden/);
  await results.first().click();
  await page.waitForSelector(".guide-detail");
  assert.match(await page.textContent(".guide-detail"), /Solar Garden/);
  await keys(back, "/");
  await keys("Shift+Tab");
  assert.equal(await focus(), "search");
  await keys("Home", "Delete", "s", ok);
  assert.equal(await page.locator(".guide-result-tile").count(), 1);
  await switchTab("movies", "Movie:100");
  await switchTab("series", "Series:200");
  await page.evaluate(() => {
    const now = Date.now;
    Date.now = () => now() + 13 * 3600000;
  });
  const refresh = page.waitForRequest(request =>
    new URL(request.url()).searchParams.get("action") === "get_vod_streams");
  await page.click('#navigation [data-value="movies"]');
  await refresh;
  assert.deepEqual(errors, []);
}

async function checkSidebar(browser) {
  const requests = [];
  let releaseDetails;
  const details = new Promise(resolve => { releaseDetails = resolve; });
  const { page, errors } = await fixture(browser, {
    feeds: { get_live_streams: Array.from({ length: 28 }, (_, i) => ({
      ...responses.get_live_streams[0], name: "Wave " + (i + 1), stream_id: i + 1,
    })) },
    beforeFeed: action => {
      requests.push(action);
      if (action === "get_vod_info") return details;
    },
  });
  const press = async (...keys) => {
    for (const key of keys) await page.keyboard.press(key);
  };
  const current = () => page.evaluate(() => document.activeElement.id || document.activeElement.dataset.value);
  const rail = page.locator("#sidebar");
  const isOpen = () => rail.evaluate(el => el.hasAttribute("data-open"));
  const screen = () => page.locator("#navigation [aria-current=page]").getAttribute("data-value");
  const tab = view => page.locator('#navigation [data-value="' + view + '"]');
  await page.goto(origin);
  await chooseViewer(page);
  await page.waitForSelector(".pagination");
  await page.locator(".result-row").first().focus();
  await press("ArrowRight");
  const secondPage = await current();
  assert.equal(secondPage, "Live:25");
  await press("ArrowLeft");
  assert.equal(await isOpen(), true);
  await press("ArrowRight");
  assert.equal(await current(), secondPage);
  await press("PageUp");
  assert.equal(await current(), "Live:1");
  await press("PageDown");
  assert.equal(await current(), secondPage);
  await press("ArrowLeft");
  assert.equal(await current(), "live");
  assert.equal(await isOpen(), true);
  await press("ArrowUp");
  assert.equal(await current(), "search-keys");
  await press("Enter");
  await page.waitForSelector("#search-keyboard:not([hidden])");
  assert.equal(await isOpen(), false);
  await press("Escape", "ArrowLeft", "ArrowDown", "ArrowDown", "ArrowDown");
  assert.equal(await current(), "movies");
  assert.equal(await screen(), "live");
  await press("Enter");
  await page.waitForSelector("#hero-spotlight");
  assert.equal(await screen(), "movies");
  assert.equal(await isOpen(), false);
  await page.click('[data-cmd="catalog-section"][data-value="all"]');
  const first = page.locator(".poster-grid > .tile").first();
  await first.focus();
  await page.mouse.move(670, 400);
  const left = (await first.boundingBox()).x;
  const feeds = () => requests.filter(q => q === "get_series" || q === "get_vod_streams").length;
  const before = feeds();
  await press("ArrowRight", "ArrowLeft");
  assert.equal(await current(), "Movie:100");
  assert.equal(await isOpen(), false);
  await press("ArrowLeft", "ArrowDown");
  assert.equal(await current(), "series");
  assert.equal(await isOpen(), true);
  assert.equal((await first.boundingBox()).x, left);
  assert.equal(await screen(), "movies");
  await press("ArrowRight");
  assert.equal(await current(), "Movie:100");
  await press("ArrowLeft", "ArrowDown", "Escape");
  assert.equal(await current(), "Movie:100");
  assert.equal(await isOpen(), false);
  assert.equal(feeds(), before);
  await press("Enter");
  await page.locator('[data-cmd="watch"]').focus();
  await press("ArrowLeft");
  assert.equal(await isOpen(), true);
  releaseDetails();
  await page.waitForSelector(".detail .plot");
  await press("ArrowRight");
  assert.equal(await page.evaluate(() => document.activeElement.dataset.cmd), "watch");
  await press("Escape");
  assert.equal(await current(), "Movie:100");
  await tab("series").hover();
  assert.equal(await isOpen(), true);
  await press("Escape");
  assert.equal(await isOpen(), false);
  assert.equal(await current(), "Movie:100");
  assert.equal(await page.locator('[data-cmd=catalog-section][data-value=all]').getAttribute("aria-pressed"), "true");
  await page.mouse.move(670, 400);
  await press("ArrowLeft", "ArrowDown", "Enter");
  await page.waitForSelector(".poster-grid");
  assert.equal(await screen(), "series");
  assert.equal(await isOpen(), false);
  await tab("movies").hover();
  assert.equal(await isOpen(), true);
  await page.mouse.move(670, 400);
  assert.equal(await isOpen(), false);
  await tab("movies").click();
  assert.equal(await isOpen(), false);
  await page.locator("#category").focus();
  await press("ArrowLeft");
  assert.equal(await current(), "evening-open");
  await press("ArrowLeft");
  assert.equal(await current(), "home");
  await press("ArrowLeft", "ArrowDown", "ArrowDown", "ArrowDown");
  assert.equal(await current(), "sidebar-profile");
  await press("ArrowDown");
  assert.equal(await current(), "settings");
  await press("Enter");
  assert.equal(await screen(), "settings");
  assert.equal(await page.locator("#search-keys").isVisible(), false);
  await tab("settings").focus();
  await press("ArrowLeft", "ArrowUp", "ArrowUp", "ArrowUp", "ArrowUp", "ArrowUp", "ArrowUp");
  assert.equal(await current(), "live", "skip the hidden Search action");
  await press("Enter");
  await page.waitForSelector(".result-row");
  assert.equal(await screen(), "live");
  assert.deepEqual(errors, []);
  await page.close();
}

async function checkCinema(browser) {
  const feed = Array.from({ length: 60 }, (_, i) => ({
    ...movies[i % movies.length], stream_id: 100 + i, name: "Orbit " + i,
    year: String(2026 - i % 8), rating: i === 1 ? "9.9" : "8",
    stream_icon: i < 48 ? origin + "/art/" + i + ".jpg" : "", backdrop_path: [origin + "/art/wide.jpg"],
  }));
  const counts = [];
  const { page, errors } = await fixture(browser, {
    settings: { watch_genres: { partner: [] }, compact_catalogs: ["partner"] },
    feeds: {
      get_vod_streams: feed,
      get_series: feed.map(({ stream_id, ...row }) => ({ ...row, series_id: stream_id })),
    },
    beforeFeed: action => counts.push(action),
  });
  const images = [];
  await page.route("**/art/*", route => {
    images.push(route.request().url());
    if (route.request().url().endsWith("/art/3.jpg")) return route.abort();
    return route.fulfill({ contentType: "image/svg+xml", body: '<svg xmlns="http://www.w3.org/2000/svg" width="100" height="150"><rect width="100" height="150" fill="#346"/></svg>' });
  });
  const press = key => page.keyboard.press(key);
  const current = () => page.evaluate(() => document.activeElement.dataset.value || document.activeElement.id);
  const section = name => page.locator('[data-cmd="catalog-section"][data-value="' + name + '"]');
  const grid = page.locator(".poster-grid > .tile");
  const checkProfileShortcut = async () => {
    assert.equal(await page.locator("#catalog-posters, .layout-switch").count(), 0);
    await section("top-rated").focus();
    await press("ArrowRight");
    assert.equal(await current(), "watch-profile");
    await press("ArrowLeft");
    assert.equal(await current(), "top-rated");
  };
  const tab = name => page.click('#navigation [data-value="' + name + '"]');
  await page.setViewportSize({ width: 1920, height: 1080 });
  await page.goto(origin);
  await chooseViewer(page);
  await page.waitForSelector(".result-row");
  await tab("movies");
  await grid.first().waitFor();
  assert.equal(await section("home").count(), 1);
  await page.waitForSelector("#hero-spotlight img[data-loaded]");
  assert.ok(images.includes(origin + "/art/wide.jpg"));
  assert.equal(await page.locator('#top-rated-titles [data-value="Movie:101"]').count(), 0, "avoid repeating the spotlight when the row has alternatives");
  await page.setViewportSize({ width: 1280, height: 720 });
  await page.locator("#hero-spotlight button").first().focus();
  assert.equal(await page.locator("#hero-spotlight").evaluate(el => el.scrollTop), 0);
  await page.setViewportSize({ width: 1920, height: 1080 });
  await page.locator('#navigation [data-value="movies"]').focus();
  assert.ok(!images.includes(origin + "/art/22.jpg"), "offscreen grid stays idle");
  const loads = () => counts.filter(action => action === "get_vod_streams").length;
  const before = loads();
  await press("ArrowDown");
  assert.equal(await current(), "home");
  await press("ArrowRight");
  assert.equal(await current(), "tonight");
  await press("ArrowRight");
  assert.equal(await current(), "category");
  await press("ArrowRight");
  await press("Enter");
  assert.equal(await section("all").getAttribute("aria-pressed"), "true");
  assert.equal(await grid.count(), 24);
  assert.match(await page.textContent(".catalog-total"), /60/);
  assert.equal(await page.locator("#hero-spotlight").count(), 0);
  await grid.nth(22).scrollIntoViewIfNeeded();
  await grid.nth(22).locator("img[data-loaded]").waitFor();
  await grid.first().focus();
  await press("ArrowRight");
  assert.equal(await current(), "Movie:101");
  await press("PageDown");
  assert.equal(await current(), "Movie:125");
  await press("Enter");
  await page.waitForSelector(".detail .plot");
  assert.equal(await page.textContent(".detail .plot"), "A test story.");
  await press("Escape");
  assert.equal(await current(), "Movie:125");
  await press("Escape");
  await page.waitForSelector("#hero-spotlight");
  assert.equal(await grid.nth(22).locator("img[src]").count(), 0, "returning to the dashboard still defers known offscreen URLs");
  await grid.nth(1).focus();
  await press("PageDown");
  assert.equal(await current(), "Movie:125");
  assert.equal(await section("home").getAttribute("aria-pressed"), "true");
  await press("Escape");
  await page.waitForSelector("#hero-spotlight");
  await section("all").click();
  await grid.nth(1).focus();
  await press("PageDown");
  await press("PageDown");
  assert.equal(await current(), "Movie:149", "a page without art preserves the active column");
  await press("Escape");
  await page.setViewportSize({ width: 1024, height: 768 });
  await page.locator("#category").focus();
  await press("ArrowUp");
  assert.equal(await current(), "watch-profile");
  await press("ArrowDown");
  assert.equal(await current(), "home");
  await press("ArrowUp");
  assert.equal(await current(), "watch-profile");
  await page.setViewportSize({ width: 1920, height: 1080 });
  await section("top-rated").click();
  assert.equal(await grid.first().getAttribute("data-value"), "Movie:101");
  await section("latest").click();
  assert.equal(await grid.first().getAttribute("data-value"), "Movie:100");
  await checkProfileShortcut();
  await grid.first().locator("img[data-loaded]").waitFor();
  assert.equal(await section("latest").getAttribute("aria-pressed"), "true");
  assert.equal(loads(), before);
  await tab("series");
  await grid.first().waitFor();
  await checkProfileShortcut();
  await page.waitForSelector("#hero-spotlight img[data-loaded]");
  await press("ArrowRight");
  await press("Enter");
  await page.click('[data-cmd=viewer-select][data-value=partner]');
  await page.waitForSelector("#hero-spotlight img[data-loaded]");
  await section("all").click();
  assert.equal(await grid.first().getAttribute("data-value"), "Series:100");
  await grid.first().locator("img[data-loaded]").waitFor();
  await grid.nth(3).locator("img[hidden]").waitFor({ state: "attached" });
  assert.match(await grid.nth(3).textContent(), /Orbit 3/);
  await grid.first().click();
  await page.waitForSelector(".episode");
  assert.ok((await page.locator(".detail .meta-pill").allTextContents()).includes("1 season · 1 episode"));
  assert.equal(await page.textContent(".season-count"), "1 episode");
  assert.equal(await page.locator(".detail-overview").count(), 0, "no duplicate metadata when the provider omits the plot");
  await page.reload();
  await chooseViewer(page);
  await page.waitForSelector(".result-row");
  await tab("movies");
  await grid.first().waitFor();
  assert.equal(await page.locator("#watch-profile").textContent(), "Partner");
  await page.waitForSelector("#hero-spotlight img[data-loaded]");
  await page.click("#watch-profile");
  await page.click('[data-cmd=viewer-select][data-value=together]');
  await checkProfileShortcut();
  await page.waitForSelector("#hero-spotlight img[data-loaded]");
  assert.deepEqual(errors, []);
  await page.close();
}

async function checkBrowseRemote(browser) {
  const feed = Array.from({ length: 50 }, (_, index) => ({
    ...movies[index % movies.length], stream_id: 100 + index, name: "Orbit " + index,
  }));
  const { page, errors } = await fixture(browser, {
    feeds: {
      get_vod_streams: feed,
      get_series: feed.map(({ stream_id, ...row }) => ({ ...row, series_id: stream_id })),
    },
  });
  const active = () => page.evaluate(() => document.activeElement.dataset.value);
  const grid = page.locator("#search-results .poster-grid .tile");
  await page.goto(origin);
  await chooseViewer(page);
  await page.waitForSelector(".result-row");
  for (const [view, kind, width, columns] of [
    ["movies", "Movie", 1920, 4], ["series", "Series", 1200, 3], ["movies", "Movie", 700, 2],
  ]) {
    await page.setViewportSize({ width, height: 900 });
    await page.click('#navigation [data-value="' + view + '"]');
    if (width === 700) {
      await page.keyboard.press("/");
      await page.keyboard.type("orbit 2025");
      await page.click('[data-cmd=search-key][data-value=done]');
    }
    await grid.nth(23).waitFor();
    assert.equal(await grid.count(), 24);
    assert.equal(await page.locator(".pagination button").count(), 0);
    await grid.nth(columns - 1).focus();
    await page.keyboard.press("ArrowRight");
    assert.equal(await active(), kind + ":" + (100 + columns));
    await grid.last().focus();
    await page.keyboard.press("ArrowRight");
    assert.equal(await active(), kind + ":124");
    await page.keyboard.press("ArrowLeft");
    assert.equal(await active(), kind + ":123");
    await grid.nth(25 - columns).focus();
    await page.keyboard.press("ArrowDown");
    assert.equal(await active(), kind + ":125");
    await page.keyboard.press("ArrowUp");
    assert.equal(await active(), kind + ":" + (125 - columns));
    await page.keyboard.press("PageDown");
    assert.equal(await active(), kind + ":125");
    await grid.nth(23).focus();
    await page.keyboard.press("ArrowDown");
    assert.equal(await active(), kind + ":149");
    assert.equal(await grid.count(), 2);
    await page.keyboard.press("PageDown");
    assert.equal(await active(), kind + ":149");
    await page.keyboard.press("PageUp");
    assert.equal(await active(), kind + ":" + (149 - columns));
    if (view === "movies") {
      await page.keyboard.press("Enter");
      await page.waitForSelector(".detail");
      await page.keyboard.press("Escape");
      assert.equal(await active(), kind + ":" + (149 - columns));
    }
  }
  assert.deepEqual(errors, []);
  await page.close();
}

async function checkGlobalNativeInput(browser) {
  const { page, errors } = await fixture(browser);
  await page.goto(origin);
  await chooseViewer(page);
  await page.waitForSelector(".result-row");
  await page.click("#search-keys");
  await page.click("#search");
  await page.keyboard.type("wave");
  await page.keyboard.press("Enter");
  assert.deepEqual(errors, []);
  assert.equal(await page.locator("#search-keyboard-results button:focus").getAttribute("data-value"), "Live:1");
  await page.click("#search");
  await page.keyboard.type("two");
  await page.keyboard.press("Escape");
  assert.deepEqual(errors, []);
  assert.equal(await page.inputValue("#search"), "");
  await page.close();
}

async function checkGlobalPartialFailure(browser) {
  const { page, errors } = await fixture(browser);
  await page.route("**/player_api.php?*", route => {
    const params = new URL(route.request().url()).searchParams;
    if (params.get("action") === "get_vod_streams" && !params.has("category_id")) {
      return route.fulfill({ status: 503, body: "" });
    }
    return route.fallback();
  });
  await page.goto(origin);
  await chooseViewer(page);
  await page.waitForSelector(".result-row");
  await page.click("#search-keys");
  await page.keyboard.type("orbit");
  await page.waitForSelector('#search-keyboard-results [data-value="Series:200"]');
  await page.waitForSelector('#search-keyboard-results [data-value="Movie:100"]');
  assert.match(await page.locator("#search-keyboard-results p").first().textContent({timeout:1000}), /Movies/);
  assert.deepEqual(errors, []);
  await page.close();
}

async function checkGlobalWhileRefreshing(browser) {
  let release;
  const waiting = new Promise(resolve => { release = resolve; });
  const { page, errors } = await fixture(browser, {
    beforeFeed: (action, url) => action === "get_vod_streams" && !url.searchParams.has("category_id") && waiting,
  });
  await page.goto(origin);
  await chooseViewer(page);
  await page.waitForSelector(".result-row");
  await page.click('#navigation [data-value="settings"]');
  await page.click("#source-refresh");
  await page.waitForSelector("#source-refresh[aria-disabled=true]");
  await page.click('#navigation [data-value="live"]');
  await page.click("#search-keys");
  await page.keyboard.type("orbit");
  await page.waitForTimeout(250);
  release();
  await page.waitForSelector('#search-keyboard-results [data-value="Movie:100"]');
  await page.waitForSelector('#search-keyboard-results [data-value="Series:200"]');
  await page.waitForSelector("#search-keyboard-count:empty", { state: "attached" });
  assert.deepEqual(errors, []);
  await page.close();
}

async function checkCachedGlobalSelection(browser) {
  const { page, errors } = await fixture(browser);
  await page.goto(origin);
  await chooseViewer(page);
  await page.waitForSelector(".result-row");
  await page.click('#navigation [data-value="movies"]');
  await page.waitForSelector("#category");
  await page.click('#navigation [data-value="live"]');
  await page.waitForSelector(".result-row");
  await page.evaluate(() => {
    const now = Date.now;
    Date.now = () => now() + 13 * 3600000;
  });
  await page.route("**/player_api.php?*", route =>
    new URL(route.request().url()).searchParams.get("action") === "get_vod_categories"
      ? route.fulfill({ json: {} }) : route.fallback());
  await page.click("#search-keys");
  await page.keyboard.type("orbit");
  await page.waitForSelector('#search-keyboard-results [data-value="Series:200"]');
  await page.click('#search-keyboard-results [data-value="Movie:100"]');
  await page.waitForSelector(".detail");
  assert.deepEqual(errors, []);
  await page.close();
}

async function checkGlobalReopen(browser) {
  let release;
  const waiting = new Promise(resolve => { release = resolve; });
  const feeds = [];
  const { page, errors } = await fixture(browser, {
    beforeFeed(action, url) {
      if (url.searchParams.has("category_id")) return;
      if (action === "get_series" || action === "get_vod_streams") feeds.push(action);
      if (action === "get_vod_streams") return waiting;
    },
  });
  await page.goto(origin);
  await chooseViewer(page);
  await page.waitForSelector(".result-row");
  await page.click("#search-keys");
  const started = page.waitForRequest(request => {
    const params = new URL(request.url()).searchParams;
    return params.get("action") === "get_vod_streams" && !params.has("category_id");
  });
  await page.keyboard.type("orbit");
  await started;
  await page.keyboard.press("Escape");
  await page.click("#search-keys");
  await page.keyboard.type("again");
  await page.waitForTimeout(250);
  assert.deepEqual(feeds, ["get_vod_streams"], "do not start parallel catalog loads after reopening");
  release();
  await page.waitForSelector('#search-keyboard-results [data-value="Series:200"]');
  assert.equal(await page.locator('#search-keyboard-results [data-value^="Movie:"]').count(), 0);
  assert.deepEqual(feeds, ["get_vod_streams", "get_series"]);
  assert.deepEqual(errors, []);
  await page.close();
}

async function checkCategoryFallback(browser) {
  const { page, errors } = await fixture(browser, {
    feeds: {
      get_vod_categories: [...categories, { category_id: "2", category_name: "Group B" }],
      get_vod_streams: movies.map((movie, index) => ({
        ...movie, category_id: index === 0 ? "2" : "1", genre: "",
      })),
    },
  });
  await page.goto(origin);
  await chooseViewer(page);
  await page.waitForSelector(".result-row");
  await page.click('#navigation [data-value="movies"]');
  await page.click(".catalog-sections #category");
  assert.equal(await page.locator("#catalog-picker-options button").count(), 3);
  await page.locator('#catalog-picker-options [data-value="Group B"] svg').click();
  assert.equal(await page.locator("#search-results .tile").count(), 1);
  assert.equal(await page.locator("#search-results .tile").getAttribute("data-value"), "Movie:100");
  await page.click("#watch-profile");
  assert.equal(await page.locator("#catalog-picker[data-layout]").count(), 0);
  assert.ok(await page.isVisible("#viewer-screen"));
  await page.keyboard.press("Escape");
  await page.click('#navigation [data-value="series"]');
  await page.waitForSelector("#search-results .tile");
  assert.equal(await page.locator("#category").count(), 0);
  assert.deepEqual(errors, []);
  await page.close();
}

async function checkGenresAndGlobalSearch(browser) {
  const requests = [];
  const genres = ["Action", "Animation", "Comedy", "Drama", "Mystery", "Thriller"];
  const feed = movies.slice(0, genres.length).map((movie, index) => ({ ...movie, genre: genres[index] }));
  const { page, errors } = await fixture(browser, {
    feeds: {
      get_vod_streams: feed,
      get_series: feed.map(({ stream_id, ...row }) => ({ ...row, series_id: stream_id })),
      get_live_streams: [
        { ...responses.get_live_streams[0], name: "Orbit Live" },
        { ...responses.get_live_streams[0], stream_id: 2, stream_type: "radio", name: "Orbit Audio" },
      ],
    },
    beforeFeed(action, url) {
      if (!url.searchParams.has("category_id")) requests.push(action);
    },
  });
  const press = async (...keys) => {
    for (const key of keys) await page.keyboard.press(key);
  };
  const current = () => page.evaluate(() => document.activeElement.dataset.value);
  const scope = name => page.locator('#search-scopes [data-value="' + name + '"]');
  const results = page.locator("#search-keyboard-results");
  const tiles = page.locator("#search-results .poster-grid .tile");
  const genreTiles = page.locator("#catalog-picker-options button");
  await page.goto(origin);
  await chooseViewer(page);
  await page.waitForSelector(".result-row");
  await page.click('#navigation [data-value="movies"]');
  await page.waitForSelector(".catalog-sections #category");
  assert.equal(await page.locator(".selector #category, #browse-categories").count(), 0);
  await page.click("#category");
  assert.equal(await genreTiles.count(), 7);
  assert.equal(await genreTiles.locator("svg").count(), 7);
  await press("ArrowUp");
  assert.equal(await page.locator("#catalog-picker-close:focus").count(), 1);
  await press("ArrowDown", "ArrowRight", "ArrowRight", "ArrowRight", "ArrowRight");
  assert.equal(await current(), "genre:Komedie", "stay in the first row at its right edge");
  await press("ArrowDown");
  assert.equal(await current(), "genre:Thriller", "land on the last tile of a partial row");
  await press("ArrowUp", "ArrowLeft", "Enter");
  assert.equal(await tiles.count(), 1);
  assert.equal(await current(), "Movie:100");
  assert.equal(await page.locator("#category").getAttribute("aria-pressed"), "true");
  await press("ArrowUp", "Enter");
  assert.equal(await current(), "genre:Actie");
  await press("Escape", "/");
  assert.equal(await scope("movies").getAttribute("aria-pressed"), "true");
  await page.keyboard.type("orbi");
  assert.equal(await results.locator("button").count(), 1);
  await press("Escape");
  await page.click("#search-keys");
  assert.equal(await scope("all").getAttribute("aria-pressed"), "true");
  assert.equal(await page.inputValue("#search"), "");
  await press("o");
  assert.equal(await results.locator("button").count(), 0);
  assert.ok(!requests.includes("get_series"));
  await page.keyboard.type("rbit");
  await results.locator('[data-value="Series:100"]').waitFor();
  await results.locator('[data-value="Live:1"]').waitFor();
  assert.equal(await results.locator('[data-value="Radio:2"]').count(), 1);
  assert.equal(await results.locator(".search-group").count(), 4);
  assert.equal(await results.locator('[data-value^="Movie:"]').count(), 3);
  assert.equal(await current(), "A");
  await press("Escape");
  assert.equal(await page.inputValue("#search"), "orbi");
  assert.equal(await page.locator("#category").getAttribute("aria-pressed"), "true");
  assert.equal(await tiles.count(), 1);
  await press("/");
  await scope("all").click();
  assert.equal(await page.inputValue("#search"), "orbi");
  await scope("movies").click();
  assert.equal(await results.locator("button").count(), 6, "a specific scope after All clears the previous genre");
  await scope("all").click();
  await page.click('[data-cmd=search-key][data-value=done]');
  assert.equal(await current(), "Movie:100");
  await press("ArrowRight");
  assert.equal(await current(), "movies");
  await press("Enter");
  assert.equal(await tiles.count(), 6);
  assert.equal(await current(), "Movie:100");
  await page.click("#search-keys");
  await page.locator("#search-keyboard-chips .search-chip").first().click();
  assert.equal(await current(), "Movie:100");
  await press("ArrowDown", "ArrowDown", "ArrowDown");
  assert.equal(await current(), "Series:100", "skip the group heading");
  await press("ArrowUp");
  assert.equal(await current(), "Movie:102");
  await press("ArrowDown", "Enter");
  await page.waitForSelector(".detail");
  assert.equal(await page.locator("#navigation [aria-current=page]").getAttribute("data-value"), "series");
  await press("Escape");
  assert.equal(await current(), "Series:100");
  await page.setViewportSize({ width: 700, height: 900 });
  await page.click("#category");
  await press("ArrowDown");
  assert.equal(await current(), "genre:Animatie");
  await press("Enter");
  assert.equal(await current(), "Series:101");
  assert.equal(await page.inputValue("#search"), "");
  assert.equal(requests.filter(action => action === "get_series").length, 1);
  assert.equal(requests.filter(action => action === "get_vod_streams").length, 1);
  assert.deepEqual(errors, []);
  await page.close();
}

async function checkSearchMigration(browser) {
  const sources = ["fixture", "second"].map((username, index) => ({
    id: index + 1, name: "Group " + (index + 1), source: { server: origin, username, password: "fixture" },
  }));
  const { page, errors } = await fixture(browser, {
    settings: { active_source: 1, sources }, library: { recent_searches: ["legacy"] },
  });
  const switchTo = async id => {
    await page.click('#navigation [data-value="settings"]');
    await page.click('[data-cmd=source-switch][data-value="' + id + '"]');
    await page.waitForSelector(".result-row");
    await page.reload();
    await chooseViewer(page);
    await page.waitForSelector(".result-row");
    await page.keyboard.press("/");
    await page.click('[data-cmd=search-scope][data-value=library]');
    const chips = await page.locator("#search-keyboard-chips .search-chip").allTextContents();
    await page.keyboard.press("Escape");
    return chips;
  };
  await page.goto(origin);
  await chooseViewer(page);
  await page.waitForSelector(".result-row");
  assert.deepEqual(await switchTo(2), []);
  assert.deepEqual(await switchTo(1), ["legacy"]);
  assert.deepEqual(errors, []);
  await page.close();
}

async function checkSearchHistory(browser) {
  const { page, errors } = await fixture(browser, {
    settings: { watch_genres: { partner: [] } }, library: { recent_searches: ["legacy"] },
  });
  const chips = page.locator("#search-keyboard-chips .search-chip");
  const tab = name => page.click('#navigation [data-value="' + name + '"]');
  const profile = async id => {
    await page.click("#watch-profile");
    await page.click('[data-cmd=viewer-select][data-value="' + id + '"]');
  };
  await page.goto(origin);
  await chooseViewer(page);
  await page.waitForSelector(".result-row");
  await tab("movies");
  await page.waitForSelector("#category");
  await page.keyboard.press("/");
  await page.keyboard.type("orbit");
  await page.click('[data-cmd=search-key][data-value=done]');
  await profile("partner");
  await page.keyboard.press("/");
  assert.equal(await page.inputValue("#search"), "");
  assert.ok(!(await chips.allTextContents()).includes("orbit"));
  await page.keyboard.press("Escape");
  await profile("together");
  await page.keyboard.press("/");
  assert.equal(await chips.first().textContent(), "orbit");
  await page.click('[data-cmd=search-scope][data-value=series]');
  assert.ok(!(await chips.allTextContents()).includes("orbit"));
  await page.click('[data-cmd=search-scope][data-value=library]');
  assert.equal(await chips.first().textContent(), "legacy");
  await page.reload();
  await chooseViewer(page);
  await page.waitForSelector(".result-row");
  await tab("movies");
  await page.keyboard.press("/");
  assert.equal(await chips.first().textContent(), "orbit");
  assert.deepEqual(errors, []);
  await page.close();
}

async function checkLiveRemote(browser) {
  const channels = Array.from({ length: 18 }, (_, i) => ({
    ...responses.get_live_streams[0], stream_id: i + 1, name: "Wave " + (i + 1), epg_channel_id: "ch" + (i + 1),
  }));
  const now = Math.floor(Date.now() / 1000);
  const requested = [];
  const epg = { epg_listings: [
    { title: "Current show", start_timestamp: now - 60, stop_timestamp: now + 600 },
    { title: "Later show", start_timestamp: now + 600, stop_timestamp: now + 900 },
  ] };
  const { page, errors } = await fixture(browser, {
    feeds: { get_live_streams: channels, get_short_epg: epg },
    beforeFeed: (action, url) => {
      if (action === "get_short_epg") requested.push(url.searchParams.get("stream_id"));
    },
  });
  await page.addInitScript(() => {
    // Simulate the TV decoder only. No stream leaves the fixture.
    Object.defineProperties(HTMLMediaElement.prototype, {
      src: { get() { return this.testUrl || ""; }, set(url) { this.testUrl = url; } },
      currentSrc: { get() { return this.src; } }, readyState: { get() { return 4; } },
      paused: { get() { return false; } },
      play: { value: async function () {
        await Promise.resolve();
        this.dispatchEvent(new Event("playing"));
      } },
      pause: { value() {} }, load: { value() {} },
    });
    Object.defineProperties(HTMLVideoElement.prototype, {
      videoWidth: { get() { return 1280; } }, videoHeight: { get() { return 720; } },
    });
  });
  await page.goto(origin);
  await chooseViewer(page);
  await page.waitForSelector('[data-value="Live:18"]');
  const press = key => page.keyboard.press(key);
  const title = () => page.textContent("#player-title");
  const guide = page.locator("#live-guide-content [data-cmd=live-guide-tune]");
  await page.click('.result-row[data-value="Live:1"]');
  requested.length = 0;
  await press("PageUp");
  assert.equal(await title(), "Wave 2");
  await page.keyboard.down("0");
  await page.keyboard.down("0");
  await page.keyboard.up("0");
  assert.equal(await title(), "Wave 1");
  await press("0");
  assert.equal(await title(), "Wave 2");
  await press("1");
  await press("0");
  await press("Enter");
  assert.equal(await title(), "Wave 10");
  await press("9");
  await press("9");
  await press("Enter");
  assert.equal(await page.textContent("#player-notice"), "Channel 99 not found");
  assert.equal(await title(), "Wave 10");
  await press("ArrowDown");
  await page.waitForSelector("#live-now .live-programmes");
  assert.match(await page.textContent("#live-now"), /Later show/);
  assert.deepEqual(requested, ["10"]);
  await press("ArrowUp");
  await guide.first().waitFor();
  assert.equal(await guide.count(), 8);
  assert.equal(await guide.first().getAttribute("data-value"), "9");
  await press("PageDown");
  assert.equal(await guide.count(), 2);
  assert.equal(await guide.first().getAttribute("data-value"), "17");
  assert.ok(await guide.first().evaluate(el => el === document.activeElement));
  await press("PageDown");
  await press("0");
  assert.equal(await guide.count(), 2);
  await press("PageUp");
  assert.equal(await guide.first().getAttribute("data-value"), "9");
  await press("Escape");
  assert.equal(await title(), "Wave 10");
  await press("PageDown");
  assert.equal(await title(), "Wave 9");
  await press("Escape");
  await page.waitForSelector("#app:not([hidden])");
  await page.click('[data-cmd="open-guide"]');
  await page.waitForSelector(".guide-channel");
  await press("PageDown");
  assert.equal(await page.locator(".guide-channel").first().getAttribute("data-value"), "7");
  await press("PageUp");
  assert.equal(await page.locator(".guide-channel").first().getAttribute("data-value"), "1");
  await page.waitForSelector(".guide-programme");
  epg.epg_listings = [];
  const result = page.waitForResponse(response => {
    const params = new URL(response.url()).searchParams;
    return params.get("action") === "get_short_epg" && params.get("stream_id") === "5";
  });
  await page.click('.guide-channel[data-value="5"]');
  await press("ArrowDown");
  await result;
  await page.waitForFunction(() => document.querySelector("#live-now .live-epg-hint")?.textContent === "No program information available.");
  assert.equal(requested.at(-1), "5");
  assert.deepEqual(errors, []);
  await page.close();
}

function editionFile(dolby, width = dolby ? 1920 : 3840) {
  const number = n => { const data = Buffer.alloc(4); data.writeUInt32BE(n); return data; };
  const real = n => { const data = Buffer.alloc(8); data.writeDoubleBE(n); return data; };
  const tag = (id, ...children) => {
    const body = Buffer.concat(children.map(value => Buffer.from(value)));
    return Buffer.concat([Buffer.from(id, "hex"), number(0x10000000 + body.length), body]);
  };
  const track = (n, kind, codec, ...fields) => tag("ae", tag("d7", [n]), tag("83", [kind]), tag("86", codec), ...fields);
  const header = Buffer.concat([
    tag("114d9b74", tag("4dbb", tag("53ab", Buffer.from("1c53bb6b", "hex")), tag("53ac", number(65536 - 16)))),
    tag("1549a966", tag("4489", real(80000))),
    tag("1654ae6b", track(1, 1, "V_MPEGH/ISO/HEVC", tag("63a2", Buffer.alloc(24, 1)),
      tag("23e383", number(41708333)), tag("e0", tag("b0", number(width)), tag("ba", number(800)))),
    track(2, 2, dolby ? "A_AC3" : "A_AAC", tag("e1", tag("9f", [6]), tag("b5", real(48000)))),
    track(3, 17, "S_HDMV/PGS")),
  ]);
  const cue = (id, n) => tag("b7", tag("f7", [id]), tag("f1", number(1024 + n * 100)));
  const index = tag("1c53bb6b", ...Array.from({ length: 80 }, (_, n) =>
      tag("bb", tag("b3", number(n * 1000 + (dolby ? 0 : 43))), cue(1, n), cue(3, n))));
  return Buffer.concat([tag("1a45dfa3"), tag("18538067", header, Buffer.alloc(65536 - 16 - header.length), index)]);
}

async function checkWarmHeader(browser) {
  const filmKey = "f39a210b5d1ac46b:Movie:100";
  const { page, errors } = await fixture(browser, {
    library: {
      positions: { [filmKey]: 40 },
      recent: { [filmKey]: { kind: "movie", id: "100", title: "Orbit", extension: "mkv",
        sidecars: [{ name: "Track 1", lang: "en", url: origin + "/track.srt" }] } },
    },
  });
  const file = editionFile(false);
  let requests = 0;
  await page.route("**/*.mkv", route => {
    if (route.request().resourceType() === "media") return route.abort();
    requests++;
    return route.fulfill({ status: 206, headers: { "Content-Range": `bytes 0-65535/${file.length}` },
      body: file.subarray(0, 65536) });
  });
  try {
    for (let i = 0; i < 2; i++) {
      await page.goto(origin);
      await chooseViewer(page);
      await page.click('#navigation [data-value=movies]');
      await page.evaluate(() => { window.sierusSet = (_, url) => { if (url) window.started = true; }; });
      await page.click("#continue-watching [data-cmd=continue-item]");
      await page.waitForFunction(() => window.started);
      assert.equal(requests, 1, "resume should reuse a verified header with no subtitle timeline");
    }
    assert.deepEqual(errors, []);
  } finally { await page.close(); }
}

async function checkCompleteEdition(browser, { frozenSeek = false, interruption = false } = {}) {
  const versions = [100, 101, 102].map((stream_id, index) => ({
    ...movies[0], stream_id, name: ["Orbit (2025)", "Orbit 4K (2025)", "Orbit (2024)"][index], container_extension: "mkv",
  }));
  const { page, errors } = await fixture(browser, {
    feeds: { get_vod_streams: versions },
    library: frozenSeek ? { positions: { "f39a210b5d1ac46b:Movie:100": 90 } } : undefined,
  });
  const reads = [];
  await page.route("**/*.mkv", route => {
    const id = path.basename(route.request().url());
    const file = editionFile(id !== "100.mkv", id === "100.mkv" ? 1920 : 3840);
    reads.push([id, route.request().headers().range]);
    return route.fulfill({ status: 206, headers: { "Content-Range": `bytes 0-65535/${file.length}` }, body: file.subarray(0, 65536) });
  });
  const open = async () => {
    await page.goto(origin);
    await chooseViewer(page);
    await page.click('#navigation [data-value=movies]');
    await page.click('[data-cmd="catalog-section"][data-value="all"]');
    await page.locator('.poster-grid [data-value="Movie:100"]').first().click();
    await page.waitForSelector(".detail [data-cmd=watch]");
  };
  try {
    await open();
    await page.waitForFunction(() => !!localStorage.getItem("iptv-rs.presentation-recent"));
    const start = async () => {
      await open();
      await page.evaluate(() => {
        window.starts = [];
        window.sierusPair = () => { window.starts.push("paired"); return false; };
        window.sierusSet = (_, url) => { if (url) window.starts.push(url.split("/").pop()); };
        HTMLMediaElement.prototype.play = async function() {};
      });
      await page.click(".detail [data-cmd=watch]");
    };
    await start();
    assert.deepEqual(await page.evaluate(() => window.starts), ["101.mkv"]);
    if (interruption) {
      await page.evaluate(async () => {
        const video = document.querySelector("video");
        Object.defineProperties(video, {
          readyState: {value: 4}, paused: {value: false}, seeking: {value: false},
          duration: {value: 600}, currentTime: {value: 31, writable: true},
        });
        window.sierusSource = () => "https://host/101.mkv";
        window.sierusReload = () => starts.push("retry");
        video.dispatchEvent(new Event("loadedmetadata"));
        video.dispatchEvent(new Event("playing"));
        for (let i = 0; i < 6; i++) {
          await new Promise(resolve => setTimeout(resolve, 210));
          video.currentTime += 0.25;
          video.dispatchEvent(new Event("timeupdate"));
        }
        video.dispatchEvent(new Event("error"));
      });
      await page.waitForFunction(() => starts.length === 2, null, {timeout: 3000});
      assert.deepEqual(await page.evaluate(() => starts), ["101.mkv", "retry"]);
      await page.evaluate(() => document.querySelector("video").dispatchEvent(new Event("error")));
      await page.waitForFunction(() => starts.length === 3, null, {timeout: 4000});
      assert.deepEqual(await page.evaluate(() => starts), ["101.mkv", "retry", "100.mkv"],
        "use a verified complete edition if the live decoder retry also fails");
      const resumed = await page.evaluate(async () => {
        const video = document.querySelector("video");
        video.currentTime = 0;
        video.dispatchEvent(new Event("loadedmetadata"));
        video.dispatchEvent(new Event("playing"));
        const position = video.currentTime;
        for (let i = 0; i < 6; i++) {
          await new Promise(resolve => setTimeout(resolve, 210));
          video.currentTime += 0.25;
          video.dispatchEvent(new Event("timeupdate"));
        }
        return position;
      });
      assert.equal(resumed, 32.5);
      await start();
      assert.deepEqual(await page.evaluate(() => starts), ["100.mkv"], "prefer the edition that recovered");
      assert.deepEqual(errors, []);
      return;
    }
    await page.evaluate(seeking => {
      const video = document.querySelector("video");
      Object.defineProperties(video, {
        readyState: { value: 4 }, paused: { value: false }, seeking: { value: seeking },
        currentTime: { value: seeking ? 90 : 0, writable: true },
      });
      video.dispatchEvent(new Event("playing"));
      video.dispatchEvent(new Event("stalled"));
    }, frozenSeek);
    await page.waitForFunction(() => window.starts.length === 2, null, {timeout: 2600});
    assert.deepEqual(await page.evaluate(() => window.starts), ["101.mkv", "100.mkv"]);
    if (frozenSeek) {
      assert.deepEqual(errors, []);
      return;
    }
    await page.evaluate(async () => {
      const video = document.querySelector("video");
      video.dispatchEvent(new Event("playing"));
      for (let i = 0; i < 6; i++) {
        await new Promise(resolve => setTimeout(resolve, 210));
        video.currentTime += 0.21;
        video.dispatchEvent(new Event("timeupdate"));
      }
    });
    await start();
    assert.deepEqual(await page.evaluate(() => window.starts), ["100.mkv"]);
    await page.evaluate(() => {
      const video = document.querySelector("video");
      Object.defineProperty(video, "paused", { value: false });
      video.dispatchEvent(new Event("playing"));
      video.dispatchEvent(new Event("stalled"));
      document.querySelector("#player-play").click();
    });
    await page.waitForTimeout(700);
    assert.deepEqual(await page.evaluate(() => window.starts), ["100.mkv"]);
    const ranges = [["100.mkv", "bytes=0-65535"], ["101.mkv", "bytes=0-65535"]];
    assert.deepEqual(reads, ranges);
    await page.addInitScript(() => {
      window.webOSSystem = { deviceInfo: JSON.stringify({ screenWidth: 1920, screenHeight: 1080 }) };
      localStorage.removeItem("iptv-rs.presentation-recovery");
      localStorage.removeItem("iptv-rs.presentation-recent");
    });
    await open();
    await page.waitForFunction(() => !!localStorage.getItem("iptv-rs.presentation-recent"), null, {timeout: 3000});
    await start();
    assert.deepEqual(await page.evaluate(() => window.starts), ["100.mkv"]);
    assert.deepEqual(reads, ranges.concat(ranges));
    assert.deepEqual(errors, []);
  } finally { await page.close(); }
}

async function checkEditionCache(browser) {
  const versions = [100, 101].map((stream_id, index) => ({
    ...movies[0], stream_id, name: index ? "Orbit (2025)" : "Orbit 4K (2025)", container_extension: "mkv",
  }));
  const { page, errors } = await fixture(browser, { feeds: { get_vod_streams: versions } });
  const reads = [];
  await page.route("**/*.mkv", route => {
    if (route.request().resourceType() === "media") return route.abort();
    const file = editionFile(route.request().url().endsWith("/101.mkv"));
    const [, start, end] = route.request().headers().range.match(/^bytes=(\d+)-(\d+)$/);
    reads.push(Number(start));
    return route.fulfill({ status: 206, headers: { "Content-Range": `bytes ${start}-${end}/${file.length}` },
      body: file.subarray(Number(start), Number(end) + 1) });
  });
  const setting = page.locator("#alternate-audio");
  const open = async () => {
    await page.click('#navigation [data-value=movies]');
    await page.click('[data-cmd="catalog-section"][data-value="all"]');
    await page.locator('.poster-grid [data-value="Movie:100"]').first().click();
    await page.waitForSelector(".detail [data-cmd=watch]");
  };
  try {
    await page.goto(origin);
    await chooseViewer(page);
    await page.click('#navigation [data-value=settings]');
    assert.equal(await setting.getAttribute("aria-pressed"), "false");
    await setting.focus();
    await page.keyboard.press("Enter");
    assert.equal(await setting.getAttribute("aria-pressed"), "true");
    assert.equal(await page.evaluate(() => document.activeElement.id), "alternate-audio");
    if (process.env.PREVIEW_DIR) await setting.locator("xpath=../..").screenshot({ path: path.join(process.env.PREVIEW_DIR, "edition-setting.png") });
    await open();
    await page.waitForFunction(() => !!localStorage.getItem("iptv-rs.presentation-recent"));
    assert.deepEqual(reads, [0, 65536, 0, 65536]);
    await page.reload();
    await chooseViewer(page);
    await page.click('#navigation [data-value=settings]');
    assert.equal(await setting.getAttribute("aria-pressed"), "true");
    await open();
    await page.evaluate(() => {
      window.sierusPair = (video, picture, audio, json) => {
        window.result = [picture.endsWith("/100.mkv"), audio.endsWith("/101.mkv"), JSON.parse(json).delay];
        return true;
      };
    });
    await page.click(".detail [data-cmd=watch]");
    await page.waitForFunction(() => window.result);
    assert.deepEqual(await page.evaluate(() => window.result), [true, true, 43]);
    assert.equal(reads.length, 4, "a warm start must not reread either timeline");
    // Reload without stopping the combined stream, as after a process restart.
    await page.reload();
    await chooseViewer(page);
    await open();
    await page.evaluate(() => {
      window.sierusPair = () => { window.mode = "paired"; return true; };
      window.sierusSet = (_, url) => { if (url) window.mode = "native"; };
      window.webOSSystem = {};
      Object.defineProperties(document.querySelector("video"), {
        readyState: {value: 4}, paused: {value: false}, currentTime: {value: 40, writable: true},
        seekable: {value: {length: 1, start: () => 0, end: () => 80}},
        play: {value: async function() {
          await Promise.resolve();
          this.dispatchEvent(new Event("playing"));
          this.dispatchEvent(new Event("timeupdate"));
        }},
      });
    });
    await page.click(".detail [data-cmd=watch]");
    await page.waitForFunction(() => window.mode);
    assert.equal(await page.evaluate(() => window.mode), "native", "an interrupted pair must not loop on restart");
    await page.click("#player-rewind");
    await page.waitForFunction(() => document.querySelector("video").currentTime === 30);
    assert.ok(await page.locator("#video").evaluate(v => v.hasAttribute("data-preroll")),
      "native fallback still protects the first keyframe and watches for a frozen seek");
    assert.deepEqual(errors, []);
  } finally {
    await page.close();
  }
}

async function checkAudioMenu(browser) {
  const filmKey = "f39a210b5d1ac46b:Movie:100";
  const otherKey = "f39a210b5d1ac46b.tom:Movie:100";
  const film = { kind: "movie", id: "100", title: "Orbit", extension: "mkv",
    sidecars: [{ name: "Track 1 CC", lang: "en", url: origin + "/track.srt" }] };
  const { page, errors } = await fixture(browser, {
    library: {
      positions: { [filmKey]: 90.375, [otherKey]: 90.375 },
      recent: { [filmKey]: film, [otherKey]: film },
    },
  });
  const tag = (id, ...children) => {
    const body = Buffer.concat(children.map(value => Buffer.from(value)));
    assert.ok(body.length < 127);
    return Buffer.concat([Buffer.from(id, "hex"), Buffer.from([body.length | 128]), body]);
  };
  const entry = channels => tag("ae", tag("83", [2]), tag("86", "A_AAC"),
    tag("22b59c", "eng"), tag("e1", tag("9f", [channels])));
  const file = Buffer.alloc(65536);
  Buffer.concat([tag("1a45dfa3"), tag("18538067", tag("1654ae6b", entry(8), entry(6)))]).copy(file);
  let reads = 0;
  await page.route("**/*.mkv", route => {
    if (route.request().resourceType() === "media") return;
    reads++;
    assert.equal(route.request().headers().range, "bytes=0-65535");
    return route.fulfill({ status: 206, headers: { "Content-Range": "bytes 0-65535/100000" }, body: file });
  });
  await page.route("**/track.srt", route => route.fulfill({
    contentType: "text/plain", body: "1\n00:01:30,000 --> 00:01:33,000\nFirst line\n",
  }));
  await page.addInitScript(() => {
    window.webOSSystem = {};
    const tracks = Object.assign(new EventTarget(), {
      0: { language: "en", enabled: true, id: "1" },
      1: { language: "en", enabled: false, id: "2" }, length: 2,
    });
    let ready = 0, paused = true;
    Object.defineProperties(HTMLMediaElement.prototype, {
      audioTracks: { get: () => tracks },
      currentSrc: { get() { return this.src || this.querySelector("source")?.src || ""; } },
      readyState: { get: () => ready }, duration: { get: () => 600 },
      currentTime: { get: () => 90.375, set() {} },
      paused: { get: () => paused },
      load: { value() {
        if (!this.currentSrc) return;
        setTimeout(() => { ready = 4; this.dispatchEvent(new Event("loadedmetadata")); }, 15);
      } },
      play: { value: async function() { paused = false; await Promise.resolve(); this.dispatchEvent(new Event("playing")); } },
      pause: { value: function() { paused = true; } },
    });
  });
  const start = async (viewer = "together") => {
    await page.goto(origin);
    await page.click(`#viewer-grid [data-cmd=viewer-select][data-value="${viewer}"]`);
    await page.waitForSelector("#viewer-screen", { state: "hidden" });
    await page.click('#navigation [data-value=movies]');
    await page.click("#continue-watching [data-cmd=continue-item]");
    await page.waitForFunction(() => !document.querySelector("video").paused);
  };
  const status = () => page.evaluate(() => Array.from(document.querySelector("video").audioTracks, t => t.enabled));
  const open = async () => {
    await page.click("#player-audio");
    await page.waitForSelector("#audio-panel:not([hidden])");
    assert.equal(await page.isVisible("#subtitle-panel"), false);
  };
  const press = key => page.keyboard.press(key);
  try {
    await start();
    assert.deepEqual(await status(), [false, true], "prefer the main 5.1 mix over ambiguous 8-channel AAC");
    await open();
    const rows = page.locator("#audio-list button");
    assert.equal(await rows.count(), 3);
    assert.match(await rows.nth(1).textContent(), /AAC.*7\.1/);
    assert.match(await rows.nth(2).textContent(), /AAC.*5\.1/);
    assert.equal(await rows.first().getAttribute("aria-pressed"), "true");
    assert.equal(await rows.first().evaluate(b => b === document.activeElement), true);
    await press("ArrowDown");
    await page.evaluate(() => {
      const t = document.querySelector("video").audioTracks;
      t[1].enabled = true;
      t[0].enabled = false;
      t.dispatchEvent(new Event("addtrack"));
    });
    assert.equal(await rows.nth(1).evaluate(b => b === document.activeElement), true, "late tracks preserve focus");
    await press("Enter");
    assert.deepEqual(await status(), [true, false]);
    assert.match(await rows.first().textContent(), /5\.1/, "Auto previews the recommended track after a manual choice");
    assert.equal(await rows.nth(1).getAttribute("aria-pressed"), "true");
    await press("Escape");
    await page.waitForSelector("#player-audio:focus");
    assert.equal(await page.locator("video track[data-online]").count(), 1);
    assert.equal(reads, 1, "no additional media request for audio");
    await page.click("#player-back");
    await start("tom");
    assert.deepEqual(await status(), [false, true], "another viewer still uses the automatic mix");
    await page.click("#player-back");
    await start();
    await open();
    assert.equal(await rows.nth(1).getAttribute("aria-pressed"), "true");
    await rows.first().click();
    assert.deepEqual(await status(), [false, true]);
    await page.click("#audio-close");
    await page.click("#player-back");
    await start();
    assert.deepEqual(await status(), [false, true], "automatic mode survives reload");
    assert.equal(reads, 4);
    await open();
    await rows.nth(2).click();
    await page.click("#audio-close");
    await page.click("#player-back");
    await page.route("**/*.mkv", route => {
      if (route.request().resourceType() !== "media") return route.fulfill({ status: 416 });
    });
    await start();
    assert.deepEqual(await status(), [false, true], "manual choice survives a missing MKV header");
    await open();
    assert.notEqual(await rows.nth(1).locator("strong").textContent(), await rows.nth(2).locator("strong").textContent());
    await page.evaluate(() => {
      const t = document.querySelector("video").audioTracks;
      t.length = 1;
      t[0].enabled = true;
      t.dispatchEvent(new Event("removetrack"));
    });
    assert.equal(await page.locator("#audio-list button:enabled").count(), 0, "one track cannot overwrite a preference");
    await press("Escape");
    await page.waitForSelector("#player-audio:focus");
    assert.deepEqual(errors, []);
  } finally { await page.close(); }
}

const resumeRecoveryModes = ["reconnect", "network", "exhausted", "cancel", "hold"];
const embeddedCases = ["missingCc", "missingDutch", "lateCc", "ccOff"];
const playbackCases = ["longPlayback", "movieStall", "episodeError", "seekGap", ...embeddedCases];

async function checkResumeCaptions(browser) {
  await checkNativeResume(browser, ["saved", "expired", "preparing", ...resumeRecoveryModes]);
}

const keyframeCases = [
  "seekPreroll", "seekBurst", "seekPausedFrame", "seekLateFrame", "seekStop", "seekMuted",
  "seekSystemPause", "seekRejectedPlay", "seekHidden", "seekTentative", "seekBuffered",
];

const captionCases = [
  "captionWait", "captionStale", "captionSeek", "captionOff", "captionFreeze", "captionEmbedded",
  "captionPause", "captionPausedSeek", "captionResumeJump", "captionResumeReady",
];

const resumeBufferCases = ["resumeUhdKeyframe", "resumeUhdKeyframeMuted", "resumeUhdKeyframeUnsupported",
  "resumeStalled", "resumePreroll", "resumeUhd", "resumeLateUhd"];
const uhdStallCases = [
  "resumeUhdNoFrame", "resumeUhdPartial", "resumeUhdStallCleared", "resumeUhdStallSeeking", "resumeUhdStallAtFrame", "resumeUhdStallAfterProgress",
  "resumeUhdSlowDirect", "resumeUhdSlowBackup", "resumeUhdPrefix", "resumeUhdIdlePrefix", "resumeUhdFalseClock", "resumeUhdLateData",
];
const missingRangeCases = ["seekResumeLateRangeUhd", "seekResumeNoRangeUhd", "seekResumeNoRangeHintUhd"];
const earlySeekCases = ["seekResumeLoadingUhd", "seekResumeLoadingArrowsUhd", "seekResumeLoadingDirectUhd", "seekResumePastEndUhd", ...missingRangeCases];
const directStallCases = [
  "seekResumeDirectStallUhd", "seekResumeDirectBufferedUhd", "seekResumeDirectPrefixUhd", "seekResumeDirectGrowingUhd",
  "seekResumeFinalNativeUhd",
];
const resumeSeekCases = [
  "seekResumePartialRangeUhd", "seekResumeGapUhd", "seekResumeLateDurationUhd",
  "seekResumeUhd", "seekResumePendingUhd", "seekResumeDirectUhd", "seekResumeIgnoredUhd",
  "seekResumePlainRangeUhd", "seekResumePausedUhd", ...earlySeekCases, ...directStallCases,
];
const doubleSeekCases = [
  "seekDoubleUhd", "seekInFlight", "seekDuringPreroll", "seekSlowUhd", "seekRetryTarget", "seekRetryLostMetadata", "seekUhdTimeout", "seekUhdTentative",
];

async function checkNativeResume(browser, modes = [
  "stuck", "stuckForever", "honored", "delayed", "early", "overshoot", "ignored", "range", "unsupported", "manual", "paused", "late",
  "scrub", "seekStall", "seekFrozen", "seekIgnored", "seekHold", "seekError",
  ...keyframeCases,
  ...captionCases,
  ...resumeBufferCases,
  "resumeUhdParallelCc", "resumeParallelCc",
  ...uhdStallCases,
  ...resumeSeekCases,
  ...doubleSeekCases,
]) {
  for (const mode of modes) {
    const episode = ["paused", "network", "episodeError", "seekStall", "seekBurst", "captionSeek", "resumePreroll", "seekInFlight"].includes(mode);
    const recovery = resumeRecoveryModes.includes(mode);
    const key = episode ? "f39a210b5d1ac46b:Episode:301" : "f39a210b5d1ac46b:Movie:100";
    const expired = mode === "expired";
    const seeking = mode === "scrub" || mode.startsWith("seek");
    const caption = captionCases.includes(mode);
    const buffering = resumeBufferCases.includes(mode);
    const earlySeek = earlySeekCases.includes(mode);
    const parallelCc = mode === "resumeUhdParallelCc" || mode === "resumeParallelCc";
    const backup = mode === "resumeUhdSlowBackup";
    const uhdTitle = earlySeek || mode === "resumeUhdParallelCc" || backup || mode === "resumeUhdSlowDirect" || mode === "stuckForever";
    const embedded = embeddedCases.includes(mode);
    const restore = mode === "saved" || expired || recovery || mode === "preparing" || seeking || caption || buffering
      || uhdStallCases.includes(mode) || parallelCc || (playbackCases.includes(mode) && !embedded);
    const { page, errors } = await fixture(browser, {
      feeds: uhdTitle ? { get_vod_streams: [
        {...movies[0], name: "Orbit 4K", container_extension: "mkv"},
        ...(backup ? [{...movies[1], name: "Orbit", container_extension: "mkv"}] : []),
      ] } : {},
      library: {
        positions: { [key]: 90.375 },
        episode_subtitles: embedded ? { [key]: { embedded: mode === "missingDutch"
          ? {id: "2", label: "Track 2", language: "dutch", cc: false}
          : {id: "1", label: "Track 1 CC", language: "english", cc: true},
        } } : restore ? { [key]: { external: {
          subtitle: { name: "Track 1 CC", language: "english", cc: true,
            download: { sidecar: origin + (parallelCc ? "/selected/track.srt" : "/track.srt") } },
          timing: { offset: 0.25, auto: expired, manual_choice: !expired && !backup },
        } } } : {},
        ...(episode ? {
          series: { "f39a210b5d1ac46b:Series:200": {
            series: {kind: "series", id: "200", title: "Orbit Again"}, episode_id: "301",
            season: 1, episode: 1, finished: false,
          } },
        } : {
          recent: { [key]: {
            kind: "movie", id: "100", title: uhdTitle ? "Orbit 4K" : "Orbit", extension: "mkv",
            sidecars: mode === "late" || mode.startsWith("stuck") || expired ? [] : [
              { name: "Track 1 CC", lang: "en", url: origin + "/track.srt" },
              ...(mode === "missingDutch" ? [{ name: "Track 2", lang: "nl", url: origin + "/alternate/track.srt" }] : []),
            ],
          } },
        }),
      },
    });
    await page.route(/\/(movie|series)\//, route => {
      if (route.request().resourceType() !== "media") return route.fulfill({ status: 416 });
    });
    let downloads = 0;
    await page.route("**/track.srt", route => {
      downloads++;
      if (expired) return route.fulfill({ status: 404 });
      if (parallelCc && route.request().url().endsWith("/selected/track.srt")) {
        return route.fulfill({contentType: "text/plain", body: "1\n00:01:30,000 --> 00:01:33,000\nSaved line\n"});
      }
      return route.fulfill({
        contentType: "text/plain", body: (resumeSeekCases.includes(mode)
          ? "1\n00:01:10,000 --> 00:01:13,000\nEarlier line\n\n2" : "1") +
          "\n00:01:30,000 --> 00:01:33,000\nFirst line\n" +
          (caption ? "\n2\n00:01:32,000 --> 00:01:38,000\nSecond line\n" : ""),
      });
    });
    await page.addInitScript(() => {
      window.webOSSystem = {};
      const get = IDBObjectStore.prototype.get;
      IDBObjectStore.prototype.get = function(key) {
        if (typeof key === "string" && key.startsWith("subtitle:")) window.readSavedCaption = true;
        return get.call(this, key);
      };
      window.playback = { time: 0, ready: 0, paused: true, seeks: [], plays: [], reloads: [] };
      Object.defineProperties(HTMLMediaElement.prototype, {
        seekable: { get() {
          const ranges = playback.ranges || [[0, 600]];
          return { length: playback.noRange ? 0 : ranges.length, start: i => ranges[i][0], end: i => ranges[i][1] };
        } },
        seeking: { get() { return !!playback.seeking; } },
        currentSrc: { get() { return this.src || this.querySelector("source")?.src || ""; } },
        readyState: { get() { return playback.ready; } },
        paused: { get() { return playback.paused; } },
        duration: { get() { return 600; } },
        currentTime: {
          get() { return playback.time; },
          set(value) {
            if (playback.noRange) return;
            if (playback.waitForSeek) playback.seeking = true;
            else playback.time = value;
            playback.seeks.push(value);
          },
        },
        play: { value: async function() {
          playback.plays.push(this.querySelector("track[data-online]")?.readyState ?? null);
          playback.paused = false;
          await Promise.resolve();
          if (playback.ready >= 2) this.dispatchEvent(new Event("playing"));
        }},
        load: { value() { if (this.src) playback.reloads.push(this.src); } },
        pause: { value() { playback.paused = true; queueMicrotask(() => this.dispatchEvent(new Event("pause"))); } },
      });
    });
    await page.goto(origin);
    await chooseViewer(page);
    await page.click(episode ? '#navigation [data-value=series]' : '#navigation [data-value=movies]');
    const source = page.locator("video source");
    const beforeSource = mode === "seekResumeNoRangeHintUhd";
    if (parallelCc) await openWithSlowHeader(page);
    else if (backup) await openWithBackup(page);
    else if (!beforeSource) await page.click("#continue-watching [data-cmd=continue-item]");
    if (earlySeek) {
      if (!beforeSource) await source.waitFor({state: "attached", timeout: 2500});
      if (mode === "seekResumeLoadingArrowsUhd") {
        await page.keyboard.press("ArrowLeft");
        await page.keyboard.press("ArrowLeft");
        await page.keyboard.press("ArrowRight");
        await page.keyboard.press("ArrowLeft");
        assert.match(await page.textContent("#subtitle-loading-status"), /1:10/);
        assert.equal(await page.evaluate(() => document.activeElement.id), "vod-loading");
      } else await page.evaluate(({beforeSource, pastEnd}) => {
        if (pastEnd) {
          Object.defineProperty(document.querySelector("#video"), "duration", {get: () => playback.ready ? 105 : NaN});
          playback.ranges = [[0, 105]];
        }
        // Keep the key events in the opening task to test a destination handed to the native source itself.
        if (beforeSource) document.querySelector("#continue-watching [data-cmd=continue-item]").click();
        playback.noRange = true;
        for (let i = 0; i < 2; i++) {
          document.activeElement.dispatchEvent(new KeyboardEvent("keydown", {
            keyCode: pastEnd ? 417 : 412, bubbles: true, cancelable: true,
          }));
        }
      }, {beforeSource, pastEnd: mode === "seekResumePastEndUhd"});
      assert.match(await page.textContent("#subtitle-loading-title"), /4K/);
      if (beforeSource) assert.match(await page.textContent("#subtitle-loading-status"), /1:10/,
        "the loading overlay shows the requested position after both rewind steps");
      assert.deepEqual(await page.evaluate(() => [playback.ready, playback.seeks]), [0, []],
        "do not seek a decoder with no metadata or ranges");
    }
    await source.waitFor({state: "attached", timeout: 2500});
    const options = JSON.parse(decodeURIComponent((await source.getAttribute("type")).split("mediaOption=")[1]));
    const nativeStart = options.option.transmission.playTime.start;
    assert.equal(nativeStart, beforeSource ? 70375 : 90375);
    if (restore) {
      await page.waitForFunction(() => window.readSavedCaption, null, {timeout: 1100});
      assert.equal(await page.locator("video").evaluate(v => v.preload), "auto");
      assert.deepEqual(await page.evaluate(() => playback.plays), []);
      assert.equal(await page.locator("video track[data-online]").count(), 0, "wait for media identity");
      if (expired) {
        await page.waitForTimeout(140);
        await page.evaluate(() => {
          document.querySelector("video").addTextTrack("captions", "Track 2 CC", "en").mode = "disabled";
        });
      }
    }
    if (mode === "preparing") {
      const url = await source.evaluate(node => {
        const video = node.parentElement;
        node.dispatchEvent(new Event("error"));
        video.dispatchEvent(new Event("error"));
        return video.src;
      });
      await page.waitForFunction(() => playback.reloads.length === 1, null, {timeout: 2600});
      assert.deepEqual(await page.evaluate(() => [playback.reloads, playback.plays]), [[url], []],
        "reconnect during preparation without starting ahead of the captions");
      await page.evaluate(() => {
        playback.ready = 4;
        document.querySelector("video").dispatchEvent(new Event("loadedmetadata"));
      });
      await page.waitForFunction(() => playback.plays.length);
      assert.deepEqual(await page.evaluate(() => [playback.seeks, playback.plays]), [[90.375], [2]]);
      assert.equal(downloads, 1);
      assert.deepEqual(errors, []);
      await page.close();
      continue;
    }
    if (mode.startsWith("stuck")) {
      await page.waitForTimeout(1200);
      await page.evaluate(() => {
        const start = performance.now();
        window.advanceRequest = ms => { performance.now = () => start + ms; };
        advanceRequest(14500);
        document.querySelector("video").dispatchEvent(new Event("stalled"));
      });
      await page.waitForTimeout(1300);
      assert.deepEqual(await page.evaluate(() => playback.plays), [null], "keep the first active request even without a resolution label");
      await page.evaluate(() => advanceRequest(20000));
      await page.waitForFunction(() => document.querySelector("video").src.endsWith("100.mkv"), null, {timeout: 2500});
      if (mode === "stuckForever") {
        await page.waitForTimeout(1200);
        await page.evaluate(() => advanceRequest(40000));
        await page.waitForFunction(() => !document.querySelector("video[src], video source"), null, {timeout: 2500});
        assert.deepEqual(await page.evaluate(() => [playback.plays, playback.reloads]), [[null, null], []],
          "stop after both routes exhaust their metadata deadline without a response");
        assert.deepEqual(errors, []);
        await page.close();
        continue;
      }
      await page.evaluate(() => {
        playback.ready = 4;
        document.querySelector("video").dispatchEvent(new Event("loadedmetadata"));
      });
      assert.deepEqual(await page.evaluate(() => playback.plays), [null, null], "one retry when no metadata arrived");
      assert.deepEqual(await page.evaluate(() => playback.seeks), [90.375], "retry preserves the original timestamp");
      assert.deepEqual(errors, []);
      await page.close();
      continue;
    }
    if (mode === "late") {
      assert.deepEqual(await page.evaluate(() => playback.plays), [null]);
      await source.evaluate(node => {
        playback.paused = true;
        node.dispatchEvent(new Event("error"));
      });
      await page.evaluate(() => {
        playback.ready = 1;
        document.querySelector("video").dispatchEvent(new Event("loadedmetadata"));
      });
      assert.deepEqual(await page.evaluate(() => playback.seeks), [90.375]);
      assert.deepEqual(await page.evaluate(() => playback.plays), [null, null], "retry direct playback");
      assert.deepEqual(errors, []);
      await page.close();
      continue;
    }
    if (mode === "range") {
      await page.evaluate(() => Object.assign(playback, { time: 96, noRange: true, waitForSeek: true }));
    }
    if (mode === "unsupported") {
      await source.evaluate(node => node.dispatchEvent(new Event("error")));
      await page.waitForFunction(() => document.querySelector("video").src.endsWith("100.mkv"));
    }
    if (parallelCc) {
      const video = page.locator("#video");
      await video.evaluate(v => {
        Object.defineProperty(v, "videoHeight", {value: 2160});
        Object.assign(playback, {time: 90.375, ready: 4});
        v.dispatchEvent(new Event("loadedmetadata"));
      });
      await page.waitForFunction(() => playback.plays.length);
      assert.deepEqual(await video.evaluate(v => {
        const track = v.textTracks[0];
        return [playback.plays, playback.seeks, v.textTracks.length, track.kind, track.mode, track.cues[0].text, track.cues[0].startTime];
      }), [[2], [], 1, "captions", "showing", "Saved line", 90.25], "start with the saved CC file and its offset");
      assert.equal(downloads, 1);
      assert.deepEqual(errors, []);
      await page.close();
      continue;
    }
    if (uhdStallCases.includes(mode)) {
      await checkUhdStartupStall(page, mode);
      assert.equal(downloads, 1, "a startup stall must not download the saved CC file twice");
      assert.deepEqual(errors, []);
      await page.close();
      continue;
    }
    if (resumeSeekCases.includes(mode)) {
      await checkSeekDuringResume(page, mode, nativeStart);
      assert.equal(downloads, 1, "rewinding during resume reuses the saved captions");
      assert.deepEqual(errors, []);
      await page.close();
      continue;
    }
    await page.evaluate(() => {
      playback.ready = 4;
      document.querySelector("video").dispatchEvent(new Event("loadedmetadata"));
    });
    await page.waitForFunction(() => playback.plays.length);
    if (playbackCases.includes(mode)) {
      if (embedded) await page.locator("#video").evaluate(v => v.dispatchEvent(new Event("playing")));
      await checkPlaybackRecovery(page, mode);
      assert.equal(downloads, mode === "lateCc" || mode === "ccOff" ? 0 : 1, "keep one caption file, respect later choices");
      assert.deepEqual(errors, []);
      await page.close();
      continue;
    }
    if (expired) {
      assert.equal(await page.evaluate(() => document.querySelector("video").textTracks[0].mode), "showing",
          "automatic fallback must wait for embedded captions");
      assert.equal(downloads, 1);
      assert.deepEqual(errors, []);
      await page.close();
      continue;
    }
    if (mode === "paused") {
      await page.evaluate(() => document.querySelector("video").dispatchEvent(new Event("playing")));
      await page.click("#player-play");
      assert.ok(await page.evaluate(() => playback.paused));
      await page.click("#player-play");
      await page.evaluate(() => {
        playback.time = 1;
        document.querySelector("video").dispatchEvent(new Event("timeupdate"));
      });
      assert.deepEqual(await page.evaluate(() => playback.seeks), [90.375], "pause must preserve the episode target");
      assert.deepEqual(errors, []);
      await page.close();
      continue;
    }
    assert.deepEqual(await page.evaluate(() => playback.plays), [2], "captions loaded at play");
    assert.deepEqual(await page.evaluate(() => playback.seeks), mode === "unsupported" ? [90.375] : []);
    if (mode === "range") {
      await page.evaluate(() => {
        playback.noRange = false;
        document.querySelector("video").dispatchEvent(new Event("timeupdate"));
      });
      assert.deepEqual(await page.evaluate(() => playback.seeks), [90.375], "recover when the media becomes seekable");
      await page.click("#player-back");
      await page.reload();
      await chooseViewer(page);
      await page.click('#navigation [data-value=movies]');
      await page.click("#continue-watching [data-cmd=continue-item]");
      const type = await source.getAttribute("type");
      assert.equal(JSON.parse(decodeURIComponent(type.split("mediaOption=")[1])).option.transmission.playTime.start,
        90375, "leaving mid-seek must preserve progress");
      assert.deepEqual(errors, []);
      await page.close();
      continue;
    }
    if (buffering) {
      await checkBufferedResume(page, mode);
      assert.equal(downloads, 1, "keep the loaded captions throughout buffering");
      assert.deepEqual(errors, []);
      await page.close();
      continue;
    }
    if (recovery) {
      await checkResumeRecovery(page, mode);
      assert.equal(downloads, 1, "reuse the selected caption file");
      assert.deepEqual(errors, []);
      await page.close();
      continue;
    }
    if (caption) {
      await checkCaptionRecovery(page, mode);
      assert.equal(downloads, 1, "repair reuses the loaded file");
      assert.deepEqual(errors, []);
      await page.close();
      continue;
    }
    if (seeking) {
      await checkInteractiveSeek(page, mode);
      assert.equal(downloads, 1, "keep the loaded captions");
      assert.deepEqual(errors, []);
      await page.close();
      continue;
    }
    if (mode === "manual") await page.click("[data-cmd=forward]");
    if (mode === "delayed") await page.waitForTimeout(350);
    await page.evaluate(mode => {
      playback.time = ({honored: 90.42, delayed: 90.725, early: 89, overshoot: 91.8, saved: 84.2, manual: 30})[mode] ?? 1;
      document.querySelector("video").dispatchEvent(new Event("timeupdate"));
    }, mode);
    if (mode === "ignored") await page.waitForFunction(() => playback.seeks.length);
    assert.deepEqual(await page.evaluate(() => playback.seeks),
        ["honored", "delayed"].includes(mode) ? [] : mode === "manual" ? [30] : [90.375]);
    if (mode === "saved") {
      const current = await page.evaluate(() => {
        const video = document.querySelector("video");
        video.dispatchEvent(new Event("seeked"));
        video.dispatchEvent(new Event("timeupdate"));
        const tracks = Array.from(video.textTracks).filter(track => track.mode === "showing");
        return [playback.seeks, tracks.length, tracks[0].kind, tracks[0].cues[0].startTime, playback.time];
      });
      assert.deepEqual(current, [[90.375], 1, "captions", 90.25, 90.375]);
      assert.equal(downloads, 1);
    }
    await page.click("#player-back");
    assert.equal(await source.count(), 0);
    assert.deepEqual(errors, []);
    await page.close();
  }
}

async function checkPlaybackRecovery(page, mode) {
  const video = page.locator("#video");
  const tick = time => video.evaluate((v, t) => {
    playback.time = t;
    v.dispatchEvent(new Event("timeupdate"));
  }, time);
  await tick(90.375);
  await page.waitForTimeout(650);
  await tick(91.375);
  if (mode === "ccOff") {
    await page.click("#player-subs");
    await page.click("[data-cmd=track-off]");
    await page.keyboard.press("Escape");
  }
  if (mode === "lateCc") {
    await video.evaluate(v => {
      v.addTextTrack("captions", "Track 1 CC", "en").mode = "disabled";
    });
  }
  if (embeddedCases.includes(mode)) {
    await page.waitForTimeout(1450);
    await tick(93);
    if (mode === "ccOff") {
      assert.equal(await video.evaluate(v => v.textTracks.length), 0);
    } else {
      await page.waitForFunction(() => Array.from(document.querySelector("video").textTracks)
        .some(t => t.mode === "showing"), null, {timeout: 2500});
      assert.equal(await video.evaluate(v => v.textTracks.length), 1);
      assert.equal(await video.evaluate(v => v.textTracks[0].language), mode === "missingDutch" ? "nl" : "en");
    }
    return;
  }
  await tick(93);
  if (mode === "longPlayback") {
    const result = await video.evaluate(async v => {
      Object.defineProperty(v, "duration", { value: 9000 });
      const track = v.textTracks[0];
      const count = document.getElementsByTagName("*").length;
      for (let i = 1; i <= 14400; i++) {
        playback.time = 93 + i / 2;
        if (i % 480 === 0) {
          v.dispatchEvent(new Event("waiting"));
          v.dispatchEvent(new Event("playing"));
          await new Promise(resolve => setTimeout(resolve, 0));
        }
        v.dispatchEvent(new Event("timeupdate"));
      }
      return [v.currentTime, playback.reloads, playback.seeks, v.textTracks.length,
        v.textTracks[0] === track, track.mode, document.getElementsByTagName("*").length - count];
    });
    const extraNodes = result.pop();
    assert.deepEqual(result, [7293, [], [], 1, true, "showing"], "two simulated hours of progress keep one CC track");
    assert.ok(extraNodes <= 10, "timeline updates should not accumulate controls");
    return;
  }
  if (mode === "seekGap") {
    await page.evaluate(() => { playback.ranges = [[0, 60], [90, 600]]; });
    await page.click("#player-rewind");
    await page.waitForFunction(() => playback.seeks.length);
    assert.deepEqual(await page.evaluate(() => playback.seeks), [90], "snap to an available boundary");
    await tick(90);
    await page.waitForTimeout(210);
    await tick(90.25);
    assert.equal(await video.evaluate(v => v.muted || v.hasAttribute("data-preroll")), false);
    await page.click("#player-forward");
    await page.evaluate(() => { playback.ranges = [[0, 99], [130, 600]]; });
    await page.waitForFunction(() => playback.seeks.length === 2);
    assert.equal(await page.evaluate(() => playback.seeks[1]), 130, "recheck the range before sending a queued seek");
    return;
  }
  const jumpClock = () => page.evaluate(() => {
    const next = performance.now() + 30000;
    Object.defineProperty(performance, "now", { configurable: true, value: () => next });
  });
  const wait = () => video.evaluate(v => {
    playback.ready = 2;
    v.dispatchEvent(new Event("waiting"));
    v.dispatchEvent(new Event("stalled"));
  });
  const interrupt = () => video.evaluate(v => {
    playback.time = 0;
    playback.ready = 0;
    playback.paused = true;
    v.dispatchEvent(new Event("error"));
  });
  if (mode === "movieStall") {
    await page.click("#player-play");
    await jumpClock();
    await page.waitForTimeout(1100);
    assert.equal(await page.evaluate(() => playback.plays.length), 1, "do not resume a user pause");
    await page.click("#player-play");
    await wait();
    await page.waitForTimeout(1200);
    await page.evaluate(() => { playback.ready = 4; });
    await tick(94.125);
    await wait();
    await page.waitForTimeout(1200);
    assert.equal(await page.evaluate(() => playback.plays.length), 2, "short buffering preserves the stream");
    await jumpClock();
  } else {
    await interrupt();
  }
  const expected = mode === "movieStall" ? 94125 : 93000;
  await page.waitForFunction(ms => {
    const type = document.querySelector("source[data-resume]")?.type;
    return type && JSON.parse(decodeURIComponent(type.split("mediaOption=")[1])).option.transmission.playTime.start === ms;
  }, expected, {timeout: 3200});
  await video.evaluate((v, ms) => {
    playback.time = ms / 1000;
    playback.ready = 4;
    v.dispatchEvent(new Event("loadedmetadata"));
    v.dispatchEvent(new Event("playing"));
  }, expected);
  await tick(expected / 1000);
  await tick(expected / 1000 + 0.25);
  assert.deepEqual(await video.evaluate(v => [v.textTracks.length, v.textTracks[0].mode, v.textTracks[0].cues[0].startTime]),
    [1, "showing", 90.25], "keep the chosen file and its offset");
  if (mode === "episodeError") {
    await page.waitForTimeout(650);
    await tick(94);
    await interrupt();
    await page.waitForFunction(() => playback.plays.length === 3);
    await interrupt();
    await page.waitForFunction(() => !document.querySelector("source[data-resume]"));
    assert.ok(await page.textContent("#player-notice"), "leave a manual retry after two interruptions");
    assert.equal(await page.evaluate(() => playback.plays.length), 3);
  }
}

async function checkArchiveRetry(browser) {
  const { page, errors } = await fixture(browser, {
    feeds: { get_live_streams: [{...responses.get_live_streams[0], tv_archive: 1, tv_archive_duration: 1}] },
  });
  try {
    await page.route("**/xmltv.php?*", route => {
      const now = Math.floor(Date.now() / 1800000) * 1800000;
      const stamp = i => new Date(now + i * 1800000).toISOString().slice(0, 19).replace(/[^0-9]/g, "") + " +0000";
      const entries = [-3, -2, -1, 0, 1].map(i =>
        '<programme channel="ch1" start="' + stamp(i) + '" stop="' + stamp(i + 1) + '"><title>Chapter ' + i + '</title></programme>');
      return route.fulfill({ contentType: "application/xml", body: "<tv>" + entries.join("") + "</tv>" });
    });
    await page.addInitScript(() => {
      window.webOSSystem = {};
      window.attempts = [];
      Object.defineProperties(HTMLMediaElement.prototype, {
        src: { get() { return this.uri || ""; }, set(url) { this.uri = url; } },
        readyState: { get: () => 4 },
        paused: { get: () => false },
        play: { value: async function() {
          const path = new URL(this.src).pathname;
          await Promise.resolve();
          if (path.startsWith("/timeshift/") || path.startsWith("/movie/")) attempts.push(path);
          else this.dispatchEvent(new Event("playing"));
        }},
        load: { value() {} },
      });
    });
    await page.goto(origin);
    await chooseViewer(page);
    await page.click(".result-row");
    await page.keyboard.press("ArrowUp");
    await page.click("#live-guide-switch");
    await page.waitForSelector(".guide-programme[aria-current=time]");
    await page.click("[data-cmd=live-guide-time][data-value=prev]");
    const replay = page.locator(".guide-programme[data-replay]").first();
    const label = await replay.getAttribute("aria-label");
    await replay.click();
    await page.click("[data-cmd=live-guide-archive]");
    await page.waitForFunction(() => attempts.length === 1);
    const fail = () => page.locator("#video").evaluate(v => v.dispatchEvent(new Event("error")));
    await fail();
    await page.waitForFunction(() => attempts.length === 2);
    await fail();
    await page.keyboard.press("Enter");
    await page.waitForFunction(() => attempts.length === 3);
    const [first, second, retry] = await page.evaluate(() => attempts);
    assert.match(first, /^\/timeshift\//);
    assert.notEqual(first, second);
    assert.equal(retry, first, "retry the same broadcast, never a movie with the channel ID");
    await page.click("#player-back");
    await page.waitForSelector(".guide-detail [data-cmd=live-guide-archive]:focus");
    assert.ok(label.includes(await page.textContent(".guide-detail h2")));
    assert.deepEqual(errors, []);
  } finally { await page.close(); }
}

async function openWithSlowHeader(page) {
  let header;
  await page.route("**/100.mkv", route => {
    if (route.request().resourceType() === "media") return route.fallback();
    header = route;
  });
  await Promise.all([
    page.waitForRequest(r => r.url().endsWith("/100.mkv") && r.headers().range === "bytes=0-65535"),
    page.click("#continue-watching [data-cmd=continue-item]"),
  ]);
  await page.waitForTimeout(600);
  assert.deepEqual(await page.locator("#video").evaluate(v => [
    !!window.readSavedCaption, !!v.currentSrc, v.textTracks.length, playback.plays,
  ]), [true, false, 0, []], "look up the saved CC during the pending header without applying it before metadata");
  const file = editionFile(false);
  await header.fulfill({status: 206, headers: {"Content-Range": `bytes 0-65535/${file.length}`}, body: file.subarray(0, 65536)});
}

async function openWithBackup(page) {
  const reads = new Set();
  await page.route("**/*.mkv", route => {
    if (route.request().resourceType() === "media") return route.fallback();
    const id = path.basename(route.request().url());
    reads.add(id);
    const primary = id === "100.mkv";
    const file = editionFile(primary, primary ? 3840 : 1920);
    return route.fulfill({status: 206, headers: {"Content-Range": `bytes 0-65535/${file.length}`}, body: file.subarray(0, 65536)});
  });
  await page.click('[data-cmd="catalog-section"][data-value="all"]');
  await page.locator('.poster-grid [data-value="Movie:100"]').first().click();
  await page.waitForFunction(() => !!localStorage.getItem("iptv-rs.presentation-recent"), null, {timeout: 3000});
  assert.deepEqual([...reads].sort(), ["100.mkv", "101.mkv"]);
  await page.click(".detail [data-cmd=watch]");
}

async function checkUhdStartupStall(page, mode) {
  const video = page.locator("#video");
  await video.evaluate(v => {
    Object.defineProperty(v, "videoHeight", {value: 2160, configurable: true});
    playback.ready = 1;
    v.dispatchEvent(new Event("loadedmetadata"));
  });
  await page.waitForFunction(() => playback.plays.length === 1);
  assert.deepEqual(await video.evaluate(v => [v.readyState, v.currentTime, v.paused, v.seeking]), [1, 0, false, false]);
  if (mode === "resumeUhdIdlePrefix") {
    await video.evaluate(v => {
      Object.defineProperties(v, {
        buffered: {value:{length:1, start:()=>0, end:()=>4}},
        networkState: {value:HTMLMediaElement.NETWORK_IDLE},
      });
      const start = performance.now();
      performance.now = () => start + 1400;
      v.dispatchEvent(new Event("timeupdate"));
    });
    assert.deepEqual(await page.evaluate(() => playback.seeks), [90.375],
      "do not wait four seconds for a stopped prefix download when the target is seekable");
    return;
  }
  if (mode === "resumeUhdPrefix") {
    await video.evaluate(v => {
      window.startupTrack = v.textTracks[0];
      Object.defineProperty(v, "buffered", { value: { length: 1, start: () => 0, end: () => 4 } });
      playback.ranges = [[0, 4], [100, 600]];
      v.dispatchEvent(new Event("stalled"));
      const start = performance.now();
      performance.now = () => start + 5300;
    });
    await page.waitForTimeout(1200);
    assert.deepEqual(await page.evaluate(() => playback.seeks), [], "do not seek into a gap");
    await page.evaluate(() => { playback.ranges = [[0, 4], [80, 600]]; });
    await page.waitForFunction(() => playback.seeks.length, null, {timeout: 2600});
    await video.evaluate(v => {
      playback.ready = 4;
      for (const event of ["seeked", "playing", "timeupdate"]) v.dispatchEvent(new Event(event));
    });
    await page.waitForTimeout(600);
    assert.deepEqual(await video.evaluate(v => {
      playback.time += 0.75;
      v.dispatchEvent(new Event("timeupdate"));
      return [playback.seeks, playback.plays, playback.reloads, v.textTracks[0] === startupTrack, startupTrack.cues[0].startTime];
    }), [[90.375], [2], [], true, 90.25], "recover the buffered prefix once on the same connection with the same CC");
    return;
  }
  if (mode === "resumeUhdFalseClock" || mode === "resumeUhdLateData") {
    const late = mode === "resumeUhdLateData";
    await video.evaluate((v, late) => {
      Object.assign(playback, { time: 90.375, ready: late ? 2 : 4 });
      v.dispatchEvent(new Event("playing"));
      v.dispatchEvent(new Event("timeupdate"));
      if (late) {
        v.dispatchEvent(new Event("waiting"));
        const now = performance.now.bind(performance);
        performance.now = () => now() + 2400;
        Object.assign(playback, { time: 92.75, ready: 4 });
        v.dispatchEvent(new Event("playing"));
        v.dispatchEvent(new Event("timeupdate"));
      }
    }, late);
    await page.waitForTimeout(600);
    await video.evaluate((v, late) => {
      playback.time = late ? 93.375 : 150;
      v.dispatchEvent(new Event("timeupdate"));
    }, late);
    await page.click("#player-back");
    await page.click("#continue-watching [data-cmd=continue-item]");
    const type = await video.locator("source[data-resume]").getAttribute("type", {timeout: 3000});
    assert.equal(JSON.parse(decodeURIComponent(type.split("mediaOption=")[1])).option.transmission.playTime.start,
      late ? 93375 : 90375, "only continuous playback can replace the saved position");
    return;
  }
  const stalled = await video.evaluate((v, mode) => {
    window.startupTrack = v.textTracks[0];
    if (mode === "resumeUhdPartial") {
      Object.defineProperty(v, "buffered", {value: {length: 1, start: () => 0, end: () => 5}});
    } else if (mode === "resumeUhdStallSeeking") {
      playback.seeking = true;
      v.dispatchEvent(new Event("seeking"));
    } else if (mode === "resumeUhdStallAtFrame") {
      Object.assign(playback, {time: 90.375, ready: 2});
      v.dispatchEvent(new Event("loadeddata"));
    } else if (mode === "resumeUhdStallAfterProgress") {
      Object.assign(playback, {time: 90.375, ready: 4});
      v.dispatchEvent(new Event("playing"));
      playback.time = 90.625;
      v.dispatchEvent(new Event("timeupdate"));
      Object.assign(playback, {time: 0, ready: 1});
      v.dispatchEvent(new Event("waiting"));
    }
    const start = performance.now();
    v.dispatchEvent(new Event("stalled"));
    return start;
  }, mode);
  const slowDirect = mode === "resumeUhdSlowDirect" || mode === "resumeUhdSlowBackup";
  const fallback = mode === "resumeUhdNoFrame" || slowDirect;
  if (fallback) {
    await page.waitForFunction(() => document.querySelector("#video").src.endsWith("100.mkv")
      && playback.plays.length === 2, null, {timeout: 3000});
    const elapsed = await page.evaluate(start => performance.now() - start, stalled);
    assert.ok(elapsed >= 500 && elapsed < 3000, "allow transient stalls, then retry before the ordinary resume timeout");
    if (slowDirect) {
      await video.evaluate(v => {
        Object.defineProperty(v, "videoHeight", {value: 0, configurable: true});
        playback.ready = 0;
        const start = performance.now();
        window.directClock = ms => { performance.now = () => start + ms; };
        directClock(0);
      });
      await page.waitForTimeout(1100);
      await page.evaluate(() => directClock(8500));
      // The backup-edition timeout runs on a separate five-second wall timer.
      await page.waitForTimeout(mode === "resumeUhdSlowBackup" ? 4400 : 1100);
      assert.ok(await video.evaluate(v => v.src.endsWith("100.mkv")), "keep the UHD file while waiting for metadata");
      assert.deepEqual(await page.evaluate(() => [playback.plays, playback.reloads, playback.seeks]), [[2, 2], [], []],
        "give the direct UHD source time to receive metadata before restarting it");
      await video.evaluate(v => {
        directClock(9000);
        Object.defineProperty(v, "videoHeight", {value: 2160});
        playback.ready = 1;
      });
    }
    await video.evaluate(v => v.dispatchEvent(new Event("loadedmetadata")));
    assert.equal(await video.evaluate(v => v.currentTime), 90.375, "apply the saved position to the same edition");
  } else {
    await page.waitForTimeout(mode === "resumeUhdStallCleared" ? 300 : 3100);
  }
  await video.evaluate(v => {
    Object.assign(playback, {time: 90.375, ready: 4, seeking: false});
    v.dispatchEvent(new Event("playing"));
    playback.time += 0.25;
    v.dispatchEvent(new Event("timeupdate"));
  });
  await page.waitForTimeout(mode === "resumeUhdStallCleared" ? 2800 : 700);
  const result = await video.evaluate(v => {
    playback.time += 0.5;
    v.dispatchEvent(new Event("timeupdate"));
    return [!!v.querySelector("source[data-resume]"), playback.plays, playback.reloads, playback.seeks,
      v.paused, v.currentTime, v.textTracks.length, v.textTracks[0] === startupTrack, startupTrack.mode, startupTrack.cues[0].startTime];
  });
  assert.deepEqual(result, [!fallback, fallback ? [2, 2] : [2], [], fallback ? [90.375] : [],
    false, 91.125, 1, true, "showing", 90.25], "retry only before the decoder has obtained a frame");
}

async function checkBufferedResume(page, mode) {
  const video = page.locator("#video");
  if (mode.startsWith("resumeUhdKeyframe")) {
    const muted = mode.endsWith("Muted");
    const unsupported = mode.endsWith("Unsupported");
    if (unsupported) await video.evaluate(v => {
      Object.defineProperty(v, "playbackRate", {
        get: () => 1,
        set() { throw new DOMException("Unsupported rate", "NotSupportedError"); },
      });
    });
    if (muted) await video.evaluate(v => {
      let rate = 1;
      let ignoredReset = false;
      Object.defineProperty(v, "playbackRate", {
        get: () => rate,
        set(value) {
          if (value === 1 && !ignoredReset) {
            ignoredReset = true;
            return;
          }
          rate = value;
        },
      });
    });
    await video.evaluate((v, muted) => {
      Object.defineProperties(v, {
        videoHeight: {value: 2160},
        buffered: {value: {length: 1, start: () => 0, end: () => 89}},
      });
      window.resumeTrack = v.textTracks[0];
      v.muted = muted;
      playback.time = 86;
      v.dispatchEvent(new Event("timeupdate"));
    }, muted);
    const status = () => video.evaluate(v => [
      playback.seeks, playback.plays.length, playback.reloads.length, v.hasAttribute("data-preroll"),
      v.muted, v.textTracks[0] === resumeTrack, resumeTrack.mode, resumeTrack.cues[0].startTime,
    ]);
    assert.deepEqual(await status(), [[], 1, 0, true, true, true, "showing", 90.25],
      "let the decoder reach its destination from a buffered UHD keyframe without a second seek");
    for (const time of [86.1, 88.1, 89.95, 90.375, 90.6]) {
      await video.evaluate((v, time) => {
        playback.time = time;
        v.dispatchEvent(new Event("timeupdate"));
      }, time);
      if (unsupported) assert.equal(await video.evaluate(v => v.playbackRate), 1);
      else if (time === 86.1) assert.ok(await video.evaluate(v => v.muted && v.playbackRate > 1),
        "only speed up the hidden lead-in on a decoder that accepts rate changes");
      if (time >= 89.95) assert.equal(await video.evaluate(v => v.playbackRate), 1);
    }
    assert.deepEqual(await status(), [[], 1, 0, false, muted, true, "showing", 90.25],
      "restore picture, audio and the existing CC at the requested time");
    return;
  }
  await video.evaluate((v, mode) => {
    window.resumeTrack = v.textTracks[0];
    if (mode === "resumeUhd") Object.defineProperty(v, "videoHeight", {value: 2160});
    playback.time = 1;
    v.dispatchEvent(new Event("timeupdate"));
    v.dispatchEvent(new Event("seeking"));
    playback.ready = 2;
    v.dispatchEvent(new Event("waiting"));
    v.dispatchEvent(new Event("seeked"));
    if (mode === "resumeStalled") v.dispatchEvent(new Event("stalled"));
  }, mode);
  const sameStream = async () => {
    assert.deepEqual(await video.evaluate(v => [
      playback.plays.length, playback.reloads.length, playback.seeks, !!v.querySelector("source[data-resume]"),
    ]), [1, 0, [90.375], true], "do not abort a native resume while the decoder is catching up");
  };
  if (mode === "resumeLateUhd") {
    await page.waitForTimeout(2100);
    await video.evaluate(v => {
      Object.defineProperty(v, "videoHeight", { value: 2160 });
      v.dispatchEvent(new Event("resize"));
    });
  }
  const waitBeforeFirstFrame = {resumeUhd: 7400, resumeLateUhd: 5300, resumePreroll: 3500, resumeStalled: 800};
  await page.waitForTimeout(waitBeforeFirstFrame[mode]);
  await sameStream();
  await video.evaluate(v => {
    playback.ready = 4;
    v.dispatchEvent(new Event("playing"));
  });
  // webOS reports the requested time before it exposes the earlier keyframe.
  for (let step = mode === "resumePreroll" ? -24 : 0; step <= 4; step++) {
    await video.evaluate((v, time) => {
      playback.time = time;
      v.dispatchEvent(new Event("timeupdate"));
    }, 90.375 + step * 0.25);
    await page.waitForTimeout(250);
  }
  await sameStream();
  assert.deepEqual(await video.evaluate(v => [v.textTracks[0] === resumeTrack, resumeTrack.mode,
    resumeTrack.cues[0].startTime, v.currentTime]), [true, "showing", 90.25, 91.375]);
}

async function checkCaptionRecovery(page, mode) {
  const video = page.locator("#video");
  await video.evaluate((v, stale) => {
    playback.time = 90.375;
    v.dispatchEvent(new Event("timeupdate"));
    window.originalTrack = v.querySelector("track[data-online]").track;
    window.captionUrl = v.querySelector("track[data-online]").src;
    Object.defineProperty(originalTrack, "activeCues", {
      get: () => Array.from(originalTrack.cues).filter(c =>
        stale || (c.startTime <= playback.time && playback.time < c.endTime)),
    });
    playback.time = 92.5;
    v.dispatchEvent(new Event("timeupdate"));
  }, ["captionStale", "captionSeek", "captionPausedSeek", "captionResumeJump", "captionResumeReady"].includes(mode));
  if (mode === "captionResumeJump" || mode === "captionResumeReady") {
    const result = await video.evaluate((v, event) => {
      if (event === "timeupdate") playback.ready = 2;
      playback.time = 170;
      v.dispatchEvent(new Event(event));
      return [originalTrack.mode, v.textTracks.length, v.querySelector("track[data-online]").src === captionUrl,
        playback.reloads.length, playback.seeks.length];
    }, mode === "captionResumeJump" ? "timeupdate" : "playing");
    assert.deepEqual(result, ["disabled", 1, true, 0, 0],
      "discard a stale line at the resume event without waiting for a one-second timer");
    return;
  }
  if (mode === "captionPausedSeek") {
    await page.click("#player-play");
    await video.evaluate(v => {
      playback.seeking = true;
      v.dispatchEvent(new Event("seeking"));
      playback.time = 91;
      playback.seeking = false;
      v.dispatchEvent(new Event("seeked"));
    });
    await page.waitForFunction(() => {
      const el = document.querySelector("track[data-online]");
      return el && el.track !== originalTrack && el.readyState === 2;
    }, null, {timeout: 2000});
    assert.deepEqual(await video.evaluate(v => [
      v.paused, v.currentTime, originalTrack.mode, v.textTracks.length, v.textTracks[0].mode, playback.reloads.length,
    ]), [true, 91, "disabled", 1, "showing", 0], "clear a future line on the paused destination frame");
    await video.evaluate(v => {
      window.repaired = v.textTracks[0];
      Object.defineProperty(repaired, "activeCues", {get: () => Array.from(repaired.cues)});
      v.dispatchEvent(new Event("seeked"));
    });
    assert.ok(await video.evaluate(v => repaired === v.textTracks[0]), "ignore a duplicate seeked at the same time");
    await video.evaluate(v => {
      playback.time = 70.5;
      v.dispatchEvent(new Event("seeked"));
    });
    await page.waitForFunction(() => {
      const el = document.querySelector("track[data-online]");
      return el && el.track !== repaired && el.readyState === 2;
    }, null, {timeout: 2000});
    assert.deepEqual(await video.evaluate(v => [
      v.paused, v.currentTime, repaired.mode, v.textTracks.length, v.textTracks[0].mode, playback.reloads.length,
      v.querySelector("track[data-online]").src === captionUrl,
    ]), [true, 70.5, "disabled", 1, "showing", 0, true], "repair the second paused destination without reopening media");
    return;
  }
  if (mode === "captionStale") {
    await page.waitForTimeout(1100);
    assert.ok(await video.evaluate(v => v.textTracks[0] === originalTrack && originalTrack.mode === "showing"),
      "keep two intentionally overlapping lines");
    await video.evaluate(v => {
      playback.time = 95;
      v.dispatchEvent(new Event("timeupdate"));
    });
    await page.waitForFunction(() => {
      const el = document.querySelector("track[data-online]");
      return el && el.track !== originalTrack && el.readyState === 2;
    }, null, {timeout: 2000});
    assert.deepEqual(await video.evaluate(v => {
      const el = v.querySelector("track[data-online]");
      return [originalTrack.mode, el.src === captionUrl, v.textTracks.length, el.track.mode,
        el.track.cues[1].startTime, playback.time, playback.reloads.length];
    }), ["disabled", true, 1, "showing", 92.25, 95, 0]);
    return;
  }
  if (mode === "captionEmbedded") {
    await video.evaluate(v => {
      window.embedded = v.addTextTrack("captions", "Track 2 CC", "en");
      embedded.mode = "disabled";
    });
    await page.click("#player-subs");
    await page.click("#subtitle-results [aria-pressed=true]");
    await page.click("#subtitle-versions [data-cmd=track]");
    await page.waitForFunction(() => embedded.mode === "showing");
    await video.evaluate(v => {
      window.other = v.addTextTrack("subtitles", "Track 3", "l2");
      other.mode = "disabled";
    });
  }
  const currentMode = () => page.evaluate(() => (window.embedded || originalTrack).mode);
  if (mode === "captionFreeze") {
    await page.waitForFunction(() => originalTrack.mode === "hidden", null, {timeout:4000});
  } else {
    if (mode === "captionWait") {
      await video.evaluate(v => {
        playback.paused = true;
        v.dispatchEvent(new Event("pause"));
        v.dispatchEvent(new Event("waiting"));
      });
      assert.equal(await currentMode(), "showing", "keep a paused caption readable");
      await video.evaluate(v => {
        playback.paused = false;
        v.dispatchEvent(new Event("playing"));
        v.dispatchEvent(new Event("stalled"));
      });
      assert.equal(await currentMode(), "showing", "network stall with buffered video");
    }
    await video.evaluate((v, seeking) => {
      playback.seeking = seeking;
      playback.ready = 2;
      v.dispatchEvent(new Event(seeking ? "seeking" : "waiting"));
      v.textTracks.dispatchEvent(new Event("change"));
    }, mode === "captionSeek");
    assert.equal(await currentMode(), "hidden", "clear the native layer until playback recovers");
    if (mode === "captionPause") {
      await page.click("#player-play");
      assert.deepEqual(await video.evaluate(v => [v.paused, v.currentTime, originalTrack.mode]),
        [true, 92.5, "showing"], "keep a paused caption readable when pausing during buffering");
      return;
    }
    if (mode === "captionWait") {
      await video.evaluate(v => {
        playback.time += 0.1;
        v.dispatchEvent(new Event("timeupdate"));
      });
      assert.equal(await currentMode(), "hidden", "a final timestamp while buffering is not a new frame");
    }
  }
  if (mode === "captionOff") {
    await page.click("#player-subs");
    await page.click("[data-cmd=track-off]");
  }
  if (mode === "captionEmbedded") {
    await video.evaluate(v => {
      other.mode = "showing";
      v.textTracks.dispatchEvent(new Event("change"));
    });
  }
  await video.evaluate((v, mode) => {
    Object.assign(playback,{time:95,ready:4,seeking:false});
    if (mode !== "captionFreeze" && mode !== "captionEmbedded") {
      v.dispatchEvent(new Event(mode === "captionSeek" ? "seeked" : "playing"));
    }
    v.dispatchEvent(new Event("timeupdate"));
  }, mode);
  if (mode === "captionOff") {
    assert.equal(await video.locator("track[data-online]").count(), 0);
    assert.equal(await currentMode(), "disabled", "never revive a discarded track");
    return;
  }
  if (mode === "captionEmbedded") {
    assert.deepEqual(await page.evaluate(() => [embedded.mode, other.mode]), ["showing", "disabled"],
      "do not show the decoder's default alongside the chosen track");
  }
  await page.waitForFunction(() => Array.from(document.querySelector("video").textTracks)
    .filter(t => t.mode === "showing").length === 1);
  if (mode === "captionSeek") {
    assert.equal(await currentMode(), "disabled", "discard stale cues after jumping");
    assert.equal(await video.evaluate(v => v.querySelector("track[data-online]").src === captionUrl), true);
  } else {
    assert.equal(await currentMode(), "showing", "keep the selected track if its cues are current");
  }
  assert.deepEqual(await video.evaluate(v => [v.currentTime, playback.reloads.length, playback.seeks.length]), [95,0,0]);
}

async function checkInteractiveSeek(page, mode) {
  const video = page.locator("#video");
  await video.evaluate(v => {
    playback.time = 90.375;
    v.dispatchEvent(new Event("timeupdate"));
    playback.waitForSeek = true;
  });
  if (keyframeCases.includes(mode)) {
    await checkKeyframeSeek(page, mode);
    return;
  }
  if (doubleSeekCases.includes(mode)) {
    await checkDoubleSeek(page, mode);
    return;
  }
  if (mode.startsWith("seek")) {
    const url = await video.locator("source").evaluate(node => node.src);
    await page.click("#player-rewind");
    await page.waitForFunction(() => playback.seeks.length === 1);
    if (mode === "seekHold") await page.click("#player-play");
    await video.evaluate((v, mode) => {
      if (mode === "seekFrozen" || mode === "seekIgnored") {
        playback.seeking = false;
        if (mode === "seekFrozen") playback.time = 80.375;
        v.dispatchEvent(new Event("seeked"));
        if (mode === "seekIgnored") playback.time += 0.1;
        v.dispatchEvent(new Event("timeupdate"));
      }
      if (mode === "seekError") {
        v.dispatchEvent(new Event("error"));
      } else if (mode !== "seekStall") {
        const now = performance.now.bind(performance);
        performance.now = () => now() + 7000;
        v.dispatchEvent(new Event("timeupdate"));
      }
    }, mode);
    if (mode === "seekHold") {
      await page.waitForTimeout(1200);
      assert.deepEqual(await page.evaluate(() => [playback.paused, playback.plays.length]), [true,1]);
      await page.click("#player-play");
    }
    await page.waitForFunction(total => playback.plays.length === total, mode === "seekHold" ? 3 : 2,
      {timeout: mode === "seekStall" ? 9500 : 3500});
    assert.deepEqual(await page.evaluate(() => playback.seeks), [80.375]);
    if (mode === "seekError") {
      assert.equal(await video.evaluate(v => v.src), url, "the native source failed, retry the same file directly");
    } else {
      const type = await video.locator("source").getAttribute("type");
      assert.equal(JSON.parse(decodeURIComponent(type.split("mediaOption=")[1])).option.transmission.playTime.start, 80375);
    }
    await video.evaluate(v => {
      Object.assign(playback, { time: v.querySelector("source") ? 80.375 : 0, seeking: false, waitForSeek: false });
      for (const event of ["loadedmetadata", "playing", "seeked", "timeupdate"]) v.dispatchEvent(new Event(event));
    });
    if (mode === "seekError") assert.deepEqual(await page.evaluate(() => playback.seeks), [80.375, 80.375]);
    assert.deepEqual(await video.evaluate(v => [playback.time, v.textTracks[0].mode, v.textTracks[0].cues[0].startTime]),
      [80.375, "showing", 90.25]);
    return;
  }
  const preview = await video.evaluate(v => {
    const slider = document.querySelector("#player-seek");
    slider.focus();
    for (const code of [412, 37, 37, 37, 417]) {
      slider.dispatchEvent(new KeyboardEvent("keydown", {keyCode: code, bubbles: true, cancelable: true}));
      v.dispatchEvent(new Event("timeupdate"));
    }
    return [slider.valueAsNumber, playback.seeks.length];
  });
  assert.deepEqual(preview, [60.375, 0], "preview the accumulated target without interrupting the decoder");
  await page.waitForFunction(() => playback.seeks.length);
  assert.deepEqual(await page.evaluate(() => playback.seeks), [60.375]);
  await page.click("#player-rewind");
  await video.evaluate(v => {
    Object.assign(playback, { time: 60.375, seeking: false, waitForSeek: false });
    v.dispatchEvent(new Event("seeked"));
  });
  await page.waitForFunction(() => playback.seeks.length === 2);
  assert.deepEqual(await page.evaluate(() => playback.seeks), [60.375, 50.375], "add the next step to the pending target");
  await page.click("#player-play");
  await page.locator("#player-seek").evaluate(slider => {
    for (const value of [42, 31, 15, 5]) {
      slider.valueAsNumber = value;
      slider.dispatchEvent(new Event("input", { bubbles: true }));
    }
  });
  await page.waitForFunction(() => playback.seeks.length === 3);
  assert.deepEqual(await page.evaluate(() => [playback.seeks, playback.paused]), [[60.375,50.375,5], true]);
  await page.click("#player-rewind");
  await page.waitForFunction(() => playback.seeks.length === 4);
  assert.deepEqual(await page.evaluate(() => playback.seeks), [60.375,50.375,5,0]);
  await page.evaluate(() => {
    document.querySelector("#player-forward").click();
    document.querySelector("#player-back").click();
  });
  await page.waitForTimeout(380);
  assert.deepEqual(await page.evaluate(() => playback.seeks), [60.375,50.375,5,0], "stop cancels the last queued seek");
}

async function checkOldTargetStall(page, mode) {
  const video = page.locator("#video");
  const buffered = mode === "seekResumeDirectBufferedUhd";
  const growing = mode === "seekResumeDirectGrowingUhd";
  const prefix = growing || mode === "seekResumeDirectPrefixUhd" || mode === "seekResumeFinalNativeUhd";
  await video.evaluate((v, {buffered, prefix}) => {
    // An empty range on this decoder can be reported as one [0, 0] entry.
    Object.defineProperty(v, "buffered", {value: {length: 1, start: () => buffered ? 60 : 0, end: () => buffered ? 100 : prefix ? 4 : 0}});
    playback.seeking = true;
    v.dispatchEvent(new Event("seeking"));
    for (let i = 0; i < 2; i++) v.dispatchEvent(new KeyboardEvent("keydown", {keyCode: 412, bubbles: true}));
    const now = performance.now.bind(performance);
    const start = now();
    window.advanceStall = elapsed => { performance.now = () => start + elapsed; };
    advanceStall(1800);
    v.dispatchEvent(new Event("stalled"));
    advanceStall(8900);
  }, {buffered, prefix});
  const status = () => video.evaluate(v => [v.currentTime, playback.plays.length, playback.reloads.length, playback.seeks]);
  await page.waitForTimeout(1200);
  assert.deepEqual(await status(), [90.375, 1, 0, [90.375]], "wait at least eight seconds from the stall");
  await video.evaluate((v, growing) => {
    if (growing) {
      v.buffered.end = () => 6;
      v.dispatchEvent(new Event("progress"));
    }
    advanceStall(11800);
  }, growing);
  await page.waitForTimeout(1200);
  if (buffered || growing) {
    assert.deepEqual(await status(), [90.375, 1, 0, [90.375]], "do not interrupt a seek with buffered media");
    await video.evaluate(v => {
      v.buffered.start = v.buffered.end = () => 0;
      playback.time = 90.75;
      v.dispatchEvent(new Event("timeupdate"));
      advanceStall(13600);
    });
    await page.waitForTimeout(1200);
    assert.deepEqual(await status(), [90.75, 1, 0, [90.375]], "clock progress cancels stale recovery when the buffer drains");
    return;
  }
  assert.equal(await page.evaluate(() => playback.plays.length), 2, "reopen once for the replacement target");
  if (mode === "seekResumeFinalNativeUhd") {
    await video.evaluate(v => {
      Object.assign(playback, {time: 0, seeking: true, waitForSeek: false});
      for (const event of ["loadedmetadata", "seeking", "stalled"]) v.dispatchEvent(new Event(event));
    });
    assert.deepEqual(await status(), [70.375, 2, 1, [90.375, 70.375]], "retry the direct source at the new target");
    await page.waitForTimeout(1200);
    await page.evaluate(() => advanceStall(22500));
    await page.waitForTimeout(1200);
    assert.equal(await page.evaluate(() => playback.plays.length), 2, "allow the new target a full UHD start window");
    await page.evaluate(() => advanceStall(25300));
    await page.waitForFunction(() => playback.plays.length >= 3, null, {timeout: 2500});
    const last = await video.evaluate(v => {
      const source = v.querySelector("source[data-resume]");
      const start = source && JSON.parse(decodeURIComponent(source.type.split("mediaOption=")[1])).option.transmission.playTime.start;
      return [start, playback.plays, playback.reloads.length, v.textTracks.length, v.textTracks[0] === beforeRewind,
        beforeRewind.kind, beforeRewind.mode !== "disabled", beforeRewind.cues[0].startTime];
    });
    assert.deepEqual(last, [70375, [2, 2, 2], 1, 1, true, "captions", true, 70.25],
      "spend the final retry on a native start at the requested time with the same CC");
    await video.locator("source[data-resume]").evaluate(source => {
      source.dispatchEvent(new Event("error"));
      advanceStall(42000);
    });
    await page.waitForTimeout(1500);
    assert.deepEqual(await video.evaluate(v => [v.currentSrc, playback.plays.length, playback.reloads.length]),
      ["", 3, 1], "the final native failure must not trigger another direct open");
    return;
  }
  const result = await video.evaluate(v => {
    const source = v.querySelector("source[data-resume]");
    const start = source ? JSON.parse(decodeURIComponent(source.type.split("mediaOption=")[1])).option.transmission.playTime.start : 0;
    Object.assign(playback, {time: start / 1000, seeking: false, waitForSeek: false});
    for (const event of ["loadedmetadata", "seeked", "playing", "timeupdate"]) v.dispatchEvent(new Event(event));
    return [v.currentTime, playback.plays, playback.reloads.length, playback.seeks,
      v.textTracks.length, v.textTracks[0] === beforeRewind, beforeRewind.mode, beforeRewind.cues[0].startTime];
  });
  const native = await video.locator("source[data-resume]").count();
  assert.deepEqual(result, [70.375, [2, 2], native ? 0 : 1, native ? [90.375] : [90.375, 70.375], 1, true, "showing", 70.25],
    "keep the chosen CC file, offset and final destination on recovery");
}

async function checkSeekDuringResume(page, mode, nativeStart) {
  const video = page.locator("#video");
  const early = earlySeekCases.includes(mode);
  const plain = mode === "seekResumePlainRangeUhd";
  const pause = mode === "seekResumePausedUhd";
  const missingRange = plain || missingRangeCases.includes(mode);
  const directStall = directStallCases.includes(mode);
  const lateDuration = mode === "seekResumeLateDurationUhd";
  const direct = lateDuration || mode === "seekResumeDirectUhd" || mode === "seekResumeLoadingDirectUhd" || missingRange || directStall;
  const ignored = mode === "seekResumeIgnoredUhd";
  if (direct) {
    await video.locator("source").evaluate(node => node.dispatchEvent(new Event("error")));
    await page.waitForFunction(() => document.querySelector("video").src.endsWith("100.mkv"));
  }
  const initialTime = direct || ignored || mode === "seekResumePendingUhd" ? 0 : nativeStart / 1000;
  await video.evaluate((v, {initialTime, missingRange, lateDuration}) => {
    if (lateDuration) Object.defineProperty(v, "duration", {get: () => playback.duration ?? Infinity});
    Object.defineProperty(v, "videoHeight", {value: 2160});
    playback.noRange = missingRange;
    playback.time = initialTime;
    playback.ready = 4;
    v.dispatchEvent(new Event("loadedmetadata"));
    if (lateDuration) {
      playback.duration = 600;
      v.dispatchEvent(new Event("durationchange"));
      v.dispatchEvent(new Event("durationchange"));
    }
  }, {initialTime, missingRange, lateDuration});
  await page.waitForFunction(() => playback.plays.length === 1);
  const initialSeeks = direct && !missingRange ? [early ? 70.375 : 90.375] : [];
  assert.deepEqual(await page.evaluate(() => playback.seeks), initialSeeks);
  await video.evaluate(v => {
    window.beforeRewind = v.textTracks[0];
    playback.waitForSeek = true;
    v.dispatchEvent(new Event("timeupdate"));
  });
  if (directStall) return checkOldTargetStall(page, mode);
  const tick = time => video.evaluate((v, time) => {
    if (playback.seeking) return false;
    playback.time = time;
    v.dispatchEvent(new Event("timeupdate"));
    return true;
  }, time);
  const advance = async times => {
    for (const time of times) {
      await page.waitForTimeout(300);
      if (!await tick(time)) break;
    }
  };
  if (mode === "seekResumePastEndUhd") {
    await advance([90.675, 90.975, 91.275, 91.575, 91.875]);
    const seeks = await page.evaluate(() => playback.seeks);
    assert.equal(seeks.length, 1, "apply both early forward steps with one seek");
    assert.ok(seeks[0] >= 104 && seeks[0] < 105, `seek inside the movie when the duration arrives, got ${seeks[0]}`);
    return;
  }
  const checkPlayback = async () => {
    const result = await video.evaluate(v => {
      const track = v.textTracks[0];
      const atPosition = Array.from(track.cues).filter(c => c.startTime <= v.currentTime && v.currentTime < c.endTime);
      return [v.paused, v.muted, v.hasAttribute("data-preroll"), playback.plays, playback.reloads, v.textTracks.length,
        track === beforeRewind, track.kind, track.mode, atPosition.map(c => [c.startTime, c.endTime])];
    });
    const cue = plain ? [90.25, 93.25] : [70.25, 73.25];
    assert.deepEqual(result, [false, false, false, pause ? [2, 2] : [2], [], 1, true, "captions", "showing", [cue]],
      "keep the loaded CC track and its saved time offset across the jump");
  };
  if (mode === "seekResumeNoRangeUhd" || mode === "seekResumeNoRangeHintUhd") {
    await page.waitForTimeout(1100);
    await video.evaluate(v => {
      const now = performance.now.bind(performance);
      const start = now();
      performance.now = () => start + (now() - start) * 10;
      playback.timer = setInterval(() => {
        playback.time = (performance.now() - start) / 1000;
        v.dispatchEvent(new Event("timeupdate"));
      }, 25);
    });
    await page.waitForFunction(() => playback.time >= 25);
    const state = await video.evaluate(v => {
      clearInterval(playback.timer);
      return [v.currentTime >= 25, v.paused, v.muted, playback.seeks, playback.plays, playback.reloads,
        v.textTracks[0] === beforeRewind, beforeRewind.mode];
    });
    assert.deepEqual(state, [true, false, false, [], [2], [], true, "showing"],
      "do not reopen a stream that is playing without seekable ranges");
    await video.evaluate(v => v.dispatchEvent(new KeyboardEvent("keydown", {keyCode: 413, bubbles: true})));
    await page.waitForSelector("#player", {state: "hidden"});
    await page.reload();
    await chooseViewer(page);
    await page.click('#navigation [data-value=movies]');
    await page.click("#continue-watching [data-cmd=continue-item]");
    const type = await video.locator("source").getAttribute("type");
    assert.equal(JSON.parse(decodeURIComponent(type.split("mediaOption=")[1])).option.transmission.playTime.start,
      90375, "a failed rewind must not replace the earlier checkpoint with playback from zero");
    await video.evaluate(v => {
      Object.defineProperty(v, "videoHeight", {value: 2160});
      Object.assign(playback, {time: 90.375, ready: 4});
      v.dispatchEvent(new Event("loadedmetadata"));
    });
    await page.waitForFunction(() => playback.plays.length);
    assert.deepEqual(await video.evaluate(v => {
      const track = v.textTracks[0];
      return [playback.plays, v.textTracks.length, track.kind, track.mode, track.cues[1].startTime, track.cues[1].text];
    }), [[2], 1, "captions", "showing", 90.25, "First line"], "restore the original CC track and offset");
    return;
  }
  if (!missingRange && early && direct) {
    await advance([70.5, 70.8, 71.1]);
    assert.deepEqual(await video.evaluate(v => [playback.seeks, v.currentTime]), [initialSeeks, 71.1],
      "do not seek again after opening at the requested time");
    await checkPlayback();
    return;
  }
  const slider = page.locator("#player-seek");
  if (!early && !plain) {
    await slider.focus();
    await page.keyboard.press("ArrowLeft");
    await page.keyboard.press("ArrowLeft");
  }
  if (pause) {
    await video.evaluate(v => {
      v.dispatchEvent(new KeyboardEvent("keydown", {keyCode: 19, bubbles: true, cancelable: true}));
      const now = performance.now.bind(performance);
      performance.now = () => now() + 25000;
      v.dispatchEvent(new Event("stalled"));
    });
    await page.waitForTimeout(1200);
    assert.deepEqual(await video.evaluate(v => [v.paused, v.muted, playback.seeks, playback.plays, playback.reloads]),
      [true, false, [], [2], []], "a user pause holds the deferred seek and suppresses retries");
    await video.evaluate(v => v.dispatchEvent(new KeyboardEvent("keydown", {keyCode: 415, bubbles: true, cancelable: true})));
  }
  if (missingRange) {
    const start = plain ? 1 : 90.375;
    await tick(start);
    await advance([start + 0.3, start + 0.6]);
    await page.evaluate(() => { playback.noRange = false; });
    await advance([start + 0.9, start + 1.2, start + 1.5, start + 1.8]);
  } else {
    assert.equal(await slider.evaluate(el => el.valueAsNumber), 70.375, "both steps start at the saved position");
    // webOS may report playing at the requested time before exposing the first decoded keyframe.
    await page.waitForTimeout(550);
    assert.deepEqual(await page.evaluate(() => playback.seeks), initialSeeks, "wait for a moving decoder clock");
    await tick(ignored ? 1.1 : 87.1);
    assert.equal(await slider.evaluate(el => el.valueAsNumber), 70.375, "the early keyframe must not move the destination");
    if (mode === "seekResumePartialRangeUhd" || mode === "seekResumeGapUhd") {
      await page.evaluate(gap => {
        playback.ranges = gap ? [[0, 61], [81, 600]] : [[0, 4]];
      }, mode === "seekResumeGapUhd");
      await advance([87.4, 87.7, 88, 88.3, 88.6]);
      assert.deepEqual(await page.evaluate(() => playback.seeks), [], "never clamp a queued rewind to a range edge");
      await page.evaluate(() => { playback.ranges = [[0, 600]]; });
      await advance([88.9, 89.2, 89.5]);
    } else {
      await advance(ignored ? [1.4, 1.7, 2, 2.3] : [87.4, 87.7, 88, 88.3]);
    }
  }
  await page.waitForFunction(() => playback.seeking);
  const target = plain ? 90.375 : 70.375;
  assert.deepEqual(await page.evaluate(() => playback.seeks), [...initialSeeks, target], "one decoder seek to the final target");
  await video.evaluate((v, target) => {
    Object.assign(playback, {time: target, seeking: false});
    v.dispatchEvent(new Event("seeked"));
    playback.time = target - 0.875;
    v.dispatchEvent(new Event("playing"));
    for (const delta of [-0.575, -0.175, 0.025]) {
      playback.time = target + delta;
      v.dispatchEvent(new Event("timeupdate"));
    }
  }, target);
  await checkPlayback();
  await page.click("#player-back");
  await page.reload();
  await chooseViewer(page);
  await page.click('#navigation [data-value=movies]');
  await page.click("#continue-watching [data-cmd=continue-item]");
  const type = await video.locator("source").getAttribute("type");
  assert.equal(JSON.parse(decodeURIComponent(type.split("mediaOption=")[1])).option.transmission.playTime.start,
    plain ? 90400 : 70400, "save the decoded destination rather than the earlier keyframe or original resume point");
}

async function checkDoubleSeek(page, mode) {
  const video = page.locator("#video");
  await video.evaluate(v => {
    Object.defineProperty(v, "videoHeight", {value: 2160});
    window.beforeRewind = v.textTracks[0];
    window.rewindOnce = () => v.dispatchEvent(new KeyboardEvent("keydown", {
      keyCode: 412, bubbles: true, cancelable: true,
    }));
    rewindOnce();
  });
  if (mode === "seekDuringPreroll") {
    await page.waitForFunction(() => playback.seeks.length === 1);
    const rates = await video.evaluate(v => {
      Object.assign(playback, { time: 80.375, seeking: false, ready: 4 });
      v.dispatchEvent(new Event("seeked"));
      playback.time = 76;
      v.dispatchEvent(new Event("playing"));
      playback.time = 76.3;
      v.dispatchEvent(new Event("timeupdate"));
      const before = v.playbackRate;
      rewindOnce();
      return [before, v.playbackRate, v.muted];
    });
    assert.ok(rates[0] > 1, "the first destination is still catching up");
    assert.deepEqual(rates.slice(1), [1, true], "cancel acceleration while keeping the cover");
    await page.waitForFunction(() => playback.seeks.length === 2);
    assert.deepEqual(await page.evaluate(() => playback.seeks), [80.375, 70.375]);
  } else if (mode === "seekInFlight") {
    await page.waitForFunction(() => playback.seeks.length === 1);
    await page.evaluate(() => rewindOnce());
    await page.waitForTimeout(510);
    assert.deepEqual(await page.evaluate(() => playback.seeks), [80.375], "do not overlap two native seeks");
    await video.evaluate(v => {
      Object.assign(playback, {time: 80.375, seeking: false});
      v.dispatchEvent(new Event("seeked"));
    });
    await page.waitForFunction(() => playback.seeks.length === 2);
    assert.deepEqual(await page.evaluate(() => playback.seeks), [80.375, 70.375]);
  } else {
    if (mode === "seekDoubleUhd") await page.waitForTimeout(255);
    await page.evaluate(() => rewindOnce());
    await page.waitForFunction(() => playback.seeks.includes(70.375));
    assert.deepEqual(await page.evaluate(() => playback.seeks), [70.375], "send one combined rewind");
  }
  if (mode === "seekRetryTarget" || mode === "seekRetryLostMetadata") {
    if (mode === "seekRetryLostMetadata") await page.evaluate(() => { playback.ready = 0; });
    for (let attempt = 2; attempt <= 5; attempt++) {
      await video.evaluate(v => v.dispatchEvent(new Event("error")));
      if (attempt < 5) {
        await page.waitForFunction(n => playback.plays.length === n, attempt, {timeout: 3800});
        if (attempt === 4) {
          const type = await video.evaluate(v => v.querySelector("source[data-resume]")?.type);
          assert.ok(type, "transfer the UHD flag from manual rewind to the last recovery");
          assert.equal(JSON.parse(decodeURIComponent(type.split("mediaOption=")[1])).option.transmission.playTime.start, 70375);
        }
      }
    }
    await page.waitForFunction(() => !document.querySelector("video[src], video source[data-resume]"), null, {timeout: 3800});
    await video.evaluate(() => Object.assign(playback, {time:0, ready:0, seeking:false, waitForSeek:false}));
    await page.click("#player-play");
    const type = await video.locator("source").getAttribute("type");
    assert.equal(JSON.parse(decodeURIComponent(type.split("mediaOption=")[1])).option.transmission.playTime.start,
      70375, "manual retry must start at the requested destination instead of an older checkpoint");
    return;
  }
  if (["seekSlowUhd", "seekUhdTimeout", "seekUhdTentative"].includes(mode)) {
    await video.evaluate((v, tentative) => {
      const now = performance.now.bind(performance);
      window.advanceSeekClock = ms => {
        performance.now = () => now() + ms;
        v.dispatchEvent(new Event("timeupdate"));
      };
      v.dispatchEvent(new Event("seeking"));
      if (tentative) {
        Object.assign(playback, { time: 70.375, seeking: false });
        v.dispatchEvent(new Event("seeked"));
        playback.time += 0.03;
        v.dispatchEvent(new Event("timeupdate"));
        playback.ready = 2;
        v.dispatchEvent(new Event("waiting"));
      }
      advanceSeekClock(19000);
    }, mode === "seekUhdTentative");
    assert.deepEqual(await page.evaluate(() => [playback.plays.length, playback.reloads.length]),
      [1, 0], "allow the decoder to finish a slow UHD jump");
    if (mode === "seekUhdTimeout") {
      await page.evaluate(() => {
        playback.ready = 1;
        advanceSeekClock(26000);
      });
      await page.waitForFunction(() => playback.plays.length === 2);
      const type = await video.locator("source").getAttribute("type");
      assert.equal(JSON.parse(decodeURIComponent(type.split("mediaOption=")[1])).option.transmission.playTime.start, 70375);
      await video.evaluate(v => v.dispatchEvent(new Event("loadedmetadata")));
      await page.waitForTimeout(20600);
      assert.equal(await page.evaluate(() => playback.plays.length), 2, "one watchdog owns the reopened seek");
      await video.evaluate(v => {
        Object.assign(playback, {time: 70.375, ready: 4, seeking: false});
        v.dispatchEvent(new Event("seeked"));
        v.dispatchEvent(new Event("playing"));
      });
      assert.deepEqual(await video.evaluate(v => [v.currentTime, v.textTracks[0] === beforeRewind, beforeRewind.mode]),
        [70.375, true, "showing"]);
      return;
    }
  }
  const result = await video.evaluate(v => {
    Object.assign(playback, {time: 70.375, seeking:false, ready:4});
    v.dispatchEvent(new Event("seeked"));
    playback.time = 66;
    v.dispatchEvent(new Event("playing"));
    const rates = [];
    for (const time of [66.3, 68, 70.2, 70.4]) {
      playback.time = time;
      v.dispatchEvent(new Event("timeupdate"));
      rates.push(v.playbackRate);
    }
    window.prerollRates = rates;
    return [v.currentTime, v.muted, v.hasAttribute("data-preroll"), v.textTracks[0] === beforeRewind,
      beforeRewind.mode, beforeRewind.cues[0].startTime, playback.plays.length, playback.reloads.length];
  });
  assert.deepEqual(result, [70.4, false, false, true, "showing", 90.25, 1, 0]);
  if (mode === "seekDoubleUhd" || mode === "seekDuringPreroll") {
    const rates = await page.evaluate(() => window.prerollRates);
    assert.ok(rates[0] > 1 && rates[1] > 1, "shorten the hidden part of a UHD rewind");
    assert.deepEqual(rates.slice(2), [1, 1], "normal speed before restoring the sound");
  }
}

async function checkKeyframeSeek(page, mode) {
  const video = page.locator("#video");
  const burst = mode === "seekBurst";
  const target = burst ? 60.375 : 80.375;
  const muted = mode === "seekMuted";
  const paused = mode === "seekPausedFrame" || mode === "seekRejectedPlay";
  if (paused) await page.click("#player-play");
  await video.evaluate(async (v, {burst, muted}) => {
    v.muted = muted;
    window.originalTrack = v.textTracks[0];
    Object.defineProperty(v, "buffered", {get: () => v.seekable});
    for (let i = 0; i < (burst ? 3 : 1); i++) {
      if (i) await new Promise(resolve => setTimeout(resolve, 55));
      v.dispatchEvent(new KeyboardEvent("keydown", {keyCode:412, bubbles:true, cancelable:true}));
    }
  }, {burst, muted});
  await page.waitForFunction(() => playback.seeks.length);
  if (burst) await page.waitForTimeout(240);
  assert.deepEqual(await page.evaluate(() => playback.seeks), [target], "one decoder seek even with optimistic buffered ranges");
  const sample = async (time, event = "timeupdate") => video.evaluate((v, {time, event}) => {
    Object.assign(playback, { time, seeking: false });
    v.dispatchEvent(new Event(event));
    return {
      muted: v.muted, covered: !!document.querySelector("#seek-preroll")?.offsetWidth,
      slider: document.querySelector("#player-seek").valueAsNumber,
    };
  }, {time, event});
  // The decoder acknowledges the requested position before it reports its actual keyframe.
  await sample(target, "seeked");
  if (mode === "seekTentative") {
    const early = await sample(target + 0.03);
    assert.ok(early.covered && early.muted, "a tentative clock tick is not proof of playback");
    await video.evaluate(v => {
      playback.ready = 2;
      v.dispatchEvent(new Event("waiting"));
    });
    await page.waitForTimeout(210);
    assert.ok((await sample(target + 0.07)).covered, "one available frame is not enough");
    await video.evaluate(() => { playback.ready = 4; });
  }
  if (mode === "seekBuffered") {
    await page.waitForTimeout(240);
    const active = await sample(target + 0.2);
    assert.ok(!active.covered && !active.muted, "already buffered playback can omit playing");
    return;
  }
  if (paused) {
    assert.deepEqual(await sample(target - 3), {muted:false, covered:false, slider:target});
    assert.equal(await video.evaluate(v => v.paused), true);
    if (mode === "seekRejectedPlay") {
      await video.evaluate(v => { v.play = () => Promise.reject(new DOMException("Canceled", "AbortError")); });
      await page.click("#player-play");
      await page.waitForTimeout(100);
      assert.deepEqual(await video.evaluate(v => [v.muted, v.hasAttribute("data-preroll")]), [false,false]);
      await video.evaluate(v => { delete v.play; });
    }
    await page.click("#player-play");
  }
  if (mode === "seekLateFrame") {
    await sample(target + 1.8, "playing");
    await sample(target + 2.0);
    const requests = await page.evaluate(() => playback.seeks);
    assert.ok(requests.length === 2 && requests[1] < target, "approach a late keyframe from before the target");
    await sample(requests[1], "seeked");
  }
  await sample(target - 3.2, "playing");
  assert.deepEqual(await sample(target - 3), {muted:true, covered:true, slider:target},
    "keep preroll out of the picture, sound, captions and timeline");
  if (mode === "seekSystemPause") {
    await video.evaluate(v => v.pause());
    assert.deepEqual(await video.evaluate(v => [v.muted, v.hasAttribute("data-preroll")]), [false,false]);
    await video.evaluate(v => v.play());
  }
  if (mode === "seekHidden") {
    await video.evaluate(v => {
      Object.defineProperty(document, "hidden", {value:true, configurable:true});
      document.dispatchEvent(new Event("visibilitychange"));
      window.dispatchEvent(new Event("pagehide"));
      v.pause();
    });
    assert.deepEqual(await video.evaluate(v => [v.muted, v.hasAttribute("data-preroll")]), [false,false]);
    await page.reload();
    await chooseViewer(page);
    await page.click('#navigation [data-value=movies]');
    await page.click("#continue-watching [data-cmd=continue-item]");
    const type = await video.locator("source").getAttribute("type");
    assert.equal(JSON.parse(decodeURIComponent(type.split("mediaOption=")[1])).option.transmission.playTime.start,
      80375, "a background pause cannot replace the requested position with the earlier keyframe");
    return;
  }
  if (mode === "seekStop") {
    await page.click("#player-back");
    assert.deepEqual(await video.evaluate(v => [v.muted, v.hasAttribute("data-preroll")]), [false,false]);
    return;
  }
  for (const delta of [2.8, 1.5, 0.35]) {
    assert.deepEqual(await sample(target - delta), {muted:true, covered:true, slider:target});
  }
  assert.deepEqual(await sample(target + 0.025), {muted, covered:false, slider:target + 0.025});
  assert.deepEqual(await video.evaluate(v => [v.textTracks[0] === originalTrack, originalTrack.mode,
    originalTrack.cues[0].startTime, playback.reloads.length, playback.seeks.length]),
    [true, "showing", 90.25, 0, mode === "seekLateFrame" ? 2 : 1]);
}

async function checkResumeRecovery(page, mode) {
  const video = page.locator("video");
  await video.locator("source").evaluate(node => node.dispatchEvent(new Event("error")));
  await page.waitForFunction(() => playback.plays.length === 2);
  const url = await video.evaluate(v => {
    playback.waitForSeek = true;
    playback.time = 90.375;
    v.dispatchEvent(new Event("loadedmetadata"));
    v.dispatchEvent(new Event("playing"));
    v.dispatchEvent(new Event("stalled"));
    return v.src;
  });
  assert.deepEqual(await page.evaluate(() => playback.seeks), [90.375]);
  const networkError = () => video.evaluate(v => {
    Object.defineProperty(v, "error", { configurable: true, value: {code: 2} });
    v.dispatchEvent(new Event("error"));
  });
  if (mode !== "reconnect") await networkError();
  if (mode === "hold") {
    await page.click("#player-play");
    await page.waitForTimeout(2100);
    assert.deepEqual(await page.evaluate(() => [playback.paused, playback.plays.length, playback.reloads]),
      [true, 2, []], "pause takes priority over an outstanding retry");
    await page.click("#player-back");
    await page.waitForTimeout(1100);
    assert.equal(await page.evaluate(() => playback.plays.length), 2, "leaving the player cancels recovery");
    return;
  }
  if (mode === "cancel") {
    await page.click("[data-cmd=forward]");
    await page.waitForTimeout(2100);
    assert.deepEqual(await page.evaluate(() => playback.seeks), [90.375, 120.375]);
    assert.equal(await page.evaluate(() => playback.plays.length), 2, "manual seek cancels recovery");
    return;
  }
  await page.waitForFunction(() => playback.plays.length === 3, null, {timeout: mode === "reconnect" ? 10000 : 3000});
  assert.deepEqual(await page.evaluate(() => playback.reloads), [url], "reopen the same edition");
  if (mode === "exhausted") {
    await networkError();
    await page.waitForFunction(() => playback.plays.length === 4, null, {timeout: 4000});
    await networkError();
    await page.waitForFunction(() => !document.querySelector("video").hasAttribute("src"), null, {timeout: 3000});
    assert.deepEqual(await page.evaluate(() => playback.reloads), [url, url], "stop after two reconnects");
    assert.equal(await page.evaluate(() => playback.plays.length), 4);
    assert.ok(await page.textContent("#player-notice"), "keep the manual retry visible");
    await page.click("#player-back");
    await page.reload();
    await chooseViewer(page);
    await page.click('#navigation [data-value=movies]');
    await page.click("#continue-watching [data-cmd=continue-item]");
    const type = await video.locator("source").getAttribute("type");
    assert.equal(JSON.parse(decodeURIComponent(type.split("mediaOption=")[1])).option.transmission.playTime.start,
        90375, "a failed resume never overwrites the saved position");
    return;
  }
  await video.evaluate((v, lostTrack) => {
    delete v.error;
    if (lostTrack) v.querySelector("track[data-online]").remove();
    else v.textTracks[0].mode = "disabled";
    Object.assign(playback, { time: 0, seeking: false, waitForSeek: false });
    v.dispatchEvent(new Event("loadedmetadata"));
    v.dispatchEvent(new Event("seeked"));
    v.dispatchEvent(new Event("playing"));
  }, mode === "reconnect");
  await page.waitForFunction(() => document.querySelector("track[data-online]")?.readyState === 2);
  assert.deepEqual(await video.evaluate(v => {
    const tracks = Array.from(v.textTracks).filter(track => track.mode === "showing");
    return [playback.seeks, tracks.length, tracks[0].kind, tracks[0].cues[0].startTime, playback.time];
  }), [[90.375, 90.375], 1, "captions", 90.25, 90.375]);
  await page.waitForTimeout(650);
  await video.evaluate(v => {
    playback.time += 0.7;
    v.dispatchEvent(new Event("timeupdate"));
    v.dispatchEvent(new Event("stalled"));
  });
  await page.waitForTimeout(mode === "reconnect" ? 8100 : 1100);
  assert.equal(await page.evaluate(() => playback.plays.length), 3, "stable playback ends recovery");
}

async function checkFeedTrial(browser) {
  const channels = ["Wave1 4K", "Wave 1 Extra FHD", "Wave 1 FHD", "Wave 2"].map((name, i) => ({
    ...responses.get_live_streams[0], stream_id: i + 1, name,
  }));
  for (const scenario of ["success", "lower", "failed", "interrupted"]) {
    const { page, errors } = await fixture(browser, { feeds: {get_live_streams: channels} });
    await page.addInitScript(() => {
      window.webOSSystem = {};
      const now = performance.now.bind(performance);
      window.jump = 0;
      performance.now = () => now() + window.jump;
      window.tunes = [];
      window.height = 1080;
      Object.defineProperties(HTMLMediaElement.prototype, {
        src: {get() { return this.url || ""; }, set(url) { this.url = url; }},
        currentSrc: {get() { return this.src; }},
        readyState: {get() { return 4; }}, paused: {get() { return false; }},
        play: {value: async function () { tunes.push(Number(this.src.split("/").pop().split(".")[0])); }},
        pause: {value() {}}, load: {value() { this.url = ""; }},
      });
      Object.defineProperties(HTMLVideoElement.prototype, {
        videoHeight: {get() { return window.height; }}, videoWidth: {get() { return window.height * 16 / 9; }},
      });
    });
    await page.goto(origin);
    await chooseViewer(page);
    const open = () => page.click('.result-row[data-value="Live:1"]');
    const play = async (ms, height) => page.evaluate(({ms,height}) => {
      window.height = height;
      window.jump += ms;
      document.querySelector("video").dispatchEvent(new Event("playing"));
    }, {ms,height});
    await open();
    await play(6500, 1080);
    await page.keyboard.press("Escape");
    await open();
    assert.deepEqual(await page.evaluate(() => tunes), [1,3], "try the same station only");
    if (scenario === "interrupted") {
      await page.reload();
      await chooseViewer(page);
      await open();
      assert.deepEqual(await page.evaluate(() => tunes), [1], "cool down across restarts");
      assert.deepEqual(errors, []);
      await page.close();
      continue;
    }
    if (scenario === "failed") {
      await page.evaluate(() => {
        window.sierusFailed = () => true;
        document.querySelector("video").dispatchEvent(new Event("error"));
        window.sierusFailed = () => false;
      });
    } else await play(800, scenario === "lower" ? 720 : 1080);
    if (scenario !== "success") {
      assert.deepEqual(await page.evaluate(() => tunes), [1,3,1]);
      await play(6400,1080);
    }
    assert.equal(await page.textContent("#player-title"), "Wave1 4K");
    await page.keyboard.press("Escape");
    await open();
    assert.deepEqual(await page.evaluate(() => tunes), scenario === "success" ? [1,3,3] : [1,3,1,1]);
    assert.deepEqual(errors, []);
    await page.close();
  }
}


async function checkStartupCaptions(browser, mode = "skip") {
  const { page, errors } = await fixture(browser, {
    settings: mode === "browse" ? {subdl:"fixture"} : {},
    feeds: { get_vod_info: { info: { plot: "A test story.", subtitles: [
      { title: "Track 1 CC", language: "en", url: origin + "/track.srt" },
    ] } } },
  });
  await page.addInitScript(() => {
    window.webOSSystem = {};
    window.media = { time: 0, ready: 0, paused: true, calls: [], captionsAtPlay: [] };
    Object.defineProperties(HTMLMediaElement.prototype, {
      src: { get() { return this.testUrl || ""; }, set(url) { media.calls.push("source"); this.testUrl = url; } },
      currentSrc: { get() { return this.src; } }, readyState: { get() { return media.ready; } },
      paused: { get() { return media.paused; } }, duration: { get() { return 600; } },
      currentTime: { get() { return media.time; }, set(value) { media.time = value; } },
      play: { value: async function() {
        media.calls.push("play");
        media.captionsAtPlay.push(this.querySelector("track[data-online]")?.readyState ?? null);
        media.paused = false;
        await Promise.resolve();
        this.dispatchEvent(new Event("playing"));
      } },
      pause: { value() { media.calls.push("pause"); } }, load: { value() { media.calls.push("load"); } },
    });
  });
  let release;
  const waiting = new Promise(resolve => { release = resolve; });
  if (mode === "profile") await page.addInitScript(() => {
    const put = IDBObjectStore.prototype.put;
    IDBObjectStore.prototype.put = function(value,key) {
      if (key?.startsWith("subtitle:")) window.subtitleKey = key;
      return put.apply(this, arguments);
    };
  });
  const body = "1\n00:00:02,000 --> 00:00:06,000\nFirst line\n";
  let requests = 0;
  await page.route("**/track.srt", async route => {
    requests++;
    await waiting;
    await route.fulfill({ contentType: "text/plain", body });
  });
  const tick = (time, ready = 4, event = "timeupdate") => page.evaluate(({time, ready, event}) => {
    media.time = time; media.ready = ready;
    document.querySelector("video").dispatchEvent(new Event(event));
  }, {time, ready, event});
  const track = page.locator("video track[data-online]");
  await page.goto(origin);
  await chooseViewer(page);
  await page.click("#navigation [data-value=movies]");
  await page.click(".poster-grid > .tile");
  await page.waitForSelector(".detail .plot");
  await page.click("[data-cmd=watch]");
  await page.waitForSelector("#player:not([hidden])");
  await page.waitForSelector("#vod-loading[data-preparing]:focus");
  if (process.env.PREVIEW_DIR) await page.screenshot({path: path.join(process.env.PREVIEW_DIR, "loading.png")});
  assert.equal(await page.evaluate(() => media.calls.includes("play")), false);
  if (mode === "browse") {
    let calls = 0;
    await page.route("**/api/v1/subtitles?*",async route => {
      calls++;
      if (calls === 1) await waiting;
      await route.fulfill({headers:{"Access-Control-Allow-Origin":"*"},json:{status:true,subtitles:[]}});
    });
    await page.keyboard.press("Enter");
    await page.click("#player-subs");
    const first = page.waitForRequest("**/api/v1/subtitles?*", {timeout:1500});
    await page.click("#subtitle-search-button");
    await first;
    await page.click("[data-cmd=track-off]");
    await page.click("#subtitle-search-button");
    await page.waitForTimeout(300);
    release();
    assert.equal(calls,2,"disabling subtitles during a search must leave search usable");
    assert.deepEqual(errors,[]);
    await page.close();
    return;
  }
  if (mode !== "skip") {
    const started = page.waitForRequest("**/track.srt");
    await tick(0, 1, "loadedmetadata");
    await started;
    await page.waitForTimeout(100);
    assert.deepEqual(await page.evaluate(() => media.captionsAtPlay), []);
    if (mode === "cancel") {
      await page.keyboard.press("Escape");
      await page.waitForSelector("#app:not([hidden])");
      release();
      await page.waitForTimeout(250);
      assert.equal(await track.count(), 0);
      assert.deepEqual(await page.evaluate(() => media.captionsAtPlay), []);
    } else {
      if (mode === "ready" || mode === "profile") release();
      await page.waitForFunction(() => media.captionsAtPlay.length, null, {timeout: 5500});
      assert.deepEqual(await page.evaluate(() => media.captionsAtPlay), [mode === "timeout" ? null : 2]);
      if (mode === "timeout") release();
      if (mode === "profile") {
        const [key,stream] = await page.evaluate(() => [window.subtitleKey,document.querySelector("video").src]);
        assert.ok(key?.startsWith("subtitle:"));
        const fingerprint = text => require("node:crypto").createHash("sha256").update(text).digest("base64").replace(/=+$/,"");
        const profile = {video:fingerprint(stream),subtitle:fingerprint(body),duration:600,
          sections:[{from:0,until:20,clock:{offset:1,rate:1}}]};
        await page.click('#player-actions [data-cmd=stop]');
        await page.evaluate(library => localStorage.setItem("iptv-rs.library",JSON.stringify(library)),
          {subtitle_profiles:{[key]:[profile]}});
        await page.reload();
        await chooseViewer(page);
        await page.click("#navigation [data-value=movies]");
        await page.click(".poster-grid > .tile");
        await page.waitForSelector(".detail .plot");
        await page.evaluate(() => {
          const digest = crypto.subtle.digest.bind(crypto.subtle);
          const pending = new Promise(resolve => {window.finishDigest = resolve;});
          crypto.subtle.digest = async (...args) => {
            window.checkingTiming = true;
            await pending;
            return digest(...args);
          };
        });
        await page.click("[data-cmd=watch]");
        await tick(0,1,"loadedmetadata");
        await page.waitForFunction(() => window.checkingTiming && document.querySelector("track[data-online]")?.readyState === 2);
        await page.keyboard.press("Enter");
        await tick(0,2,"waiting");
        await page.evaluate(() => window.finishDigest());
        await page.waitForTimeout(300);
        assert.equal(await track.evaluate(el=>el.track.cues[0].startTime),2,"a late profile must leave a buffering decoder alone");
        await tick(0,4,"playing");
        await page.waitForTimeout(600);
        await tick(.7);
        await page.waitForFunction(() => document.querySelector("track[data-online]")?.track.cues?.[0]?.startTime === 3);
        assert.equal(requests,1);
      }
      assert.equal(await page.isVisible("#vod-loading[data-preparing]"), false);
    }
    assert.deepEqual(errors, []);
    await page.close();
    return;
  }
  await page.keyboard.press("Enter");
  await tick(0, 4, "playing");
  const calls = await page.evaluate(() => media.calls);
  assert.equal(calls.filter(action => action === "play").length, 1);
  await page.waitForTimeout(900);
  assert.equal(requests, 0, "playing alone does not mean the TV decoder has advanced");
  await tick(1, 2, "waiting");
  await page.waitForTimeout(750);
  assert.equal(requests, 0);
  const request = page.waitForRequest("**/track.srt", {timeout: 3500});
  await tick(1, 4, "playing");
  await page.waitForTimeout(400);
  await tick(1.4);
  await page.waitForTimeout(400);
  await tick(1.8);
  await request;
  await tick(1.8, 2, "waiting");
  const response = page.waitForResponse("**/track.srt");
  release();
  await response;
  await page.waitForTimeout(400);
  assert.equal(await track.count(), 0, "late captions must wait while buffering");
  await tick(1.8, 4, "playing");
  await page.waitForTimeout(420);
  await tick(2.2);
  await page.waitForTimeout(420);
  await tick(2.6);
  await track.waitFor({state: "attached"});
  assert.equal(await track.count(), 1);
  assert.equal(await track.getAttribute("srclang"), "en");
  assert.deepEqual(await page.evaluate(() => media.calls), calls, "applying a caption leaves the video source alone");
  await page.click('#player-actions [data-cmd=stop]');
  await page.waitForSelector("#app:not([hidden])");
  assert.equal(await track.count(), 0);
  assert.deepEqual(errors, []);
  await page.close();
}

module.exports = { checkCompleteEdition, editionFile, checkNativeResume, fixture, chooseViewer, origin, checkStartupCaptions, checkAccountMenu, checkBackupHistory, checkViewerWhileResuming, checkViewers, checkArchiveRetry };

if (require.main === module) (async () => {
  const browser = await chromium.launch({ channel: process.env.BROWSER_CHANNEL });
  try {
    await checkViewers(browser);
    await checkAddFromCatalog(browser);
    await checkAccountMenu(browser);
    await checkBackupHistory(browser);
    for (const mode of ["skip", "ready", "timeout", "cancel", "browse", "profile"]) await checkStartupCaptions(browser, mode);
    await checkViewerRows(browser);
    await checkGlobalNativeInput(browser);
    await checkGlobalPartialFailure(browser);
    await checkGlobalWhileRefreshing(browser);
    await checkCachedGlobalSelection(browser);
    await checkGlobalReopen(browser);
    await checkGenresAndGlobalSearch(browser);
    await checkCategoryFallback(browser);
    await checkSidebar(browser);
    await checkCinema(browser);
    await checkBrowseRemote(browser);
    await checkSearchMigration(browser);
    await checkSearchHistory(browser);
    await checkLiveRemote(browser);
    await checkViewerWhileResuming(browser);
    await checkHeldChannel(browser);
    await checkFeedTrial(browser);
    await checkNativeResume(browser);
    await checkNativeResume(browser, playbackCases);
    await checkArchiveRetry(browser);
    await checkResumeCaptions(browser);
    await checkAudioMenu(browser);
    await checkCompleteEdition(browser);
    await checkCompleteEdition(browser, { frozenSeek: true });
    await checkCompleteEdition(browser, { interruption: true });
    await checkEditionCache(browser);
    await checkWarmHeader(browser);
    await checkCatalogRecovery(browser);
    await checkCatalogInterrupted(browser);
    await checkCatalogRejected(browser);
    await checkResumeDuringLoad(browser);
    await checkResumeRail(browser);
    await checkResumeCache(browser);
    await checkDashboard(browser);
    await checkDashboardError(browser);
    await checkSearch(browser);
    console.log("Search and remote navigation passed");
  } finally {
    await browser.close();
  }
})().catch(error => {
  console.error(error);
  process.exitCode = 1;
});
