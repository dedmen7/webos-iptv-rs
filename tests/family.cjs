const { chromium } = require("playwright");
const assert = require("node:assert/strict");
const { PNG } = require("pngjs");
const { fixture, chooseViewer, origin } = require("./search.cjs");
const screenshot = async (page, id) => {
  if (process.env.PREVIEW_DIR) await page.screenshot({ path: process.env.PREVIEW_DIR + "/" + id + ".png" });
};
const titles = [
  "Garden Lights",
  "Night Watch",
  "F1 Grand Prix • Free Practice 2",
  "The Kickboxer",
  "Kickboxing • Round 4",
  "Formula 1: Qualifying",
  "F1 The Movie",
];
const movies = titles.map((name, i) => ({
  name,
  category_id: "1",
  year: 2025,
  stream_id: 100 + i,
  container_extension: "mp4",
  rating: "8.2",
}));
const shows = ["Daybreak", "After Midnight"].map((name, i) => ({
  name,
  category_id: "1",
  series_id: 200 + i,
  year: 2024,
}));
const programmes = [
  "Golden Coast",
  "Summer Rain",
  "City Walks",
  "Tales of the Forest",
  "Ascent",
  "Blue Skies",
  "The Crossing",
  "Night Watch",
];
const feeds = {
  get_vod_streams: movies,
  get_vod_info: { info: { releasedate: "2025-01-02", plot: "Somewhere sunny." } },
  get_live_categories: [
    { category_id: "1", category_name: "Group A" },
    { category_id: "2", category_name: "Group B" },
  ],
  get_series: shows,
  get_live_streams: Array.from({ length: 10 }, (_, i) => ({
    name: "Channel " + (i + 1),
    stream_id: i + 1,
    category_id: i < 4 ? "1" : "2",
    epg_channel_id: "channel" + i,
    tv_archive: 1,
    tv_archive_duration: 1,
  })),
  get_series_info: {
    episodes: {
      1: [1, 2].map((n) => ({
        id: String(300 + n),
        title: "Chapter " + n,
        episode_num: n,
        is_adult: n === 2,
        container_extension: "mp4",
      })),
    },
  },
};
async function setup(browser, options = {}) {
  const { page, errors } = await fixture(browser, { feeds, ...options });
  if (options.hour != null) await page.clock.setFixedTime(new Date().setHours(options.hour,0,0,0));
  await page.route("**/player_api.php?*action=get_short_epg*", (route) => {
    const channel = Number(new URL(route.request().url()).searchParams.get("stream_id")) - 1;
    if (channel === options.missingScheduleIndex) return route.fulfill({ json: { epg_listings: [] } });
    const start = Math.floor(Date.now() / 1000) - 300 - ((channel * 1193 + 800) % 2800);
    const epg_listings = [0, 1].map((slot) => ({
      title: Buffer.from(programmes[(channel + slot) % programmes.length]).toString("base64"),
      start_timestamp: start + slot * 3600,
      stop_timestamp: start + (slot + 1) * 3600,
    }));
    return route.fulfill({ json: { epg_listings } });
  });
  await page.addInitScript(() => {
    window.webOSSystem = {};
    Object.defineProperty(navigator, "language", { value: "nl-NL" });
    Object.defineProperties(HTMLMediaElement.prototype, {
      // This decoder only supports direct src assignment. Native resume has a separate fixture.
      canPlayType: { value: () => "" },
      src: {
        get() {
          return this.testUrl || "";
        },
        set(value) {
          this.testUrl = value;
          this.pos = undefined;
          this.frameTime = undefined;
        },
      },
      currentSrc: {
        get() {
          return this.src;
        },
      },
      readyState: {
        get() {
          return 4;
        },
      },
      ended: {
        get() {
          return this.currentTime >= this.duration;
        },
      },
      paused: {
        get() {
          return !!this.hold;
        },
      },
      duration: {
        get() {
          return 6540;
        },
      },
      seekable: {
        get() {
          return { length: 1, start: () => 0, end: () => 6540 };
        },
      },
      currentTime: {
        get() {
          return this.pos ?? 2412;
        },
        set(v) {
          this.pos = v;
        },
      },
      play: {
        value: async function () {
          this.hold = false;
          await Promise.resolve();
          this.dispatchEvent(new Event("playing"));
        },
      },
      pause: {
        value() {
          if (this.hold) return;
          this.hold = true;
          queueMicrotask(() => this.dispatchEvent(new Event("pause")));
        },
      },
      load: { value() {} },
    });
    Object.defineProperties(HTMLVideoElement.prototype, {
      // Present frames while keeping the exact playback position available for assertions.
      requestVideoFrameCallback: {
        value(callback) {
          return requestAnimationFrame(now => {
            if (this.paused || this.ended) return;
            this.frameTime = (this.frameTime ?? this.currentTime) + 1 / 25;
            callback(now, {mediaTime: this.frameTime});
          });
        },
      },
      cancelVideoFrameCallback: { value(id) { cancelAnimationFrame(id); } },
      videoWidth: {
        get() {
          return 1920;
        },
      },
      videoHeight: {
        get() {
          return 1080;
        },
      },
    });
  });
  await page.setViewportSize({ width: 1920, height: 1080 });
  await page.goto(origin);
  await chooseViewer(page);
  await page.waitForSelector(".result-row");
  return { page, errors };
}
async function liveAndSettings(browser) {
  const channels = Array.from({ length: 60 }, (_, i) => ({
    ...feeds.get_live_streams[i % 10],
    name: "Channel " + (i + 1) + " ABC".repeat(25),
    stream_id: i + 1,
  }));
  const { page, errors } = await setup(browser, {
    feeds: { ...feeds, get_live_streams: channels },
  });
  const key = (name) => page.keyboard.press(name);
  const rows = page.locator(".live-results .result-row");
  await page.waitForSelector(".result-next:not(:empty)");
  await rows.first().focus();
  const geometry = () => rows.first().evaluate((el) => {
    const rect = el.getBoundingClientRect();
    const text = el.querySelector(".result-programme").getBoundingClientRect();
    return [rect.left, rect.top, rect.width, rect.height, text.left];
  });
  const highlight = () => rows.first().evaluate((row) => {
    const style = getComputedStyle(row);
    const badge = getComputedStyle(row.querySelector(".channel-badge"));
    const guide = [".result-next", ".result-time", ".live-progress > span"].map((selector) => {
      const field = getComputedStyle(row.querySelector(selector));
      return [field.color, field.backgroundColor];
    });
    return { ring: style.boxShadow, badge: badge.backgroundColor, guide };
  });
  const start = await geometry();
  const selected = await highlight();
  assert.ok(await rows.first().evaluate((row) => row.clientHeight === row.offsetHeight),
    "webOS scrolls the client box into view, so it must include the entire focus ring");
  await key("ArrowDown");
  const idle = await highlight();
  assert.deepEqual(selected.guide, idle.guide, "moving focus must leave guide text and progress colors alone");
  assert.notEqual(selected.ring, idle.ring);
  assert.notEqual(selected.badge, idle.badge);
  assert.deepEqual(await geometry(), start, "focus must not move any channel or guide column");
  assert.equal(await rows.nth(1).evaluate((row) => row === document.activeElement), true);
  assert.equal(await rows.count(), 24, "only render the current page");
  assert.equal(await rows.locator("img,video").count(), 0);
  assert.ok(await rows.first().locator("[role=progressbar]").isVisible());
  const scrollStart = await page.evaluate(() => window.scrollY);
  for (let i = 0; i < 10; i++) await key("ArrowDown");
  assert.ok(await rows.nth(11).evaluate((row, startY) => {
    const rect = row.getBoundingClientRect();
    return row === document.activeElement && window.scrollY > startY &&
      rect.top >= 0 && rect.bottom <= innerHeight;
  }, scrollStart), "the twelfth channel must scroll fully into view");
  for (let i = 0; i < 11; i++) await key("ArrowUp");
  assert.equal(await rows.first().evaluate((row) =>
    row === document.activeElement && row.getBoundingClientRect().top >= 0), true);
  assert.deepEqual(await highlight(), selected, "the highlight follows focus back after scrolling");
  await rows.nth(2).hover();
  await page.evaluate(() => document.dispatchEvent(
    new CustomEvent("cursorStateChange", { detail: { visibility: false } }),
  ));
  assert.equal(await rows.nth(2).evaluate((row) => row === document.activeElement), true);
  await key("ArrowDown");
  assert.equal(await rows.nth(3).evaluate((row) => row === document.activeElement), true);
  await page.evaluate(() => document.activeElement.blur());
  await key("ArrowUp");
  assert.equal(await rows.nth(2).evaluate((row) => row === document.activeElement), true);
  await page.click("#navigation [data-value=settings]");
  await page.waitForSelector("#source-name");
  await page.focus("#source-server");
  for (const id of ["source-user", "source-pass", "source-m3u", "source-epg"]) {
    await key("ArrowDown");
    assert.equal(await page.evaluate(() => document.activeElement.id), id);
  }
  await key("ArrowUp");
  assert.equal(await page.evaluate(() => document.activeElement.id), "source-m3u");
  await page.focus("#source-new");
  await key("ArrowRight");
  assert.equal(await page.evaluate(() => document.activeElement.id), "source-refresh");
  for (const width of [1920, 1280, 720]) {
    await page.setViewportSize({ width, height: Math.round(width * 9 / 16) });
    if (width > 720) {
      await page.focus("#source-refresh");
      for (let i = 0; i < 3; i++) {
        await key("ArrowRight");
        if (await page.locator("#backup-export:focus").count()) break;
      }
      assert.equal(await page.evaluate(() => document.activeElement.id), "backup-export");
      await key("ArrowRight");
      assert.equal(await page.evaluate(() => document.activeElement.id), "backup-import");
      await key("ArrowDown");
      assert.equal(await page.locator("[data-cmd=kids-setup]:focus").count(), 1);
    }
    const layout = await page.evaluate(() => {
      const card = (id) => document.querySelector(id).closest(".settings-card").getBoundingClientRect();
      const backup = card("#backup-export");
      const source = card("#source-name");
      const family = card("[data-cmd=kids-setup]");
      return {
        fits: document.documentElement.scrollWidth <= innerWidth &&
          [...document.querySelectorAll(".settings-card .field")].every((label) => label.scrollWidth <= label.clientWidth + 1),
        packed: family.left === backup.left && family.top >= backup.bottom && family.top - backup.bottom < 40,
        stacked: backup.top >= source.bottom,
      };
    });
    assert.deepEqual(layout, { fits: true, packed: true, stacked: width === 720 });
  }
  const paragraphs = page.locator("#privacy-policy p");
  assert.equal(await paragraphs.count(), 0, "avoid creating hidden policy text at startup");
  await page.click("#privacy-toggle");
  const count = await paragraphs.count();
  assert.ok(count > 0);
  await key("Enter");
  assert.equal(await page.isVisible("#privacy-policy"), false);
  await key("Enter");
  assert.equal(await paragraphs.count(), count);
  assert.deepEqual(errors, []);
  await page.close();
}


async function settingsNavigation(browser) {
  const sources = ["A", "B", "C"].map((letter, i) => ({
    id: i + 1,
    name: letter.repeat(101),
    source: { server: origin, username: "fixture" + i, password: "fixture" },
  }));
  const { page, errors } = await setup(browser, { settings: { active_source: 1, sources } });
  await page.evaluate(() => { window.PalmServiceBridge = function () {}; });
  await page.click("#navigation [data-value=settings]");
  await page.waitForSelector("#direct-send");
  for (const width of [1920, 1280, 720]) {
    await page.setViewportSize({ width, height: Math.round(width * 9 / 16) });
    await page.focus(".settings-save");
    await page.keyboard.press("ArrowUp");
    assert.ok(["privacy-toggle", "playback-webhook"].includes(await page.evaluate(() => document.activeElement.id)),
      "Up from Save returns to a bottom control");
    const names = page.locator("[data-cmd=source-switch]");
    assert.equal(await names.count(), 2);
    assert.ok(await names.evaluateAll((list) => list.every((el) =>
      getComputedStyle(el).overflowX === "hidden" && el.getBoundingClientRect().right <= el.closest(".settings-card").getBoundingClientRect().right
    )), "long source names must stay within the card");
  }
  assert.deepEqual(errors, []);
  await page.close();
}

async function filter(browser) {
  const { page, errors } = await setup(browser);
  const open = () => page.click("#navigation [data-value=movies]");
  const all = page.locator(".poster-grid .tile");
  await open();
  await all.first().waitFor();
  assert.equal(await all.count(), 4, "remove live sport replays without removing fiction");
  assert.equal(await page.locator('#content button[data-value="Movie:102"]').count(), 0);
  await page.click("#navigation [data-value=settings]");
  await page.click("[data-cmd=show-sports]");
  await open();
  await all.first().waitFor();
  assert.equal(await all.count(), 7);
  await page.reload();
  await chooseViewer(page);
  await open();
  await all.first().waitFor();
  assert.equal(await all.count(), 7);
  await page.click("#navigation [data-value=settings]");
  await page.click("[data-cmd=show-sports]");
  await open();
  await all.first().waitFor();
  assert.equal(await all.count(), 4);
  assert.deepEqual(errors, []);
  await page.close();
}
const kidsTile = "#viewer-grid #viewer-kids.viewer-tile";
async function selectKids(page) {
  await page.waitForSelector(kidsTile);
  assert.equal(await page.locator("#viewer-tools #viewer-kids").count(), 0);
  assert.equal(await page.locator("#kids-home").count(), 0);
  await page.click(kidsTile + " .viewer-art");
  await page.waitForSelector("#kids-home");
  assert.equal(await page.isVisible("#viewer-screen"), false);
  assert.equal(await page.isVisible("#parent-pin"), false);
}
async function pickParent(page, profile = "together") {
  await page.click('#viewer-grid [data-value="' + profile + '"]');
  await page.waitForSelector("#pin-keys button:focus");
  assert.equal(await page.isVisible("#sidebar"), false);
  assert.equal(await page.locator(".settings-card,.result-row,#kids-home").count(), 0);
}

