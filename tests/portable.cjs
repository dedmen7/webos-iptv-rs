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
let subtitleRequests = 0;
const server = http.createServer((req, res) => {
  const url = new URL(req.url, "http://" + req.headers.host);
  const name = url.pathname === "/station" ? "test.m3u8" : url.pathname.endsWith("/100.mp4") ? "sample.mp4" : url.pathname.slice(1) || "index.html";
  if (name === "player_api.php") {
    const feeds = {
      get_vod_categories: [{category_id:"1",category_name:"Group A"}],
      get_vod_streams: [{stream_id:100,name:"Orbit",container_extension:"mp4",category_id:"1"}],
      get_vod_info: {info:{plot:"A story.", subtitles:[
        {title:"Track 1 CC",language:"en",url:url.origin+"/track.srt"},
        {title:"Track 2 CC",language:"en",url:url.origin+"/other.srt"},
      ]}},
    };
    res.writeHead(200, {"Content-Type":"application/json"});
    return res.end(JSON.stringify(feeds[url.searchParams.get("action")] || []));
  }
  if (name === "track.srt" || name === "other.srt") {
    subtitleRequests++;
    res.writeHead(200, {"Content-Type":"text/plain; charset=utf-8"});
    const line = name === "track.srt" ? "First line" : "Second line";
    return res.end("1\n00:00:00,050 --> 00:00:08,000\n" + line + "\n");
  }
  if (name === "list.m3u") {
    res.writeHead(200, {"Content-Type":"audio/x-mpegurl"});
    return res.end("#EXTM3U\n#EXTINF:-1,Station A\ntest.m3u8\n#EXTINF:-1,Station B\nsample.mp4\n#EXTINF:-1,Station C\nstation\n");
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
    await page.locator(".result-row").nth(2).click();
    await playing("station");
    await key(413);
    await page.waitForSelector("#player",{state:"hidden"});
    const movie = await browser.newPage({viewport:{width:1280,height:720},locale:"nl"});
    movie.setDefaultTimeout(10500);
    movie.on("pageerror", e => errors.push(e.message));
    await movie.addInitScript(() => {
      if (!localStorage.getItem("iptv-rs.settings")) localStorage.setItem("iptv-rs.settings",JSON.stringify({
        source:{server:location.origin,username:"fixture",password:"fixture"}, viewers:{legacy:false,names:{}}
      }));
      window.captionsAtStart = [];
      document.addEventListener("playing", event => {
        if (event.target.id === "video") window.captionsAtStart.push(event.target.querySelector("track[data-online]")?.readyState ?? null);
      },true);
    });
    const activeLine = line => movie.waitForFunction(expected => {
      const video = document.querySelector("video");
      const showing = Array.from(video.textTracks).filter(track => track.mode === "showing");
      return video.videoWidth === 640 && video.currentTime > .25 && !video.paused &&
        showing.length === 1 && showing[0].activeCues?.[0]?.text === expected;
    }, line);
    for (let attempt = 0; attempt < 3; attempt++) {
      await movie.goto(origin + "/?film=" + attempt);
      await movie.click("#viewer-grid [data-value=together]");
      await movie.click("#navigation [data-value=movies]");
      await movie.click(".poster-grid > .tile");
      await movie.waitForSelector(".detail .plot");
      await movie.click("[data-cmd=watch]");
      await activeLine(attempt === 2 ? "Second line" : "First line");
      const first = await movie.evaluate(() => [window.captionsAtStart[0],document.querySelector("video").currentTime]);
      console.log("Movie " + (attempt + 1) + ", caption state at playing, seconds at active cue",first);
      assert.equal(first[0],2);
      await movie.waitForSelector("#vod-loading",{state:"hidden",timeout:1500});
      if (attempt === 1) {
        assert.equal(subtitleRequests,1,"a saved subtitle should be restored using the encrypted cache");
        await movie.evaluate(() => {
          window.interruptions = [];
          for (const event of ["loadstart","pause","seeking"]) {
            document.querySelector("video").addEventListener(event,() => window.interruptions.push(event));
          }
        });
        await movie.click("#player-subs");
        await movie.keyboard.press("Enter");
        await movie.waitForSelector("#subtitle-versions button[aria-pressed=true]:focus");
        await movie.keyboard.press("ArrowDown");
        assert.match(await movie.textContent("#subtitle-versions button:focus"),/Track 2 CC/);
        assert.equal(subtitleRequests,1,"browsing should not download the other file");
        await movie.keyboard.press("Enter");
        await activeLine("Second line");
        await movie.waitForFunction(start => document.querySelector("video").currentTime > start + .4,first[1]);
        assert.deepEqual(await movie.evaluate(() => window.interruptions),[]);
      }
      await movie.click("#player-actions [data-cmd=stop]");
    }
    assert.equal(subtitleRequests,2,"both chosen tracks should only download once each");
    await movie.close();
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
