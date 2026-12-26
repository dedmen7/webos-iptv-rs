const assert = require("node:assert/strict");
const { chromium } = require("playwright");
const { fixture, chooseViewer, origin } = require("./search.cjs");

const tab = (page, view) => page.locator('#navigation [data-value="' + view + '"]');
const movie = (name, id) => ({ name, stream_id: id + 100, category_id: "1", container_extension: "mp4" });
const series = (name, id) => ({ name, series_id: id + 100, category_id: "1" });
const ids = page => page.locator("#search-results .poster-grid .tile").evaluateAll(
  tiles => tiles.map(tile => tile.dataset.value).sort()
);

async function start(page) {
  await page.goto(origin);
  await chooseViewer(page);
  await page.waitForSelector(".result-row");
}

async function cacheFallback(browser) {
  let downloads = 0;
  const { page, errors } = await fixture(browser, {
    feeds: { get_vod_streams: ["Kickboxing 210", "Dutch - Drift", "Dutch - Evening"].map(movie) },
    beforeFeed(action, url) {
      if (action === "get_vod_streams" && !url.searchParams.has("category_id")) downloads++;
    },
  });
  await start(page);
  await tab(page, "movies").click();
  await page.waitForSelector("#search-results .pagination");
  const cold = await ids(page);
  assert.deepEqual(cold, ["Movie:101", "Movie:102"]);
  await tab(page, "live").click();
  await tab(page, "movies").click();
  await page.waitForSelector("#catalog-loading", { state: "hidden" });
  assert.deepEqual(await ids(page), cold, "filter hidden broadcasts before determining a language fallback");
  assert.equal(downloads, 1, "restore from the local cache");
  assert.deepEqual(errors, []);
  await page.close();
}

async function uppercaseTitles(browser) {
  const titles = ["IN THE SHADE", "IT TAKES FIVE", "NO EXIT FROM HERE", "Orbit", "Dutch - Drift"];
  const { page, errors } = await fixture(browser, {
    feeds: { get_vod_streams: titles.map(movie), get_series: titles.map(series) },
  });
  await start(page);
  for (const [view, kind] of [["movies", "Movie"], ["series", "Series"]]) {
    await tab(page, view).click();
    await page.waitForSelector("#search-results .pagination");
    assert.deepEqual(await ids(page), [100, 101, 102, 103].map(id => kind + ":" + id));
    await page.keyboard.press("/");
    await page.keyboard.type("in the shade");
    assert.equal(await page.locator('#search-keyboard-results [data-value="' + kind + ':100"]').count(), 1);
    await page.keyboard.press("Escape");
  }
  assert.deepEqual(errors, []);
  await page.close();
}

async function dashboardRequests(browser) {
  const requests = [];
  const { page, errors } = await fixture(browser, {
    beforeFeed(action, url) {
      if (["get_vod_streams", "get_series"].includes(action)) {
        requests.push([action, url.searchParams.get("category_id")]);
      }
    },
  });
  await start(page);
  for (const view of ["movies", "series"]) {
    await tab(page, view).click();
    await page.waitForSelector("#search-results .pagination");
  }
  assert.deepEqual(requests, [["get_vod_streams", null], ["get_series", null]],
    "a dashboard cannot display a separate category preview");
  assert.deepEqual(errors, []);
  await page.close();
}

async function searchDuringLoad(browser) {
  let release;
  const full = new Promise(resolve => { release = resolve; });
  const requests = [];
  const { page, errors } = await fixture(browser, {
    beforeFeed(action, url) {
      if (action !== "get_vod_streams") return;
      requests.push(url.searchParams.get("category_id"));
      if (!url.searchParams.has("category_id")) return full;
    },
  });
  await start(page);
  try {
    const started = page.waitForRequest(request => {
      const params = new URL(request.url()).searchParams;
      return params.get("action") === "get_vod_streams" && !params.has("category_id");
    });
    await tab(page, "movies").click();
    await started;
    await page.keyboard.press("/");
    await page.keyboard.type("orbi");
    await page.waitForSelector('#search-keyboard-results [data-value="Movie:100"]');
    assert.deepEqual(requests, [null, "1"], "start the full stream first and wake a search preview only once");
  } finally {
    release();
  }
  assert.deepEqual(errors, []);
  await page.close();
}