async function profileTile(browser) {
  const { page, errors } = await setup(browser);
  await page.reload();
  await page.waitForSelector("#viewer-grid [data-value=together]:focus");
  await page.waitForSelector(kidsTile);
  assert.equal(await page.textContent(kidsTile), "Kinderen");
  await page.waitForTimeout(300);
  await screenshot(page, "profiles");
  const boot = await page.evaluate(() => performance.timeOrigin);
  const key = (k) => page.keyboard.press(k);
  await key("ArrowRight");
  await key("ArrowRight");
  await key("ArrowRight");
  assert.equal(await page.evaluate(() => document.activeElement.id), "viewer-kids");
  await key("Enter");
  await page.waitForSelector("#kids-home .empty");
  assert.equal(await page.locator(".settings-card,.tile,.result-row,#sidebar:visible").count(), 0);
  await key("Escape");
  await page.waitForSelector(kidsTile + ":focus");
  await page.click("#viewer-grid [data-value=together]");
  await page.waitForSelector(".result-row");
  assert.equal(await page.evaluate(() => performance.timeOrigin), boot);
  assert.equal(await page.evaluate(() => localStorage.getItem("iptv-rs.family")), null);
  await page.click("#navigation [data-value=movies]");
  await page.waitForSelector(".poster-grid .tile");
  await page.click("#watch-profile");
  await selectKids(page);
  assert.equal(await page.locator(".tile,.result-row,.poster-grid,.continue-section").count(), 0);
  await page.click("[data-cmd=kids-profiles]");
  await page.click("#viewer-grid [data-value=partner]");
  await page.waitForSelector(".result-row");
  assert.equal(await page.textContent("#sidebar-profile-name"), "Vriendin");
  assert.deepEqual(errors, []);
  await page.close();
}

async function kids(browser) {
  let lists = 0;
  const { page, errors } = await setup(browser, {
    beforeFeed(action) { if (action === "get_series_info") lists++; },
  });
  const cmd = (key) => page.locator('[data-cmd="' + key + '"]:visible').first();
  const key = (k) => page.keyboard.press(k);
  const digits = async (value) => {
    for (const ch of value) await key(ch);
  };
  await page.click("#navigation [data-value=movies]");
  await page.click('.poster-grid [data-value="Movie:100"]');
  await cmd("kids-allow").click();
  await page.waitForSelector("#parent-pin:not([hidden])");
  await screenshot(page, "pin");
  await digits("13572468");
  assert.ok(await page.locator("#parent-pin").isVisible());
  await digits("13571357");
  await page.waitForSelector("#parent-pin[hidden]", { state: "attached" });
  await page.waitForSelector("[data-cmd=kids-allow][aria-pressed=true]");
  const saved = await page.evaluate(() => localStorage.getItem("iptv-rs.family"));
  assert.match(saved, /^sealed:/);
  assert.ok(!saved.includes('"1357"'));
  await cmd("kids-allow").click();
  await page.waitForSelector("[data-cmd=kids-allow][aria-pressed=false]");
  await cmd("kids-allow").click();
  await page.click("#navigation [data-value=series]");
  await page.click('.poster-grid [data-value="Series:200"]');
  await page.waitForSelector('.episode[data-value="302"]');
  await cmd("kids-allow").click();
  await page.waitForSelector("[data-cmd=kids-allow][aria-pressed=true]");
  await page.reload();
  await selectKids(page);
  await page.waitForSelector("#kids-home .tile");
  const restricted = async () => {
    assert.equal(
      await page
        .locator(
          "#sidebar:visible,#viewer-screen:visible,#search-keyboard:visible,.continue-section:visible,.settings-card:visible",
        )
        .count(),
      0,
    );
    assert.doesNotMatch(await page.locator("body").innerText(), /Night Watch|After Midnight|The Kickboxer/);
  };
  await restricted();
  await screenshot(page, "kids");
  assert.equal(await page.locator("#kids-home .tile").count(), 1);
  for (const k of ["/", "ArrowLeft", "PageUp", "0"]) await key(k);
  await page.evaluate(() => document.querySelector("#navigation [data-value=settings]").click());
  await restricted();
  await page.click("#kids-home .tile");
  await page.waitForSelector(".detail");
  await restricted();
  assert.equal(await cmd("kids-allow").count(), 0);
  await cmd("watch").click();
  await page.waitForSelector("#player:not([hidden])");
  await page.click("#player-subs");
  await page.click('#subtitle-size button[data-value="150"]');
  assert.equal(await page.getAttribute("#video", "data-subtitle-size"), "150");
  await key("Escape");
  await cmd("stop").click();
  await page.waitForSelector(".detail");
  await key("Escape");
  await page.click("[data-cmd=kids-series]");
  await page.waitForSelector('#kids-home [data-value="Series:200"]');
  assert.equal(await page.locator("#kids-home .tile").count(), 1);
  await page.click("#kids-home .tile");
  await page.waitForSelector("[data-cmd=series-start]");
  assert.equal(await page.locator("[data-cmd=episode]").count(), 1);
  assert.equal(lists, 1, "apply the Kids filter again when reusing the parent's list");
  await key("Escape");
  const originalClock = await page.evaluateHandle(() => Date.now);
  await page.evaluate(() => {
    const now = Date.now.bind(Date);
    Date.now = () => now() + 16 * 60_000;
  });
  let attempts = 0;
  await page.route("**/player_api.php*get_series_info*", route =>
    ++attempts <= 2 ? route.abort("connectionreset") : route.fallback());
  await page.click('#kids-home [data-value="Series:200"]');
  await page.waitForSelector("[data-cmd=retry-episodes]:focus");
  assert.equal(await page.locator(".episode").count(), 0, "require a current list in Kids");
  await key("Enter");
  await page.waitForSelector("[data-cmd=series-start]");
  assert.equal(attempts, 3);
  await page.evaluate(now => { Date.now = now; }, originalClock);
  await originalClock.dispose();
  assert.equal(await page.locator(".episode").count(), 1);
  await restricted();
  await cmd("series-start").click();
  await page.waitForSelector("#player:not([hidden])");
  assert.ok(await page.locator("#player-next-episode").isHidden());
  await key("ArrowDown");
  assert.match(await page.textContent("#player-title"), /Chapter 1/);
  await cmd("stop").click();
  await page.waitForSelector(".detail");
  await key("Escape");
  await cmd("kids-profiles").click();
  await page.waitForSelector(kidsTile + ":focus");
  await pickParent(page);
  await digits("2468");
  assert.equal(await page.locator(".result-row,.settings-card").count(), 0);
  assert.ok(await page.locator("#parent-pin").isVisible());
  await key("Escape");
  await pickParent(page);
  for (let i = 0; i < 4; i++) await digits("2468");
  assert.match(await page.locator("#pin-status").innerText(), /minuut/);
  await page.reload();
  await selectKids(page);
  await page.waitForSelector("#kids-home .tile");
  await cmd("kids-profiles").click();
  await pickParent(page);
  await digits("1357");
  assert.match(await page.locator("#pin-status").innerText(), /minuut/);
  assert.equal(await page.locator(".result-row,.settings-card").count(), 0);
  await page.evaluate(() => {
    const now = Date.now.bind(Date);
    Date.now = () => now() + 62000;
  });
  await digits("1357");
  await page.waitForSelector(".result-row");
  await page.click("#navigation [data-value=movies]");
  await page.waitForSelector(".poster-grid .tile");
  assert.equal(await page.locator(".poster-grid .tile").count(), 4);
  await page.click('.poster-grid [data-value="Movie:100"]');
  await cmd("watch").click();
  await page.waitForSelector("#player:not([hidden])");
  assert.equal(await page.getAttribute("#video", "data-subtitle-size"), "120");
  await cmd("stop").click();
  await page.waitForSelector(".detail");
  await key("Escape");
  await page.click("#sidebar-profile");
  await page.click("#viewer-kids");
  await page.waitForSelector("#kids-home .tile");
  await restricted();
  await cmd("kids-profiles").click();
  await pickParent(page, "partner");
  await digits("1357");
  await page.waitForSelector(".result-row");
  assert.equal(await page.textContent("#sidebar-profile-name"), "Vriendin");
  await page.click("#navigation [data-value=settings]");
  await cmd("kids-disable").click();
  await digits("1357");
  await page.waitForSelector("#parent-pin[hidden]", { state: "attached" });
  await page.reload();
  await chooseViewer(page);
  assert.deepEqual(errors, []);
  await page.close();
}
async function lateCatalog(browser) {
  let resume;
  const gate = new Promise((resolve) => {
    resume = resolve;
  });
  const { page, errors } = await fixture(browser, {
    feeds,
    beforeFeed: (action) => (action === "get_vod_streams" ? gate : undefined),
  });
  const moviesRequest = (req) => new URL(req.url()).searchParams.get("action") === "get_vod_streams";
  // Simulate a transport that still delivers the response after cancellation.
  await page.addInitScript(() => {
    const fetch = window.fetch;
    window.fetch = function (request, options) {
      if (request instanceof Request && new URL(request.url).searchParams.get("action") === "get_vod_streams") {
        window.moviesSignal = request.signal;
        return fetch.call(this, request, { signal: new AbortController().signal });
      }
      return fetch.call(this, request, options);
    };
  });
  await page.goto(origin);
  await chooseViewer(page);
  await page.waitForSelector(".result-row");
  const loading = page.waitForRequest(moviesRequest);
  await page.click("#navigation [data-value=movies]");
  await loading;
  await page.click("#sidebar-profile");
  await selectKids(page);
  const loaded = page.waitForResponse(moviesRequest);
  resume();
  await loaded;
  assert.ok(await page.evaluate(() => window.moviesSignal.aborted));
  await page.waitForTimeout(350);
  await page.waitForSelector("#kids-home .empty");
  assert.equal(
    await page.locator(".tile,.result-row,.poster-grid,.continue-section,#sidebar:visible").count(),
    0,
  );
  assert.deepEqual(errors, []);
  await page.close();
}

async function profileLimit(browser) {
  const { page, errors } = await fixture(browser, {
    settings: { viewers: { legacy: true, names: { 1: "Alpha" } } },
  });
  await page.goto(origin);
  await page.waitForSelector(kidsTile);
  assert.equal(await page.locator("#viewer-add").count(), 0);
  assert.equal(await page.locator("#viewer-grid .viewer-tile").count(), 5);
  await selectKids(page);
  await page.keyboard.press("Escape");
  await page.waitForSelector(kidsTile + ":focus");
  assert.deepEqual(errors, []);
  await page.close();
  const old = await fixture(browser, {
    settings: { viewers: { legacy: true, names: { 1: "Kids", 2: "Beta" } } },
  });
  await old.page.goto(origin);
  await old.page.waitForSelector(kidsTile);
  assert.equal(await old.page.locator("[data-cmd=viewer-select]").count(), 5);
  assert.notEqual(await old.page.textContent("#viewer-grid [data-value=local-1]"), "Kids");
  await old.page.click("#viewer-settings");
  await old.page.waitForSelector("[data-cmd=kids-setup]");
  assert.deepEqual(old.errors, []);
  await old.page.close();
}

async function parentalKeys(browser) {
  const { page, errors } = await setup(browser);
  const key = (k) => page.keyboard.press(k);
  await page.click("#navigation [data-value=movies]");
  for (const id of [100, 101]) {
    await page.click('.poster-grid [data-value="Movie:' + id + '"]');
    await page.click("[data-cmd=kids-allow]");
    if (id === 100) for (const d of "12341234") await key(d);
    await page.waitForSelector("[data-cmd=kids-allow][aria-pressed=true]");
    await key("Escape");
  }
  await page.reload();
  await selectKids(page);
  await page.waitForSelector("#kids-home .tile");
  assert.equal(await page.locator("#kids-home .tile").count(), 2);
  await key("ArrowRight");
  await key("ArrowRight");
  assert.equal(await page.evaluate(() => document.activeElement.dataset.cmd), "kids-profiles");
  await key("Enter");
  await page.waitForSelector(kidsTile + ":focus");
  await key("ArrowLeft");
  await key("Enter");
  await page.waitForSelector("#pin-keys button:focus");
  for (const move of [
    "Enter",
    "ArrowRight",
    "Enter",
    "ArrowRight",
    "Enter",
    "ArrowLeft",
    "ArrowLeft",
    "ArrowDown",
    "Enter",
  ])
    await key(move);
  await page.waitForSelector("#viewer-screen[hidden]", { state: "attached" });
  assert.equal(await page.textContent("#sidebar-profile-name"), "Vriendin");
  await page.waitForSelector(".result-row");
  await page.evaluate(() => {
    Object.defineProperty(document, "hidden", { value: true });
    document.dispatchEvent(new Event("visibilitychange"));
  });
  await page.waitForSelector(kidsTile);
  await screenshot(page, "protected");
  assert.equal(await page.locator("#sidebar:visible").count(), 0);
  for (const control of ["#viewer-settings", "#viewer-rename", "#viewer-add"]) {
    await page.click(control);
    await page.waitForSelector("#pin-keys button:focus");
    await key("Escape");
    assert.ok(await page.isVisible(kidsTile));
    assert.equal(await page.locator(".settings-card,#viewer-name:visible").count(), 0);
  }
  for (const [action, target] of [
    ["#viewer-add", "#viewer-name"],
    ["#viewer-rename", "#viewer-back"],
    ["#viewer-settings", "[data-cmd=kids-disable]"],
  ]) {
    await page.click(action);
    await page.waitForSelector("#pin-keys button:focus");
    for (const digit of "1234") await key(digit);
    await page.waitForSelector(target);
    await key("Escape");
    await page.waitForSelector(kidsTile);
    await page.click("#viewer-grid [data-value=together]");
    assert.equal(await page.isVisible("#parent-pin"), true, action + " must relock");
    await key("Escape");
    assert.equal(await page.locator("#content > *").count(), 0, "no catalog behind the startup picker");
  }
  await selectKids(page);
  await page.waitForSelector("#kids-home .tile");
  assert.deepEqual(errors, []);
  await page.close();
}

