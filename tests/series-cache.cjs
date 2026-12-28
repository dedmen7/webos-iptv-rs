const assert = require("node:assert/strict");
const { chromium } = require("playwright");
const { fixture, chooseViewer, origin } = require("./search.cjs");

const series = { id: "200", kind: "series", title: "Coast" };
const key = "f39a210b5d1ac46b:Series:200";
const card = '.poster-grid [data-value="Series:200"]';
const third = '.episode[data-value="303"]';
const tab = "#navigation [data-value=series]";
const episodes = (count) => ({ episodes: { 1: Array.from({ length: count }, (_, i) =>
  ({ id: 301 + i, episode_num: i + 1, title: "Chapter " + (i + 1) })) } });
const advance = (page, minutes) => page.evaluate(minutes => {
  const now = Date.now;
  Date.now = () => now() + minutes * 60_000;
}, minutes);

async function setup(browser, reply, library) {
  const feed = { series_id: 200, name: series.title, category_id: "1", year: 2020 };
  const { page, errors } = await fixture(browser, { feeds: { get_series: [feed] }, library });
  let count = 0;
  await page.route("**/player_api.php*", route => {
    if (new URL(route.request().url()).searchParams.get("action") !== "get_series_info") {
      return route.fallback();
    }
    return reply(route, ++count);
  });
  await page.goto(origin);
  await chooseViewer(page);
  await page.click(tab);
  await page.waitForSelector(card);
  return { page, errors, requests: () => count };
}

async function open(page) {
  await page.focus(card);
  await page.keyboard.press("Enter");
}

async function inFlight(browser) {
  let release;
  const gate = new Promise(resolve => { release = resolve; });
  const library = {
    series: { [key]: { series, episode_id: "302", season: 1, episode: 2, finished: false } },
    watching: { [key]: { updated: 101, duration: 3600, has_next: false } },
    positions: { "f39a210b5d1ac46b:Episode:302": 3540 },
    follows: { [key]: { latest: [1, 2], next: 0, updated: false } },
  };
  const { page, errors, requests } = await setup(browser, async route => {
    await gate;
    await route.fulfill({ json: episodes(3) });
  }, library);
  try {
    if (!requests()) await page.waitForRequest("**/player_api.php*get_series_info*");
    await open(page);
    await page.waitForSelector(".detail");
    release();
    await page.waitForSelector(third);
    assert.equal(requests(), 1, "transfer the pending check to the episode page");
    assert.equal(await page.locator(".episode[data-resume]").getAttribute("data-value"), "302");
    assert.equal(await page.isVisible("#player"), false);
    assert.deepEqual(errors, []);
  } finally { release(); await page.close(); }
}

async function recovery(browser) {
  for (const failure of ["reset", 503, "throttle", "truncated", "empty", "missing", 403, 404, "too-large", "busy"]) {
    const retry = ![403, 404, "too-large", "busy"].includes(failure);
    const { page, errors, requests } = await setup(browser, (route, call) => {
      if (call > 1) return route.fulfill({ json: episodes(3) });
      if (failure === "reset") return route.abort("connectionreset");
      if (failure === "truncated") return route.fulfill({ body: '{"episodes":{' });
      if (failure === "empty") return route.fulfill({ json: { episodes: {} } });
      if (failure === "missing") return route.fulfill({ json: { info: {} } });
      if (failure === "throttle" || failure === "busy") {
        return route.fulfill({ status: 429, headers: { "Retry-After": failure === "busy" ? "60" : "1" } });
      }
      if (failure === "too-large") return route.fulfill({ body: "x".repeat(4 * 1024 * 1024 + 1) });
      return route.fulfill({ status: failure, body: "unavailable" });
    });
    try {
      await open(page);
      if (retry) await page.waitForSelector(third);
      else await page.waitForFunction(() => {
        const message = document.querySelector("#content .empty");
        return message && !/loading/i.test(message.textContent);
      });
      assert.equal(requests(), retry ? 2 : 1, String(failure));
      assert.deepEqual(errors, []);
    } finally { await page.close(); }
  }
}

