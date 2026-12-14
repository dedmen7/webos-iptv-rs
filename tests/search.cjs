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

async function fixture(browser, { beforeFeed, library, feeds = {}, settings = {} } = {}) {
  const page = await browser.newPage({ viewport: { width: 1280, height: 720 } });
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
    if (!/^[\w.-]+\.(html|css|js|png)$/.test(filename)) return route.abort();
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
  const cards = page.locator("#content .continue-card, #content .tile, #hero-spotlight");
  await page.goto(origin);
  await page.locator('[data-value="Live:1"]').first().waitFor();
  for (const [view, action] of [["movies", "get_vod_streams"], ["series", "get_series"]]) {
    const requested = page.waitForRequest(request => {
      const params = new URL(request.url()).searchParams;
      return params.get("action") === action && !params.has("category_id");
    });
    await tab(view).click();
    await requested;
    assert.equal(await cards.count(), 0, "no temporary rows before " + view + " is ready");
    assert.ok(await loader.isVisible());
    assert.equal(await loader.getAttribute("role"), "status");
    assert.equal(await page.evaluate(() => document.activeElement.dataset.value), view);
    if (view === "movies") {
      await page.keyboard.press("/");
      await page.keyboard.type("orbi");
      await page.locator("#search-keyboard-results button").first().waitFor();
      await page.keyboard.press("Escape");
      await page.keyboard.press("Escape");
      assert.ok(await loader.isVisible());
      await tab("live").click();
      assert.equal(await loader.count(), 0);
      await tab(view).click();
      assert.ok(await loader.isVisible());
    }
    releases[action]();
    await page.waitForSelector("#search-results .pagination");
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
  await page.route("**/player_api.php?*", route => {
    const action = new URL(route.request().url()).searchParams.get("action");
    if (action === "get_vod_streams") return route.fulfill({ status: 503, body: "" });
    return route.fallback();
  });
  await page.goto(origin);
  await page.locator('[data-value="Live:1"]').first().waitFor();
  await page.click('#navigation [data-value="movies"]');
  await page.waitForSelector("#search-results .empty");
  assert.equal(await page.locator("#catalog-loading").count(), 0);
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
  await page.locator('[data-value="Live:1"]').first().waitFor();
  await page.click('#navigation [data-value="movies"]');
  await page.waitForSelector("#category");
  await keys(down);
  assert.equal(await focus(), "category");
  await keys(ok, down);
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
  await page.locator(".shelf-more").first().click();
  await page.waitForSelector(".collection-bar");
  await page.click("#category");
  await page.click('[data-cmd=picker-select][data-value="genre:Thriller"]');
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
    await page.waitForSelector(".result-row");
    await page.keyboard.press("/");
    await page.click('[data-cmd=search-scope][data-value=library]');
    const chips = await page.locator("#search-keyboard-chips .search-chip").allTextContents();
    await page.keyboard.press("Escape");
    return chips;
  };
  await page.goto(origin);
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
    await page.click('[data-cmd=picker-select][data-value="' + id + '"]');
  };
  await page.goto(origin);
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

(async () => {
  const browser = await chromium.launch({ channel: process.env.BROWSER_CHANNEL });
  try {
    await checkBrowseRemote(browser);
    await checkSearchMigration(browser);
    await checkSearchHistory(browser);
    await checkLiveRemote(browser);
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