async function earlyTitle(browser) {
  const { page, errors } = await setup(browser);
  await page.click("#navigation [data-value=movies]");
  await page.click('.poster-grid [data-value="Movie:100"]');
  await page.click("[data-cmd=kids-allow]");
  for (const d of "12341234") await page.keyboard.press(d);
  await page.waitForSelector("[data-cmd=kids-allow][aria-pressed=true]");
  await page.addInitScript((first) => {
    const original = window.fetch;
    window.fetch = (req, opts) => {
      if (!String(req.url || req).includes("action=get_vod_streams")) return original(req, opts);
      return Promise.resolve(
        new Response(
          new ReadableStream({
            start(control) {
              const rows = [
                first,
                ...Array.from({ length: 700 }, (_, i) => ({
                  ...first,
                  stream_id: 600 + i,
                  name: "Unknown " + i,
                })),
              ];
              control.enqueue(new TextEncoder().encode(JSON.stringify(rows).slice(0, -1) + ","));
              window.finishTitles = () => {
                control.enqueue(
                  new TextEncoder().encode(
                    JSON.stringify({ ...first, stream_id: 5000, name: "Hidden" }) + "]",
                  ),
                );
                control.close();
              };
            },
          }),
          { headers: { "Content-Type": "application/json" } },
        ),
      );
    };
  }, movies[0]);
  await page.reload();
  await selectKids(page);
  await page.waitForSelector('#kids-home .tile[data-value="Movie:100"]');
  await page.evaluate(() => window.finishTitles());
  await page.waitForTimeout(100);
  assert.equal(await page.locator("#kids-home .tile").count(), 1);
  assert.deepEqual(errors, []);
  await page.close();
}

async function permissions(browser) {
  const { page, errors } = await setup(browser);
  await page.click("#navigation [data-value=movies]");
  await page.click('.poster-grid [data-value="Movie:100"]');
  await page.getByText("Somewhere sunny.").first().waitFor();
  await page.click("[data-cmd=save-title]");
  await page.click("#navigation [data-value=library]");
  await page.click('.library-card[data-value="Movie:100"]');
  await page.getByText("Somewhere sunny.").first().waitFor();
  await page.click("[data-cmd=kids-allow]");
  for (const d of "12341234") await page.click('#pin-keys button[data-value="' + d + '"]');
  const approval = page.locator("[data-cmd=kids-allow]");
  await page.waitForSelector("[data-cmd=kids-allow][aria-pressed=true]");
  await approval.focus();
  await page.hover("[data-cmd=watch-subtitles]");
  await page.keyboard.down("Enter");
  assert.equal(await approval.getAttribute("aria-pressed"), "true", "hover must not invoke a hidden keyboard action");
  await page.keyboard.down("Enter");
  await page.keyboard.up("Enter");
  assert.equal(await approval.getAttribute("aria-pressed"), "true", "restoring keyboard focus must not change a child permission");
  assert.ok(await approval.locator(".title-label").isVisible());
  await page.keyboard.press("Enter");
  await page.waitForSelector("[data-cmd=kids-allow][aria-pressed=false]");
  await page.focus("[data-cmd=watch-subtitles]");
  await approval.click();
  await page.waitForSelector("[data-cmd=kids-allow][aria-pressed=true]");
  await page.reload();
  await selectKids(page);
  await page.waitForSelector('#kids-home .tile[data-value="Movie:100"]');
  const original = movies[0].name;
  try {
    movies[0].is_adult = "1";
    await page.reload();
    await selectKids(page);
    await page.waitForSelector("#kids-home .empty");
    assert.equal(await page.locator("#kids-home .tile").count(), 0);
    delete movies[0].is_adult;
    feeds.get_vod_info.info.adult = true;
    await page.reload();
    await selectKids(page);
    await page.click('#kids-home .tile[data-value="Movie:100"]');
    await page.waitForSelector(".empty");
    assert.equal(await page.locator("[data-cmd=watch]").count(), 0);
    assert.doesNotMatch(await page.locator("body").innerText(), /Somewhere sunny/);
    delete feeds.get_vod_info.info.adult;
    movies[0].name = "New title";
    await page.reload();
    await selectKids(page);
    await page.waitForSelector("#kids-home .empty");
    assert.equal(await page.locator("#kids-home .tile").count(), 0);
    assert.doesNotMatch(await page.locator("body").innerText(), /New title/);
  } finally {
    delete movies[0].is_adult;
    delete feeds.get_vod_info.info.adult;
    movies[0].name = original;
  }
  assert.deepEqual(errors, []);
  await page.close();
}

// Hide only the glyphs to sample the composited video directly beneath each label.
async function checkOverlay(page, selectors) {
  const samples = await page.evaluate(
    (selectors) =>
      selectors.map((selector) => {
        const label = document.querySelector(selector);
        const rect = label.getBoundingClientRect();
        const color = getComputedStyle(label).color.match(/\d+/g).map(Number);
        return {
          selector,
          color,
          x: Math.floor(rect.x + rect.width * 0.5),
          y: Math.floor(rect.y + rect.height * 0.5),
        };
      }),
    selectors,
  );
  async function frame(background) {
    const style = await page.addStyleTag({
      content:
        "#video { background: " +
        background +
        " !important } #player * { -webkit-text-fill-color: transparent; text-shadow: none }",
    });
    try {
      const { data, width } = PNG.sync.read(await page.screenshot());
      return samples.map(({ x, y }) => {
        // Ignore the moving time marker if it crosses a sample.
        const pixels = [-6, 0, 6].map((dx) => {
          const offset = (y * width + x + dx) * 4;
          return Array.from(data.subarray(offset, offset + 3));
        });
        return pixels.sort((a, b) => a[0] - b[0])[1];
      });
    } finally {
      await style.evaluate((node) => node.remove());
    }
  }
  const dark = await frame("black");
  const bright = await frame("white");
  const luminance = (rgb) =>
    rgb.reduce((sum, channel, index) => {
      const value = channel / 255;
      const linear = value <= 0.04045 ? value / 12.92 : ((value + 0.055) / 1.055) ** 2.4;
      return sum + linear * [0.2126, 0.7152, 0.0722][index];
    }, 0);
  for (const [i, { selector, color }] of samples.entries()) {
    const change = bright[i][0] - dark[i][0];
    const contrast = (luminance(color) + 0.05) / (luminance(bright[i]) + 0.05);
    assert.ok(change >= 24, selector + " obscures the video, difference " + change);
    assert.ok(contrast >= 4.5, selector + " contrast on white video is " + contrast);
  }
}

async function swipe(page, tile, forward) {
  await tile.scrollIntoViewIfNeeded();
  const rect = await tile.boundingBox();
  const y = rect.y + rect.height / 2;
  const x = (n) => rect.x + rect.width * n;
  await page.mouse.move(x(forward ? 0.8 : 0.2), y);
  await page.mouse.down();
  await page.mouse.move(x(forward ? 0.2 : 0.8), y, { steps: 4 });
  await page.mouse.up();
}

async function listNavigation(browser) {
  const stations = Array.from({ length: 27 }, (_, i) => ({
    stream_type: "radio",
    stream_id: 100 + i,
    name: "Station " + (i + 1),
    category_id: "1",
  }));
  const favorites = {};
  for (let i = 0; i < 27; i++) {
    const kind = i % 2 ? "Series" : "Movie";
    const id = String(200 + i);
    favorites["f39a210b5d1ac46b:" + kind + ":" + id] = {
      kind: kind.toLowerCase(),
      id,
      title: "Orbit " + (100 + i),
    };
  }
  favorites["f39a210b5d1ac46b:Radio:120"] = { kind: "radio", id: "120", title: "Station 21" };
  const { page, errors } = await setup(browser, {
    feeds: { ...feeds, get_live_streams: [...feeds.get_live_streams, ...stations] },
    library: { favorites, last_radio: { kind: "radio", id: "125", title: "Station 26" } },
  });
  const selected = () => page.evaluate(() => document.activeElement.dataset.value);
  const key = (k) => page.keyboard.press(k);
  await page.click("#navigation [data-value=library]");
  const cards = page.locator(".library-card");
  await cards.first().waitFor();
  assert.equal(await cards.count(), 24);
  const firstSeries = page.locator("[data-library-section=series] .library-card").first();
  await page.locator("[data-library-section=movies] .library-card").last().focus();
  await key("ArrowRight");
  assert.equal(await selected(), await firstSeries.getAttribute("data-value"));
  const last = await cards.last().getAttribute("data-value");
  await cards.last().focus();
  await key("ArrowRight");
  assert.equal(await cards.count(), 3);
  assert.equal(await selected(), await cards.first().getAttribute("data-value"));
  await key("ArrowLeft");
  assert.equal(await selected(), last);
  await swipe(page, cards.first(), true);
  assert.equal(await cards.count(), 3);
  assert.equal(await page.locator(".detail").count(), 0);
  await swipe(page, cards.first(), false);
  assert.equal(await cards.count(), 24);
  await page.focus("#navigation [data-value=radio]");
  await key("ArrowLeft");
  await page.focus("#navigation [data-value=radio]");
  await key("Enter");
  await page.waitForSelector('.radio-card[data-value^="Radio:1"]');
  assert.equal(await page.locator("[data-cmd=radio-resume]").count(), 0);
  assert.equal(await selected(), "Radio:125");
  await key("ArrowLeft");
  assert.equal(await selected(), "Radio:124", "move within the last row");
  await key("ArrowLeft");
  assert.equal(await selected(), "radio", "open the sidebar instead of loading the previous page");
  await key("ArrowRight");
  assert.equal(await selected(), "Radio:124");
  await key("PageUp");
  assert.equal(await selected(), "Radio:120");
  for (const width of [1920, 960, 640]) {
    await page.setViewportSize({ width, height: width * 9 / 16 });
    const station = page.locator('.radio-card[data-value="Radio:120"]');
    await station.scrollIntoViewIfNeeded();
    const top = () => station.evaluate(el => el.getBoundingClientRect().top);
    const before = await top();
    await key("ArrowLeft");
    assert.equal(await selected(), "radio", "one press from a lower row at " + width);
    assert.equal(await page.locator("#sidebar[data-open=keys] :focus").count(), 1);
    assert.equal(await top(), before, "opening the sidebar keeps the list in place");
    await key(width === 960 ? "Escape" : "ArrowRight");
    assert.ok(await station.evaluate(el => document.activeElement === el), "return to the grid, not its favorite copy");
    assert.equal(await top(), before, "keep the scroll position on return");
  }
  await page.setViewportSize({ width: 1920, height: 1080 });
  const favorite = page.locator('.fav-stream-card[data-value="Radio:120"]');
  await favorite.focus();
  await key("ArrowLeft");
  await key("ArrowRight");
  assert.ok(await favorite.evaluate(el => document.activeElement === el));
  await favorite.dispatchEvent("keydown", { key: "ColorF1Green", keyCode: 404, bubbles: true });
  assert.equal(await favorite.count(), 0);
  assert.equal(await selected(), "Radio:120", "unpinning keeps the same station selected in the grid");
  for (let i = 0; i < 3; i++) await key("ArrowRight");
  assert.equal(await selected(), "Radio:123");
  await key("ArrowRight");
  assert.equal(await selected(), "Radio:124");
  await page.click("#navigation [data-value=library]");
  await page.click("#navigation [data-value=radio]");
  await page.waitForSelector('.radio-card[data-value^="Radio:1"]');
  assert.equal(await page.locator('.radio-card[data-value="Radio:125"]').count(), 1);
  assert.equal(await page.isVisible("#player"), false);
  assert.deepEqual(errors, []);
  await page.close();
}

async function movieCredits(browser) {
  const { page, errors } = await setup(browser, { settings: { watch_genres: { partner: [] } } });
  const films = () => page.click("#navigation [data-value=movies]");
  const tile = page.locator('.poster-grid [data-value="Movie:100"]');
  const resume = page.locator('#continue-watching [data-value="Movie:100"]');
  const toggle = page.locator(".detail [data-cmd=toggle-watched]");
  const start = async () => {
    await tile.click();
    await page.click(".detail [data-cmd=watch]");
    await page.waitForSelector("#player-play:focus");
    await page.evaluate(() => document.querySelector("video").dispatchEvent(new Event("loadedmetadata")));
  };
  const time = async (position, duration = 6540, seeking = false) => page.evaluate(({ position, duration, seeking }) => {
    const video = document.querySelector("video");
    Object.defineProperties(video, {
      duration: { configurable: true, value: duration },
      seeking: { configurable: true, value: seeking },
    });
    video.currentTime = position;
    video.dispatchEvent(new Event("timeupdate"));
  }, { position, duration, seeking });
  const library = () => page.evaluate(() => localStorage.getItem("iptv-rs.library"));
  const back = () => page.click("#player-back");
  const leaveDetail = async () => {
    await page.click(".detail .back-button");
    await tile.waitFor();
  };
  await films();
  await start();
  await time(6239);
  await back();
  assert.equal(await toggle.textContent(), "Markeer als gezien");
  await leaveDetail();
  assert.equal(await resume.count(), 1, "keep a movie with five minutes and one second left");

  await start();
  const before = await library();
  await time(6240);
  const watched = await library();
  assert.ok(watched && watched !== before, "save at the threshold even inside the usual 15-second interval");
  assert.ok(await page.isVisible("#player"));
  assert.equal(await page.evaluate(() => document.querySelector("video").paused), false, "credits keep playing");
  await back();
  assert.equal(await toggle.textContent(), "Markeer als ongezien", "five minutes left counts as watched");
  await leaveDetail();
  assert.equal(await resume.count(), 0);
  assert.match(await tile.textContent(), /Gezien/);

  await page.reload();
  await chooseViewer(page);
  await films();
  await tile.waitFor();
  assert.equal(await resume.count(), 0);
  assert.match(await tile.textContent(), /Gezien/);
  await page.click("#watch-profile");
  await page.click("#viewer-grid [data-value=partner]");
  await tile.waitFor();
  assert.doesNotMatch(await tile.textContent(), /Gezien/, "watch status stays with the viewer");
  await page.click("#watch-profile");
  await page.click("#viewer-grid [data-value=together]");
  await tile.click();
  await toggle.click();
  assert.equal(await toggle.textContent(), "Markeer als gezien");
  await leaveDetail();

  await start();
  await time(901, 1200);
  await back();
  assert.equal(await toggle.textContent(), "Markeer als gezien", "a short movie must reach 90%");
  await leaveDetail();
  await start();
  const shortResume = await library();
  await page.evaluate(() => {
    window.libraryAttempts = 0;
    window.normalSet = Storage.prototype.setItem;
    Storage.prototype.setItem = function (key, data) {
      if (key !== "iptv-rs.library") return window.normalSet.call(this, key, data);
      window.libraryAttempts++;
      throw new DOMException("Full", "QuotaExceededError");
    };
  });
  await time(1080, 1200);
  const attempts = await page.evaluate(() => window.libraryAttempts);
  assert.ok(attempts > 0, "90% triggers a save for short films");
  await time(1081, 1200);
  assert.equal(await page.evaluate(() => window.libraryAttempts), attempts, "throttle retries when storage is full");
  await page.evaluate(() => { Storage.prototype.setItem = window.normalSet; });
  await time(1095, 1200);
  const shortWatched = await library();
  assert.ok(shortWatched && shortWatched !== shortResume, "retry at the next save interval");
  await time(1110, 1200);
  await time(1111, Infinity);
  assert.ok((await library()) === shortWatched, "do not rewrite the library throughout the credits");
  await back();
  assert.equal(await toggle.textContent(), "Markeer als ongezien");
  await toggle.click();
  await leaveDetail();

  await start();
  await time(6350, 6540, true);
  await back();
  assert.equal(await toggle.textContent(), "Markeer als gezien", "do not finish in the middle of a seek");
  await toggle.click();
  assert.equal(await toggle.textContent(), "Markeer als ongezien", "manual override still works");
  await leaveDetail();
  assert.equal(await resume.count(), 0);
  assert.deepEqual(errors, []);
  await page.close();
}

