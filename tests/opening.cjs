// Fresh playback only. Exercise the packaged app without a provider or a television.
const assert = require("node:assert/strict");
const { chromium } = require("playwright");
const { fixture, chooseViewer, origin } = require("./search.cjs");
const { feeds } = require("./family.cjs");

async function openTitle(page, episode) {
  await page.goto(origin);
  await chooseViewer(page);
  await page.click('#navigation [data-value=' + (episode ? "series" : "movies") + ']');
  await page.click('.poster-grid [data-value="' + (episode ? "Series:200" : "Movie:100") + '"]');
  await page.click(episode ? "[data-cmd=series-start]" : "[data-cmd=watch]");
  await page.waitForSelector("#player:visible");
}

async function simulated(browser, {episode, captions, frames, locale, scenario}) {
  const { page, errors } = await fixture(browser, {
    feeds, locale, settings: captions ? { subdl: "fixture" } : {},
  });
  try {
    await page.setViewportSize({ width: 1920, height: 1080 });
    await page.addInitScript(({withFrames, blocked}) => {
      window.webOSSystem = {};
      let url = "", position = 0, ready = 0, width = 0, paused = true;
      const callbacks = new Map();
      let sequence = 0;
      window.decoder = {
        opens: 0, plays: 0, seeks: 0,
        emit(event, time, level, size = 1920) {
          ready = level;
          width = size;
          position = time;
          const v = document.querySelector("#video");
          v.dispatchEvent(new Event(event));
          if (event === "frame") {
            const current = [...callbacks.values()];
            callbacks.clear();
            current.forEach(fn => fn(performance.now(), { mediaTime: time }));
          }
        },
      };
      Object.defineProperties(HTMLMediaElement.prototype, {
        audioTracks: {value:Object.assign(new EventTarget(), {length:0})},
        src: {get: () => url, set(value) { url = value; decoder.opens++; }},
        currentSrc: {get: () => url},
        currentTime: {get: () => position, set(value) { position = value; decoder.seeks++; }},
        readyState: {get: () => ready},
        duration: {get: () => 1200},
        paused: {get: () => paused},
        play: {value: async () => {
          decoder.plays++;
          if (blocked) throw new DOMException("Blocked", "NotAllowedError");
          paused = false;
        }},
        pause: {value: () => { paused = true; }},
        load: {value: () => {}},
      });
      Object.defineProperties(HTMLVideoElement.prototype, {
        videoWidth: {get: () => width}, videoHeight: {get: () => width ? 1080 : 0},
        requestVideoFrameCallback: {value: withFrames ? fn => { callbacks.set(++sequence, fn); return sequence; } : undefined},
        cancelVideoFrameCallback: {value: withFrames ? id => callbacks.delete(id) : undefined},
      });
    }, {withFrames:frames, blocked:scenario === "blocked"});
    await openTitle(page, episode);
    const cover = page.locator("#vod-loading");
    const emit = (...args) => page.evaluate(args => decoder.emit(...args), args);
    const covered = async () => {
      assert.ok(await cover.isVisible(), "keep the opening covered");
      assert.ok(await cover.evaluate(node => {
        const style = getComputedStyle(node), box = node.getBoundingClientRect();
        return Number(style.zIndex) > 0 && style.opacity === "1" && /^rgb\(/.test(style.backgroundColor) &&
          box.width === innerWidth && box.height === innerHeight;
      }), "the loading screen must cover the video and the playback controls");
      assert.equal(await cover.locator("button").count(), 0, "playback starts automatically");
    };
    if (scenario === "blocked") {
      await page.waitForSelector("#player-notice:not(:empty)");
      assert.ok(await cover.isHidden(), "a playback error must not be hidden behind the loader");
      await page.waitForSelector("#player-play:focus");
      assert.deepEqual(errors, []);
      return;
    }
    await covered();
    if (captions) {
      assert.equal(await page.evaluate(() => decoder.plays), 0);
      await page.waitForSelector("#vod-loading[data-preparing]:focus");
      await page.keyboard.press("Enter");
    }
    await page.waitForFunction(() => decoder.plays === 1);
    await emit("loadedmetadata", 0, 1);
    if (scenario === "back") {
      await emit("playing", 0, 4);
      await emit("frame", 0, 4);
      await page.keyboard.press("Escape");
      await page.waitForSelector("#player", {state:"hidden", timeout:1000});
      await emit("frame", .04, 4);
      assert.ok(await cover.isHidden(), "a late frame must not bring back a canceled title");
      assert.deepEqual(errors, []);
      return;
    }
    await emit("playing", 0, 4, 0);
    await page.waitForTimeout(140);
    await covered();
    if (scenario === "audio-only") {
      await emit("timeupdate", .14, 4, 0);
      await page.evaluate(() => {
        const now = performance.now.bind(performance);
        performance.now = () => now() + 20000;
      });
      await emit("timeupdate", 20, 4, 0);
      await cover.waitFor({state:"hidden", timeout:2200});
      await page.waitForSelector("#player-notice:not(:empty)", {timeout:800});
      assert.equal(await page.evaluate(() => document.querySelector("#video").paused), true);
      assert.deepEqual(errors, []);
      return;
    }
    await emit("resize", 0, 4);
    await emit("frame", 0, 4);
    await emit("waiting", 0, 2);
    await page.waitForTimeout(120);
    await covered();
    await emit("playing", 0, 4);
    await page.waitForTimeout(90);
    await covered();
    if (scenario === "pause") {
      await emit("frame", 0, 4);
      await page.keyboard.press("MediaPlayPause");
      await emit("pause", 0, 4);
      await page.waitForSelector("#vod-loading[data-paused]", {timeout:600});
      assert.equal(await cover.evaluate(node => getComputedStyle(node).zIndex), "auto");
      await page.keyboard.press("MediaPlayPause");
      await emit("playing", 0, 4);
      assert.equal(await cover.getAttribute("data-paused"), null);
    }
    if (scenario === "stalled-frame") {
      await emit("frame", 0, 4);
      for (let i = 1; i <= 6; i++) {
        await page.waitForTimeout(80);
        await emit("timeupdate", i * .08, 4);
      }
      await covered();
    }
    if (scenario === "audio") {
      await emit("frame", 0, 4);
      await emit("frame", 0, 4);
      await page.waitForTimeout(80);
      const selected = await page.evaluate(() => {
        const tracks = document.querySelector("#video").audioTracks;
        Object.assign(tracks, {
          0:{label:"Track 1", enabled:true},
          1:{label:"Track 2", language:"English", enabled:false}, length:2,
        });
        tracks.dispatchEvent(new Event("addtrack"));
        return [tracks[0].enabled, tracks[1].enabled];
      });
      assert.deepEqual(selected, [false,true]);
      await emit("frame", .04, 4);
      await covered();
    }
    if (scenario === "disable") {
      await page.click("#player-subs");
      await page.click("#subtitle-panel [data-cmd=track-off]");
      await page.keyboard.press("Escape");
      await page.waitForSelector("#subtitle-panel", {state:"hidden"});
      assert.ok(await cover.isVisible(), "choosing a track is independent of video readiness");
    }
    if (frames && !scenario) {
      await emit("frame", 0, 4);
      await emit("frame", 7, 4);
      await covered();
      await emit("resize", 0, 4);
    }
    for (let frame = 1; frame <= 5; frame++) {
      await emit("frame", frame / 25, 4);
      await page.waitForTimeout(40);
    }
    await cover.waitFor({state:"hidden", timeout:600});
    await emit("waiting", .2, 2);
    await emit("playing", .2, 4);
    assert.ok(await cover.isHidden(), "a second playing event must not flash the loader again");
    assert.deepEqual(await page.evaluate(() => [decoder.opens, decoder.plays, decoder.seeks]),
      [1, scenario === "pause" ? 2 : 1, 0]);
    await page.click("#player-back");
    await page.waitForSelector("#player", {state:"hidden"});
    assert.deepEqual(errors, []);
  } finally { await page.close(); }
}

(async () => {
  const browser = await chromium.launch();
  try {
    await simulated(browser, {episode:true, captions:false, frames:true, locale:"nl"});
    await simulated(browser, {episode:false, captions:true, frames:false, locale:"en"});
    await simulated(browser, {episode:true, captions:false, frames:true, locale:"fr", scenario:"back"});
    await simulated(browser, {episode:false, captions:false, frames:true, locale:"de", scenario:"blocked"});
    for (const scenario of ["disable", "pause", "stalled-frame", "audio-only", "audio"]) {
      await simulated(browser, {episode:true, captions:false, frames:true, locale:"nl", scenario});
    }
    console.log("Fresh playback covers early frame changes and opens the source once.");
  } finally { await browser.close(); }
})().catch(error => { console.error(error); process.exitCode = 1; });
