const assert = require("node:assert/strict");
const { chromium } = require("playwright");
const { fixture, chooseViewer, origin } = require("./search.cjs");

const source = "f39a210b5d1ac46b";
const movies = "#navigation [data-value=movies]";
const settings = "#navigation [data-value=settings]";
const command = name => '[data-cmd="' + name + '"]';
const movie = id => '.poster-grid [data-value="Movie:' + id + '"]';

function progress(remote) {
  const keys = [100, 101, 102].map(id => source + ":Movie:" + id);
  const recent = {};
  const positions = {};
  const watching = {};
  for (const [i, key] of keys.entries()) {
    recent[key] = { kind:"movie", id:String(100 + i), title:["Orbit", "Orbit Two", "Orbit Three"][i] };
    positions[key] = remote ? 225 : 90;
    watching[key] = {updated:remote ? [200, 80, 100][i] : 100, duration:7200};
  }
  const device = remote ? "remote" : "local";
  Object.assign(recent[keys[0]], {
    poster:origin+"/icon.png?"+device,
    extension:"mp4",
    sidecars:[{name:"Track 1 CC",lang:"en",url:origin+"/"+device+".srt"}]
  });
  const key = source + ":Series:200";
  const series = { [key]: {
    series:{ kind:"series", id:"200", title:"Orbit Again", poster:origin+"/largeIcon.png?"+device },
    episode_id:"301", season:1, episode:1, finished:false
  }};
  watching[key] = {updated:remote ? 200 : 100, duration:3600};
  positions[source + ":Episode:301"] = remote ? 186 : 60;
  const watched = remote ? [keys[2]] : [];
  const progress_changes = {};
  if (remote) {
    delete recent[keys[2]];
    delete positions[keys[2]];
    delete watching[keys[2]];
    progress_changes[keys[0]] = 260;
    progress_changes[keys[2]] = 300;
    const kidKey = "kids-" + keys[0];
    recent[kidKey] = recent[keys[0]];
    positions[kidKey] = 15;
    watching[kidKey] = {updated:500, duration:600};
  }
  return { positions, watching, series, recent, watched, progress_changes };
}

async function sync(browser) {
  const sender = await fixture(browser, {library:progress(true)});
  const receiver = await fixture(browser, {library:progress(false), settings:{subdl:"local-only"}});
  const page = receiver.page;
  try {
    for (const p of [sender.page, page]) {
      await p.goto(origin);
      await chooseViewer(p);
      await p.click(settings);
    }
    const download = sender.page.waitForEvent("download");
    await sender.page.click("#backup-export");
    const file = await (await download).path();
    const code = await sender.page.textContent("#phone-origin");
    async function importFile(){
      const picker = page.waitForEvent("filechooser");
      await page.click("#backup-import");
      await (await picker).setFiles(file);
      await page.fill("#backup-code", code);
      await page.keyboard.press("Enter");
      await page.waitForSelector("#phone-cancel:focus");
    }
    const stored = () => page.evaluate(() => ["settings","library"].map(k=>localStorage.getItem("iptv-rs."+k)));
    const before = await stored();
    await importFile();
    await page.keyboard.press("ArrowRight");
    await page.waitForSelector("#progress-sync:focus");
    assert.match(await page.textContent("#progress-sync"), /\(3\)/, "skip old, tied and Kids records");
    await page.evaluate(() => {
      window.write = Storage.prototype.setItem;
      Storage.prototype.setItem = function(k,v) {
        if (k === "iptv-rs.library") throw new Error("quota");
        return window.write.call(this,k,v);
      };
    });
    await page.keyboard.press("Enter");
    assert.deepEqual(await stored(), before);
    await page.evaluate(() => { Storage.prototype.setItem = window.write; });
    await page.keyboard.press("Enter");
    await page.waitForSelector("#backup-import:focus");
    const after = await stored();
    assert.equal(after[0],before[0]);
    assert.notEqual(after[1],before[1]);
    assert.ok(after[1].startsWith("sealed:"));
    await page.reload();
    await chooseViewer(page);
    await page.click(movies);
    for (const [id,time] of [[100,/3:45/],[101,/1:30/]]) {
      await page.click(movie(id));
      assert.match(await page.textContent("#resume-movie"),time);
      await page.click(".detail .back-button");
    }
    await page.click(movie(102));
    await page.waitForSelector(".detail [data-cmd=toggle-watched]");
    assert.equal(await page.locator("#resume-movie").count(),0);
    await page.click(".detail .back-button");
    await page.click("#navigation [data-value=series]");
    await page.click('.poster-grid [data-value="Series:200"]');
    await page.waitForSelector(".episode");
    assert.match(await page.textContent("#content"), /3:06/);
    await page.click(settings);
    assert.equal(await page.inputValue("#source-subdl"),"local-only");
    await importFile();
    assert.equal(await page.locator("#progress-sync:visible").count(),0,
      "reimport must preserve a change newer than the watch timestamp");
    await page.keyboard.press("Escape");
    for (const [view,key,icon] of [[movies,"Movie:100","icon"],["#navigation [data-value=series]","Series:200","largeIcon"]]) {
      await page.click(view);
      const card = page.locator('#continue-watching [data-value="'+key+'"]');
      await card.waitFor();
      assert.equal(await card.locator("img").getAttribute("data-poster"),origin+"/"+icon+".png?local");
    }
    await page.click(movies);
    await page.route("**/*.srt", route => route.fulfill({
      contentType:"text/plain", body:"1\n00:03:45,000 --> 00:03:48,000\nLine 1\n",
    }));
    await page.evaluate(() => { window.sierusSet = () => {}; });
    await page.click('#continue-watching [data-value="Movie:100"]');
    await page.click("#player-subs");
    const caption = page.waitForRequest("**/*.srt");
    await page.click("#subtitle-panel [data-cmd=sidecar]");
    assert.equal((await caption).url(),origin+"/local.srt","resume with the receiver's sidecar");
    await page.reload();
    await chooseViewer(page);
    await page.click(settings);
    await page.fill("#source-user","different");
    await page.click(".settings-save");
    await page.waitForSelector(".settings-save",{state:"hidden"});
    await page.click(settings);
    await importFile();
    assert.equal(await page.locator("#progress-sync:visible").count(),0);
    assert.deepEqual([...sender.errors,...receiver.errors],[]);
  } finally { await sender.page.close(); await page.close(); }
}