async function titleActions(browser) {
  const movieKey = "f39a210b5d1ac46b:Movie:101";
  const { page, errors } = await setup(browser, {
    feeds: { ...feeds, get_vod_streams: movies.map(movie => movie.stream_id === 101
      ? { ...movie, stream_icon: origin + "/brand-mark.png" } : movie) },
    library: { positions: { [movieKey]: 4472 }, watching: { [movieKey]: { duration: 7250 } } },
  });
  const checkButtons = async scope => {
    const geometry = await page.evaluate(scope => Array.from(document.querySelectorAll(scope + " button"), button => {
      const icon = button.querySelector('svg[aria-hidden="true"]');
      const box = button.getBoundingClientRect();
      const bounds = icon?.getBoundingClientRect();
      return {
        aligned: !!bounds && bounds.width >= 18 && Math.abs(bounds.y + bounds.height / 2 - box.y - box.height / 2) <= 1,
        fits: box.left >= 0 && box.right <= innerWidth && button.scrollWidth <= button.clientWidth + 1,
        height: box.height,
        label: button.textContent.trim(),
      };
    }), scope);
    assert.ok(geometry.length > 1);
    for (const button of geometry) {
      assert.ok(button.aligned, "center the icon for " + button.label);
      assert.ok(button.fits && button.height >= 48 && button.label);
    }
  };
  const key = name => page.keyboard.press(name);
  try {
    await page.click("#navigation [data-value=movies]");
    await page.waitForSelector(".hero-actions button");
    await checkButtons(".hero-actions");
    await page.click('.poster-grid [data-value="Movie:100"]');
    await page.waitForSelector(".detail [data-cmd=watch-subtitles]:enabled");
    const play = page.locator(".detail [data-cmd=watch]");
    await page.mouse.move(0, 0);
    await play.focus();
    await checkButtons(".detail .actions");
    const actionStates = () => page.evaluate(() => Array.from(
      document.querySelectorAll(".detail .actions button:not(.primary)"), button => {
        const label = button.querySelector(".title-label");
        const box = button.getBoundingClientRect();
        const text = label.getBoundingClientRect();
        return {
          name: button.getAttribute("aria-label"),
          label: label.textContent,
          visible: getComputedStyle(label).visibility === "visible" && text.width > 0,
          fits: text.left >= 0 && text.right <= innerWidth && text.bottom <= button.closest(".detail").getBoundingClientRect().bottom,
          size: [box.x, box.y, box.width, box.height],
        };
      }));
    const initial = await actionStates();
    assert.equal(initial.length, 5);
    assert.ok(initial.some(button => button.name === "Beoordelen"));
    for (const control of initial) {
      assert.equal(control.size[2], control.size[3], "secondary actions should be circular");
      assert.equal(control.name, control.label, "keep a name when the caption is hidden");
      assert.ok(control.name && !control.visible);
    }
    const checkHint = async pattern => {
      const current = await actionStates();
      const hints = current.filter(button => button.visible);
      assert.equal(hints.length, 1);
      assert.ok(hints[0].fits);
      assert.match(hints[0].label, pattern);
      assert.deepEqual(current.map(button => button.size), initial.map(button => button.size));
    };
    const playStyle = () => page.evaluate(() => {
      const play = document.querySelector(".detail [data-cmd=watch]");
      const css = getComputedStyle(play);
      const { x, y, width, height } = play.getBoundingClientRect();
      return {
        box: { x, y, width, height },
        fill: css.backgroundImage,
        shadow: css.boxShadow,
        background: css.backgroundColor,
        foreground: css.color,
        icon: getComputedStyle(play.querySelector(".resume-play svg")).fill
      };
    });
    const rowTops = await page.locator(".detail .actions button").evaluateAll(buttons => buttons.map(button => button.getBoundingClientRect().top));
    assert.equal(new Set(rowTops).size, 1, "keep all movie actions on one row at TV width");
    const focused = await playStyle();
    assert.ok(focused.fill.includes("gradient"));
    assert.equal(focused.shadow, "none");
    await screenshot(page, "title-play");
    await key("ArrowRight");
    assert.equal(await page.locator("[data-cmd=watch-subtitles]:focus").count(), 1);
    const resting = await playStyle();
    assert.notEqual(resting.fill, focused.fill);
    const rgb = color => color.match(/\d+/g).slice(0, 3).map(Number);
    assert.ok(Math.max(...rgb(resting.background)) < 128, "only the focused action should have a bright fill");
    assert.equal(resting.icon, resting.foreground);
    await checkHint(/Ondertitels/);
    await screenshot(page, "title-captions");
    await page.hover(".detail [data-cmd=kids-allow]");
    await checkHint(/kinderen/);
    await screenshot(page, "title-hover");
    await key("ArrowRight");
    await checkHint(/Markeer als gezien/);
    await key("ArrowLeft");
    await checkHint(/Ondertitels/);
    await page.mouse.move(0, 0);
    await page.hover(".detail [data-cmd=kids-allow]");
    await checkHint(/kinderen/);
    await page.evaluate(() => document.dispatchEvent(
      new CustomEvent("cursorStateChange", { detail: { visibility: false } })));
    await checkHint(/Ondertitels/);
    await page.mouse.move(0, 0);
    assert.deepEqual(resting.box, focused.box);
    const save = page.locator(".detail [data-cmd=save-title]");
    await save.focus();
    await key("Enter");
    await page.waitForSelector(".detail [data-cmd=save-title][data-active]:focus");
    assert.match(await save.innerText(), /Verwijder/);
    await checkHint(/Verwijder/);
    await screenshot(page, "title-saved");
    await save.click();
    assert.equal(await save.getAttribute("data-active"), null);
    await page.setViewportSize({ width: 1280, height: 720 });
    await checkButtons(".detail .actions");
    await page.click(".detail .back-button");
    await page.click('.poster-grid [data-value="Movie:101"]');
    await page.waitForSelector(".detail .artwork");
    await page.waitForSelector("#resume-movie .live-progress");
    await page.mouse.move(0, 0);
    for (const width of [1280, 1100, 800, 700]) {
      await page.setViewportSize({ width, height: Math.round(width * 9 / 16) });
      await page.locator(".detail [data-cmd=kids-allow]").focus();
      const last = (await actionStates()).find(button => button.visible);
      assert.ok(last?.fits && /kinderen/.test(last.label), "fit the caption next to the poster at " + width);
      assert.ok(await page.evaluate(() => {
        const bar = document.querySelector("#resume-movie .live-progress").getBoundingClientRect();
        const icons = document.querySelector(".title-tools").getBoundingClientRect();
        return bar.right <= icons.left || bar.bottom < icons.top;
      }), "keep the progress bar clear of the icon row");
    }
    await page.setViewportSize({ width: 1280, height: 720 });
    await page.click(".detail .back-button");
    await page.click("#navigation [data-value=series]");
    await page.click('.poster-grid [data-value="Series:200"]');
    await page.waitForSelector(".episode");
    assert.equal(await page.locator(".season-bar button").count(), 0, "no picker for one season");
    assert.match(await page.locator(".season-bar").innerText(), /Seizoen 1/);
    const episodeSize = await page.evaluate(() => getComputedStyle(document.querySelector(".episode-code")).fontSize);
    assert.ok(parseFloat(episodeSize) >= 18, "episode code size was " + episodeSize);
    await checkButtons(".detail .actions");
    await screenshot(page, "title-series");
    assert.deepEqual(errors, []);
  } finally { await page.close(); }
}

async function seriesActionRows(browser) {
  const episodes = Array.from({ length: 4 }, (_, i) => ({
    id: String(301 + i),
    episode_num: i + 1,
    title: "Chapter " + (i + 1),
  }));
  const { page, errors } = await setup(browser, {
    feeds: {
      ...feeds,
      get_series: Array.from({ length: 6 }, (_, i) => ({
        ...shows[0], series_id: 200 + i, name: "Daybreak " + i, cover: origin + "/brand-mark.png",
      })),
      get_series_info: { episodes: { 1: episodes } },
    },
  });
  try {
    await page.click("#navigation [data-value=series]");
    await page.click('.poster-grid [data-value="Series:200"]');
    await page.waitForSelector("#related-series button:nth-child(2)");
    await page.waitForSelector(".detail .artwork");
    for (const width of [1920, 1280]) {
      await page.setViewportSize({ width, height: width * 9 / 16 });
      for (const cmd of ["save-title", "kids-allow", "series-start"]) {
        await page.focus(".detail [data-cmd=" + cmd + "]");
        await page.keyboard.press("ArrowDown");
        const selected = () => page.evaluate(() => document.activeElement.dataset.cmd);
        assert.equal(await selected(), "episode", "Down from " + cmd + " should reach the first episode row");
        await page.keyboard.press("ArrowDown");
        assert.equal(await selected(), "episode", "visit the partial row before related titles");
        await page.keyboard.press("ArrowDown");
        assert.equal(await selected(), "discover-series");
        await page.keyboard.press("ArrowUp");
        assert.equal(await selected(), "episode");
      }
    }
    assert.deepEqual(errors, []);
  } finally { await page.close(); }
}

async function resumeNavigation(browser) {
  const filmKey = "f39a210b5d1ac46b:Movie:100";
  const seriesKey = "f39a210b5d1ac46b:Series:200";
  const series = { kind: "series", title: "Daybreak", id: "200" };
  const episodes = Array.from({ length: 27 }, (_, i) => ({
    id: String(301 + i),
    episode_num: i + 1,
    title: "Chapter " + (i + 1),
    container_extension: "mp4",
  }));
  const { page, errors } = await setup(browser, {
    feeds: { ...feeds, get_vod_streams: [{ ...movies[0], name: "Garden Lights and the Last House on the Far Side of the Lake" }, ...movies.slice(1)], get_series_info: { episodes: { 1: [{ id: "2001", episode_num: 1 }], 2: episodes } } },
    library: {
      positions: { [filmKey]: 90, "f39a210b5d1ac46b:Episode:326": 113 },
      recent: { [filmKey]: { kind: "movie", id: "100", title: titles[0] } },
      series: { [seriesKey]: { series, episode_id: "326", season: 2, episode: 26, finished: false } },
    },
  });
  const selected = () => page.evaluate(() => document.activeElement.dataset.value);
  const key = (k) => page.keyboard.press(k);
  await page.click("#navigation [data-value=movies]");
  const resume = page.locator("#continue-watching [data-cmd=continue-item]").first();
  await resume.focus();
  assert.equal(await resume.locator(".card-pill--accent").count(), 0);
  assert.match(await resume.innerText(), /1:30/);
  assert.equal(await resume.locator(".resume-play svg").count(), 1);
  await screenshot(page, "continue-rail");
  await key("Enter");
  await page.waitForSelector("#player-play:focus");
  await page.evaluate(() => document.querySelector("video").dispatchEvent(new Event("loadedmetadata")));
  await page.waitForFunction(() => document.querySelector("video").currentTime === 90);
  await page.click("#player-back");
  await page.click('.poster-grid [data-value="Movie:100"]');
  await page.waitForSelector(".detail #resume-movie:focus");
  assert.equal(await page.locator(".detail [data-cmd=watch]").count(), 1, "offer a single play or resume action");
  await page.waitForSelector(".detail [data-cmd=watch-subtitles]:enabled");
  const action = page.locator(".detail #resume-movie");
  await action.waitFor();
  assert.match(await action.innerText(), /Verder kijken/);
  assert.equal(await action.locator(".resume-clock").textContent(), "1:30");
  const geometry = () => page.evaluate(() => {
    const title = document.querySelector(".detail");
    const box = selector => {
      const { x, y, width, height } = title.querySelector(selector).getBoundingClientRect();
      return { x, y, width, height };
    };
    return {
      size: box("#resume-movie"),
      titleBox: box(".resume-name"),
      decoration: getComputedStyle(title.querySelector("#resume-movie")).textDecorationLine
    };
  });
  const { size, titleBox, decoration } = await geometry();
  assert.ok(size.height >= 52 && size.width < 600);
  assert.ok(size.y >= titleBox.y + titleBox.height + 8, "keep the resume action below the title");
  assert.ok(Math.abs(size.x - titleBox.x) < 1);
  assert.equal(decoration, "none");
  await screenshot(page, "resume-title");
  await key("ArrowRight");
  await page.waitForSelector(".detail [data-cmd=watch-subtitles]:focus");
  await key("ArrowLeft");
  await page.waitForSelector(".detail #resume-movie:focus");
  await key("ArrowDown");
  assert.equal(await page.locator(".detail .actions button:focus").count(), 1);
  assert.equal(await page.locator(".detail [data-cmd=watch-subtitles]:focus").count(), 1);
  assert.deepEqual((await geometry()).size, size);
  await key("ArrowUp");
  await page.waitForSelector(".detail #resume-movie:focus");
  await page.click(".detail .resume-name");
  await page.waitForSelector("#player-play:focus");
  await page.evaluate(() => document.querySelector("video").dispatchEvent(new Event("loadedmetadata")));
  await page.waitForFunction(() => document.querySelector("video").currentTime === 90);
  await page.click("#player-back");
  await page.waitForSelector(".detail #resume-movie:focus");
  await key("Escape");
  await page.click("#navigation [data-value=series]");
  await page.route("**/player_api.php?*action=get_series_info*", (route) =>
    new URL(route.request().url()).searchParams.get("series_id") === "201"
      ? route.fulfill({ json: { episodes: { 1: [{ id: "501", episode_num: 1 }] } } })
      : route.fallback(),
  );
  await page.click('.poster-grid [data-value="Series:201"]');
  await page.waitForSelector('.episode[data-value="501"]');
  const related = page.locator('#related-series [data-value="Series:200"]');
  await related.focus();
  await key("Enter");
  await page.waitForSelector(".episode[data-resume]:focus");
  assert.equal(await selected(), "326");
  await key("Escape");
  assert.equal(await page.locator(".episode").count(), 1, "Back restores the previous show's page");
  assert.ok(await related.evaluate((el) => el === document.activeElement));
  await key("Escape");
  await page.click('.poster-grid [data-value="Series:200"]');
  await page.waitForSelector(".episode[data-resume]:focus");
  assert.equal(await selected(), "326");
  assert.equal(await page.locator(".episode").count(), 3);
  assert.equal(await page.locator(".pagination button,[data-cmd=series-resume]").count(), 0);
  const badgeFill = await page.evaluate(() => {
    const badge = document.querySelector(".episode[data-resume] .episode-badge--resume");
    return getComputedStyle(badge).backgroundImage;
  });
  assert.match(badgeFill, /gradient/);
  await screenshot(page, "resume-season");
  await key("ArrowUp");
  assert.equal(await selected(), "323");
  await key("ArrowDown");
  assert.equal(await selected(), "326");
  await key("ArrowLeft");
  await key("ArrowLeft");
  assert.equal(await selected(), "324");
  assert.equal(await page.locator(".episode").count(), 24);
  await key("ArrowRight");
  await key("ArrowRight");
  assert.equal(await selected(), "326");
  await key("Enter");
  await page.waitForSelector("#player-play:focus");
  await page.evaluate(() => document.querySelector("video").dispatchEvent(new Event("loadedmetadata")));
  await page.waitForFunction(() => document.querySelector("video").currentTime === 113);
  assert.match(await page.textContent("#player-title"), /Chapter 26/);
  await page.evaluate(() => {
    const video = document.querySelector("video");
    video.currentTime = video.duration - 300;
    video.dispatchEvent(new Event("timeupdate"));
  });
  await page.click("#player-subs");
  await key("ArrowDown");
  assert.match(await page.textContent("#player-title"), /Chapter 26/);
  await key("Escape");
  await page.click("#player-back");
  await page.waitForSelector(".episode[data-resume]:focus");
  assert.equal(await selected(), "326");
  await key("Enter");
  await page.waitForSelector("#player-play:focus");
  await page.evaluate(() => document.querySelector("video").dispatchEvent(new Event("loadedmetadata")));
  await page.waitForFunction(() => {
    const video = document.querySelector("video");
    return video.currentTime === video.duration - 300;
  });
  await page.evaluate(() => {
    const video = document.querySelector("video");
    video.currentTime = video.duration;
    video.dispatchEvent(new Event("ended"));
  });
  await page.click("#player-play");
  assert.match(await page.textContent("#player-title"), /Chapter 27/);
  assert.deepEqual(errors, []);
  await page.close();
}

