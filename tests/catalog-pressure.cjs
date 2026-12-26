// Run with the production bundle. Only synthetic catalog and artwork requests are served.
const { chromium } = require("playwright");
const assert = require("node:assert/strict");
const { fixture, chooseViewer, origin } = require("./search.cjs");

const { PNG } = require("pngjs");

// Throttling is a stress test. Only a physical TV can establish timings and system memory use.
const rate = Number(process.env.TV_CPU_SLOWDOWN || 1);

async function emulateTV(page) {
  if (rate > 1) {
    const client = await page.context().newCDPSession(page);
    await client.send("Emulation.setHardwareConcurrencyOverride", { hardwareConcurrency: 4 });
    await client.send("Emulation.setCPUThrottlingRate", { rate });
    page.setDefaultTimeout(45000);
  }
  await page.addInitScript(() => {
    window.webOSSystem = {};
  });
}

function poster(width, height) {
  const png = new PNG({ width, height });
  png.data.fill(168);
  return PNG.sync.write(png);
}

const small = poster(185, 280);
const artHeaders = { "access-control-allow-origin": "*" };

async function oversizedArtwork(browser) {
  const { page, errors } = await fixture(browser, {
    feeds: {
      get_vod_streams: Array.from({ length: 24 }, (_, i) => ({
        stream_id: 100 + i,
        name: "Orbit " + i,
        category_id: "1",
        stream_icon: origin + "/covers/" + i + ".png",
        container_extension: "mp4",
      })),
    },
  });
  const oversized = poster(1200, 1800);
  const decodes = [];
  await emulateTV(page);
  await page.route("**/covers/*", (route) => {
    const id = Number.parseInt(route.request().url().split("/").pop(), 10);
    if (route.request().resourceType() === "image") decodes.push(id);
    return route.fulfill({ contentType: "image/png", body: id === 12 ? oversized : small });
  });
  await page.goto(origin);
  await chooseViewer(page);
  await page.waitForSelector(".result-row");
  await page.click('#navigation [data-value="movies"]');
  await page.click("[data-cmd=catalog-section][data-value=all]");
  const grid = page.locator(".poster-grid > .tile");
  await grid.first().focus();
  await page.keyboard.press("PageDown");
  await grid.nth(1).locator("img[data-loaded]").waitFor();
  assert.ok(!decodes.includes(12), "never send an unchecked oversized image to the decoder");
  await grid.first().locator("img[hidden]").waitFor({ state: "attached" });
  assert.ok(await grid.first().locator(".poster-card-title").isVisible());
  assert.equal(await grid.first().locator("img[src]").count(), 0);
  const loaded = grid.nth(1).locator("img[data-loaded]");
  await loaded.scrollIntoViewIfNeeded();
  const box = await loaded.boundingBox();
  const middle = box.y + box.height / 2;
  await page.mouse.move(box.x + 10, middle);
  await page.mouse.down();
  await page.mouse.move(box.x + 90, middle, { steps: 6 });
  await page.mouse.up();
  assert.equal(
    await grid.first().getAttribute("data-value"),
    "Movie:100",
    "dragging the loaded poster turns a page",
  );
  assert.equal(await page.locator(".detail").count(), 0);
  assert.deepEqual(errors, []);
  await page.close();
}

