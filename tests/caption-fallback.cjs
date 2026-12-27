const assert = require("node:assert/strict");
const { chromium } = require("playwright");
const { setup, feeds } = require("./family.cjs");
const { chooseViewer, origin } = require("./search.cjs");

const track = (id, language = "en") => ({
  title: "Track " + id + (language === "en" ? " CC" : ""),
  language,
  url: origin + "/subtitle/" + id,
});

async function play(page) {
  await page.click("#navigation [data-value=movies]");
  await page.click('.poster-grid [data-value="Movie:100"]');
  await page.waitForSelector(".detail .plot");
  await page.click("[data-cmd=watch]");
  await page.waitForSelector("#player-play:focus");
}

async function expectCue(page, id) {
  await page.waitForFunction(expected => {
    const showing = Array.from(document.querySelector("#video").textTracks)
      .filter(track => track.mode === "showing");
    return showing.length === 1 && showing[0].cues?.[0]?.text === expected;
  }, "Line " + id);
}

async function withCaptions(browser, subtitles, check) {
  const { page, errors } = await setup(browser, {
    feeds: { ...feeds, get_vod_info: { info: { plot: "A test story.", subtitles } } },
  });
  const downloads = [];
  try {
    await page.route("**/subtitle/*", route => {
      const id = new URL(route.request().url()).pathname.split("/").pop();
      const broken = id === "A" && !downloads.includes(id);
      downloads.push(id);
      if (id === "rapid") return route.fulfill({contentType:"text/plain",body:
        Array.from({length:15},(_,i)=>String(i+1)+"\n00:40:"+String(i+10)+",000 --> 00:40:"+String(i+11)+",000\nLine "+id+"\n").join("\n")});
      const body = broken
        ? "Invalid subtitle data"
        : "1\n00:40:00,000 --> 00:40:20,000\nLine " + id + "\n";
      return route.fulfill({ contentType: "text/plain", body });
    });
    await play(page);
    await check(page, downloads);
    assert.deepEqual(errors, []);
  } finally {
    await page.close();
  }
}

async function fallback(browser, language) {
  await withCaptions(browser, [track("A"), track("B", language)], async (page, downloads) => {
    assert.deepEqual(downloads, ["A", "B"], "an unreadable CC file should fall back to " + language);
    await expectCue(page, "B");
  });
}

async function cooldown(browser, elapsedMinutes) {
  const subtitles = [track("A")];
  await withCaptions(browser, subtitles, async (page, downloads) => {
    assert.deepEqual(downloads, ["A"]);
    assert.equal(await page.locator("track[data-online]").count(), 0);
    await page.click("#player-back");
    await page.waitForSelector("#resume-movie");

    // Add the alternative only after the first playback so a saved selection cannot mask a retry.
    subtitles.push(track("B"));
    await page.reload();
    await chooseViewer(page);
    await page.evaluate(minutes => {
      const now = Date.now;
      Date.now = () => now() + minutes * 60_000;
    }, elapsedMinutes);
    await play(page);
    if (elapsedMinutes >= 24 * 60) {
      assert.deepEqual(downloads, ["A", "A"], "retry the first choice after 24 hours");
      await expectCue(page, "A");
      return;
    }
    assert.deepEqual(downloads, ["A", "B"], "skip the invalid file for a day, including after reload");
    await expectCue(page, "B");
    await page.click("#player-subs");
    await page.waitForSelector("#subtitle-results [aria-pressed=true]:focus");
    await page.keyboard.press("Enter");
    await page.waitForSelector("#subtitle-versions [aria-pressed=true]:focus");
    await page.keyboard.press("ArrowDown");
    assert.match(await page.textContent("#subtitle-versions button:focus"), /Track A CC/);
    await page.keyboard.press("Enter");
    await expectCue(page, "A");
    assert.deepEqual(downloads, ["A", "B", "A"], "manual selection should retry the repaired file immediately");
  });
}

async function rapid(browser) {
  await withCaptions(browser,[track("rapid")],async (page,downloads)=>{
    await expectCue(page,"rapid");
    await page.evaluate(()=>{
      const video=document.querySelector("#video");
      const el=video.querySelector("track[data-online]");
      window.firstRapid=el.track;
      window.rapidSource=el.src;
      Object.defineProperty(firstRapid,"activeCues",{get:()=>[]});
      video.currentTime=2412.5;
      const timer=setInterval(()=>{
        if(video.currentTime>=2421) return clearInterval(timer);
        video.currentTime+=1;
        video.dispatchEvent(new Event("timeupdate"));
      },1000);
    });
    await page.waitForFunction(()=>{
      const el=document.querySelector("track[data-online]");
      return el && el.track!==firstRapid && el.src===rapidSource && el.readyState===2;
    });
    assert.equal(await page.locator("track[data-online]").count(),1);
    assert.deepEqual(downloads,["rapid"]);
  });
}

(async () => {
  const browser = await chromium.launch({ channel: process.env.BROWSER_CHANNEL });
  try {
    await rapid(browser);
    await cooldown(browser, 24 * 60 - 1);
    await cooldown(browser, 24 * 60 + 1);
    await fallback(browser, "en");
    await fallback(browser, "nl");
    console.log("Caption fallback, manual retry and cooldown expiry passed");
  } finally {
    await browser.close();
  }
})().catch(error => {
  console.error(error);
  process.exitCode = 1;
});
