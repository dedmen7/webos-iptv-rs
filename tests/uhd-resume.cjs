// After the web build: BROWSER_CHANNEL=chrome node tests/uhd-resume.cjs
// Pass --baseline to collect timings from an older bundle without enforcing the new startup budget.
const assert = require("node:assert/strict");
const { execFileSync } = require("node:child_process");
const fs = require("node:fs");
const os = require("node:os");
const path = require("node:path");
const { setTimeout: wait } = require("node:timers/promises");
const { chromium, webkit } = require("playwright");
const { fixture, chooseViewer, origin } = require("./search.cjs");

const baseline = process.argv.includes("--baseline");
const webkitHevc = process.argv.includes("--webkit-hevc");
const target = 20.375;
const key = "f39a210b5d1ac46b:Movie:100";
const sidecar = origin + "/track.srt";

function makeClip() {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), "sierus-uhd-"));
  const file = path.join(dir, "timing.mp4");
  try {
    // A small fast-start clip isolates response latency from throughput.
    const codecs = webkitHevc
      ? ["-c:v", "libx265", "-tag:v", "hvc1", "-x265-params", "pools=2:frame-threads=2:log-level=error",
         "-c:a", "ac3", "-ac", "6", "-b:a", "384k"]
      : ["-c:v", "libx264", "-c:a", "aac", "-b:a", "96k"];
    execFileSync(process.env.FFMPEG || "ffmpeg", [
      "-hide_banner", "-loglevel", "error", "-nostdin",
      "-f", "lavfi", "-i", "color=c=navy:size=3840x2160:rate=8",
      "-f", "lavfi", "-i", "sine=frequency=250:sample_rate=44100",
      "-t", "45", "-preset", "ultrafast", "-crf", "30", "-pix_fmt", "yuv420p",
      "-g", "16", ...codecs, "-movflags", "+faststart", "-threads", "3", file,
    ]);
    return fs.readFileSync(file);
  } finally {
    fs.rmSync(dir, { recursive: true, force: true });
  }
}

function serveClip(route, bytes) {
  const range = /^bytes=(\d+)-(\d*)$/.exec(route.request().headers().range || "");
  const start = range ? Number(range[1]) : 0;
  const end = range?.[2] ? Math.min(Number(range[2]), bytes.length - 1) : bytes.length - 1;
  if (start > end) return route.fulfill({ status: 416 });
  const headers = { "Accept-Ranges": "bytes", "Cache-Control": "no-store", "Content-Type": "video/mp4" };
  if (range) headers["Content-Range"] = `bytes ${start}-${end}/${bytes.length}`;
  return route.fulfill({ status: range ? 206 : 200, headers, body: bytes.subarray(start, end + 1) });
}

