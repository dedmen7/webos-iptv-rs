// Run after the web build with Playwright available to Node.
const assert = require("node:assert/strict");
const { chromium } = require("playwright");
const { fixture, chooseViewer, origin } = require("./search.cjs");

const key = "f39a210b5d1ac46b:Movie:100";
const library = {
  positions: { [key]: 90 },
  recent: { [key]: { kind: "movie", id: "100", title: "Orbit" } },
};
const movies = "#navigation [data-value=movies]";
const settings = "#navigation [data-value=settings]";
const saved = '#continue-watching [data-value="Movie:100"]';
const movie = '.poster-grid [data-value="Movie:100"]';
const digits = async (page, value) => {
  for (const digit of value) await page.keyboard.press(digit);
};

async function failWrites(page, record) {
  await page.evaluate(record => {
    const normal = Storage.prototype.setItem;
    window.rejected = 0;
    window.allowWrites = () => { Storage.prototype.setItem = normal; };
    Storage.prototype.setItem = function (key, data) {
      if (key === record) {
        window.rejected++;
        throw new DOMException("storage full", "QuotaExceededError");
      }
      return normal.call(this, key, data);
    };
  }, record);
}

async function sourceIdentity(page) {
  async function check(expected) {
    await page.click(movies);
    await page.waitForSelector(movie);
    assert.equal(await page.locator(saved).count(), expected);
  }
  async function change(field, value) {
    await page.click(settings);
    await page.fill("#source-" + field, value);
    await page.click(".settings-save");
    await page.waitForSelector(".settings-save", { state: "hidden" });
  }
  await check(1);
  await page.click(movie);
  await page.click("[data-cmd=kids-allow]");
  await digits(page, "13571357");
  await page.waitForSelector("[data-cmd=kids-allow][aria-pressed=true]");
  await change("epg", origin + "/xmltv.php");
  await check(1);
  await change("pass", "changed");
  await page.reload();
  await page.click("#viewer-grid [data-value=together]");
  await digits(page, "1357");
  await check(1);
  await page.click(movie);
  assert.equal(await page.getAttribute("[data-cmd=kids-allow]", "aria-pressed"), "true");
  await change("user", "second");
  await check(0);
  await page.click(movie);
  assert.equal(await page.getAttribute("[data-cmd=kids-allow]", "aria-pressed"), "false");
}

async function settingsDraft(page) {
  await page.click(settings);
  const fields = { name: "Changed", epg: origin + "/xmltv.php", subdl: "sample" };
  for (const [field, value] of Object.entries(fields)) await page.fill("#source-" + field, value);
  for (const cmd of ["english-vod", "show-sports"]) {
    const toggle = page.locator("[data-cmd=" + cmd + "]");
    const before = await toggle.getAttribute("aria-pressed");
    await toggle.focus();
    await page.keyboard.press("Enter");
    assert.notEqual(await toggle.getAttribute("aria-pressed"), before);
    assert.ok(await toggle.evaluate(el => el === document.activeElement));
    for (const [field, value] of Object.entries(fields)) {
      assert.equal(await page.inputValue("#source-" + field), value, cmd + " resets " + field);
    }
  }
  await page.reload();
  await chooseViewer(page);
  await page.click(settings);
  assert.equal(await page.inputValue("#source-epg"), "", "switches must not commit a draft");
  assert.equal(await page.getAttribute("[data-cmd=english-vod]", "aria-pressed"), "false");
  assert.equal(await page.getAttribute("[data-cmd=show-sports]", "aria-pressed"), "true");
}

async function settingsQuota(page) {
  await page.click(settings);
  await failWrites(page, "iptv-rs.settings");
  await page.click("[data-cmd=english-vod]");
  assert.equal(await page.getAttribute("[data-cmd=english-vod]", "aria-pressed"), "true");
  assert.ok(await page.textContent("#notice"));
}

async function progressQuota(page) {
  await page.evaluate(() => {
    Object.defineProperties(HTMLMediaElement.prototype, {
      canPlayType: { value: () => "" },
      src: { get() { return this.fixtureUrl || ""; }, set(url) { this.fixtureUrl = url; } },
      currentSrc: { get() { return this.src; } },
      readyState: { get() { return 4; } },
      paused: { get() { return false; } },
      duration: { get() { return 6540; } },
      currentTime: { get() { return this.pos || 0; }, set(value) { this.pos = value; } },
      play: { value: async function () {
        await Promise.resolve();
        this.dispatchEvent(new Event("playing"));
      } },
      load: { value() {} },
    });
  });
  await page.click(movies);
  await page.click('.poster-grid [data-value="Movie:101"]');
  await page.click(".detail [data-cmd=watch]");
  await page.waitForSelector("#player-play:focus");
  await failWrites(page, "iptv-rs.library");
  await page.evaluate(() => {
    const video = document.querySelector("video");
    video.dispatchEvent(new Event("loadedmetadata"));
    video.currentTime = 1023;
    for (let i = 0; i < 20; i++) video.dispatchEvent(new Event("timeupdate"));
  });
  assert.ok(await page.evaluate(() => window.rejected > 0 && window.rejected <= 4));
  await page.click("#player-back");
  await page.click(".detail .back-button");
  await page.waitForSelector("#storage-warning");
  assert.equal(await page.locator("#storage-warning").count(), 1);
  await page.evaluate(() => window.allowWrites());
  await page.waitForSelector("#storage-warning", { state: "hidden", timeout: 8000 });
  await page.reload();
  await chooseViewer(page);
  await page.click(movies);
  await page.waitForSelector('#continue-watching [data-value="Movie:101"]');
  await page.click('.poster-grid [data-value="Movie:101"]');
  assert.match(await page.textContent("#resume-movie"), /17:03/);
}

