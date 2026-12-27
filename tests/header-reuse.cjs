const assert = require("node:assert/strict");
const { chromium } = require("playwright");
const { chooseViewer, editionFile, fixture, origin } = require("./search.cjs");

async function checkHeader({ browser, selected, text = false, panel = false, pendingAlternative = false }) {
  const filmKey = "f39a210b5d1ac46b:Movie:100";
  const track = origin + "/track.srt";
  const movies = [100, 101].map(stream_id => ({
    stream_id, name: stream_id === 100 ? "Orbit 4K" : "Orbit", year: "2025",
    category_id: "1", container_extension: "mkv",
  }));
  const { page, errors } = await fixture(browser, {
    feeds: { get_vod_streams: movies },
    library: {
      positions: { [filmKey]: 40 },
      recent: { [filmKey]: { kind: "movie", id: "100", title: movies[0].name, extension: "mkv" } },
      episode_subtitles: { [filmKey]: { external: {
        subtitle: { name: "Track 1", language: "english", cc: true, download: { sidecar: track } },
        timing: { offset: 0.25, auto: false, manual_choice: false },
      } } },
    },
  });
  const reads = [];
  let embedded = false;
  try {
    await page.route("**/*.mkv", route => {
      if (route.request().resourceType() === "media") return route.abort();
      const id = route.request().url().endsWith("/100.mkv") ? 100 : 101;
      const dolby = id === selected;
      const file = editionFile(dolby, dolby ? 3840 : 1920);
      // Replacing an equal-length codec ID keeps all Matroska offsets intact.
      if (embedded && id === selected) file.write("S_TEXT/ASS", file.indexOf("S_HDMV/PGS"));
      const [, start, end] = route.request().headers().range.match(/^bytes=(\d+)-(\d+)$/).map(Number);
      reads.push([id, start]);
      if (pendingAlternative && id === 101) return;
      return route.fulfill({ status: 206, headers: { "Content-Range": `bytes ${start}-${end}/${file.length}` },
        body: file.subarray(start, end + 1) });
    });
    await page.route(track, route => route.fulfill({ body: "1\n00:00:40,000 --> 00:00:43,000\nLine 1\n" }));
    const open = async () => {
      await page.goto(origin);
      await chooseViewer(page);
      await page.click('#navigation [data-value=movies]');
      await page.evaluate(() => {
        window.webOSSystem = {};
        window.sierusResume = (_, url, position) => {
          window.result = [url.split("/").pop(), position];
          return true;
        };
        HTMLMediaElement.prototype.play = async function() {};
      });
    };
    if (text) {
      await open();
      await page.click("#continue-watching [data-cmd=continue-item]");
      await page.waitForFunction(() => window.result);
      assert.deepEqual(reads.splice(0), [[100, 0]]);
      embedded = true;
    }
    await open();
    await page.click('[data-cmd="catalog-section"][data-value="all"]');
    const pending = pendingAlternative && page.waitForRequest("**/101.mkv");
    await page.locator('.poster-grid [data-value="Movie:100"]').first().click();
    if (pending) {
      await pending;
      assert.equal(await page.evaluate(() => localStorage.getItem("iptv-rs.presentation-recent")), null);
    } else {
      await page.waitForFunction(() => !!localStorage.getItem("iptv-rs.presentation-recent"));
    }
    assert.deepEqual(reads.splice(0), [[100, 0], [101, 0]]);
    await page.click(panel ? ".detail [data-cmd=watch-subtitles]" : ".detail [data-cmd=watch]");
    await page.waitForFunction(() => window.result);
    assert.deepEqual(await page.evaluate(() => window.result), [selected + ".mkv", 40000]);
    if (pendingAlternative) {
      assert.deepEqual(reads, [], "the original header is reusable while another edition is still loading");
    } else if (text) {
      assert.deepEqual(reads, [[selected, 0], [selected, 65536]], "a replaced file needs a fresh subtitle fingerprint");
    } else if (panel) {
      assert.deepEqual(reads, [[selected, 0]], "explicit track selection rechecks the file");
    } else {
      assert.deepEqual(reads, [], "reuse the chosen edition's audio without fetching the same header twice");
    }
    assert.deepEqual(errors, []);
  } finally { await page.close(); }
}

async function retryUnavailableHeader(browser) {
  const key = "f39a210b5d1ac46b:Movie:100";
  const {page, errors} = await fixture(browser, {
    feeds: {get_vod_streams:[{stream_id:100, name:"Orbit 4K", category_id:"1", container_extension:"mkv"}]},
    library: {
      positions:{[key]:40},
      recent:{[key]:{kind:"movie",id:"100",title:"Orbit 4K",extension:"mkv"}},
      episode_subtitles:{[key]:{external:{
        subtitle:{name:"Track 1",language:"english",cc:true,download:{sidecar:origin+"/track.srt"}},
        timing:{offset:.25,auto:true,manual_choice:false},
      }}},
    },
  });
  let probes = 0;
  try {
    await page.route("**/*.mkv", route => {
      probes++;
      return route.fulfill({status:503,body:"Unavailable"});
    });
    await page.route("**/track.srt", route => route.fulfill({body:"1\n00:00:40,000 --> 00:00:43,000\nLine 1\n"}));
    await page.goto(origin);
    await chooseViewer(page);
    await page.click('#navigation [data-value=movies]');
    await page.evaluate(() => {
      window.webOSSystem = {};
      window.starts = [];
      window.sierusResume = (_, __, position) => { starts.push(position); return true; };
      HTMLMediaElement.prototype.play = async function() {};
    });
    for (let run = 1; run <= 3; run++) {
      if (run === 3) await page.evaluate(() => { const now = Date.now(); Date.now = () => now + 180000; });
      await page.click("#continue-watching [data-cmd=continue-item]");
      await page.waitForFunction(count => starts.length === count, run, {timeout:3000});
      assert.equal(probes, run === 3 ? 2 : 1, "skip a failed header on immediate resume and retry after expiry");
      await page.keyboard.press("Escape");
      await page.waitForSelector("#player", {state:"hidden",timeout:1000});
    }
    assert.deepEqual(await page.evaluate(() => starts), [40000,40000,40000]);
    assert.deepEqual(errors, []);
  } finally { await page.close(); }
}

(async () => {
  const browser = await chromium.launch({ channel: process.env.BROWSER_CHANNEL });
  try {
    await retryUnavailableHeader(browser);
    await checkHeader({ browser, selected: 100, panel: true });
    await checkHeader({ browser, selected: 100 });
    await checkHeader({ browser, selected: 101 });
    await checkHeader({ browser, selected: 100, text: true });
    await checkHeader({ browser, selected: 100, pendingAlternative: true });
    console.log("MKV header reuse passed");
  } finally { await browser.close(); }
})().catch(error => {
  console.error(error);
  process.exitCode = 1;
});
