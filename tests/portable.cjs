// Extracted builds on loopback. The Tizen bridge is a test double. Media decoding is real.
const assert = require("node:assert/strict");
const http = require("node:http");
const path = require("node:path");
const fs = require("node:fs");
const playwright = require("playwright");

const [directory, fixtures, engine = "chromium"] = process.argv.slice(2);
const tizen = fs.existsSync(path.join(directory,"config.xml"));
const mime = {html:"text/html",js:"text/javascript",svg:"image/svg+xml",css:"text/css",png:"image/png",
  m3u8:"application/vnd.apple.mpegurl",ts:"video/mp2t",mp4:"video/mp4",webmanifest:"application/manifest+json"};
let audioSegments = 0;
const server = http.createServer((req, res) => {
  const name = new URL(req.url,"http://localhost").pathname.slice(1) || "index.html";
  if (name === "list.m3u") {
    res.writeHead(200, {"Content-Type":"audio/x-mpegurl"});
    return res.end("#EXTM3U\n#EXTINF:-1,Station A\ntest.m3u8\n#EXTINF:-1,Station B\nsample.mp4\n");
  }
  if (/^sound\d+\.ts$/.test(name)) ++audioSegments;
  const file = path.join(/^((?:test|image|sound)\d*\.(m3u8|ts)|sample\.mp4)$/.test(name) ? fixtures : directory, name);
  if (!/^[\w.-]+$/.test(name) || !fs.statSync(file, {throwIfNoEntry:false})?.isFile()) {
    res.writeHead(404);
    return res.end();
  }
  const data = fs.readFileSync(file);
  const bytes = /^bytes=(\d+)-(\d*)$/.exec(req.headers.range || "");
  const start = bytes ? Number(bytes[1]) : 0;
  const end = bytes && bytes[2] ? Math.min(Number(bytes[2]),data.length-1) : data.length-1;
  const headers = {"Content-Type":mime[name.split(".").pop()] || "application/octet-stream",
    "Accept-Ranges":"bytes","Content-Length":end-start+1};
  if (bytes) headers["Content-Range"] = `bytes ${start}-${end}/${data.length}`;
  res.writeHead(bytes ? 206 : 200,headers);
  res.end(data.subarray(start,end+1));
});

(async () => {
  const browser = await playwright[engine].launch(engine === "chromium" ? {channel:process.env.BROWSER_CHANNEL} : {});
  const page = await browser.newPage({viewport:{width:1920,height:1080},locale:"nl"});
  const errors = [];
  page.on("pageerror", e => errors.push(e.message));
  page.setDefaultTimeout(11000);
  try {
    await new Promise(resolve => server.listen(0,"127.0.0.1",resolve));
    const origin = "http://127.0.0.1:" + server.address().port;
    await page.addInitScript(samsung => {
      if (!localStorage.getItem("iptv-rs.settings")) {
        localStorage.setItem("iptv-rs.settings",JSON.stringify({
          source:{playlist:location.origin + "/list.m3u"}, viewers:{legacy:false, names:{}}
        }));
      }
      if (!samsung) return;
      window.keys = [];
      window.exits = 0;
      window.tizen = {
        application:{getCurrentApplication:() => ({exit:() => window.exits++})},
        tvinputdevice:{
          registerKeyBatch(keys, ok, fail) { if (location.search) fail(); else { window.keys.push(...keys); ok(); } },
          registerKey(name) { if (name === "MediaRewind") throw Error("unsupported"); window.keys.push(name); }
        }
      };
    }, tizen);
    const key = code => page.evaluate(keyCode => {
      document.activeElement.dispatchEvent(new KeyboardEvent("keydown",{keyCode, bubbles:true,cancelable:true}));
    }, code);
    const playing = suffix => page.waitForFunction(end => {
      const v = document.querySelector("video");
      return window.sierusSource(v,true).endsWith(end) && !v.paused && v.videoWidth === 640 && v.currentTime > .1;
    }, suffix);
    await page.goto(origin);
    await page.waitForSelector("#viewer-grid [data-value=together]:focus");
    if (tizen) {
      const keys = await page.evaluate(() => window.keys);
      for (const code of ["ChannelUp","ChannelDown","MediaPlayPause","0","ColorF2Yellow"]) assert.ok(keys.includes(code));
      await key(10009);
      assert.equal(await page.evaluate(() => window.exits),1);
    }
    await page.click("#viewer-add");
    await page.fill("#viewer-name","Alpha");
    await page.keyboard.press("Enter");
    await page.waitForSelector(".result-row");
    await page.goto(origin + "/?retry");
    await page.waitForSelector("#viewer-grid [data-value=local-1]:focus");
    if (tizen) assert.ok(await page.evaluate(() => window.keys.includes("MediaStop")));
    await page.keyboard.press("Enter");
    await page.locator(".result-row").first().click();
    await playing("test.m3u8");
    const mode = await page.evaluate(() => document.querySelector("video").src.startsWith("blob:") ? "MSE" : "native");
    assert.ok(audioSegments > 0,"The separate audio playlist must be streamed");
    await key(10252);
    await page.waitForFunction(() => document.querySelector("video").paused);
    await page.evaluate(() => document.activeElement.dispatchEvent(new KeyboardEvent("keydown",{
      keyCode:10252, repeat:true, bubbles:true, cancelable:true,
    })));
    assert.ok(await page.evaluate(() => document.querySelector("video").paused), "Held key must stay paused");
    await key(415);
    await playing("test.m3u8");
    await key(19);
    await page.waitForFunction(() => document.querySelector("video").paused);
    await key(10252);
    await playing("test.m3u8");
    await key(427);
    await playing("sample.mp4");
    await key(428);
    await playing("test.m3u8");
    await key(413);
    await page.waitForSelector("#player",{state:"hidden"});
    assert.deepEqual(errors,[]);
    console.log(tizen ? "Tizen simulation" : "web", engine, browser.version(), mode, "HLS, MP4, switching, pause, stop and profile restore passed");
  } catch (error) {
    console.error(errors, await page.evaluate(() => {
      const v = document.querySelector("video");
      return [document.body.innerText.slice(0,250),v?.readyState,v?.error?.code,v?.paused,v?.currentTime,v?.src];
    }));
    throw error;
  } finally { server.close(); await browser.close(); }
})().catch(err => {console.error(err); process.exitCode = 1;});
