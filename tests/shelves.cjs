// Run against the packaged player with Playwright available to Node.
const assert = require("node:assert/strict");
const { chromium } = require("playwright");
const { fixture, chooseViewer, origin } = require("./search.cjs");

async function exercise(browser, view, width, columns) {
  const series = view === "series";
  const action = series ? "get_series" : "get_vod_streams";
  const release = series ? "series-releases" : "movie-releases";
  const prefix = series ? "Series:" : "Movie:";
  let requests = 0;
  const feed = Array.from({ length: 37 }, (_, i) => ({
    name: "Orbit " + String.fromCharCode(65 + (i % 26)) + i,
    [series ? "series_id" : "stream_id"]: 100 + i,
    genre: "Drama",
    category_id: "1",
    year: "2025",
    rating: "8.5",
    container_extension: "mp4",
  }));
  const { page, errors } = await fixture(browser, {
    feeds: { [action]: feed },
    beforeFeed: (name) => {
      if (name === action) requests++;
    },
  });
  await page.addInitScript(() => {
    window.webOSSystem = {};
  });
  await page.setViewportSize({ width, height: width > 1200 ? 1080 : 720 });
  await page.goto(origin);
  await chooseViewer(page);
  await page.waitForSelector(".result-row");
  await page.click('#navigation [data-value="' + view + '"]');
  const cards = (id) => page.locator("#" + id + " .poster-rail > button");
  const category = "category-rail-0";
  const active = () =>
    page.evaluate(() => {
      const el = document.activeElement;
      return [el.closest(".continue-section")?.id, el.dataset.value];
    });
  const press = (key) => page.keyboard.press(key);
  await cards(category).first().waitFor();
  const baseline = requests;
  await cards(category).first().focus();
  for (let i = 1; i < feed.length; i++) {
    await press("ArrowRight");
    assert.deepEqual(
      await active(),
      [category, prefix + (100 + i)],
      "move to the next title on the same row",
    );
    assert.equal(await cards(category).count(), columns);
    if (i === 9) {
      await press("Enter");
      await page.waitForSelector(".detail");
      if (!series && width === 1920) {
        const related = cards("related-movies");
        await related.first().focus();
        for (let j = 0; j < 5; j++) await press("ArrowRight");
        const selected = await active();
        await press("Enter");
        await page.waitForSelector("#related-movies .poster-rail");
        await related.first().focus();
        await press("ArrowLeft");
        if (await page.locator("#sidebar[data-open]").count()) await press("ArrowRight");
        await press("Escape");
        assert.deepEqual(await active(), selected, "return to a scrolled suggestions row");
      }
      await press("Escape");
      assert.deepEqual(
        await active(),
        [category, prefix + 109],
        "Back returns to the original row, not All titles",
      );
    }
  }
  await press("ArrowRight");
  assert.deepEqual(await active(), [category, prefix + 136]);
  assert.equal(await page.locator(".shelf-more, [data-cmd=open-collection]").count(), 0);
  for (let i = 35; i >= 0; i--) {
    await press("ArrowLeft");
    assert.deepEqual(await active(), [category, prefix + (100 + i)]);
  }
  await press("ArrowLeft");
  await page.waitForSelector("#sidebar[data-open]");
  await press("ArrowRight");

  for (const id of ["top-rated-titles", release]) {
    const row = cards(id);
    await row.first().focus();
    const seen = new Set();
    for (let i = 0; i < feed.length; i++) {
      const [rail, title] = await active();
      assert.equal(rail, id);
      assert.ok(!seen.has(title), "no repeats when the ranked list continues past the preview");
      seen.add(title);
      assert.equal(await row.count(), columns);
      await press("ArrowRight");
    }
    const last = await active();
    await press("Enter");
    await page.waitForSelector(".detail");
    await press("Escape");
    assert.deepEqual(await active(), last);
    await press("ArrowLeft");
    assert.notDeepEqual(await active(), last);
    await press("ArrowDown");
    assert.notEqual((await active())[0], id);
    await press("ArrowUp");
    assert.equal((await active())[0], id);
  }
  if (process.env.PREVIEW_DIR)
    await page.screenshot({ path: process.env.PREVIEW_DIR + "/" + view + "-" + width + "-shelves.png" });
  const row = cards(category);
  await row.first().focus();
  const box = await row.first().boundingBox();
  await page.mouse.move(box.x + box.width * 0.8, box.y + box.height * 0.5);
  await page.mouse.down();
  await page.mouse.move(box.x + box.width * 0.1, box.y + box.height * 0.5, { steps: 5 });
  await page.mouse.up();
  await page.waitForFunction(() =>
    document.querySelector("#category-rail-0 .poster-rail button")?.dataset.value?.endsWith(":101"),
  );
  assert.equal(await page.locator(".detail").count(), 0);
  await row.first().click();
  await page.waitForSelector(".detail");
  await press("Escape");
  assert.deepEqual(await active(), [category, prefix + 101]);
  if (width === 700) {
    const client = await page.context().newCDPSession(page);
    await client.send("Emulation.setTouchEmulationEnabled", { enabled: true });
    const tile = await row.first().boundingBox();
    const drag = (type, fraction) =>
      client.send("Input.dispatchTouchEvent", {
        type,
        touchPoints:
          fraction == null ? [] : [{ x: tile.x + tile.width * fraction, y: tile.y + tile.height / 2 }],
      });
    await drag("touchStart", 0.1);
    await drag("touchMove", 0.5);
    await drag("touchMove", 0.9);
    await drag("touchEnd");
    await page.waitForSelector("#category-rail-0 .poster-rail button[data-value$=':100']:focus");
    assert.equal(await page.locator(".detail").count(), 0);
    await client.detach();
  }
  assert.equal(requests, baseline);
  assert.deepEqual(errors, []);
  console.log(view, width, "arrows, detail/back, pointer swipe and bounded cards passed");
  await page.close();
}

