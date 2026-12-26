// Build with cargo run --locked --bin package -- --web-only. Requires playwright, pngjs and jsqr.
const assert = require("node:assert/strict");
const path = require("node:path");
const fs = require("node:fs");
const { chromium } = require("playwright");
const jsQR = require("jsqr");
const { PNG } = require("pngjs");
const install = require("../target/phone-service/service.js");
const appId = require("../web/appinfo.json").id;

async function verify(browser, phoneBrowser) {
  const interfaces = { lan: [{address: "192.168.10.2",netmask:"255.255.254.0"}] };
  const sameNetwork = ip => install.localPeer("192.168.10.2",ip,interfaces);
  assert.ok(sameNetwork("192.168.11.3"));
  assert.ok(sameNetwork("192.168.10.9"));
  for (const address of ["192.168.12.3","192.168.10.2","192.168.010.9","192.168.10.260","127.0.0.1","203.0.113.1"]) {
    assert.equal(sameNetwork(address),false);
  }
  const handlers = {};
  install({ register: (method, handler) => { handlers[method] = handler; } }, () => "127.0.0.1");
  const calls = [];
  const errors = [];
  const tv = await browser.newPage({ viewport: { width: 1920, height: 1080 }, locale: "nl" });
  tv.setDefaultTimeout(7500);
  const mobile = await phoneBrowser.newPage({ viewport: { width: 390, height: 844 }, locale: "nl", isMobile: true });
  mobile.setDefaultTimeout(7500);
  const screenshot = async (page, name) => {
    if (!process.env.PREVIEW_DIR) return;
    fs.mkdirSync(process.env.PREVIEW_DIR, { recursive: true });
    await page.screenshot({path: path.join(process.env.PREVIEW_DIR, name + ".png")});
  };
  for (const page of [tv, mobile]) page.on("pageerror", error => errors.push(error));
  const invoke = (method, payload, sender = appId) => new Promise(resolve =>
    handlers[method]({ payload, sender, respond: resolve }));
  assert.equal((await invoke("begin", { token: "A".repeat(32) }, "other")).returnValue, false);
  const transfer = (url, origin = url.origin) => fetch(new URL("transfer", url), {
    method: "POST", headers: { Origin: origin, "Content-Type": "application/octet-stream" },
    body: "A".repeat(60)
  });
  const session = { token: "A".repeat(32) };
  const now = Date.now;
  let time = now();
  Date.now = () => time;
  try {
    const late = new URL((await invoke("begin", session)).url);
    for (let second = 1; second < 180; second++) {
      time += 1000;
      assert.equal((await invoke("take", session)).returnValue, true);
    }
    time += 999;
    assert.equal((await transfer(late)).status, 202);
    time += 1001;
    assert.equal((await invoke("take", session)).data, "A".repeat(60));
    const expired = new URL((await invoke("begin", session)).url);
    time += 180000;
    assert.equal((await transfer(expired)).status, 404);
    assert.equal((await invoke("take", session)).returnValue, false);
  } finally {
    Date.now = now;
    await invoke("stop", session);
  }
  const receiver = await browser.newPage({viewport:{width:1280,height:720},locale:"nl"});
  receiver.setDefaultTimeout(7500);
  receiver.on("pageerror", error => errors.push(error));
  // Each webOS TV has its own setup service process.
  delete require.cache[require.resolve("../target/phone-service/service.js")];
  const second = {};
  require("../target/phone-service/service.js")({
    register: (method, handler) => { second[method] = handler; }
  }, () => "127.0.0.1");
  const receive = (method, payload) => new Promise(resolve =>
    second[method]({ payload, sender: appId, respond: resolve }));
  // Pairing is distinct from the three-minute scan window on both devices.
  Date.now = () => time;
  try {
    const source = new URL((await invoke("begin", { ...session, data:"send" })).url);
    const target = new URL((await receive("begin", { ...session, data:"receive" })).url);
    const submit = (url, body, origin) => fetch(url, {
      method:"POST", headers:{ "Content-Type":"application/octet-stream", ...(origin && {Origin:origin}) }, body
    });
    const data = "SIERUS1_" + "Z".repeat(90);
    const key = "Y".repeat(43);
    const ticket = "SIERUS-TV1 " + target.href + " " + key;
    assert.equal((await invoke("append", { ...session, data })).returnValue,false);
    assert.equal((await submit(new URL("copy",target),data)).status,409);
    assert.equal((await submit(new URL("offer",target),key,source.origin)).status,403);
    for (let second = 1; second <= 175; second++) {
      time += 1000;
      assert.equal((await invoke("take",session)).returnValue,true);
      assert.equal((await receive("take",session)).returnValue,true);
    }
    assert.equal((await submit(new URL("transfer",source), ticket, source.origin)).status,202);
    assert.equal((await invoke("take", session)).peer,key);
    assert.equal((await invoke("pair", { ...session, data:"X".repeat(43) })).returnValue,true);
    assert.equal((await receive("take", session)).peer,"X".repeat(43));
    assert.equal((await submit(new URL("offer",target),key)).status,409);
    time += 8000;
    assert.equal((await fetch(source)).status,404, "the initial QR page must expire");
    assert.equal((await invoke("append", { ...session, data })).returnValue,true, "allow time to compare codes");
    assert.equal((await invoke("append", { ...session, data:"" })).returnValue,true);
    assert.equal((await receive("take",session)).data,data);
    assert.equal((await receive("take",session)).returnValue,false);
  } finally {
    Date.now = now;
    await invoke("stop", session);
    await receive("stop", session);
  }
  const setupTV = async (tv, service) => {
    await tv.exposeFunction("luna", (uri, payload) => {
      assert.ok(uri.startsWith("luna://" + appId + ".setup/"));
      return service(uri.split("/").at(-1), JSON.parse(payload));
    });
    await tv.addInitScript(() => {
      window.PalmServiceBridge = class {
        call(uri, payload) {
          window.luna(uri, payload).then(value => this.onservicecallback?.(JSON.stringify(value)));
        }
        cancel() {}
      };
    });
    await tv.route("**/*", route => {
      const url = new URL(route.request().url());
      if (url.origin !== "https://host") return route.abort();
      if (url.pathname === "/get.php") {
        calls.push("playlist");
        return route.fulfill({ body: "#EXTM3U\n#EXTINF:-1,Station A\nhttps://host/item.ts" });
      }
      if (url.pathname.endsWith("/player_api.php")) {
        const action = url.searchParams.get("action");
        calls.push(action);
        return route.fulfill({ json: action === "get_live_streams" ?
          [{ stream_id: 2, name: "Station B", category_id: "1", stream_type: "live" }] : [] });
      }
      const name = path.basename(url.pathname) || "index.html";
      if (!/^[\w.-]+\.(js|html|png|css|svg)$/.test(name)) return route.abort();
      return route.fulfill({ path: path.join(__dirname, "..", "dist", name) });
    });
  };
  await setupTV(tv, invoke);
  await setupTV(receiver, receive);
  const posts = [];
  await mobile.route("**/*", route => {
    const request = route.request();
    const requested = new URL(request.url());
    // WebKit exposes the local camera image to the route handler.
    if (requested.protocol === "blob:" && requested.origin === new URL(mobile.url()).origin &&
        request.resourceType() === "image" && request.method() === "GET") return route.continue();
    if (requested.protocol !== "http:" || requested.hostname !== "127.0.0.1") {
      errors.push("unexpected destination");
      return route.abort();
    }
    if (request.method() === "POST") posts.push(request.postData());
    return route.continue();
  });
  const scan = async (tvPage = tv, mode = "") => {
    await tvPage.click(mode === "pair" ? "#direct-send" : mode ? "#backup-" + mode : "#phone-start");
    const qr = tvPage.locator("#phone-code svg");
    const png = PNG.sync.read(await qr.screenshot());
    const code = jsQR(new Uint8ClampedArray(png.data), png.width, png.height);
    assert.ok(code, "QR must decode from rendered pixels");
    const url = new URL(code.data);
    assert.equal(url.hostname, "127.0.0.1");
    if (mode) assert.equal(url.hash, "#" + mode); else assert.equal(url.hash.length, 44);
    return url;
  };
  const pageAt = async url => {
    await mobile.goto(url.href);
    await mobile.waitForSelector("#submit:enabled");
    assert.equal(await mobile.title(), "SIERUS");
    const logo = mobile.locator("header img");
    assert.equal(await logo.evaluateAll(images => images.filter(img => img.naturalWidth > 0).length), 2);
    assert.equal(new URL(mobile.url()).hash, "");
  };
  const send = async (expected = "https://host") => {
    await mobile.click("#submit");
    await mobile.waitForSelector("form[hidden]", { state: "attached" });
    assert.equal(await mobile.textContent("#title"), "Naar tv gestuurd");
    assert.match(posts.at(-1), /^[\w-]+$/);
    assert.ok(!posts.at(-1).includes("fixture"));
    await tv.waitForSelector("#phone-confirm:not([hidden])");
    assert.equal(await tv.textContent("#phone-origin"), expected);
    assert.equal(await tv.locator("#phone-cancel:focus").count(), 1);
    assert.ok(!(await tv.textContent("#phone-dialog")).includes("fixture"));
  };
  const approve = async () => {
    await tv.keyboard.press("ArrowRight");
    await tv.keyboard.press("Enter");
    await tv.waitForSelector(".result-row");
  };
  const settings = () => tv.evaluate(() => localStorage.getItem("iptv-rs.settings"));
  const link = "https://host/get.php?username=fixture&password=fixture&type=m3u_plus";
  await tv.goto("https://host");
  await tv.waitForSelector("#viewer-grid [data-value=together]:focus");
  assert.equal(await tv.locator("[data-cmd=viewer-select]").count(), 1);
  await tv.keyboard.press("Enter");
  await tv.waitForSelector("#phone-start:focus");
  await screenshot(tv, "setup");
  for (const [key, id] of [
    ["ArrowDown", "setup-xtream"], ["ArrowRight", "setup-m3u"], ["Enter", "source-m3u"],
    ["ArrowDown", ".settings-save"], ["ArrowUp", "source-m3u"],
    ["ArrowUp", "setup-m3u"], ["ArrowUp", "phone-start"], ["ArrowRight", "setup-m3u"],
    ["ArrowLeft", "setup-xtream"], ["Enter", "source-server"],
    ["ArrowDown", "source-user"], ["ArrowDown", "source-pass"],
    ["ArrowDown", ".settings-save"], ["ArrowUp", "source-pass"],
    ["ArrowUp", "source-user"], ["ArrowUp", "source-server"], ["ArrowUp", "setup-xtream"],
    ["ArrowLeft", "phone-start"]
  ]) {
    await tv.keyboard.press(key);
    assert.ok(await tv.evaluate(selector => document.activeElement.matches(selector), id.startsWith(".") ? id : "#" + id), key + " should reach " + id);
  }
  const canceled = await scan();
  await tv.keyboard.press("Escape");
  await tv.waitForSelector("#phone-start:focus");
  assert.equal(await settings(), null);
  const tampered = await scan();
  assert.equal((await transfer(tampered)).status, 202);
  await tv.waitForFunction(() => document.querySelector("#phone-title").textContent === "Geen verbinding");
  assert.equal(await tv.isVisible("#phone-confirm"), false);
  await tv.keyboard.press("Escape");
  assert.equal(await settings(), null);
  const url = await scan();
  await screenshot(tv, "scan");
  await assert.rejects(fetch(canceled.origin + canceled.pathname));
  assert.equal((await fetch(url.origin + "/")).status, 404);
  assert.equal((await transfer(url, "https://other")).status, 403);
  await pageAt(url);
  await screenshot(mobile, "mobile");
  await mobile.fill("#playlist", link + "&username=fixture");
  assert.equal(await mobile.isVisible("#convert"), false);
  await mobile.click("#xtream");
  await mobile.fill("#username", "fixture");
  await mobile.fill("#password", "fixture");
  for (const suffix of ["?key=value", "#fragment"]) {
    await mobile.fill("#server", "https://host/" + suffix);
    await mobile.click("#submit");
    assert.match(await mobile.textContent("#notice"), /Controleer/);
    assert.equal(posts.length, 0);
  }
  await mobile.click("#m3u");
  await mobile.fill("#playlist", link);
  await mobile.waitForSelector("#convert:not([hidden])");
  await mobile.locator("summary").click();
  await mobile.fill("#name", "Group A");
  await mobile.fill("#guide", "https://guide/guide.xml?token=fixture");
  await send("https://host\nXMLTV · https://guide");
  assert.equal(await settings(), null);
  assert.equal(calls.length, 0);
  await tv.evaluate(() => {
    window.originalSet = Storage.prototype.setItem;
    Storage.prototype.setItem = function(key, value) {
      if (key === "iptv-rs.settings") throw new Error("quota");
      return window.originalSet.call(this, key, value);
    };
  });
  await tv.keyboard.press("ArrowRight");
  await tv.keyboard.press("Enter");
  assert.equal(await settings(), null);
  assert.match(await tv.textContent("#phone-help"), /opslaan mislukt/);
  assert.equal(await tv.isVisible("#phone-confirm"), true);
  await tv.evaluate(() => { Storage.prototype.setItem = window.originalSet; });
  await approve();
  assert.ok(calls.includes("playlist"));
  assert.match(await settings(), /^sealed:/);
  assert.ok(!(await settings()).includes("fixture"));
  const first = await settings();
  await tv.click('#navigation [data-value="settings"]');
  assert.equal(await tv.inputValue("#source-m3u"), link);
  assert.equal(await tv.getAttribute("#source-m3u", "type"), "password");
  assert.equal(await tv.inputValue("#source-epg"), "https://guide/guide.xml?token=fixture");
  await pageAt(await scan());
  await mobile.click("#xtream");
  await mobile.fill("#server", "https://host");
  await mobile.fill("#username", "fixture");
  await mobile.fill("#password", "fixture");
  await send();
  await tv.keyboard.press("Escape");
  assert.equal(await settings(), first);
  await tv.setViewportSize({width:1280, height:720});
  await pageAt(await scan());
  await mobile.fill("#playlist", link);
  await mobile.check("#convert-choice");
  await send();
  await approve();
  assert.ok(calls.includes("get_live_streams"));
  await tv.reload();
  await tv.waitForSelector("#viewer-grid [data-value=together]:focus");
  assert.equal(await tv.locator("[data-cmd=viewer-select]").count(), 1);
  await tv.keyboard.press("Enter");
  await tv.waitForSelector(".result-row");
  await tv.click('#navigation [data-value="settings"]');
  assert.equal(await tv.locator(".source-profile").count(), 2);
  assert.equal(await tv.inputValue("#source-server"), "https://host");
  assert.equal(await tv.inputValue("#source-m3u"), "");
  await tv.click("[data-cmd=source-switch]");
  await tv.waitForSelector(".result-row");
  assert.equal(calls.filter(action => action === "get_vod_streams").length, 0);
  await tv.click("#navigation [data-value=settings]");
  await tv.fill("#source-name", "Group B");
  await tv.fill("#source-subdl", "fixture-key");
  await tv.click("[data-cmd=save]");
  await tv.waitForSelector(".result-row");
  await tv.evaluate(() => {
    const positions = Object.fromEntries(Array.from({length:3500}, (_,i) => [
      "fixture:Movie:" + i, ((i*104729) % 7001) + 60,
    ]));
    localStorage.setItem("iptv-rs.library", JSON.stringify({positions}));
  });
  await tv.reload();
  await tv.click("#viewer-add");
  await tv.fill("#viewer-name", "Alpha");
  await tv.keyboard.press("Enter");
  await tv.waitForSelector(".result-row");
  await tv.click("#navigation [data-value=settings]");
  assert.equal(await tv.inputValue("#source-name"), "Group B");
  assert.equal(await tv.locator(".source-profile").count(), 2);
  assert.equal(await tv.inputValue("#source-subdl"), "fixture-key");
  const sourceSaved = await settings();
  const urlExport = await scan(tv,"export");
  const recovery = await tv.textContent("#phone-origin");
  assert.ok(/^[A-Z0-9-]{30}$/.test(recovery));
  assert.ok(!urlExport.href.includes(recovery));
  assert.equal((await transfer(urlExport)).status,403);
  await mobile.goto(urlExport.href);
  const downloadPromise = mobile.waitForEvent("download");
  await mobile.click("#download");
  const download = await downloadPromise;
  const bytes = fs.readFileSync(await download.path());
  assert.ok(bytes.toString().startsWith("SIERUS1_"));
  assert.ok(bytes.length > 24576, "restore should cover multiple service messages");
  for (const word of ["fixture", "Alpha", "Group B", recovery, "https://host"]) assert.ok(!bytes.includes(word));
  await tv.keyboard.press("Escape");
  assert.equal(await settings(), sourceSaved);
  await tv.waitForSelector("#backup-export:focus");
  await receiver.goto("https://host");
  await receiver.click("#viewer-settings");
  const upload = async file => {
    const url = await scan(receiver,"import");
    assert.equal((await transfer(url)).status,400);
    await mobile.goto(url.href);
    await mobile.setInputFiles("#backup",{name:"fixture.sierus",mimeType:"application/octet-stream",buffer:file});
    await receiver.waitForSelector("#backup-code:focus");
    assert.equal(posts.at(-1),file.toString());
  };
  const stored = () => receiver.evaluate(() => [localStorage.getItem("iptv-rs.settings"),localStorage.getItem("iptv-rs.library")]);
  const before = await stored();
  const direct = async (checkInvalid = false) => {
    const start = await scan(tv, "pair");
    await screenshot(tv, "direct-send");
    await mobile.goto(start.href);
    await mobile.waitForSelector("#pair-camera:enabled");
    assert.equal(new URL(mobile.url()).hash, "");
    assert.equal(await mobile.isVisible("form"), false);
    await screenshot(mobile, "direct-phone");
    const count = posts.length;
    const photo = buffer => {
      const jpeg = buffer[0] === 0xff;
      return mobile.setInputFiles("#pair-camera", {
        name: jpeg ? "scan.jpg" : "scan.png", mimeType: jpeg ? "image/jpeg" : "image/png", buffer
      });
    };
    if (checkInvalid) {
      await photo(await tv.locator("#phone-code svg").screenshot());
      await mobile.waitForFunction(() => document.getElementById("notice").textContent.includes("opnieuw"));
      assert.equal(posts.length, count);
      assert.equal((await transfer(start,"https://other")).status,403);
      const invalid = "SIERUS-TV1 http://203.0.113.1:7777/" + "a".repeat(32) + "/ " + "A".repeat(43);
      assert.equal((await fetch(new URL("transfer",start), {method:"POST",
        headers:{ Origin:start.origin,"Content-Type":"application/octet-stream" },body:invalid})).status,422);
      assert.equal((await fetch(new URL("backup.sierus", start))).status,403);
      await receiver.focus("#direct-send");
      await receiver.keyboard.press("ArrowRight");
      await receiver.waitForSelector("#direct-receive:focus");
      await receiver.keyboard.press("ArrowDown");
      await receiver.waitForSelector("#backup-import:focus");
      await receiver.keyboard.press("ArrowUp");
      await receiver.waitForSelector("#direct-receive:focus");
      await receiver.keyboard.press("Enter");
    } else await receiver.click("#direct-receive");
    await receiver.waitForSelector("#phone-code svg");
    await screenshot(receiver, "direct-receive");
    // Process a full TV frame through the phone camera path, without passing a decoded ticket.
    const frame = await receiver.screenshot(checkInvalid ? {} : {type:"jpeg", quality:78});
    if (checkInvalid) {
      await mobile.route("**/transfer", route => route.fulfill({ status:422 }), { times:1 });
      await photo(frame);
      await mobile.waitForFunction(() => document.getElementById("notice").textContent.includes("bestand"));
    }
    await photo(frame);
    await mobile.waitForFunction(() => document.getElementById("title").textContent === "Vergelijk de codes");
    assert.equal(posts.length, count + 1);
    assert.match(posts.at(-1), /^SIERUS-TV1 http:\/\/127\.0\.0\.1:\d+\/[a-f0-9]{32}\/ [\w-]{43}$/);
    assert.equal((await transfer(start)).status,409);
    await tv.waitForSelector("#phone-confirm:not([hidden])");
    await receiver.waitForFunction(() => document.getElementById("phone-title").textContent === "Vergelijk de codes");
    const code = await tv.textContent("#phone-origin");
    assert.match(code, /^[0-9A-F]{5} [0-9A-F]{5}$/);
    assert.equal(await receiver.textContent("#phone-origin"),code);
    assert.ok(!posts.at(-1).includes(code));
    assert.equal(await receiver.isVisible("#phone-confirm"), false);
    assert.equal(await tv.locator("#phone-cancel:focus").count(), 1);
    await screenshot(tv, "direct-verify");
    return code;
  };
  const approveCopy = async code => {
    await tv.keyboard.press("ArrowRight");
    await tv.keyboard.press("Enter");
    await receiver.waitForSelector("#phone-confirm:not([hidden])");
    assert.equal(await tv.textContent("#phone-title"),"Kopie verstuurd");
    assert.equal(await receiver.textContent("#phone-origin"),code + "\n2 profielen · 2 tv-bronnen");
    assert.equal(await receiver.isVisible("#backup-code"),false);
    assert.equal(await receiver.locator("#phone-cancel:focus").count(),1);
    await screenshot(receiver, "direct-accept");
    await tv.keyboard.press("Enter");
    await tv.waitForSelector("#direct-send:focus");
  };
  const canceledCode = await direct(true);
  await tv.keyboard.press("Enter");
  await tv.waitForSelector("#direct-send:focus");
  await receiver.keyboard.press("Escape");
  await receiver.waitForSelector("#direct-receive:focus");
  assert.deepEqual(await stored(),before);
  await screenshot(receiver, "direct-settings");
  const secondCode = await direct();
  assert.notEqual(canceledCode,secondCode);
  await approveCopy(secondCode);
  assert.deepEqual(await stored(),before);
  await receiver.keyboard.press("Enter");
  await receiver.waitForSelector("#direct-receive:focus");
  assert.deepEqual(await stored(),before);
  assert.equal(await settings(),sourceSaved);
  const altered = Buffer.from(bytes);
  altered[40] = altered[40] === 65 ? 66 : 65;
  await upload(altered);
  await receiver.fill("#backup-code",recovery);
  await receiver.keyboard.press("Enter");
  assert.ok(await receiver.isVisible("#backup-code"));
  assert.deepEqual(await stored(),before);
  await receiver.keyboard.press("Escape");
  await upload(bytes);
  await receiver.fill("#backup-code","0".repeat(26));
  await receiver.keyboard.press("Enter");
  assert.match(await receiver.textContent("#phone-help"),/Controleer/);
  assert.deepEqual(await stored(),before);
  await receiver.fill("#backup-code",recovery.toLowerCase().replaceAll("-",""));
  await receiver.keyboard.press("Enter");
  await receiver.waitForSelector("#phone-cancel:focus");
  assert.match(await receiver.textContent("#phone-origin"),/2 profielen .* 2 tv-bronnen/);
  await screenshot(receiver, "restore");
  await receiver.keyboard.press("Enter");
  assert.deepEqual(await stored(),before);
  await upload(bytes);
  await receiver.fill("#backup-code",recovery);
  await receiver.keyboard.press("Enter");
  await receiver.evaluate(() => {
    window.normalSet = Storage.prototype.setItem;
    Storage.prototype.setItem = function(key, value) {
      if (key === "iptv-rs.library") throw new Error("quota");
      return window.normalSet.call(this, key, value);
    };
  });
  await receiver.keyboard.press("ArrowRight");
  await receiver.keyboard.press("Enter");
  assert.match(await receiver.textContent("#phone-help"),/opslaan mislukt/);
  assert.deepEqual(await stored(),before, "the first record must roll back if the second write fails");
  await receiver.evaluate(() => { Storage.prototype.setItem = window.normalSet; });
  await receiver.keyboard.press("Enter");
  await receiver.waitForSelector("#viewer-grid [data-value=local-1]:focus");
  assert.equal(await receiver.textContent("#viewer-grid [data-value=local-1]"),"Alpha");
  assert.ok((await stored()).every(record => record.startsWith("sealed:") && !record.includes("fixture")));
  assert.ok((await stored())[0] !== sourceSaved);
  await receiver.keyboard.press("Enter");
  await receiver.waitForSelector(".result-row");
  await receiver.click("#navigation [data-value=settings]");
  assert.equal(await receiver.inputValue("#source-name"), "Group B");
  assert.equal(await receiver.inputValue("#source-subdl"), "");
  assert.equal(await receiver.inputValue("#source-m3u"), link);
  assert.equal(await receiver.locator(".source-profile").count(),2);
  assert.equal(await settings(),sourceSaved);
  await receiver.fill("#source-name","Original");
  await receiver.fill("#source-subdl","receiver-api");
  await receiver.click("[data-cmd=save]");
  await receiver.waitForSelector(".result-row");
  await receiver.click("#navigation [data-value=settings]");
  const original = await stored();
  const last = await direct();
  await approveCopy(last);
  assert.deepEqual(await stored(),original);
  await receiver.keyboard.press("ArrowRight");
  await receiver.keyboard.press("Enter");
  await receiver.waitForSelector("#viewer-grid [data-value=local-1]:focus");
  assert.equal(await receiver.textContent("#viewer-grid [data-value=local-1]"),"Alpha");
  await receiver.keyboard.press("Enter");
  await receiver.waitForSelector(".result-row");
  await receiver.click("#navigation [data-value=settings]");
  assert.equal(await receiver.inputValue("#source-name"),"Group B");
  assert.equal(await receiver.inputValue("#source-m3u"),link);
  assert.equal(await receiver.inputValue("#source-subdl"),"receiver-api");
  assert.ok((await stored()).every(record => record.startsWith("sealed:") && !record.includes("fixture")));
  assert.equal(await settings(),sourceSaved);
  assert.deepEqual(errors, []);
  console.log("TV QR, phone transfer, cancellation, confirmation, encrypted storage source switching and two-device restore by file and paired QR codes passed");
}

(async () => {
  const browser = await chromium.launch({ channel: process.env.BROWSER_CHANNEL });
  const phoneBrowser = process.env.PHONE_BROWSER === "webkit" ? await require("playwright").webkit.launch() : browser;
  try {
    await verify(browser, phoneBrowser);
  } finally {
    if (phoneBrowser !== browser) await phoneBrowser.close();
    await browser.close();
  }
})().catch(error => { console.error(error); process.exitCode = 1; });