async function episodeSubtitleLookup(browser) {
  await checkEpisodeLanguages({ browser, languages: ["en", "nl"] });
  await checkEpisodeLanguages({ browser, languages: ["nl"] });
}

async function checkEpisodeLanguages({ browser, languages }) {
  const { page, errors } = await setup(browser, {
    settings: { subdl: "fixture" },
    feeds: {
      ...feeds,
      get_series: [{ ...shows[0], name: "EN - Coast (2020) (US)", year: 2020, imdb_id: "tt0000042" }],
      get_series_info: {
        info: {},
        episodes: { 6: [{ id: 301, episode_num: 1, title: "Chapter 1", container_extension: "mp4" }] },
      },
    },
  });
  const headers = { "Access-Control-Allow-Origin": "*" };
  const searches = [];
  const downloads = [];
  await page.route("**/api/v1/subtitles?*", (route) => {
    const params = new URL(route.request().url()).searchParams;
    searches.push(["imdb_id", "film_name", "season_number", "episode_number"].map(key => params.get(key)));
    if (params.get("film_name") !== "Coast") {
      return route.fulfill({ headers, json: { status: false, error: "can't find movie or tv" } });
    }
    const files = [];
    for (const language of languages) {
      for (const title of ["1080p.Other", "Other", "Coast.2011", "Coast"]) {
        files.push({
          name: title + ".S06E01." + language, format: "srt", language, hi: language === "en",
          season: 6, episode: 1, url: "/subtitle/" + title + "." + language,
        });
      }
    }
    return route.fulfill({ headers, json: { status: true, subtitles: [{ unpack_files: files }] } });
  });
  await page.route("**/subtitle/*", route => {
    downloads.push(new URL(route.request().url()).pathname);
    return route.fulfill({
      headers, contentType: "text/plain", body: "1\n00:01:00,000 --> 00:01:20,000\nLine 1\n",
    });
  });
  const showing = language => page.waitForFunction(lang =>
    Array.from(document.querySelector("#video").textTracks).some(track =>
      track.mode === "showing" && track.language === lang && track.cues?.length), language);
  try {
    await page.click("#navigation [data-value=series]");
    await page.click('.poster-grid [data-value="Series:200"]');
    await page.click("[data-cmd=series-start]");
    await page.waitForFunction(() => document.querySelector("track[data-online]")?.track.cues?.length);
    const expected = [
      ["tt0000042", null, "6", "1"],
      [null, "Coast", "6", "1"],
    ];
    if (languages.includes("en")) {
      assert.deepEqual(searches, expected);
      await showing("en");
      await page.click("#player-subs");
      await page.click("[data-cmd=subs-dutch]");
    } else {
      assert.deepEqual(searches, [...expected, ...expected]);
    }
    await showing("nl");
    assert.deepEqual(downloads, languages.map(language => "/subtitle/Coast." + language));
    assert.deepEqual(errors, []);
  } finally {
    await page.close();
  }
}

async function subtitleLookup(browser) {
  const { page, errors } = await setup(browser, {
    settings: { subdl: "fixture" },
    feeds: {
      ...feeds,
      get_vod_streams: [{ ...movies[0], name: "Garden Lights 2: Night Falls 4K (2025) STAGE NAME" }],
    },
  });
  const headers = { "Access-Control-Allow-Origin": "*" };
  const searches = [];
  await page.route("**/api/v1/subtitles?*", async (route) => {
    const params = new URL(route.request().url()).searchParams;
    searches.push([params.get("film_name"), params.get("year")]);
    if (params.get("film_name") !== "Garden Lights: Night Falls") {
      return route.fulfill({ headers, json: { status: false, error: "can't find movie or tv" } });
    }
    const files = ["en", "nl"].map((language) => ({
      name: "Garden.Lights.Night.Falls.2025.2160p." + language,
      format: "srt", language, hi: language === "en", url: "/subtitle/" + language,
    }));
    return route.fulfill({ headers, json: { status: true, subtitles: [{ unpack_files: files }] } });
  });
  await page.route("**/subtitle/*", (route) => route.fulfill({
    headers, contentType: "text/plain", body: "1\n00:40:00,000 --> 00:40:20,000\nLine 1\n",
  }));
  try {
    await page.click("#navigation [data-value=movies]");
    await page.click('.poster-grid [data-value="Movie:100"]');
    await page.waitForSelector(".detail .plot");
    await page.click("[data-cmd=watch]");
    await page.waitForFunction(() => document.querySelector("track[data-online]")?.track.cues?.length);
    assert.deepEqual(searches, [
      ["Garden Lights 2: Night Falls", "2025"],
      ["Garden Lights: Night Falls", "2025"],
    ]);
    await page.click("#player-subs");
    await page.click("#subtitle-search-button");
    await page.waitForFunction(() => document.querySelector("#subtitle-languages").textContent.includes("Nederlands"));
    assert.deepEqual(searches.slice(2), [["Garden Lights: Night Falls", "2025"]]);
    assert.deepEqual(errors, []);
  } finally {
    await page.close();
  }
}

async function captions(browser) {
  const { page, errors } = await setup(browser, {
    settings: { subdl: "fixture", opensubtitles: "fixture" },
    feeds: {
      ...feeds,
      get_vod_streams: [{ ...movies[0], name: "Garden Lights (2025) (MULTI SUB) STAGE NAME" }],
    },
  });
  const requestedTitles = [];
  const key = (k) => page.keyboard.press(k);
  const headers = { "Access-Control-Allow-Origin": "*" };
  const file = (id, name, language = "en", hi = true) => ({
    format: "srt",
    language,
    hi,
    url: "/subtitle/" + id,
    name,
  });
  const downloads = [];
  let queries = 0;
  let restoreFailure = false;
  let resolveSearch;
  const waiting = new Promise((resolve) => {
    resolveSearch = resolve;
  });
  await page.route("**/api/v1/subtitles?*", async (route) => {
    const params = new URL(route.request().url()).searchParams;
    queries++;
    requestedTitles.push(params.get("film_name") || params.get("query"));
    if (!params.has("api_key")) {
      await waiting;
      return route.fulfill({
        headers,
        json: {
          data: [
            {
              attributes: {
                language: "en",
                hearing_impaired: true,
                feature_details: { title: "Bright Garden", year: 2025, feature_type: "Movie" },
                release: "Bright.Garden.2025",
                download_count: 6000,
                files: [{ file_id: 14 }],
              },
            },
            {
              attributes: {
                language: "en",
                hearing_impaired: true,
                feature_details: { title: "Garden Lights", year: 2025, feature_type: "Movie" },
                release: "Garden Lights · Edition D",
                download_count: 80,
                files: [{ file_id: 11 }],
              },
            },
          ],
        },
      });
    }
    await route.fulfill({
      headers,
      json: {
        status: true,
        subtitles: [
          {
            unpack_files: [
              file(9, "Bright.Garden.2025.WEB-DL"),
              file(1, "Garden Lights · Edition A"),
              file(2, "Garden Lights · Edition B"),
              file(2, "Same file"),
              file(3, "Garden Lights · Edition C"),
              file(4, "Wrong", "en", false),
              file(5, "Andere uitgave", "nl", false),
              file(6, "Wrong", "de"),
              file(7, "Garden Lights · Studio Cut"),
            ],
          },
        ],
      },
    });
  });
  await page.route("**/subtitle/*", async (route) => {
    const id = Number(new URL(route.request().url()).pathname.split("/").pop());
    downloads.push(id);
    return route.fulfill({
      headers,
      contentType: "text/plain",
      status: id === 3 || restoreFailure ? 503 : 200,
      body: "1\n00:40:00,000 --> 00:40:20,000\nLine " + id + "\n",
    });
  });
  await page.addStyleTag({
    content: "#video{background:#386285 url('viewers.svg') 20% 44% / 600% auto no-repeat}",
  });
  const play = async () => {
    await page.click('.poster-grid [data-value="Movie:100"]');
    await page.waitForSelector(".detail .plot");
    await page.click("[data-cmd=watch]");
    await page.waitForSelector("#player-play:focus");
  };
  const cue = (id) =>
    page.waitForFunction(
      (id) => document.querySelector("track[data-online]")?.track.cues?.[0]?.text === "Line " + id,
      id,
    );
  const open = async () => {
    await page.click("#player-subs");
    await page.mouse.move(10, 10);
    await page.waitForSelector("#subtitle-panel:not([hidden])");
    await page.waitForTimeout(300);
  };
  await page.click("#navigation [data-value=movies]");
  await play();
  await cue(1);
  await page.waitForSelector("#vod-loading", {state:"hidden"});
  assert.deepEqual(downloads, [1]);
  assert.equal(queries, 1, "standard playback only checks the preferred provider");
  await open();
  await screenshot(page, "subtitle-main");
  assert.equal(
    await page.locator("#subtitle-panel").evaluate((el) => getComputedStyle(el).animationName),
    "subtitle-in",
  );
  await checkOverlay(page, ["#subtitle-heading", "#subtitle-title", "#subtitle-search-button"]);
  assert.match(
    await page.textContent("#subtitle-results :focus"),
    /Edition A/,
    "identify the current release on the TV",
  );
  assert.equal(await page.locator("#subtitle-results button").count(), 2);
  assert.equal(await page.isVisible("#subtitle-search-button"), true);
  const original = await page.locator("#video").evaluate((v) => [v.src, v.currentTime, v.paused]);
  await key("Enter");
  await page.waitForSelector("#subtitle-versions button[aria-pressed=true]:focus");
  await key("ArrowDown");
  assert.match(await page.textContent("#subtitle-versions :focus"), /Edition B/);
  resolveSearch();
  await page.waitForFunction(() =>
    document.querySelector("#subtitle-versions").textContent.includes("Edition D"),
  );
  assert.match(
    await page.textContent("#subtitle-versions :focus"),
    /Edition B/,
    "late results preserve the focused file",
  );
  assert.equal(await page.locator("#subtitle-versions button").count(), 5);
  assert.equal(await page.locator("#subtitle-versions img").count(), 0);
  assert.doesNotMatch(await page.innerText("#subtitle-versions"), /Wrong|Andere uitgave/);
  await screenshot(page, "subtitle-options");
  await checkOverlay(page, [
    "#subtitle-languages button[aria-pressed=false]",
    ".subtitle-hints > span > span",
  ]);
  assert.equal(await page.locator("#subtitle-panel input").count(), 0);
  await key("ArrowRight");
  assert.match(await page.textContent("#subtitle-versions :focus"), /Andere uitgave/);
  await key("ArrowLeft");
  await page.waitForSelector("#subtitle-versions [aria-pressed=true]:focus");
  assert.deepEqual(downloads, [1], "navigation never downloads files");
  await key("ArrowDown");
  await key("ArrowDown");
  assert.match(await page.textContent("#subtitle-versions :focus"), /Edition B/);
  await key("ArrowDown");
  assert.match(await page.textContent("#subtitle-versions :focus"), /Edition C/);
  await key("Enter");
  await page.waitForFunction(() => document.querySelector("#subtitle-notice").textContent.includes("503"));
  await cue(1);
  assert.deepEqual(downloads, [1, 3], "a failed explicit choice never substitutes a different file");
  await key("ArrowUp");
  await key("Enter");
  await cue(2);
  await page.waitForSelector("#player-subs:focus");
  assert.deepEqual(await page.locator("#video").evaluate((v) => [v.src, v.currentTime, v.paused]), original);
  assert.deepEqual(downloads, [1, 3, 2]);
  assert.equal(await page.locator("video track[data-online]").count(), 1);
  await page.setViewportSize({ width: 1280, height: 720 });
  await page.emulateMedia({ reducedMotion: "reduce" });
  await open();
  assert.equal(
    await page.locator("#subtitle-panel").evaluate((el) => getComputedStyle(el).animationName),
    "none",
  );
  assert.match(await page.textContent("#subtitle-results :focus"), /Edition B/);
  await screenshot(page, "subtitle-main-small");
  await page.click("#subtitle-search-button");
  await page.waitForSelector("#subtitle-versions [aria-pressed=true]:focus");
  assert.match(await page.textContent("#subtitle-versions :focus"), /Edition B/);
  await screenshot(page, "subtitle-options-small");
  for (let i = 0; i < 4; i++) await key("ArrowDown");
  assert.equal(
    await page.locator("#subtitle-versions button:focus").evaluate((el) => {
      const row = el.getBoundingClientRect();
      const body = document.querySelector("#subtitle-body").getBoundingClientRect();
      return row.top >= body.top - 1 && row.bottom <= body.bottom + 1;
    }),
    true,
    "the entire highlighted file remains visible on a small screen",
  );
  assert.equal(await page.locator("#subtitle-body").evaluate((b) => b.scrollWidth - b.clientWidth), 0);
  await key("Escape");
  assert.equal(await page.isVisible("#subtitle-versions"), false);
  assert.equal(await page.isVisible("#subtitle-panel"), true);
  assert.equal(
    await page.locator("#subtitle-search-button:focus").count(),
    1,
    "Back restores the versions shortcut",
  );
  await key("ArrowRight");
  assert.match(await page.textContent("#subtitle-versions :focus"), /Edition B/);
  await key("Escape");
  await key("ArrowUp");
  assert.equal(await page.locator('#subtitle-results [data-lang="1"]:focus').count(), 1);
  await key("ArrowRight");
  assert.equal(await page.locator('#subtitle-languages [data-value="1"][aria-pressed=true]').count(), 1);
  assert.match(await page.textContent("#subtitle-versions :focus"), /Andere uitgave/);
  await key("ArrowUp");
  assert.equal(
    await page.locator('#subtitle-languages [data-value="1"]:focus').count(),
    1,
    "Up returns to the current language tab",
  );
  await key("ArrowDown");
  await key("ArrowLeft");
  assert.match(await page.textContent("#subtitle-versions :focus"), /Edition B/);
  await key("Escape");
  assert.equal(
    await page.locator('#subtitle-results [data-lang="1"]:focus').count(),
    1,
    "Back restores the original language after switching tabs",
  );
  assert.match(await page.textContent("#subtitle-results [aria-pressed=true]"), /Edition B/);
  await key("ArrowUp");
  await key("ArrowRight");
  assert.match(await page.textContent("#subtitle-versions :focus"), /Edition B/);
  await key("Escape");
  assert.deepEqual(downloads, [1, 3, 2], "exploring languages does not fetch another file");
  for (const selector of [
    '#subtitle-results [data-lang="1"]',
    "#subtitle-search-button",
    ".subtitle-modes button",
    "[data-cmd=sync-toggle]",
    ".subtitle-shift button",
    '#subtitle-size [data-value="120"]',
  ]) {
    await key("ArrowDown");
    assert.equal(await page.locator(selector + ":focus").count(), 1, "Down reaches " + selector);
  }
  await key("ArrowRight");
  assert.equal(await page.getAttribute("#video", "data-subtitle-size"), "120");
  await key("Enter");
  assert.equal(await page.getAttribute("#video", "data-subtitle-size"), "150");
  await key("ArrowUp");
  await key("ArrowDown");
  assert.equal(await page.locator('#subtitle-size [data-value="150"]:focus').count(), 1);
  assert.equal(
    await page.locator("#subtitle-body").evaluate((body) => body.scrollHeight - body.clientHeight),
    0,
    "the standard controls fit at 720p",
  );
  assert.deepEqual(await page.locator("#video").evaluate((v) => [v.src, v.currentTime, v.paused]), original);
  await key("Escape");
  assert.equal(await page.isVisible("#subtitle-panel"), false);
  assert.equal(queries, 3, "reopening reuses the release list");
  assert.deepEqual(requestedTitles, ["Garden Lights", "Garden Lights", "Garden Lights"]);
  await page.click("#player-back");
  await page.reload();
  await chooseViewer(page);
  await page.click("#navigation [data-value=movies]");
  await play();
  await cue(2);
  assert.equal(queries, 3, "resume restores this specific subtitle");
  assert.deepEqual(downloads, [1, 3, 2]);
  await page.click("#player-back");
  restoreFailure = true;
  await page.addInitScript(() => {
    const get = IDBObjectStore.prototype.get;
    IDBObjectStore.prototype.get = function (key) {
      return get.call(this, typeof key === "string" && key.startsWith("subtitle:") ? "no-cache" : key);
    };
  });
  await page.reload();
  await chooseViewer(page);
  await page.click("#navigation [data-value=movies]");
  await play();
  assert.deepEqual(downloads, [1, 3, 2, 2]);
  assert.equal(queries, 3, "a failed manual restore must not replace the saved file via the other source");
  assert.deepEqual(errors, []);
  await page.close();
}