async function measure(browser, bytes, { delay, title = "Orbit 4K", cc = true }) {
  const { page, errors } = await fixture(browser, {
    feeds: { get_vod_streams: [{ stream_id: 100, category_id: "1", name: title, container_extension: "mp4" }] },
    library: {
      positions: { [key]: target },
      recent: { [key]: {
        kind: "movie", id: "100", title, extension: "mp4",
        sidecars: cc ? [{ name: "Track 1 CC", lang: "en", url: sidecar }] : [],
      } },
      episode_subtitles: { [key]: cc ? { external: {
        subtitle: { name: "Track 1 CC", language: "english", cc: true, download: { sidecar } },
        timing: { offset: 0.25, auto: false, manual_choice: false },
      } } : "off" },
    },
  });
  let requests = 0, captions = 0;
  try {
    if (webkitHevc) {
      // WebKit sends local caption blobs through the fixture's network interceptor.
      await page.route(url => url.protocol === "blob:" && url.origin === origin, route => route.continue());
    }
    await page.route(origin + "/movie/**/*.mp4", async route => {
      const request = route.request();
      // WebKit probes bytes 0 and 1 before making its first content request.
      if (webkitHevc ? request.headers().range !== "bytes=0-1" : request.resourceType() === "media") {
        requests++;
        await wait(delay, undefined, { ref: false });
      }
      if (!page.isClosed()) await serveClip(route, bytes);
    });
    await page.route(sidecar, route => {
      captions++;
      return route.fulfill({ contentType: "text/plain", body: "1\n00:00:19,000 --> 00:00:26,000\nLine 1\n" });
    });
    await page.addInitScript(() => { window.webOSSystem = {}; });
    await page.goto(origin);
    await chooseViewer(page);
    await page.click('#navigation [data-value=movies]');
    const selector = "#continue-watching [data-cmd=continue-item]";
    await page.locator(selector).waitFor();
    const result = await page.evaluate(async ({ selector, target, limit }) => {
      // The catalog can replace a cached tile between resolving a locator and dispatching its click.
      const button = document.querySelector(selector);
      const video = document.querySelector("video");
      const start = performance.now();
      const elapsed = () => Math.round(performance.now() - start);
      let first = null, advanced = null;
      const stalls = [];
      video.addEventListener("stalled", () => stalls.push(elapsed()));
      // During a pending seek, currentTime can report the target before any frame is decoded.
      function frame(_, { mediaTime }) {
        if (mediaTime >= target && !first) first = { ms: elapsed(), mediaTime };
        if (first && mediaTime >= first.mediaTime + 1) {
          advanced = { ms: elapsed(), mediaTime };
          return;
        }
        video.requestVideoFrameCallback(frame);
      }
      video.requestVideoFrameCallback(frame);
      button.click();
      while (!advanced && elapsed() < limit) {
        if (video.error || (stalls.length && !video.currentSrc && !video.querySelector("source") && !video.src)) break;
        await new Promise(resolve => setTimeout(resolve, 50));
      }
      const track = video.querySelector("track[data-online]")?.track;
      return {
        stalls, first, advanced, width: video.videoWidth, height: video.videoHeight,
        playing: !!advanced && !video.paused && !video.seeking && !video.error && !video.muted,
        cue: track?.activeCues?.[0]?.text ?? null,
        enabledAudio: video.audioTracks && Array.from(video.audioTracks).filter(item => item.enabled).length,
      };
    }, { selector, target, limit: baseline ? 51000 : delay + 7000 });
    assert.deepEqual(errors, []);
    return { title, delay, cc, requests, captions, ...result };
  } finally {
    await page.close();
  }
}

function verify(sample) {
  const { delay, cc, requests, captions, stalls, first, advanced, width, height, playing, cue } = sample;
  if (delay >= 6000) assert.ok(stalls.length, "exercise the browser's real stalled event");
  assert.equal(requests, 1, `${sample.title}, ${delay} ms, CC ${cc}: keep the original request`);
  assert.ok(first && first.ms >= delay && first.ms < delay + 3000, "reach the saved frame without extra startup delays");
  assert.ok(first.mediaTime <= target + 0.5, "do not skip past the saved position");
  assert.ok(advanced && advanced.ms - first.ms < 3000 && advanced.mediaTime < first.mediaTime + 2 && playing,
    "advance one second after the resume frame without a second jump");
  assert.deepEqual([width, height], [3840, 2160]);
  if (webkitHevc) assert.equal(sample.enabledAudio, 1, "select the AC-3 track");
  assert.equal(captions, Number(cc));
  assert.equal(cue, cc ? "Line 1" : null);
}

(async () => {
  const bytes = makeClip();
  const browser = webkitHevc ? await webkit.launch() : await chromium.launch({ channel: process.env.BROWSER_CHANNEL });
  try {
    const samples = [];
    const cases = [{ delay: 500 }, { delay: 6000, title: "Orbit" }, { delay: 6000 },
      { delay: 6000, cc: false }, { delay: 14000 }];
    for (const test of webkitHevc ? cases.slice(0, 1) : cases) {
      const sample = await measure(browser, bytes, test);
      console.log(JSON.stringify(sample));
      samples.push(sample);
    }
    for (const sample of samples) {
      if (!baseline || sample.delay === 500) verify(sample);
    }
  } finally {
    await browser.close();
  }
})().catch(error => {
  console.error(error);
  process.exitCode = 1;
});
