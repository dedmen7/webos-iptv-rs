// Build with cargo run --locked --bin package -- --web-only. Requires playwright, pngjs and jsqr.
const assert = require("node:assert/strict");
const path = require("node:path");
const fs = require("node:fs");
const { chromium } = require("playwright");
const jsQR = require("jsqr");
const { PNG } = require("pngjs");
const install = require("../target/phone-service/service.js");
const appId = require("../web/appinfo.json").id;

async function verify(browser) {
  const handlers = {};
  install({ register: (method, handler) => { handlers[method] = handler; } }, () => "127.0.0.1");
  const calls = [];
  const errors = [];
  const tv = await browser.newPage({ viewport: { width: 1920, height: 1080 }, locale: "nl" });
  tv.setDefaultTimeout(7500);
  const mobile = await browser.newPage({ viewport: { width: 390, height: 844 }, locale: "nl", isMobile: true });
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
  await tv.exposeFunction("luna", (uri, payload) => {
    assert.ok(uri.startsWith("luna://" + appId + ".setup/"));
    return invoke(uri.split("/").at(-1), JSON.parse(payload));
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
  const posts = [];
  await mobile.route("**/*", route => {
    const request = route.request();
    if (new URL(request.url()).hostname !== "127.0.0.1") {
      errors.push("unexpected destination");
      return route.abort();
    }
    if (request.method() === "POST") posts.push(request.postData());
    return route.continue();
  });
  const scan = async () => {
    await tv.click("#phone-start");
    const qr = tv.locator("#phone-code svg");
    const png = PNG.sync.read(await qr.screenshot());
    const code = jsQR(new Uint8ClampedArray(png.data), png.width, png.height);
    assert.ok(code, "QR must decode from rendered pixels");
    const url = new URL(code.data);
    assert.equal(url.hostname, "127.0.0.1");
    assert.equal(url.hash.length, 44);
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
    ["ArrowUp", "setup-m3u"], ["ArrowUp", "phone-start"], ["ArrowRight", "setup-m3u"],
    ["ArrowLeft", "setup-xtream"], ["Enter", "source-server"], ["ArrowUp", "setup-xtream"],
    ["ArrowLeft", "phone-start"]
  ]) {
    await tv.keyboard.press(key);
    assert.equal(await tv.evaluate(() => document.activeElement.id), id, key + " should reach " + id);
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
  assert.deepEqual(errors, []);
  console.log("TV QR, phone transfer, cancellation, confirmation, encrypted storage and source switching passed");
}

(async () => {
  const browser = await chromium.launch({ channel: process.env.BROWSER_CHANNEL });
  try { await verify(browser); } finally { await browser.close(); }
})().catch(error => { console.error(error); process.exitCode = 1; });
