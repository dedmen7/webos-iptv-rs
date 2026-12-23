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
          this.dispatchEvent(new Event("loadedmetadata"));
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
  await page.waitForFunction(() => document.querySelector("video").currentTime === 90);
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

async function checkShortcutNavigation(browser) {
  const genres = ["Action", "Adventure", "Comedy", "Horror", "Crime", "Drama", "Mystery", "Thriller"];
  const feed = Array.from({ length: 48 }, (_, index) => ({
    stream_id: 100 + index,
    name: "Orbit " + index,
    category_id: "1",
    genre: genres[index % genres.length],
    year: "2023",
    rating: "7.5",
    container_extension: "mp4",
  }));
  const { page, errors } = await fixture(browser, {
    feeds: { get_vod_streams: feed },
    settings: { watch_genres: { together: ["thriller"], partner: ["drama"] } },
  });
  await page.setViewportSize({ width: 720, height: 480 });
  await page.goto(origin);
  await chooseViewer(page);
  await page.click('#navigation [data-value="movies"]');
  const shortcuts = page.locator(".browse-shortcuts button");
  await shortcuts.first().waitFor();
  assert.equal(await shortcuts.first().getAttribute("data-value"), "genre:Thriller");
  assert.equal(await shortcuts.first().locator(".shortcut-count").textContent(), "6");
  assert.equal(await page.locator("[id^=category-rail-]").count(), 6);
  assert.equal(await page.locator("#catalog-groups").count(), 0);
  await shortcuts.first().focus();
  for (let i = 0; i < genres.length; i++) await page.keyboard.press("ArrowRight");
  assert.ok(await shortcuts.last().evaluate((el) => {
    const rect = el.getBoundingClientRect();
    return document.activeElement === el && rect.right <= innerWidth && rect.left >= 0;
  }), "the final genre is fully visible at the end of the row");
  await page.keyboard.press("ArrowDown");
  await page.waitForSelector("#hero-spotlight button:focus");
  await page.keyboard.press("ArrowUp");
  await page.waitForSelector(".browse-shortcuts button:focus");
  await page.keyboard.press("ArrowUp");
  await page.waitForSelector(".catalog-sections button:focus");
  const rail = page.locator("#category-rail-0 .poster-rail button");
  await rail.first().focus();
  for (let i = 0; i < 4; i++) await page.keyboard.press("ArrowRight");
  assert.notEqual(await rail.first().getAttribute("data-value"), "Movie:107");
  await page.click("#watch-profile");
  await page.click("#viewer-grid [data-value=partner]");
  assert.equal(await shortcuts.first().getAttribute("data-value"), "genre:Drama");
  assert.equal(await rail.first().getAttribute("data-value"), "Movie:105", "a different genre starts at its first title");
  assert.deepEqual(errors, []);
  await page.close();
}

async function checkPersonalRecommendations(browser) {
  const feed = ["Ocean", "Lighthouse", "Nightfall", "Sunrise"].map((name, i) => ({
    name, stream_id: 100 + i, imdb_id: "tt000010" + i, category_id: "1",
    year: "2020", container_extension: "mp4",
  }));
  const index = Buffer.alloc(8 + feed.length * (12 + 14));
  index.write("SIR2");
  index.writeUInt32LE(feed.length, 4);
  for (let i = 0; i < feed.length; i++) {
    index.writeBigUInt64LE((BigInt(100 + i) << 16n) | 2020n, 8 + 12 * i);
    index.writeUInt32LE((100000 << 7) | [73, 78, 89, 82][i], 16 + 12 * i);
    const offset = 8 + 12 * feed.length + 14 * i;
    index.writeUInt32LE((80 + i) << 17, offset);
    if (i < 2) index.writeUInt16LE(7, offset + 4);
  }
  const { page, errors } = await fixture(browser, { feeds: { get_vod_streams: feed } });
  try {
    await page.addInitScript(encoded => { window.sierusPersonalRatings = encoded; }, index.toString("base64"));
    await page.goto(origin);
    await chooseViewer(page);
    const open = async () => {
      await page.click('#navigation [data-value=movies]');
      await page.waitForSelector(".poster-grid .tile");
    };
    const picks = async () => {
      await page.click("#evening-open");
      await page.click('#evening [data-cmd=mood][data-value="0"]');
      return page.locator("#evening .evening-card");
    };
    await open();
    await page.locator(".poster-grid .tile").filter({hasText:"Ocean"}).first().click();
    await page.click("#opinion-open");
    await page.click('#evening [data-cmd=rate][data-value="2"]');
    await page.click(".detail .back-button");
    const personal = await picks();
    assert.equal(await personal.count(), 3);
    assert.match(await personal.first().innerText(), /Lighthouse.*81 min.*Same director as Ocean/s);
    await page.reload();
    await page.click("#viewer-grid [data-value=partner]");
    await open();
    const other = await picks();
    assert.equal(await other.count(), 4);
    assert.match(await other.first().innerText(), /Nightfall/);
    assert.deepEqual(errors, []);
    console.log("Personal IMDb recommendations, director, runtime and profile isolation passed");
  } finally { await page.close(); }
}