async function exercise(browser, series) {
  const size = series ? Number(process.env.TV_SERIES || 5000) : Number(process.env.TV_MOVIES || 10000);
  const kind = series ? "Series" : "Movie";
  const view = series ? "series" : "movies";
  const action = series ? "get_series" : "get_vod_streams";
  const calls = [];
  const feed = Array.from({ length: size }, (_, i) => ({
    name: "Orbit " + i,
    [series ? "series_id" : "stream_id"]: 100 + i,
    category_id: "1",
    genre: "Drama",
    year: "2025",
    rating: "8",
    [series ? "cover" : "stream_icon"]: origin + "/art/" + i + ".jpg",
    backdrop_path: [origin + "/art/wide.jpg"],
    container_extension: "mp4",
  }));
  const { page, errors } = await fixture(browser, {
    feeds: { [action]: feed },
    beforeFeed: (name) => calls.push(name),
  });
  page.setDefaultTimeout(15000);
  await emulateTV(page);
  await page.setViewportSize({ width: 1920, height: 1080 });
  await page.addInitScript(() => {
    const fetch = window.fetch.bind(window);
    const active = new Set();
    window.artRequests = { peak: 0, canceled: 0 };
    window.fetch = (request, options) => {
      if (!(request instanceof Request) || !new URL(request.url).pathname.startsWith("/art/")) {
        return fetch(request, options);
      }
      active.add(request);
      window.artRequests.peak = Math.max(window.artRequests.peak, active.size);
      request.signal.addEventListener(
        "abort",
        () => {
          if (active.delete(request)) window.artRequests.canceled++;
        },
        { once: true },
      );
      return fetch(request, options).finally(() => active.delete(request));
    };
  });
  let pending = 0,
    peak = 0;
  let unblock,
    ready,
    hold = false;
  const blocked = new Promise((resolve) => {
    unblock = resolve;
  });
  const slowPair = new Promise((resolve) => {
    ready = resolve;
  });
  const waiting = new Set();
  await page.route("**/art/*", async (route) => {
    const url = new URL(route.request().url());
    const index = Number.parseInt(url.pathname.split("/").pop(), 10);
    if (hold && index >= 12 && index < 24) {
      waiting.add(index);
      if (waiting.size === 2) ready();
      await blocked;
    } else {
      peak = Math.max(peak, ++pending);
      await new Promise((resolve) => setTimeout(resolve, 30));
      pending--;
    }
    await route.fulfill({
      contentType: "image/png",
      body: small,
    });
  });
  await page.goto(origin);
  await chooseViewer(page);
  await page.waitForSelector(".result-row");
  await page.click('#navigation [data-value="' + view + '"]');
  const grid = page.locator(".poster-grid > .tile");
  const section = page.locator("[data-cmd=catalog-section][data-value=all]");
  const active = () => page.evaluate(() => document.activeElement.dataset.value);
  const press = (key) => page.keyboard.press(key);
  await grid.first().waitFor();
  await page.waitForSelector("#hero-spotlight img[data-loaded]");
  const loads = calls.filter((n) => n === action).length;
  const pageSize = await grid.count();
  const downToGrid = async () => {
    await page.locator("#hero-spotlight button").first().focus();
    for (let i = 0; i < 24; i++) {
      if (await page.locator(".poster-grid > .tile:focus").count()) return;
      await press("ArrowDown");
      await page.waitForTimeout(70);
    }
    throw Error("ArrowDown must reach the All titles grid");
  };
  await downToGrid();
  await grid.last().focus();
  await grid.last().locator("img[data-loaded]").waitFor();
  await page.waitForTimeout(400);
  const art = await page.evaluate(() => {
    const list = [...document.querySelectorAll("#search-results img[src]")];
    const offscreen = list.filter((img) => {
      const r = img.getBoundingClientRect();
      return r.bottom < -120 || r.top > innerHeight + 120;
    }).length;
    const pixels = list.reduce((sum, img) => sum + img.naturalWidth * img.naturalHeight, 0);
    return { resident: list.length, offscreen, pixels };
  });
  console.log(view, { size, pageSize, ...art, peak, rate });
  if (process.env.PREVIEW_DIR)
    await page.screenshot({ path: process.env.PREVIEW_DIR + "/" + view + "-grid.png" });
  assert.equal(art.offscreen, 0, "posters above All titles must release their sources");
  assert.ok(peak <= 2, "limit simultaneous image loads on webOS");
  assert.ok(art.resident <= 24 && art.pixels <= 24 * 400000, "bound decoded grid artwork");
  assert.equal(pageSize, 12, "bound each webOS catalog page");
  await press("ArrowDown");
  assert.equal(await active(), kind + ":115");
  await press("ArrowUp");
  assert.equal(await active(), kind + ":111");
  await press("ArrowRight");
  assert.equal(await active(), kind + ":112");
  await press("ArrowLeft");
  assert.equal(await active(), kind + ":111");
  await page.locator("#hero-spotlight button").first().focus();
  await page.waitForSelector("#hero-spotlight img[data-loaded]");
  for (const id of ["top-rated-titles", "category-rail-0"]) {
    const row = page.locator("#" + id + " .poster-rail");
    await row.locator("button").first().focus();
    await row.locator("button").last().locator("img[data-loaded]").waitFor();
    const result = await row.evaluate((rail) => {
      const current = () => document.activeElement;
      const seen = new Set([current().dataset.value]);
      const times = [];
      const outgoing = rail.firstElementChild;
      const retained = rail.lastElementChild;
      const step = () => {
        const start = performance.now();
        current().dispatchEvent(
          new KeyboardEvent("keydown", {
            key: "ArrowRight",
            keyCode: 39,
            bubbles: true,
            cancelable: true,
          }),
        );
        times.push(performance.now() - start);
        seen.add(current().dataset.value);
      };
      for (let i = 0; i < 4; i++) step();
      const reused = rail.contains(retained) && !outgoing.isConnected && !outgoing.querySelector("img[src]");
      for (let i = 4; i < 40; i++) step();
      return {
        reused,
        distinct: seen.size,
        children: rail.childElementCount,
        worstMs: Math.round(Math.max(...times)),
        medianMs: Math.round(times.sort((a, b) => a - b)[20]),
      };
    });
    console.log(view, id, result);
    assert.ok(result.reused, "retain the other cards and release the poster that leaves the row");
    assert.equal(result.children, 4);
    assert.equal(result.distinct, 41, "rapid key repeat crosses multiple shelf windows");
  }
  await section.click();
  await grid.first().locator("img[data-loaded]").waitFor();
  assert.equal(await grid.count(), 12);
  assert.match(await page.textContent(".catalog-total"), new RegExp(size));
  await grid.nth(1).focus();
  hold = true;
  await press("PageDown");
  assert.equal(await active(), kind + ":113");
  try {
    await Promise.race([slowPair, page.waitForTimeout(2000)]);
    assert.equal(waiting.size, 2, "both slots should be waiting for artwork");
    const previous = await page.locator(".poster-grid img[data-loading]").elementHandles();
    assert.equal(await page.locator(".poster-grid .artwork[data-loading]").count(), 2);
    if (process.env.PREVIEW_DIR)
      await page.screenshot({ path: process.env.PREVIEW_DIR + "/" + view + "-waiting.png" });
    assert.equal(previous.length, 2);
    await press("PageDown");
    await grid.first().locator("img[data-loaded]").waitFor({ timeout: 1800 });
    for (const img of previous) {
      assert.ok(await img.evaluate((el) => !el.isConnected && !el.hasAttribute("src")));
      await img.dispose();
    }
  } finally {
    unblock();
  }
  for (let turn = 3; turn <= 12; turn++) {
    await press("PageDown");
    assert.equal(await active(), kind + ":" + (101 + 12 * turn));
  }
  await press("PageUp");
  const visiblePoster = grid.nth(7).locator("img[data-loaded]");
  await visiblePoster.waitFor({ timeout: 3000 });
  await page.evaluate(() => {
    Object.defineProperty(document, "hidden", { value: true, configurable: true });
    document.dispatchEvent(new Event("visibilitychange"));
  });
  assert.equal(await page.locator(".poster-grid img[data-poster][src]").count(), 0);
  await page.evaluate(() => {
    delete document.hidden;
    document.dispatchEvent(new Event("visibilitychange"));
  });
  await visiblePoster.waitFor({ timeout: 3000 });
  assert.equal(await active(), kind + ":239");
  assert.equal(await grid.count(), 12);
  assert.match(await page.textContent(".pagination"), /133.*144/);
  // A canceled fetch releases its slot before the simulated server's delayed response finishes.
  const client = await page.evaluate(() => window.artRequests);
  console.log(view, "poster fetches", client);
  assert.equal(client.peak, 2, "webOS can use both poster slots without starting a third fetch");
  assert.ok(client.canceled >= 2, "both slow requests are aborted on navigation");
  assert.equal(calls.filter((n) => n === action).length, loads);
  assert.deepEqual(errors, []);
  await page.close();
}