async function matches(browser) {
  const {page,errors} = await fixture(browser);
  const controls = name => page.locator("#evening "+command(name));
  try {
    await page.goto(origin);
    await page.click("#viewer-grid [data-value=partner]");
    await page.click(movies);
    await page.waitForSelector(".poster-grid .tile");
    await page.click("#evening-open");
    await controls("pair-viewers").click();
    await controls("viewer").first().click();
    await controls("viewer").last().click();
    await controls("tv-vote").click();
    const choice = await controls("toggle-pick").first().locator("strong").innerText();
    for (let turn=0;turn<2;turn++) {
      if (turn) await page.keyboard.press("Enter");
      await controls("toggle-pick").first().click();
      if (!turn) await controls("toggle-pick").last().click();
      await controls("finish-turn").click();
    }
    assert.equal(await controls("choose").count(),1);
    await page.reload();
    await chooseViewer(page);
    await page.click(movies);
    await page.waitForSelector(".poster-grid .tile");
    await page.click("#evening-open");
    await controls("past-matches").click();
    assert.equal(await controls("choose").count(),1);
    assert.equal(await controls("choose").locator("strong").innerText(),choice);
    await page.keyboard.press("ArrowUp");
    await page.waitForSelector("#evening [data-cmd=save-matches]:focus");
    await page.keyboard.press("Enter");
    assert.equal(await controls("save-matches").getAttribute("aria-pressed"),"true");
    for (const [profile, expected] of [["partner",false],["together",true]]) {
      await page.reload();
      await page.click('#viewer-grid [data-value="'+profile+'"]');
      await page.click(movies);
      const tile = page.locator(".poster-grid .tile").filter({hasText:choice}).first();
      await tile.click();
      await page.waitForSelector(".detail [data-cmd=save-title]");
      assert.equal(await page.locator(".detail [data-cmd=save-title][data-active]").count(),Number(expected));
    }
    assert.deepEqual(errors,[]);
  } finally { await page.close(); }
}

async function approvals(browser) {
  const {page,errors} = await fixture(browser);
  try {
    await page.goto(origin);
    await chooseViewer(page);
    await page.click(movies);
    await page.click(movie(100));
    await page.click(command("kids-allow"));
    for (const key of "13571357") await page.keyboard.press(key);
    await page.waitForSelector('[data-cmd=kids-allow][aria-pressed=true]');
    await page.click(settings);
    await page.click("#kids-approved");
    await page.waitForSelector("[data-cmd=kids-revoke]:focus");
    assert.match(await page.textContent("#kids-approvals"),/Orbit/);
    await page.keyboard.press("Enter");
    await page.waitForSelector("#kids-approved:focus");
    assert.equal(await page.locator(command("kids-revoke")).count(),0);
    await page.reload();
    await page.click("#viewer-kids");
    await page.waitForSelector("#kids-home .empty");
    assert.equal(await page.locator(".tile:visible,#kids-approved:visible,#progress-sync:visible").count(),0);
    assert.deepEqual(errors,[]);
  } finally { await page.close(); }
}

(async()=>{
  const browser = await chromium.launch({channel:process.env.BROWSER_CHANNEL});
  try {
    for (const check of [sync,matches,approvals]) {
      try { await check(browser); console.log(check.name,"passed"); }
      catch (error) { console.error(check.name,error); process.exitCode = 1; }
    }
  } finally { await browser.close(); }
})().catch(error=>{console.error(error);process.exitCode=1;});