async function checkPersonalRatings(browser, view) {
  const series = view === "series";
  const type = series ? "Series" : "Movie";
  const feed = Array.from({ length: 22 }, (_, i) => ({
    [series ? "series_id" : "stream_id"]: 100 + i,
    imdb_id: i === 19 ? 0 : i === 18 ? undefined : "tt" + String(100 + i).padStart(7, "0"),
    imdbId: i === 19 ? "tt0000119" : undefined,
    imdb: i === 18 ? "tt0000118" : undefined,
    name: "Orbit " + (i === 17 ? 16 : i),
    genre: i % 2 ? "Drama" : "Thriller",
    category_id: "1",
    year: i === 3 ? "2023" : "2020",
    rating: i < 20 ? "1" : "10",
    container_extension: "mp4",
  }));
  let loads = 0;
  const { page, errors } = await fixture(browser, {
    beforeFeed: action => { if (action === (series ? "get_series" : "get_vod_streams")) loads++; },
    feeds: { [series ? "get_series" : "get_vod_streams"]: feed },
  });
  const index = Buffer.alloc(4 + 21 * 12);
  index.write("SIR1");
  for (let i = 0; i < 21; i++) {
    const key = (series ? 1n << 62n : 0n) | (BigInt(100 + i) << 16n) | (i === 3 ? 2023n : 2020n);
    index.writeBigUInt64LE(key, 4 + 12 * i);
    index.writeUInt32LE(((i < 9 ? 5000 - i : 1000 + i) << 7) | (i === 20 ? 69 : i < 9 ? 75 : 83), 12 + 12 * i);
  }
  await page.addInitScript(encoded => { window.sierusPersonalRatings = encoded; }, index.toString("base64"));
  await page.goto(origin);
  await chooseViewer(page);
  await page.click('#navigation [data-value="' + view + '"]');
  const top = page.locator("#top-rated-titles");
  await top.waitFor();
  assert.match(await top.locator(".shelf-tag").textContent(), /IMDb/);
  assert.match(await page.textContent("#hero-spotlight .meta-pill--rating"), /IMDb 8\.3.*1,019 votes/);
  const section = page.locator('[data-cmd=catalog-section][data-value=top-rated]');
  const popular = page.locator("#most-voted-titles .poster-rail > button");
  assert.equal(await popular.count() > 0, true, "most voted has a separate preview");
  assert.equal(await popular.first().getAttribute("data-value"), type + ":100");
  const preview = await top.locator(".poster-rail > button").evaluateAll(nodes => nodes.map(n => n.dataset.value));
  assert.ok((await popular.evaluateAll(nodes => nodes.map(n => n.dataset.value))).every(value => !preview.includes(value)));
  const baseline = loads;
  const press = key => page.keyboard.press(key);
  await popular.first().focus();
  for (let i = 1; i <= 7; i++) {
    await press("ArrowRight");
    assert.equal(await page.locator("#most-voted-titles :focus").getAttribute("data-value"), type + ":" + (100 + i));
  }
  await press("Enter");
  await page.waitForSelector(".detail");
  await press("Escape");
  assert.equal(await page.locator("#most-voted-titles :focus").getAttribute("data-value"), type + ":107");
  await section.click();
  const values = () => page.locator(".poster-grid > .tile").evaluateAll(els => els.map(el => el.dataset.value));
  assert.match(await page.textContent(".catalog-total"), /20/);
  assert.match(await page.textContent(".collection-bar"), /IMDb/);
  assert.equal((await values())[0], type + ":119");
  await page.keyboard.press("PageDown");
  assert.equal((await values()).at(-1), type + ":108");
  const order = value => page.locator('[data-cmd=rating-sort][data-value="' + value + '"]');
  await press("PageUp");
  await press("ArrowUp");
  await page.waitForSelector('[data-cmd=rating-sort][data-value=score]:focus');
  await press("ArrowRight");
  await press("Enter");
  await page.waitForSelector(".poster-grid button:focus");
  assert.equal(await order("votes").getAttribute("aria-pressed"), "true");
  assert.equal((await values())[0], type + ":100");
  assert.match(await page.locator(".poster-grid .poster-card-meta").first().textContent(), /5,000 votes/);
  await page.click("#category");
  await page.click('[data-cmd=picker-select][data-value="genre:Drama"]');
  assert.match(await page.textContent(".catalog-total"), /10/);
  assert.ok((await values()).every(value => Number(value.split(":")[1]) % 2 === 1));
  assert.equal((await values())[0], type + ":101", "votes survive the genre change");
  await order("newest").click();
  assert.equal((await values())[0], type + ":103");
  await press("ArrowUp");
  await press("ArrowUp");
  await page.waitForSelector(".catalog-sections [data-value=top-rated]:focus");
  await press("ArrowDown");
  await page.waitForSelector('[data-cmd=rating-sort][data-value=newest]:focus');
  await press("ArrowDown");
  await press("Enter");
  await page.waitForSelector(".detail");
  await press("Escape");
  assert.equal(await order("newest").getAttribute("aria-pressed"), "true");
  assert.equal((await values())[0], type + ":103");
  await order("score").click();
  assert.equal((await values())[0], type + ":119");
  assert.equal(loads, baseline, "sorting does not reload the provider catalog");
  assert.deepEqual(errors, []);
  await page.close();
}