function indexedMovie(starts, cut, { complementary = false } = {}) {
  const number = (value) => {
    const bytes = Buffer.alloc(4);
    bytes.writeUInt32BE(value);
    return bytes;
  };
  const element = (id, ...children) => {
    const payload = Buffer.concat(children);
    return Buffer.concat([Buffer.from(id, "hex"), number(0x10000000 + payload.length), payload]);
  };
  const tracks = complementary ? [7, 8] : [7];
  const cues = element(
    "1c53bb6b",
    ...starts.map((ms, i) => {
      // Each track omits a separate stretch of dialogue.
      const present =
        complementary && i >= 120 && i < 127 ? [8] : complementary && i >= 390 && i < 397 ? [7] : tracks;
      return element(
        "bb",
        element("b3", number(ms)),
        ...present.map((id) => element("b7", element("f7", number(id)), element("f1", number(8000)))),
      );
    }),
  );
  const track = element(
    "1654ae6b",
    ...tracks.map((id) =>
      element(
        "ae",
        element("d7", number(id)),
        element("83", number(17)),
        element("22b59c", Buffer.from("eng")),
        element("86", Buffer.from("S_TEXT/UTF8")),
      ),
    ),
  );
  const indexAt = 200000;
  const seek = element(
    "114d9b74",
    element("4dbb", element("53ab", Buffer.from("1c53bb6b", "hex")), element("53ac", number(indexAt))),
  );
  const header = Buffer.concat([seek, element("1549a966", element("73a4", Buffer.alloc(16, cut))), track]);
  return Buffer.concat([
    element("1a45dfa3"),
    element("18538067", header, Buffer.alloc(indexAt - header.length), cues),
  ]);
}

async function subtitleEdits(browser) {
  await subtitleSpeed(browser, { edits: true });
}

async function subtitleIncomplete(browser) {
  await subtitleSpeed(browser, { edits: true, partial: true });
}

async function subtitleComplementary(browser) {
  await subtitleSpeed(browser, { complementary: true });
}

async function subtitleSpeed(browser, { edits = false, partial = false, complementary = false } = {}) {
  const { page, errors } = await setup(browser, {
    feeds: {
      ...feeds,
      get_vod_streams: [{ ...movies[0], container_extension: "mkv" }],
      get_vod_info: {
        info: {
          plot: "Test.",
          subtitles: [{ url: origin + "/subtitle/dutch", title: "Track A", language: "nl" }],
        },
      },
    },
  });
  const starts = Array.from(
    { length: 600 },
    (_, i) =>
      20000 +
      i * 10200 +
      ((i * 102031) % 6919) +
      (edits && i >= 202 ? 12000 : 0) +
      (edits && i >= 398 ? 12000 : 0),
  );
  if (partial) starts[203] = starts[202] + 5095;
  const index = partial ? starts.filter((_, i) => i % 8 !== 4) : starts;
  const edited = (ms, i) => Math.round(ms * 1.001) - 340 + (edits && i >= 202 && i < 398 ? 5100 : 0);
  const stamp = (ms) => new Date(ms).toISOString().slice(11, 23).replace(".", ",");
  const source = starts
    .map((ms, i) => {
      const from = edited(ms, i);
      return i + 1 + "\n" + stamp(from) + " --> " + stamp(from + 1300) + "\nLine " + i + "\n";
    })
    .join("\n");
  await page.addInitScript(() => {
    const put = IDBObjectStore.prototype.put;
    IDBObjectStore.prototype.put = function (value, key) {
      if (typeof key === "string" && key.startsWith("subtitle:"))
        sessionStorage.setItem("test-subtitle-key", key);
      return put.apply(this, arguments);
    };
  });
  await page.reload();
  await chooseViewer(page);
  let movie = indexedMovie(index, 1, { complementary });
  let downloads = 0;
  let unsupported = false;
  let indexMissing = false;
  const probes = [];
  await page.route("**/subtitle/dutch", (route) => {
    downloads++;
    return route.fulfill({ contentType: "text/plain", body: source });
  });
  await page.route("**/*.mkv", (route) => {
    const range = route.request().headers().range;
    probes.push(range);
    if (indexMissing && !range.startsWith("bytes=0-")) return route.fulfill({ status: 416 });
    if (unsupported) return route.fulfill({ status: 200, body: "no range support" });
    const [, from, to] = range.match(/^bytes=(\d+)-(\d+)$/).map(Number);
    return route.fulfill({
      status: 206,
      headers: { "Content-Range": "bytes " + from + "-" + to + "/" + movie.length },
      body: movie.subarray(from, to + 1),
    });
  });
  const check = async (correction, adjustment = 0) => {
    const values = await page.evaluate(() =>
      Array.from(document.querySelector("track[data-online]").track.cues, (cue) => cue.startTime),
    );
    assert.equal(values.length, starts.length);
    for (const [num, ms] of starts.entries()) {
      const expected = adjustment + (correction ? ms : edited(ms, num));
      assert.ok(
        Math.abs(values[num] * 1000 - expected) < 40,
        JSON.stringify({ num, expected, actual: values[num] }),
      );
    }
  };
  const play = async () => {
    await page.click("#navigation [data-value=movies]");
    await page.click('.poster-grid [data-value="Movie:100"]');
    await page.waitForSelector(".detail .plot");
    await page.click("[data-cmd=watch]");
    await page.waitForSelector("#player-play:focus");
    await page.waitForFunction(
      () => document.querySelector("track[data-online]")?.track.cues?.length === 600,
    );
  };
  const reopen = async () => {
    await page.click("#player-back");
    await page.reload();
    await chooseViewer(page);
    await play();
  };
  await page.evaluate(() => {
    const v = document.querySelector("video");
    Object.defineProperty(v, "duration", { configurable: true, get: () => NaN });
  });
  await play();
  await page.evaluate(() => {
    const v = document.querySelector("video");
    delete v.duration;
    v.dispatchEvent(new Event("durationchange"));
  });
  await page.waitForFunction(
    () => document.querySelector("track[data-online]")?.track.cues?.[0]?.startTime > 19.95,
  );
  await check(true);
  assert.equal(probes.length, 2);
  await page.keyboard.press("MediaPlayPause");
  await page.waitForFunction(() => document.querySelector("video").paused);
  await page.keyboard.press("MediaPlayPause");
  await page.waitForFunction(() => !document.querySelector("video").paused);
  await check(true);
  assert.equal(probes.length, 2);
  await reopen();
  await check(true);
  assert.equal(probes.length, 3, "the same file only needs its header checked");
  assert.equal(downloads, 1);
  await page.click("#player-subs");
  await page.click('[data-cmd=offset][data-value="0.5"]');
  await page.waitForFunction(
    () => document.querySelector("track[data-online]")?.track.cues?.[0]?.startTime > 20.45,
  );
  await page.keyboard.press("Escape");
  await reopen();
  await check(true, 500);
  movie = indexedMovie(starts.map(edited), 2);
  await reopen();
  await check(false);
  movie = indexedMovie(index, 1, { complementary });
  await reopen();
  await check(true, 500);
  unsupported = true;
  await reopen();
  await check(false);
  unsupported = false;
  await reopen();
  await check(true, 500);
  const initialProbes = probes.length;
  await page.click("#player-subs");
  await page.click("[data-cmd=sync-toggle]");
  await page.waitForFunction(
    () => document.querySelector("track[data-online]")?.track.cues?.[0]?.startTime < 20.05,
  );
  await page.keyboard.press("Escape");
  await check(true);
  await page.addInitScript(() => {
    const get = IDBObjectStore.prototype.get;
    IDBObjectStore.prototype.get = function (key) {
      return get.call(this, typeof key === "string" && key.startsWith("cue-index:") ? "empty" : key);
    };
  });
  indexMissing = true;
  await reopen();
  await check(true);
  assert.equal(
    probes.length,
    initialProbes + 2,
    "encrypted timing survives a missing index if the header still matches",
  );
  indexMissing = false;
  movie = indexedMovie(starts.map(edited), 2);
  await reopen();
  await check(false);
  assert.equal(probes.length, initialProbes + 4, "a replacement at the same URL needs a new check");
  unsupported = true;
  await reopen();
  await check(false);
  assert.equal(probes.length, initialProbes + 5);
  unsupported = false;
  movie = indexedMovie(index, 1, { complementary });
  const [key, stream] = await page.evaluate(() => [
    sessionStorage.getItem("test-subtitle-key"),
    document.querySelector("video").src,
  ]);
  assert.ok(key?.startsWith("subtitle:"));
  const fingerprint = (text) =>
    require("node:crypto").createHash("sha256").update(text).digest("base64").replace(/=+$/, "");
  const measured = {
    video: fingerprint(stream),
    subtitle: fingerprint(source),
    duration: 6540,
    sections: [
      { from: 0, until: 3000, clock: { offset: 1, rate: 1 } },
      { from: 3000, until: 6500, clock: { offset: 2, rate: 1 } },
    ],
  };
  await page.click("#player-back");
  await page.evaluate((library) => localStorage.setItem("iptv-rs.library", JSON.stringify(library)), {
    subtitle_profiles: { [key]: [measured] },
  });
  await page.reload();
  await chooseViewer(page);
  await play();
  await page.waitForFunction(
    () => document.querySelector("track[data-online]")?.track.cues?.[0]?.startTime === 20.68,
  );
  assert.deepEqual(errors, []);
  await page.close();
}

