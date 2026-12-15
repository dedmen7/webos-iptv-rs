// Run against production bundles with isolated storage. See README for the fixture.
const { chromium } = require("playwright");
const fs = require("node:fs");
const path = require("node:path");
const http = require("node:http");
const assert = require("node:assert/strict");

const [clip, ...directories] = process.argv.slice(2);
if (!clip || !directories.length) throw Error("Pass a fast-start MP4 and one or more dist directories");
const video = fs.readFileSync(clip);
const count = 10000;
const runs = Number(process.env.RUNS || 15);
const types = { ".html":"text/html", ".js":"text/javascript", ".css":"text/css", ".png":"image/png", ".svg":"image/svg+xml", ".json":"application/json" };
let playlist;
let root;
const server = http.createServer((req, res) => {
  const url = new URL(req.url, "http://localhost");
  if (url.pathname === "/list.m3u") {
    res.writeHead(200, {"Content-Type":"audio/x-mpegurl"});
    return res.end(playlist);
  }
  if (/^\/watch\/\d+$/.test(url.pathname)) {
    const range = /^bytes=(\d+)-(\d*)$/.exec(req.headers.range || "");
    const start = range ? Number(range[1]) : 0;
    const end = range && range[2] ? Math.min(Number(range[2]), video.length - 1) : video.length - 1;
    const headers = { "Content-Type":"video/mp4", "Accept-Ranges":"bytes", "Content-Length":end-start+1 };
    if (range) headers["Content-Range"] = `bytes ${start}-${end}/${video.length}`;
    res.writeHead(range ? 206 : 200, headers);
    return res.end(video.subarray(start, end+1));
  }
  const file = path.resolve(root, "." + (url.pathname === "/" ? "/index.html" : url.pathname));
  if (!file.startsWith(root+path.sep) || !fs.statSync(file, {throwIfNoEntry:false})?.isFile()) {
    res.writeHead(404);
    return res.end();
  }
  res.writeHead(200, {"Content-Type":types[path.extname(file)] || "application/octet-stream"});
  fs.createReadStream(file).pipe(res);
});

async function measure(browser, origin, directory) {
  root = path.resolve(directory);
  const isLegacy = !fs.existsSync(path.join(root, "player.js"));
  const page = await browser.newPage({viewport:{width:1920,height:1080}, locale:"en-US"});
  try {
    page.setDefaultTimeout(10000);
    await page.route("**/*", route => new URL(route.request().url()).origin === origin ? route.continue() : route.abort());
    await page.addInitScript(legacy => {
      const url = location.origin + "/list.m3u";
      if (legacy) localStorage.setItem("iptv_playlists", JSON.stringify([{id:"p1",name:"Test",url}]));
      else localStorage.setItem("iptv-rs.settings", JSON.stringify({source:{playlist:url}}));
      const selector = legacy ? ".channel-main .channel-item" : ".result-row";
      const observer = new MutationObserver(() => {
        const profile = document.querySelector('#viewer-screen:not([hidden]) [data-value="together"]');
        if (profile) { profile.click(); return; }
        const row = document.querySelector(selector);
        if (!row || !row.offsetWidth || !row.textContent.includes("Station 00001")) return;
        observer.disconnect();
        requestAnimationFrame(() => { window.listReady = performance.now(); });
      });
      observer.observe(document, {childList:true, subtree:true, attributes:true, attributeFilter:["hidden","data-ready"]});
      document.addEventListener("click", e => {
        if (!e.target.closest(selector)) return;
        const video = document.querySelector(legacy ? "#video-player" : "#video");
        const start = performance.now();
        video.requestVideoFrameCallback(() => {
          if (new URL(video.currentSrc).pathname === "/watch/1" && video.videoWidth === 640) {
            window.firstPicture = performance.now() - start;
          }
        });
      }, true);
    }, isLegacy);
    await page.goto(origin);
    await page.waitForFunction(() => window.listReady > 0);
    const row = page.locator(isLegacy ? ".channel-main .channel-item" : ".result-row").first();
    await row.click();
    await page.waitForFunction(() => window.firstPicture > 0);
    return await page.evaluate(() => [window.listReady, window.firstPicture]);
  } catch (error) {
    console.error(directory, await page.evaluate(() => [document.body.innerText.slice(0,200), window.listReady, ...Array.from(document.querySelectorAll("video"), v=>[v.readyState,v.error?.code])]));
    throw error;
  } finally { await page.close(); }
}

(async () => {
  const browser = await chromium.launch({channel:process.env.BROWSER_CHANNEL});
  try {
    await new Promise(resolve => server.listen(0, "127.0.0.1", resolve));
    const origin = "http://127.0.0.1:" + server.address().port;
    playlist = "#EXTM3U\n" + Array.from({length:count}, (_,i) => `#EXTINF:-1 tvg-id="ch${i+1}" group-title="Group A",Station ${String(i+1).padStart(5,"0")}\n${origin}/watch/${i+1}\n`).join("");
    const results = directories.map(() => []);
    console.log("Chromium", browser.version(), "channels",count, "runs", runs);
    for (let i=0; i<=runs; ++i) {
      for (let j=0; j<directories.length; ++j) {
        const index = (i+j)%directories.length;
        const sample = await measure(browser,origin,directories[index]);
        assert.ok(sample.every(x => Number.isFinite(x) && x>0));
        if (i) results[index].push(sample);
      }
    }
    const percentile = (samples, p) => Math.round(samples.sort((a,b) => a-b)[Math.ceil(samples.length*p)-1]);
    results.forEach((rows,i) => console.log(path.basename(path.resolve(directories[i],"..")), JSON.stringify({
      list:[0.5,0.9].map(p=>percentile(rows.map(r=>r[0]),p)),
      firstPicture:[0.5,0.9].map(p=>percentile(rows.map(r=>r[1]),p)),
      samples: rows.map(row=>row.map(Math.round)),
    })));
  } finally { server.close(); await browser.close(); }
})().catch(err => {console.error(err); process.exitCode = 1;});