async function checkSparseTheme(browser) {
  const feed = Array.from({ length: 16 }, (_, i) => ({
    stream_id: 100 + i,
    name: i === 0 ? "Christmas Orbit" : i === 1 ? "Christmas Moon" : "Planet " + i,
    genre: i % 2 ? "Drama" : "Thriller",
    category_id: "1",
    year: i === 0 ? "2025" : "2019",
    rating: "7.5",
    container_extension: "mp4",
  }));
  const { page, errors } = await fixture(browser, { feeds: { get_vod_streams: feed } });
  await page.clock.setFixedTime(new Date("2026-12-17T12:00:00Z"));
  await page.goto(origin);
  await chooseViewer(page);
  await page.click('#navigation [data-value="movies"]');
  await page.waitForSelector("#category-rail-0");
  assert.match(await page.textContent("#hero-spotlight"), /Christmas Orbit/);
  assert.equal(await page.locator("#seasonal-new, #seasonal-titles").count(), 0, "avoid rows with only one seasonal title");
  assert.equal(await page.locator("#top-rated-titles .poster-rail button").count(), 4);
  assert.match(await page.textContent("#top-rated-titles .shelf-tag"), /Provider|Aanbieder/);
  assert.equal(await page.locator("#most-voted-titles").count(), 0);
  await page.click('[data-cmd=catalog-section][data-value=top-rated]');
  assert.equal(await page.locator('[data-cmd=rating-sort][data-value=votes]').count(), 0);
  await page.click('[data-cmd=rating-sort][data-value=newest]');
  assert.equal(await page.locator(".poster-grid button").first().getAttribute("data-value"), "Movie:100");
  await page.click('[data-cmd=catalog-section][data-value="all"]');
  assert.match(await page.textContent(".catalog-total"), /16/);
  assert.deepEqual(errors, []);
  await page.close();
}

async function checkLargePicker(browser) {
  const groups = Array.from({ length: 2000 }, (_, i) => ({
    category_id: String(i + 1),
    category_name: "Group " + String(i + 1).padStart(4, "0"),
  }));
  const feed = groups.map(({ category_id }, i) => ({
    stream_id: 100 + i,
    name: "Orbit " + i,
    category_id,
    genre: i % 2 ? "Drama" : "Thriller",
    year: "2024",
    container_extension: "mp4",
  }));
  const { page, errors } = await fixture(browser, {
    feeds: { get_vod_streams: feed, get_vod_categories: groups },
  });
  const press = key => page.keyboard.press(key);
  const options = page.locator("#catalog-picker-options button");
  const active = () => page.evaluate(() => document.activeElement.dataset.value);
  await page.setViewportSize({ width: 1920, height: 1080 });
  await page.goto(origin);
  await chooseViewer(page);
  await page.click('#navigation [data-value="movies"]');
  await page.click("#catalog-groups");
  assert.ok(await options.count() <= 24, "do not mount all provider groups");
  await press("ArrowRight");
  for (let i = 0; i < 6; i++) await press("ArrowDown");
  assert.equal(await active(), "Group 0025");
  await press("ArrowUp");
  assert.equal(await active(), "Group 0021");
  await press("PageDown");
  assert.equal(await active(), "Group 0045");
  await press("Enter");
  await page.waitForSelector('.poster-grid button[data-value="Movie:144"]');
  await page.click("#catalog-groups");
  assert.equal(await active(), "Group 0045");
  await press("PageUp");
  assert.equal(await active(), "Group 0021");
  await page.locator("#catalog-picker-options").evaluate(element => {
    element.scrollTop = element.scrollHeight;
    element.dispatchEvent(new WheelEvent("wheel", { deltaY: 100, cancelable: true }));
  });
  assert.equal(await active(), "Group 0024");
  await page.locator("#catalog-picker-options").evaluate(element => {
    element.scrollTop = 0;
    element.dispatchEvent(new WheelEvent("wheel", { deltaY: -100, cancelable: true }));
  });
  assert.equal(await active(), "Group 0023");
  await press("Tab");
  assert.equal(await active(), "Group 0024");
  await press("Shift+Tab");
  assert.equal(await active(), "Group 0023");
  await press("Escape");
  assert.deepEqual(errors, []);
  await page.close();
}