async function checkChangingRows(browser) {
  const library = { positions: {}, recent: {}, watching: {} };
  const feed = Array.from({ length: 22 }, (_, i) => {
    const id = String(100 + i);
    const title = "Orbit " + (i === 9 ? 1 : i);
    if (i < 8) {
      const key = "f39a210b5d1ac46b:Movie:" + id;
      library.positions[key] = 90;
      library.recent[key] = { kind: "movie", id, title, extension: "mp4" };
      library.watching[key] = { updated: 20 - i, duration: 600 };
    }
    return {
      name: title,
      stream_id: Number(id),
      category_id: "1",
      year: "2025",
      rating: "8.5",
      container_extension: "mp4",
    };
  });
  const { page, errors } = await fixture(browser, { library, feeds: { get_vod_streams: feed } });
  await page.addInitScript(() => {
    Object.defineProperties(HTMLMediaElement.prototype, {
      src: {
        get() {
          return this.testUrl || "";
        },
        set(url) {
          this.testUrl = url;
        },
      },
      readyState: {
        get() {
          return 4;
        },
      },
      duration: {
        get() {
          return 600;
        },
      },
      currentTime: {
        get() {
          return this.point || 0;
        },
        set(time) {
          this.point = time;
        },
      },
      play: {
        value: async function () {
          await Promise.resolve();
          this.dispatchEvent(new Event("playing"));
        },
      },
    });
  });
  await page.goto(origin);
  await chooseViewer(page);
  await page.click("#navigation [data-value=movies]");
  const row = page.locator("#continue-watching .poster-rail button");
  const press = (key) => page.keyboard.press(key);
  await row.first().focus();
  for (let i = 0; i < 6; i++) await press("ArrowRight");
  const chosen = await row.last().getAttribute("data-value");
  assert.equal(chosen, "Movie:106");
  await press("Enter");
  await page.waitForSelector("#player:not([hidden])");
  await page.evaluate(() => {
    document.querySelector("video").currentTime = 120;
    document.querySelector("#player-actions [data-cmd=stop]").click();
  });
  const first = await row.first().getAttribute("data-value");
  const resumed = await page.evaluate(() => document.activeElement.dataset.value);
  const ranked = page.locator("#top-rated-titles .poster-rail button");
  await ranked.first().focus();
  const names = new Set();
  for (let i = 0; i < feed.length - 1; i++) {
    names.add(await page.locator("#top-rated-titles :focus .poster-card-title").textContent());
    await press("ArrowRight");
  }
  await row.last().focus();
  const last = await row.last().getAttribute("data-value");
  await page.setViewportSize({ width: 700, height: 720 });
  await page.waitForFunction(() => document.querySelectorAll("#continue-watching .poster-card").length === 2);
  assert.deepEqual(
    {
      resumed,
      first,
      distinct: names.size,
      focus: await page.evaluate(() => document.activeElement.dataset.value),
    },
    { resumed: chosen, first: chosen, distinct: feed.length - 1, focus: last },
    "keep the selected item on resume and resize, merge ranked variants",
  );
  assert.deepEqual(errors, []);
  await page.close();
}

(async () => {
  const browser = await chromium.launch({ channel: process.env.BROWSER_CHANNEL });
  try {
    await exercise(browser, "movies", 1920, 4);
    await checkChangingRows(browser);
    await exercise(browser, "series", 1920, 4);
    await exercise(browser, "movies", 1100, 3);
    await exercise(browser, "series", 700, 2);
  } finally {
    await browser.close();
  }
})().catch((err) => {
  console.error(err);
  process.exitCode = 1;
});