async function subtitleRecovery(browser) {
  const starts = Array.from({ length: 600 }, (_, i) => 20000 + i * 10200 + ((i * 102031) % 6919));
  let movie = indexedMovie(starts, 7);
  const stamp = (ms) => new Date(ms).toISOString().slice(11, 23).replace(".", ",");
  const file = (label, shift) =>
    starts
      .map((ms, i) => {
        const start = ms + shift(i);
        return [i + 1, stamp(start) + " --> " + stamp(start + 1200), label + " " + i + "\n"].join("\n");
      })
      .join("\n");
  for (const mode of [
    "outside",
    "late",
    "online",
    "repair",
    "fixed",
    "failed",
    "unverified",
    "identity",
    "timeout",
  ]) {
    const online = mode === "online";
    const { page, errors } = await setup(browser, {
      settings: online ? { subdl: "fixture" } : {},
      feeds: {
        ...feeds,
        get_vod_streams: [{ ...movies[0], container_extension: "mkv" }],
        get_vod_info: {
          info: {
            plot: "Test.",
            subtitles: online
              ? []
              : ["a", "b", "c"].map((id) => ({
                  url: origin + "/subtitle/" + id,
                  title: "Track " + id,
                  language: "nl",
                })),
          },
        },
      },
    });
    const downloads = [];
    let lookups = 0;
    let restored = false;
    const headers = { "Access-Control-Allow-Origin": "*" };
    if (online) {
      await page.route("**/api/v1/subtitles?*", (route) => {
        lookups++;
        return route.fulfill({
          headers,
          json: {
            status: true,
            subtitles: [
              {
                unpack_files: ["a", "b"].map((id) => ({
                  format: "srt",
                  language: "en",
                  hi: true,
                  url: "/subtitle/" + id,
                  name: "Garden Lights · Edition " + id,
                })),
              },
            ],
          },
        });
      });
    }
    if (mode === "late") {
      await page.evaluate(() =>
        Object.defineProperty(document.querySelector("video"), "duration", {
          configurable: true,
          get: () => NaN,
        }),
      );
    }
    let pending;
    await page.route("**/*.mkv", (route) => {
      const [, from, to] = route
        .request()
        .headers()
        .range.match(/^bytes=(\d+)-(\d+)$/)
        .map(Number);
      return route.fulfill({
        status: 206,
        headers: { "Content-Range": "bytes " + from + "-" + to + "/" + movie.length },
        body: movie.subarray(from, to + 1),
      });
    });
    await page.route("**/subtitle/*", (route) => {
      const id = route.request().url().split("/").pop();
      downloads.push(id);
      if (id === "b" && mode === "timeout") {
        pending = route;
        return;
      }
      if (id === "b" && mode === "failed") return route.fulfill({ status: 503 });
      if (mode === "outside" && id === "a")
        return route.fulfill({ contentType: "text/plain", body: file(id, () => 1200000) });
      if (online)
        return route.fulfill({
          headers,
          contentType: "text/plain",
          body: file(id, (i) => (id === "a" ? 0 : i % 2 ? 4600 : 2100)),
        });
      const body =
        id === "a" && mode === "fixed"
          ? file(id, () => 1500)
          : id === "a" && mode === "identity"
            ? file(id, () => 0)
            : id === "b" && ["repair", "late"].includes(mode)
              ? file(id, (i) => (i < 323 ? 0 : 7000))
              : file(id, (i) => (i % 2 ? 4600 : 2100));
      return route.fulfill({ contentType: "text/plain", body });
    });
    const play = async () => {
      await page.click("#navigation [data-value=movies]");
      await page.click('.poster-grid [data-value="Movie:100"]');
      await page.waitForSelector(".detail .plot");
      await page.click("[data-cmd=watch]");
      await page.waitForSelector("#player-play:focus");
      if (mode === "outside") {
        assert.deepEqual(
          downloads,
          ["a", "b"],
          "an unverified replacement cannot re-enter via duration fallback",
        );
        assert.equal(await page.locator("track[data-online]").count(), 0);
        return;
      }
      await page.waitForFunction(
        () => document.querySelector("track[data-online]")?.track.cues?.length === 600,
      );
      if (mode === "late") {
        await page.evaluate(() => {
          const v = document.querySelector("video");
          delete v.duration;
          v.dispatchEvent(new Event("durationchange"));
          v.dispatchEvent(new Event("durationchange"));
          setInterval(() => {
            v.currentTime += 0.25;
            v.dispatchEvent(new Event("timeupdate"));
          }, 200);
        });
        await page.waitForFunction(
          () => document.querySelector("track[data-online]")?.track.cues?.[0]?.text === "b 0",
        );
      }
      const points = await page.evaluate(() =>
        [0, 322, 323, 599].map((i) => {
          const cue = document.querySelector("track[data-online]").track.cues[i];
          return [cue.text, Math.round(cue.startTime * 1000)];
        }),
      );
      for (const [j, i] of [0, 322, 323, 599].entries()) {
        const delta =
          ["failed", "unverified", "timeout"].includes(mode) || restored ? (i % 2 ? 4600 : 2100) : 0;
        const expectedId = mode === "repair" || mode === "late" || restored ? "b" : "a";
        assert.deepEqual(points[j], [expectedId + " " + i, starts[i] + delta], mode);
      }
    };
    await play();
    if (online) {
      await page.click("#player-back");
      movie = indexedMovie(
        starts.map((t, i) => t + (i % 2 ? 4600 : 2100)),
        9,
      );
      restored = true;
      await page.reload();
      await chooseViewer(page);
      await play();
      assert.equal(lookups, 2, "restore can find another release from the same provider");
      movie = indexedMovie(starts, 7);
    }
    assert.deepEqual(downloads, mode === "fixed" || mode === "identity" ? ["a"] : ["a", "b"], mode);
    if (mode === "repair") {
      await page.click("#player-back");
      await page.reload();
      await chooseViewer(page);
      await play();
      assert.deepEqual(downloads, ["a", "b"], "restore only the verified replacement");
      await page.click("#player-subs");
      await page.waitForSelector("#subtitle-results [aria-pressed=true]:focus");
      await page.keyboard.press("Enter");
      await page.locator("#subtitle-versions").getByText("Track a", { exact: true }).click();
      await page.waitForFunction(
        () => document.querySelector("track[data-online]")?.track.cues?.[0]?.text === "a 0",
      );
      await page.waitForSelector("#player-subs:focus");
      assert.deepEqual(downloads, ["a", "b", "a"], "a manual file wins even with a verified alternative");
      await page.click("#player-back");
      await page.reload();
      await chooseViewer(page);
      await page.click("#navigation [data-value=movies]");
      await page.click('.poster-grid [data-value="Movie:100"]');
      await page.waitForSelector(".detail .plot");
      await page.click("[data-cmd=watch]");
      await page.waitForSelector("#player-play:focus");
      await page.waitForFunction(
        () => document.querySelector("track[data-online]")?.track.cues?.[0]?.text === "a 0",
      );
      assert.deepEqual(downloads, ["a", "b", "a"], "the manual choice stays pinned after restore");
    }
    if (pending) await pending.abort().catch(() => {});
    assert.deepEqual(errors, []);
    await page.close();
  }
}

async function subtitleProbe(browser) {
  const { page, errors } = await setup(browser, {
    feeds: {
      ...feeds,
      get_vod_streams: [{ ...movies[0], container_extension: "mkv" }],
      get_vod_info: {
        info: {
          plot: "Test.",
          subtitles: [{ url: origin + "/subtitle/dutch", title: "Track A", language: "nl" }],
        },
      },
    },
  });
  const blocked = [];
  await page.route("**/*.mkv", (route) => blocked.push(route));
  await page.route("**/subtitle/dutch", (route) =>
    route.fulfill({ contentType: "text/plain", body: "1\n00:00:21,000 --> 00:00:23,000\nLine\n" }),
  );
  for (const mode of ["skip", "cancel", "timeout", "manual"]) {
    if (mode !== "skip") {
      await page.reload();
      await chooseViewer(page);
    }
    await page.click("#navigation [data-value=movies]");
    await page.click('.poster-grid [data-value="Movie:100"]');
    await page.waitForSelector(".detail .plot");
    const request = page.waitForRequest("**/*.mkv");
    const aborted = page.waitForEvent("requestfailed", {
      predicate: (r) => r.url().endsWith(".mkv"),
      timeout: 3500,
    });
    await page.click(mode === "manual" ? "[data-cmd=watch-subtitles]" : "[data-cmd=watch]");
    await request;
    assert.equal(
      await page.evaluate(() => document.querySelector("video").src),
      "",
      "no second connection during inspection",
    );
    if (mode === "skip" || mode === "manual") await page.keyboard.press("Enter");
    if (mode === "cancel") await page.keyboard.press("Escape");
    if (mode === "cancel") {
      await page.waitForSelector("#player[hidden]", { state: "attached" });
    } else {
      await page.waitForSelector(mode === "manual" ? "#subtitle-panel:not([hidden])" : "#player-play:focus", {
        timeout: mode === "timeout" ? 2700 : 1000,
      });
      assert.match(await page.evaluate(() => document.querySelector("video").src), /\.mkv$/);
    }
    await aborted;
    await blocked
      .shift()
      .abort()
      .catch(() => {});
  }
  assert.equal(blocked.length, 0);
  assert.deepEqual(errors, []);
  await page.close();
}

async function localCaptions(browser) {
  const subtitles = ["Track A CC", "Track B CC", "Track C"].map((title, i) => ({
    url: origin + "/subtitle/" + i,
    title,
    language: "en",
  }));
  const { page, errors } = await setup(browser, {
    feeds: { ...feeds, get_vod_info: { info: { plot: "Test.", subtitles } } },
  });
  const downloads = [];
  await page.route("**/subtitle/*", (route) => {
    const id = route.request().url().split("/").pop();
    downloads.push(id);
    return route.fulfill({
      contentType: "text/plain",
      body: "1\n00:40:00,000 --> 00:40:20,000\nLine " + id + "\n",
    });
  });
  const key = (k) => page.keyboard.press(k);
  await page.click("#navigation [data-value=movies]");
  await page.click('.poster-grid [data-value="Movie:100"]');
  await page.waitForSelector(".detail .plot");
  await page.click("[data-cmd=watch]");
  await page.waitForSelector("#player-play:focus");
  await page.evaluate(() => {
    const video = document.querySelector("video");
    video.addTextTrack("captions", "Track D", "en");
    video.addTextTrack("captions", "Track E", "en");
    video.addTextTrack("subtitles", "Track F", "nl");
    video.addTextTrack("subtitles", "Track G", "en");
  });
  await page.click("#player-subs");
  await page.waitForSelector("#subtitle-results [aria-pressed=true]:focus");
  await key("Enter");
  await page.waitForSelector("#subtitle-versions [aria-pressed=true]:focus");
  const list = page.locator("#subtitle-versions");
  assert.equal(await list.locator("button").count(), 4);
  assert.doesNotMatch(await list.textContent(), /Track [CFG]/);
  await key("ArrowDown");
  await key("ArrowDown");
  assert.match(await page.textContent("#subtitle-versions :focus"), /Track E/);
  await key("Enter");
  await page.waitForSelector("#player-subs:focus");
  const visible = () =>
    page.evaluate(() =>
      Array.from(document.querySelector("video").textTracks)
        .filter((t) => t.mode === "showing")
        .map((t) => t.label),
    );
  assert.deepEqual(await visible(), ["Track E"]);
  await key("Enter");
  await key("Enter");
  await list.getByText("Track B CC", { exact: true }).click();
  await page.waitForSelector("#player-subs:focus");
  await page.waitForFunction(
    () => document.querySelector("track[data-online]")?.track.cues?.[0]?.text === "Line 1",
  );
  const active = await visible();
  assert.equal(active.length, 1, "only the new track is displayed: " + active.join(" | "));
  assert.deepEqual(downloads, ["0", "1"]);
  assert.deepEqual(errors, []);
  await page.close();
}

async function captionTabs(browser) {
  const { page, errors } = await setup(browser, { settings: { subdl: "fixture", opensubtitles: "fixture" } });
  const headers = { "Access-Control-Allow-Origin": "*" };
  const key = (k) => page.keyboard.press(k);
  let deliver;
  const waiting = new Promise((resolve) => {
    deliver = resolve;
  });
  await page.route("**/api/v1/subtitles?*", async (route) => {
    const params = new URL(route.request().url()).searchParams;
    if (!params.has("api_key")) {
      await waiting;
      return route.fulfill({
        headers,
        json: { data: [{ attributes: { language: "nl", release: "Version X", files: [{ file_id: 21 }] } }] },
      });
    }
    const unpack_files = [1, 2, 3].map((id) => ({
      format: "srt",
      language: "en",
      hi: true,
      url: "/subtitle/" + id,
      name: id === 3 ? "<img src=x> " + "Long.".repeat(60) : "Shared label",
    }));
    return route.fulfill({ headers, json: { status: true, subtitles: [{ unpack_files }] } });
  });
  await page.route("**/subtitle/*", (route) =>
    route.fulfill({ headers, contentType: "text/plain", body: "1\n00:40:00,000 --> 00:40:20,000\nTest\n" }),
  );
  await page.click("#navigation [data-value=movies]");
  await page.click('.poster-grid [data-value="Movie:100"]');
  await page.waitForSelector(".detail .plot");
  await page.click("[data-cmd=watch]");
  await page.waitForSelector("#player-play:focus");
  await page.click("#player-subs");
  await key("Enter");
  await page.waitForSelector("#subtitle-versions button:focus");
  const dutch = page.locator("#subtitle-languages [data-value='1']");
  await dutch.focus();
  deliver();
  await page.waitForFunction(() => document.querySelector("#subtitle-notice").textContent === "");
  assert.ok(
    await dutch.evaluate((el) => el === document.activeElement),
    "a late response must preserve the highlighted language tab",
  );
  await key("Enter");
  assert.match(await page.textContent("#subtitle-versions :focus"), /Version X/);
  await key("ArrowLeft");
  assert.equal(
    await page.locator("#subtitle-versions button").count(),
    3,
    "different files can have identical release names",
  );
  assert.equal(await page.locator("#subtitle-versions img").count(), 0);
  await key("ArrowDown");
  await key("ArrowLeft");
  assert.equal(
    await page.locator("#subtitle-versions button:nth-child(2):focus").count(),
    1,
    "a horizontal boundary preserves the file",
  );
  await key("ArrowDown");
  assert.equal(await page.locator("#subtitle-body").evaluate((b) => b.scrollWidth - b.clientWidth), 0);
  assert.deepEqual(errors, []);
  await page.close();
}