async function checkDiscovery(browser, view) {
  const series = view === "series";
  const action = series ? "get_series" : "get_vod_streams";
  const prefix = series ? "Series:" : "Movie:";
  let loads = 0;
  const feed = Array.from({ length: 60 }, (_, i) => ({
    name: "Orbit " + i,
    [series ? "series_id" : "stream_id"]: 100 + i,
    category_id: i % 3 === 0 ? "2" : "1",
    genre: i % 2 ? "Drama" : "Thriller",
    year: String(2000 + Math.floor(i / 3)),
    rating: i === 6 ? "9.9" : i % 2 ? "9.5" : "8.0",
    container_extension: "mp4",
  }));
  const { page, errors } = await fixture(browser, {
    feeds: {
      [action]: feed,
      [series ? "get_series_categories" : "get_vod_categories"]: [
        { category_id: "1", category_name: "Group A" },
        { category_id: "2", category_name: "Group B" },
      ],
    },
    beforeFeed: (name) => { if (name === action) loads++; },
  });
  const press = (key) => page.keyboard.press(key);
  const section = (name) => page.locator('[data-cmd=catalog-section][data-value="' + name + '"]');
  const grid = page.locator(".poster-grid > .tile");
  const values = () => grid.evaluateAll((els) => els.map((el) => Number(el.dataset.value.split(":")[1])));
  const active = () => page.evaluate(() => document.activeElement.dataset.value);
  await page.goto(origin);
  await chooseViewer(page);
  await page.waitForSelector(".result-row");
  await page.click('#navigation [data-value="' + view + '"]');
  await page.waitForSelector("#category-rail-0");
  const baseline = loads;
  const shortcuts = page.locator(".browse-shortcuts button");
  assert.equal(await shortcuts.count(), 2, "expose both genres without opening a dialog");
  assert.equal(await page.locator("#catalog-groups").count(), 1, "provider categories stay accessible alongside genres");
  assert.ok(await page.locator('[id^=category-rail-]').count() >= 4);
  await section("home").focus();
  await press("ArrowDown");
  assert.equal(await active(), "genre:Drama");
  await press("ArrowRight");
  assert.equal(await active(), "genre:Thriller");
  await press("Enter");
  assert.equal(await active(), prefix + 100);
  assert.match(await page.textContent(".catalog-total"), /30/);
  await section("latest").click();
  assert.ok((await values()).every((id) => id % 2 === 0));
  assert.equal(await active(), prefix + 158);
  await press("PageDown");
  assert.ok((await values()).every((id) => id % 2 === 0));
  await section("top-rated").click();
  assert.equal(await active(), prefix + 106);
  assert.match(await page.textContent(".collection-title"), /Thriller/);
  await page.click("#catalog-groups");
  await page.locator('#catalog-picker-options [data-value="Group B"]').click();
  assert.match(await page.textContent(".collection-title"), /Group B/);
  assert.match(await page.textContent(".catalog-total"), /20/);
  assert.ok((await values()).every((id) => (id - 100) % 3 === 0));
  await section("latest").click();
  assert.equal(await active(), prefix + 157);
  await press("Escape");
  assert.match(await page.textContent(".catalog-grid-header"), /Group B/);
  await press("Escape");
  await page.waitForSelector(".browse-shortcuts");
  await section("all").click();
  assert.match(await page.textContent(".catalog-total"), /60/);
  assert.equal(loads, baseline);
  assert.deepEqual(errors, []);
  await page.close();
  console.log(view, "genre shortcuts, provider groups, ranked pages and reset passed");
}

(async () => {
  const browser = await chromium.launch({ channel: process.env.BROWSER_CHANNEL });
  try {
    await checkPersonalRecommendations(browser);
    await checkPersonalRatings(browser, "movies");
    await checkPersonalRatings(browser, "series");
    await checkSparseTheme(browser);
    await checkLargePicker(browser);
    await checkShortcutNavigation(browser);
    await checkDiscovery(browser, "movies");
    await checkDiscovery(browser, "series");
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