async function checkPosterSizes(browser) {
  const sized = "https://image.tmdb.org/t/p/";
  const { page, errors } = await fixture(browser, {
    feeds: {
      get_vod_streams: ["one", "two"].map((id, i) => ({
        stream_id: 100 + i,
        name: "Orbit " + id,
        stream_icon: sized + "original/" + id + ".jpg",
        category_id: "1",
        container_extension: "mp4",
        backdrop_path: [origin + "/art/wide.jpg"],
      })),
    },
  });
  const paths = [];
  await emulateTV(page);
  await page.route(sized + "**", async (route) => {
    const path = route.request().url().slice(sized.length);
    paths.push(path);
    if (path.endsWith("two.jpg")) return route.abort();
    if (path.startsWith("w342/")) await new Promise((resolve) => setTimeout(resolve, 500));
    await route.fulfill({
      contentType: "image/png",
      headers: artHeaders,
      body: small,
    });
  });
  await page.goto(origin);
  await chooseViewer(page);
  await page.waitForSelector(".result-row");
  await page.click('#navigation [data-value="movies"]');
  await page.click("[data-cmd=catalog-section][data-value=all]");
  const first = page.locator(".poster-grid > .tile").first();
  await first.locator("img[data-loaded]").waitFor();
  await page.waitForSelector(".poster-grid img[hidden]", { state: "attached" });
  const detailRequest = page.waitForRequest(sized + "w342/one.jpg");
  await first.click();
  await detailRequest;
  await page.waitForSelector(".detail .plot");
  assert.equal(await page.locator(".detail .artwork img[data-poster-preview]").count(), 0);
  await page.waitForSelector(".detail .artwork img[data-loaded]", { state: "attached" });
  const sources = await page
    .locator(".detail .artwork img[src]")
    .evaluateAll((list) => list.map((el) => el.src));
  await page.keyboard.press("Escape");
  await first.locator("img[data-loaded]").waitFor();
  assert.ok(paths.includes("w185/one.jpg"));
  assert.ok(paths.includes("w185/two.jpg"));
  assert.ok(paths.includes("w342/one.jpg"));
  assert.equal(sources.length, 1);
  assert.match(sources[0], /^blob:/, "use only a checked detail image on TV");
  assert.ok(
    !paths.some((path) => path.startsWith("original/")),
    "a failed thumbnail must not fetch a full-size original",
  );
  assert.deepEqual(errors, []);
  await page.close();
}

(async () => {
  const browser = await chromium.launch({
    channel: process.env.BROWSER_CHANNEL,
    args: rate > 1 ? ["--js-flags=--max-old-space-size=96"] : [],
  });
  try {
    await oversizedArtwork(browser);
    await checkPosterSizes(browser);
    await exercise(browser, false);
    await exercise(browser, true);
    console.log("webOS catalog pressure checks passed");
  } finally {
    await browser.close();
  }
})().catch((err) => {
  console.error(err);
  process.exitCode = 1;
});