async function controls(browser) {
  // The missing-data contrast check needs a row without either guide source.
  const { page, errors } = await setup(browser, { missingScheduleIndex: 5 });
  const key = (k) => page.keyboard.press(k);
  const shot = async (label) => {
    await page.waitForTimeout(330);
    await screenshot(page, label);
    const clipped = await page.evaluate(() =>
      Array.from(document.querySelectorAll("#player-actions button, #live-guide-modal button"))
        .filter((b) => {
          const rect = b.getBoundingClientRect();
          return (
            rect.width &&
            getComputedStyle(b).visibility === "visible" &&
            (rect.left < 0 || rect.right > innerWidth + 1 || rect.bottom > innerHeight + 1 || rect.top < 0)
          );
        })
        .map((b) => b.dataset.cmd),
    );
    assert.deepEqual(clipped, []);
  };
  await page.addStyleTag({
    content: "#video{background:#386285 url('viewers.svg') 20% 44% / 600% auto no-repeat}",
  });
  await page.click(".result-row");
  await key("ArrowDown");
  await page.waitForSelector("#live-now .live-programmes");
  await shot("live");
  await checkOverlay(page, [
    ".live-indicator",
    ".live-current-channel strong",
    ".live-programme-card strong",
    ".live-programme-time",
  ]);
  await key("ArrowUp");
  await page.waitForSelector(".quick-channel");
  assert.equal(await page.locator(".quick-channel").count(), 8);
  assert.equal(await page.locator(".quick-channel[aria-current=true]").count(), 1);
  const channelNames = await page.locator(".quick-channel .guide-channel-heading").allTextContents();
  assert.ok(
    channelNames.every((name) => /^Channel \d+$/.test(name)),
    "Do not label channels with global positions when number keys follow the current group",
  );
  await page.waitForSelector(".quick-channel:nth-child(8) .quick-next");
  await shot("guide");
  await key("ArrowRight");
  await page.waitForSelector(".quick-channel:nth-child(2):focus");
  await shot("guide-focus");
  await checkOverlay(page, [
    "#live-guide-heading",
    ".quick-channel:focus .quick-programme-title",
    ".quick-channel[aria-current] .guide-channel-name",
    ".quick-channel:nth-child(3) .quick-next",
  ]);
  await page.setViewportSize({ width: 1280, height: 720 });
  await shot("guide-small");
  await page.setViewportSize({ width: 360, height: 800 });
  const quickOverflow = await page.locator(".quick-channel-grid").evaluate((el) => {
    const label = el.querySelector(".quick-channel:nth-child(2) .quick-next");
    label.classList.remove("quick-next");
    label.textContent = "MissingProgramInformation";
    return el.scrollWidth - el.clientWidth;
  });
  await page.setViewportSize({ width: 1920, height: 1080 });
  const selected = () => page.evaluate(() => document.activeElement.dataset.value);
  const channelTitle = await page.textContent("#player-title");
  await page.focus(".quick-channel:nth-child(4)");
  await key("ArrowRight");
  assert.equal(await selected(), "5", "cross rows in the quick guide");
  await key("ArrowDown");
  assert.equal(await selected(), "9");
  assert.equal(await page.locator(".quick-channel").count(), 2);
  await key("ArrowUp");
  assert.equal(await selected(), "5");
  await page.focus(".quick-channel:nth-child(8)");
  await key("ArrowRight");
  assert.equal(await selected(), "9");
  await key("ArrowRight");
  await key("ArrowRight");
  assert.equal(await selected(), "10");
  await key("ArrowLeft");
  await key("ArrowLeft");
  assert.equal(await selected(), "8");
  await swipe(page, page.locator(".quick-channel").first(), true);
  assert.equal(await selected(), "9");
  await swipe(page, page.locator(".quick-channel").first(), false);
  assert.equal(await selected(), "1");
  assert.equal(await page.textContent("#player-title"), channelTitle, "browsing never tunes a channel");
  assert.equal(await page.locator(".guide-pagination button").count(), 0);
  await key("PageDown");
  await page.waitForSelector(".quick-channel:focus");
  assert.equal(await page.locator(".quick-channel").count(), 2);
  await key("PageUp");
  assert.equal(await page.locator(".quick-channel").count(), 8);
  await page.route("**/xmltv.php?*", async (route) => {
    const start = Math.floor(Date.now() / 1800000) * 1800000;
    const time = (slot) =>
      new Date(start + slot * 1800000)
        .toISOString()
        .slice(0, 19)
        .replace(/[^0-9]/g, "") + " +0000";
    const schedule = Array.from({ length: 5 }, (_, channel) =>
      Array.from(
        { length: 5 },
        (_, i) =>
          '<programme channel="channel' +
          channel +
          '" start="' +
          time(i - 1) +
          '" stop="' +
          time(i) +
          '"><title>' +
          programmes[(channel + i) % programmes.length] +
          "</title></programme>",
      ).join(""),
    ).join("");
    await route.fulfill({ contentType: "application/xml", body: "<tv>" + schedule + "</tv>" });
  });
  await page.click("#live-guide-switch");
  await page.waitForSelector(".programme-timeline .guide-programme[aria-current=time]");
  assert.equal(await page.locator(".programme-timeline .guide-channel").count(), 6);
  await page.locator(".guide-channel").last().focus();
  await key("ArrowDown");
  assert.equal(await selected(), "7");
  await key("ArrowUp");
  assert.equal(await selected(), "6");
  assert.equal(await page.locator(".guide-pagination button").count(), 0);
  assert.equal(await page.locator(".guide-toolbar button[data-value*=day]").count(), 0);
  await key("ArrowLeft");
  const windowLabel = page.locator(".guide-window:focus");
  await windowLabel.waitFor();
  const original = await windowLabel.textContent();
  await key("ArrowRight");
  assert.notEqual(await windowLabel.textContent(), original);
  await key("ArrowLeft");
  assert.equal(await windowLabel.textContent(), original);
  await key("PageDown");
  assert.notEqual(await windowLabel.textContent(), original);
  await key("Enter");
  assert.equal(await windowLabel.textContent(), original);
  await key("ArrowDown");
  assert.equal(await selected(), "1");
  await shot("timeline");
  await checkOverlay(page, [
    ".guide-channel-name",
    ".guide-hours span",
    ".guide-toolbar .live-programme-time",
    ".guide-programme[aria-current=time] strong",
    ".guide-missing",
  ]);
  await page.setViewportSize({ width: 1280, height: 720 });
  await shot("timeline-small");
  await page.setViewportSize({ width: 360, height: 800 });
  const guideOverflow = () =>
    page.locator("#live-guide-content").evaluate((el) => el.scrollWidth - el.clientWidth);
  const timelineOverflow = await guideOverflow();
  await page.setViewportSize({ width: 1920, height: 1080 });
  await page.click("[data-cmd=live-guide-time][data-value=prev]");
  const replay = page.locator(".guide-programme[data-replay]").first();
  await replay.focus();
  const markerMatchesLabel = await replay
    .locator(".live-programme-time")
    .evaluate((el) => getComputedStyle(el, "::after").borderTopColor === getComputedStyle(el).color);
  await key("Escape");
  await page.evaluate(() => document.querySelector("#player-actions [data-cmd=stop]").click());
  await page.click("#navigation [data-value=movies]");
  await page.click('.poster-grid [data-value="Movie:100"]');
  await page.click("[data-cmd=watch]");
  await page.waitForSelector("#player-play:focus");
  await page.waitForSelector("#player-play svg:visible");
  await page.waitForSelector("#vod-loading", {state:"hidden"});
  await shot("movie");
  await checkOverlay(page, ["#player-context", "#player-title", "#player-elapsed"]);
  assert.equal(await page.locator("#player-context").textContent(), "Film · 2025");
  await page.hover("#player-subs");
  assert.notEqual(
    await page.locator("#player-subs").evaluate((el) => getComputedStyle(el).backgroundColor),
    await page.locator("#player-play:focus").evaluate((el) => getComputedStyle(el).backgroundColor),
  );
  await page.mouse.move(2, 2);
  await key("Enter");
  await shot("pause");
  await page.waitForSelector("#player-play[data-paused] .play-icon:visible");
  await key("Escape");
  await page.waitForSelector("#player[data-controls=false]");
  await key("Enter");
  await page.waitForSelector("#player-play:focus");
  await key("ArrowUp");
  assert.equal(await page.evaluate(() => document.activeElement.id), "player-seek");
  await key("ArrowDown");
  assert.equal(await page.evaluate(() => document.activeElement.id), "player-play");
  await key("ArrowRight");
  assert.equal(await page.evaluate(() => document.activeElement.id), "player-forward");
  await key("ArrowRight");
  assert.equal(await page.evaluate(() => document.activeElement.id), "player-subs");
  await key("ArrowUp");
  assert.equal(await page.evaluate(() => document.activeElement.id), "player-seek");
  await key("ArrowDown");
  assert.equal(await page.evaluate(() => document.activeElement.id), "player-subs");
  const picture = await page.locator("#video").boundingBox();
  await key("Enter");
  await page.waitForSelector("#subtitle-panel:not([hidden])");
  assert.deepEqual(
    await page.locator("#video").boundingBox(),
    picture,
    "the subtitle panel floats above the full video",
  );
  await shot("subtitles");
  await checkOverlay(page, [
    "#subtitle-heading",
    "#subtitle-size-heading",
    "#subtitle-size [aria-pressed=true]",
  ]);
  const hoveredStyle = async (pressed) => {
    const button = page.locator("#subtitle-size [aria-pressed=" + pressed + "]").first();
    await button.hover();
    return button.evaluate((el) => {
      const css = getComputedStyle(el);
      return [css.color, css.borderColor, css.boxShadow, css.background];
    });
  };
  const selectionVisible = (await hoveredStyle(true)).join() !== (await hoveredStyle(false)).join();
  assert.deepEqual(
    { quickOverflow, timelineOverflow, markerMatchesLabel, selectionVisible },
    { quickOverflow: 0, timelineOverflow: 0, markerMatchesLabel: true, selectionVisible: true },
  );
  await key("Escape");
  await page.click("#player-actions [data-cmd=stop]");
  await page.click("#navigation [data-value=series]");
  await page.click('.poster-grid [data-value="Series:200"]');
  await page.click("[data-cmd=series-start]");
  await page.waitForSelector("#player-next-episode:visible");
  assert.equal(await page.locator("button#player-next-episode,[data-cmd=next-episode]").count(), 0);
  await page.evaluate(() =>
    document.activeElement.dispatchEvent(
      new KeyboardEvent("keydown", {
        key: "ArrowDown",
        keyCode: 40,
        bubbles: true,
        repeat: true,
        cancelable: true,
      }),
    ),
  );
  assert.match(await page.textContent("#player-title"), /Chapter 1/);
  await shot("episode");
  await page.setViewportSize({ width: 1280, height: 720 });
  await shot("episode-small");
  await key("ArrowUp");
  await key("ArrowRight");
  assert.equal(await page.evaluate(() => document.activeElement.id), "player-seek");
  await page.focus("#player-play");
  await key("ArrowDown");
  await page.waitForSelector("#player-next-episode", { state: "hidden", timeout: 2500 });
  assert.match(await page.textContent("#player-title"), /Chapter 2|S01E02/);
  await page.click("[data-cmd=stop]");
  await page.waitForSelector(".episode[data-resume]:focus");
  assert.equal(await selected(), "302");
  assert.equal(await page.locator("[data-cmd=series-resume]").count(), 0);
  await key("ArrowLeft");
  assert.equal(await selected(), "301");
  await key("Enter");
  await page.waitForSelector("#player-next-episode:visible");
  await page.evaluate(() => {
    const video = document.querySelector("video");
    video.currentTime = video.duration;
    video.dispatchEvent(new Event("ended"));
  });
  await key("Enter");
  await page.waitForSelector("#player-next-episode", { state: "hidden", timeout: 2500 });
  assert.match(await page.textContent("#player-title"), /Chapter 2|S01E02/);
  assert.deepEqual(errors, []);
  await page.close();
}
module.exports = { setup, feeds };
if (require.main === module) (async () => {
  const browser = await chromium.launch({ channel: process.env.BROWSER_CHANNEL });
  try {
    for (const test of [
      liveAndSettings,
      settingsNavigation,
      filter,
      profileTile,
      profileLimit,
      lateCatalog,
      kids,
      parentalKeys,
      permissions,
      earlyTitle,
      episodeSubtitleLookup,
      subtitleLookup,
      captions,
      subtitleSpeed,
      subtitleEdits,
      subtitleIncomplete,
      subtitleComplementary,
      subtitleRecovery,
      subtitleProbe,
      localCaptions,
      captionTabs,
      controls,
      movieCredits,
      titleActions,
      seriesActionRows,
      resumeNavigation,
      listNavigation,
    ]) {
      if (!process.env.CASE || test.name === process.env.CASE) {
        await test(browser);
        console.log(test.name, "passed");
      }
    }
  } finally {
    await browser.close();
  }
})().catch((e) => {
  console.error(e);
  process.exitCode = 1;
});