async function retryLibrary(page) {
  const prior = await page.evaluate(() => {
    const saved = localStorage.getItem("iptv-rs.library");
    localStorage.setItem("iptv-rs.library", "unreadable");
    return saved;
  });
  await page.reload();
  await page.waitForSelector("#storage-retry:focus");
  const chooser = page.waitForEvent("filechooser");
  await page.click("#backup-import");
  await (await chooser).setFiles([]);
  await page.click("#phone-cancel");
  await page.waitForSelector("#storage-retry:focus");
  assert.equal(await page.evaluate(() => localStorage.getItem("iptv-rs.library")), "unreadable");
  await page.evaluate(saved => localStorage.setItem("iptv-rs.library", saved), prior);
  await page.keyboard.press("Enter");
  await chooseViewer(page);
  await page.click(movies);
  await page.waitForSelector(saved);
}

async function recovery(page) {
  await page.click(settings);
  const download = page.waitForEvent("download");
  await page.click("#backup-export");
  const file = await (await download).path();
  const code = await page.textContent("#phone-origin");
  await page.click("#phone-cancel");
  await page.click("[data-cmd=kids-setup]");
  await digits(page, "13571357");
  await page.waitForSelector("[data-cmd=kids-disable]");
  await page.evaluate(() => localStorage.setItem("iptv-rs.library", "unreadable"));
  await page.reload();
  await page.waitForSelector("#storage-retry:focus");
  assert.equal(await page.locator("#viewer-kids:visible").count(), 0);
  await page.keyboard.press("ArrowRight");
  await page.keyboard.press("Enter");
  await page.waitForSelector("#parent-pin");
  await digits(page, "2468");
  assert.ok(await page.isVisible("#parent-pin"));
  assert.equal(await page.isVisible("#phone-dialog"), false);
  await page.keyboard.press("Escape");
  assert.equal(await page.evaluate(() => localStorage.getItem("iptv-rs.library")), "unreadable");
  await page.click("#backup-import");
  const chooser = page.waitForEvent("filechooser");
  await digits(page, "1357");
  await (await chooser).setFiles(file);
  await page.fill("#backup-code", code);
  await page.keyboard.press("Enter");
  await page.waitForSelector("#phone-cancel:focus");
  const before = await page.evaluate(() => localStorage.getItem("iptv-rs.settings"));
  await failWrites(page, "iptv-rs.library");
  await page.click("#phone-confirm");
  assert.equal(await page.evaluate(() => localStorage.getItem("iptv-rs.library")), "unreadable");
  assert.equal(await page.evaluate(() => localStorage.getItem("iptv-rs.settings")), before);
  await page.evaluate(() => window.allowWrites());
  await page.click("#phone-confirm");
  await page.waitForSelector("#viewer-grid [data-value=together]:focus");
  assert.ok(await page.evaluate(() => Object.keys(localStorage)
    .some(k => k.startsWith("iptv-rs.recovery.") && localStorage.getItem(k).startsWith("sealed:"))));
  await page.keyboard.press("Enter");
  await page.waitForSelector("#parent-pin");
  await digits(page, "1357");
  await page.click(movies);
  await page.waitForSelector(saved);
}

(async () => {
  const browser = await chromium.launch({ channel: process.env.BROWSER_CHANNEL });
  try {
    for (const check of [sourceIdentity, settingsDraft, settingsQuota, progressQuota, retryLibrary, recovery]) {
      const { page, errors } = await fixture(browser, { library });
      try {
        await page.goto(origin);
        await chooseViewer(page);
        await check(page);
        assert.deepEqual(errors, []);
        console.log(check.name, "passed");
      } catch (error) {
        console.error(check.name, error);
        process.exitCode = 1;
      } finally {
        await page.close();
      }
    }
  } finally {
    await browser.close();
  }
})().catch(error => { console.error(error); process.exitCode = 1; });