async function refresh(browser) {
  let release;
  const gate = new Promise(resolve => { release = resolve; });
  const { page, errors, requests } = await setup(browser, async (route, call) => {
    if (call === 1) return route.fulfill({ json: episodes(2) });
    if (call === 2) {
      await gate;
      return route.fulfill({ json: episodes(3) });
    }
    return route.fulfill({ status: 503, body: "unavailable" });
  });
  try {
    await open(page);
    await page.waitForSelector('.episode[data-value="302"]');
    await page.keyboard.press("Escape");
    await open(page);
    await page.waitForSelector(".episode");
    assert.equal(requests(), 1, "Back and reopen should reuse the list");
    await page.reload();
    await chooseViewer(page);
    await page.click(tab);
    await open(page);
    await page.waitForSelector(".episode");
    assert.equal(requests(), 1, "a recent list survives restarting the app");
    await page.keyboard.press("Escape");
    await advance(page, 16);
    const pending = page.waitForRequest("**/player_api.php*get_series_info*");
    await open(page);
    await pending;
    await page.focus('.episode[data-value="302"]');
    assert.equal(await page.locator(".episode").count(), 2, "do not block on the refresh");
    release();
    await page.waitForSelector(third);
    assert.equal(await page.locator(".episode:focus").getAttribute("data-value"), "302");
    await page.keyboard.press("Escape");
    await advance(page, 16);
    const retried = page.waitForResponse(response => response.status() === 503 && requests() === 4);
    await open(page);
    await page.waitForSelector(third);
    await retried;
    await page.waitForTimeout(600);
    assert.equal(requests(), 4, "only retry once");
    assert.equal(await page.locator(".episode").count(), 3, "keep the last good list");
    assert.equal(await page.locator("#content .empty").count(), 0);
    assert.deepEqual(errors, []);
  } finally { release(); await page.close(); }
}

async function selectedShow(browser) {
  const { page, errors, requests } = await setup(browser, (route, call) =>
    call === 1 ? route.fulfill({ json: episodes(3) }) : route.abort("connectionreset"));
  try {
    await page.focus(card);
    await page.focus(tab);
    await page.waitForTimeout(800);
    assert.equal(requests(), 0, "do not request every show the selection passes");
    const ready = page.waitForResponse("**/player_api.php*get_series_info*");
    await page.focus(card);
    await ready;
    assert.equal(await page.locator(".detail").count(), 0);
    assert.equal(await page.isVisible("#player"), false);
    await page.keyboard.press("Enter");
    await page.waitForSelector(third);
    assert.equal(requests(), 1);
    assert.deepEqual(errors, []);
  } finally { await page.close(); }
}

async function retryInPlace(browser) {
  const { page, errors, requests } = await setup(browser, (route, call) =>
    call <= 2 ? route.abort("connectionreset") : route.fulfill({ json: episodes(3) }));
  try {
    await open(page);
    await page.waitForSelector('[data-cmd="retry-episodes"]:focus');
    assert.equal(requests(), 2);
    await page.keyboard.press("Enter");
    await page.waitForSelector(third);
    assert.equal(requests(), 3);
    await page.keyboard.press("Escape");
    await page.waitForSelector(card + ":focus");
    assert.deepEqual(errors, []);
  } finally { await page.close(); }
}

async function stalledConnection(browser) {
  const { page, errors, requests } = await setup(browser, (route, call) => {
    if (call === 1) return;
    return route.fulfill({ json: episodes(3) });
  });
  try {
    const aborted = page.waitForEvent("requestfailed", {
      predicate: request => request.url().includes("get_series_info"), timeout: 12_000,
    });
    await open(page);
    await aborted;
    await page.waitForSelector(third);
    assert.equal(requests(), 2, "stop the hung request before trying again");
    assert.deepEqual(errors, []);
  } finally { await page.close(); }
}

async function accountChange(browser) {
  const { page, errors, requests } = await setup(browser, (route, call) =>
    route.fulfill({ json: episodes(call === 1 ? 3 : 1) }));
  try {
    await open(page);
    await page.waitForSelector(third);
    await page.evaluate(() => {
      localStorage.setItem("iptv-rs.settings", JSON.stringify({
        source: { server: location.origin, username: "other", password: "fixture" },
      }));
    });
    await page.reload();
    await chooseViewer(page);
    await page.click(tab);
    await open(page);
    await page.waitForSelector(".episode");
    assert.equal(await page.locator(".episode").count(), 1);
    assert.equal(requests(), 2, "never reuse a list from another account with the same series id");
    assert.deepEqual(errors, []);
  } finally { await page.close(); }
}

(async () => {
  const browser = await chromium.launch({ channel: process.env.BROWSER_CHANNEL || undefined });
  try {
    for (const test of [inFlight, recovery, refresh, selectedShow, retryInPlace, accountChange, stalledConnection]) {
      await test(browser);
      console.log(test.name, "passed");
    }
  } finally { await browser.close(); }
})().catch(error => { console.error(error); process.exitCode = 1; });