async function playlist(browser, { failOnce = false } = {}) {
  const { page, errors } = await fixture(browser);
  const hits = { playlist: 0, guide: 0 };
  await page.addInitScript(() => {
    localStorage.setItem("iptv-rs.settings", JSON.stringify({ source: { playlist: location.origin + "/list.m3u" } }));
  });
  await page.route("**/list.m3u", route => {
    hits.playlist++;
    return route.fulfill({
      contentType: "text/plain",
      body: '#EXTM3U url-tvg="guide.xml"\n#EXTINF:-1 tvg-id="ch1",Station A\nstation-a.m3u8\n',
    });
  });
  await page.route("**/guide.xml", route => {
    hits.guide++;
    if (failOnce && hits.guide === 1) return route.fulfill({ status: 503 });
    const now = Date.now();
    const stamp = i => new Date(now + i * 900000 - 60000).toISOString().slice(0, 19).replace(/[^0-9]/g, "") + " +0000";
    const programmes = ["Solar Garden", "Solar Night"].map((title, i) =>
      '<programme channel="ch1" start="' + stamp(i) + '" stop="' + stamp(i + 1) + '"><title>' + title + '</title></programme>'
    );
    return route.fulfill({ contentType: "application/xml", body: "<tv>" + programmes.join("") + "</tv>" });
  });
  await start(page);
  return { page, errors, hits };
}

async function playlistNavigation(browser) {
  const { page, errors } = await playlist(browser);
  for (const view of ["movies", "series"]) assert.equal(await tab(page, view).isVisible(), false, view);
  await tab(page, "radio").focus();
  await page.keyboard.press("ArrowLeft");
  await page.keyboard.press("ArrowDown");
  assert.equal(await tab(page, "library").evaluate(el => el === document.activeElement), true);
  await page.keyboard.press("Escape");
  await page.click("#search-keys");
  const scopes = page.locator("#search-scopes");
  for (const view of ["movies", "series"]) assert.equal(await scopes.locator('[data-value="' + view + '"]').isVisible(), false);
  await scopes.locator('[data-value="radio"]').focus();
  await page.keyboard.press("ArrowRight");
  assert.equal(await page.locator("#search-scopes :focus").getAttribute("data-value"), "library");
  await page.keyboard.press("ArrowLeft");
  assert.equal(await page.locator("#search-scopes :focus").getAttribute("data-value"), "radio");
  assert.deepEqual(errors, []);
  await page.close();
}

async function playlistGuide(browser) {
  const { page, errors, hits } = await playlist(browser);
  await page.click('[data-cmd="open-guide"]');
  await page.waitForSelector(".guide-programme");
  await tab(page, "live").click();
  assert.equal(await page.locator(".result-programme").first().innerText(), "Solar Garden");
  assert.match(await page.locator(".result-next").first().innerText(), /Solar Night/);
  assert.deepEqual(hits, { playlist: 1, guide: 1 });
  assert.deepEqual(errors, []);
  await page.close();
}

async function playlistLive(browser) {
  const { page, errors, hits } = await playlist(browser);
  const current = page.locator(".result-programme").filter({ hasText: "Solar Garden" });
  await current.first().waitFor();
  assert.match(await page.locator(".result-next").first().innerText(), /Solar Night/);
  await page.reload();
  await chooseViewer(page);
  await current.first().waitFor();
  await page.click('[data-cmd="open-guide"]');
  await page.waitForSelector(".guide-programme");
  assert.deepEqual(hits, { playlist: 1, guide: 1 }, "reuse the playlist header and XMLTV data on restart");
  assert.deepEqual(errors, []);
  await page.close();
}

async function playlistRetry(browser) {
  const { page, errors, hits } = await playlist(browser, { failOnce: true });
  await page.click('[data-cmd="open-guide"]');
  await page.getByText(/HTTP 503/).first().waitFor();
  await tab(page, "live").click();
  await page.click('[data-cmd="open-guide"]');
  await page.waitForSelector(".guide-programme");
  assert.deepEqual(hits, { playlist: 1, guide: 2 });
  assert.deepEqual(errors, []);
  await page.close();
}

(async () => {
  const browser = await chromium.launch({ channel: process.env.BROWSER_CHANNEL });
  try {
    for (const check of [
      cacheFallback, uppercaseTitles, dashboardRequests, searchDuringLoad,
      playlistNavigation, playlistGuide, playlistLive, playlistRetry,
    ]) {
      try {
        await check(browser);
        console.log(check.name, "passed");
      } catch (error) {
        console.error(check.name, error);
        process.exitCode = 1;
      }
    }
  } finally {
    await browser.close();
  }
})().catch(error => {
  console.error(error);
  process.exitCode = 1;
});
