const assert = require("node:assert/strict");
const { chromium } = require("playwright");
const { fixture, chooseViewer, origin } = require("./search.cjs");

const movies = Array.from({length: 18}, (_, i) => ({
  stream_id: 101+i, name: "Story "+String.fromCharCode(65+i), category_id:"1",
  year:"2025", rating:"8.1", duration:"01:43:00", genre:i%2?"Drama":"Comedy", container_extension:"mp4"
}));
const feeds = {
  get_vod_streams: movies,
  get_series: movies.map(({stream_id, ...row}) => ({...row, series_id:stream_id+200, name:"Show "+stream_id})),
  get_series_info: { episodes: { "1": Array.from({length:14}, (_,i) => ({
    id: String(300+i), title: "Episode "+i, episode_num:i+1, container_extension:"mp4"
  })) } }
};
async function delayedResume(browser, cancel) {
  let release;
  const waiting = new Promise(resolve => { release = resolve; });
  const series = {kind:"series",id:"200",title:"Orbit Again"};
  const {page,errors} = await fixture(browser, {
    library: {series:{"f39a210b5d1ac46b:Series:200":{series,episode_id:"301",season:1,episode:1,finished:false}}},
    beforeFeed: action => action === "get_series_info" ? waiting : undefined
  });
  try {
    await page.goto(origin);
    await chooseViewer(page);
    await page.click("#navigation [data-value=series]");
    const request = page.waitForRequest(req => req.url().includes("action=get_series_info"));
    await page.click("[data-cmd=continue-item]");
    await request;
    await page.keyboard.press("/");
    await page.waitForSelector("#search-keyboard:visible");
    if (cancel) await page.keyboard.press("Escape");
    const ready = page.waitForResponse(response => response.url().includes("action=get_series_info"));
    release();
    await ready;
    await page.waitForTimeout(300);
    assert.ok(!await page.isVisible("#player"),"Delayed episodes must not interrupt a new action");
    if (!cancel) await page.keyboard.press("Escape");
    await page.waitForSelector("[data-cmd=episode]");
    assert.deepEqual(errors,[]);
  } finally { release(); await page.close(); }
}

async function remote(browser, width, locale) {
  const {page,errors} = await fixture(browser, {feeds});
  const press = async (...keys) => {
    for (const key of keys) {
      if (key === "Back" || key === "Yellow") {
        await page.evaluate(keyCode => document.activeElement.dispatchEvent(
          new KeyboardEvent("keydown",{keyCode, bubbles:true, cancelable:true})
        ),key==="Back"?461:405);
      } else {
        await page.keyboard.press(key);
      }
    }
  };
  const failed = [];
  const check = async (label, selector) => {
    if (!await page.evaluate(selector => document.activeElement.matches(selector),selector)) {
      failed.push([label,await page.evaluate(() => document.activeElement.id || document.activeElement.dataset.cmd || document.activeElement.tagName)]);
    }
  };
  try {
    await page.setViewportSize({width,height:width*9/16});
    await page.addInitScript(locale=>{window.webOSSystem={locale}},locale);
    const start = async () => {
      await page.goto(origin);
      await chooseViewer(page);
      await page.waitForSelector(".result-row");
    };
    const catalog = async view => {
      await start();
      await press("ArrowLeft","ArrowDown","ArrowDown");
      if (view === "series") await press("ArrowDown");
      await press("Enter");
      await page.waitForSelector("#evening-open");
      await press("ArrowRight");
      await check("Enter toolbar", '[data-cmd=catalog-section][data-value=home]');
    };
    await start();
    await press("ArrowRight","ArrowUp");
    await page.keyboard.down("Enter");
    await page.keyboard.down("Enter");
    await page.keyboard.up("Enter");
    await check("Hold OK in guide",".guide-programme,.guide-channel");
    await start();
    await press("ArrowRight","ArrowUp","Enter");
    await page.waitForSelector('.guide-programme[aria-current=time]');
    await check("Open guide",".guide-programme,.guide-channel");
    await press("Back");
    await page.waitForSelector("[data-cmd=open-guide]");
    await check("Close guide","[data-cmd=open-guide]");
    await catalog("movies");
    await press("ArrowDown","ArrowDown","ArrowRight","ArrowRight","ArrowRight");
    await check("Stay in hero",".hero-actions [data-cmd=save-title]");
    await catalog("series");
    await press("ArrowDown","ArrowDown","ArrowDown","Enter");
    await page.waitForSelector(".episode");
    await press("ArrowRight","ArrowRight","ArrowRight","ArrowRight");
    await check("Stay in series actions",".title-actions [data-cmd=kids-allow]");
    await catalog("movies");
    await press("ArrowDown","ArrowDown","ArrowDown","ArrowRight","ArrowRight","Enter");
    await page.waitForSelector("[data-cmd=watch]:focus");
    const title = await page.locator(".detail h1, .detail h2").first().innerText();
    await page.waitForSelector("[data-cmd=watch-subtitles]:enabled");
    await press("ArrowRight");
    await check("Before search","[data-cmd=watch-subtitles]");
    await press("Yellow");
    await page.waitForSelector("#search-keyboard:not([hidden])");
    await press("A","Back");
    await check("Cancel search","[data-cmd=watch-subtitles]");
    if (await page.locator(".detail").count()) {
      assert.equal(await page.locator(".detail h1, .detail h2").first().innerText(),title);
    }
    await press("Yellow","ArrowUp","ArrowRight","Enter");
    await check("Switch search scope",'[data-cmd=search-scope][data-value=series]');
    await press("Back");
    await check("Cancel in another scope","[data-cmd=watch-subtitles]");
    await catalog("movies");
    await press("ArrowRight","Enter","Enter","Enter","Enter","Enter");
    const vote = () => press("Enter","ArrowRight","Enter","ArrowDown","ArrowDown","ArrowDown","ArrowDown","Enter");
    await vote();
    await press("Enter");
    await vote();
    const matches = page.locator("#evening [data-cmd=choose]");
    assert.equal(await matches.count(),2);
    const choices = await matches.allInnerTexts();
    await press("ArrowRight","Enter");
    await page.waitForSelector("[data-cmd=watch]:focus");
    await press("Back");
    await check("Return to second match",'#evening [data-cmd=choose][data-value="1"]');
    if (await matches.count()) assert.deepEqual(await matches.allInnerTexts(),choices);
    assert.deepEqual(errors,[]);
    assert.deepEqual(failed,[]);
    console.log("Remote routes passed",width,locale);
  } finally { await page.close(); }
}

// Check individual edges on a small, static catalog. Real remote sequences run above without focus injection.
async function reachable(browser, width, locale) {
  const {page,errors} = await fixture(browser, {feeds:{
    ...feeds,
    get_vod_streams: movies.slice(0,3),
    get_series: feeds.get_series.slice(0,3),
    get_live_streams: Array.from({length:17}, (_,i)=>({
      stream_id:501+i, stream_type:i>12?"radio":"live", name:(i>12?"Radio ":"Channel ")+(i+1),
      category_id:"1", epg_channel_id:"ch"+(i+1)
    }))
  }});
  let tested = 0;
  async function check(name) {
    await page.mouse.move(width-2,3);
    const result = await page.evaluate(()=>{
      const root = document.querySelector("#content");
      const items = Array.from(root.querySelectorAll("button:enabled,input:enabled"))
        .filter(el=>el.offsetWidth && el.offsetHeight);
      const send = (key,keyCode)=>document.activeElement.dispatchEvent(
        new KeyboardEvent("keydown",{key,keyCode,bubbles:true,cancelable:true})
      );
      const leaveSidebar = () => {
        if (document.activeElement.closest("#sidebar")) send("ArrowRight",39);
      };
      leaveSidebar();
      const start = items.indexOf(document.activeElement);
      const edges = items.map(el=>["ArrowLeft","ArrowUp","ArrowRight","ArrowDown"].map((key,i)=>{
        leaveSidebar();
        el.focus({preventScroll:true});
        send(key,37+i);
        return items.indexOf(document.activeElement);
      }));
      const seen = new Set([start]);
      for (const n of seen) {
        for (const dest of edges[n]||[]) if (dest>=0) seen.add(dest);
      }
      return {
        start, moves:items.length*4,
        missing:items.filter((el,i)=>!seen.has(i)||!el.isConnected).map(el=>el.id||el.dataset.cmd)
      };
    });
    const label = [name,width,locale].join(" ");
    assert.ok(result.start>=0,label+" initial focus");
    assert.deepEqual(result.missing,[],label);
    tested += result.moves;
  }
  try {
    await page.setViewportSize({width,height:width*9/16});
    await page.addInitScript(locale=>{window.webOSSystem={locale}},locale);
    await page.goto(origin);
    await chooseViewer(page);
    for (const [view,ready] of Object.entries({
      settings:".settings-save", radio:".radio-card", live:".result-row",
      library:".library-tabs", series:".poster-grid .tile", movies:".poster-grid .tile"
    })) {
      await page.click('#navigation [data-value="'+view+'"]');
      await page.waitForSelector(ready);
      await check(view);
      if (view === "movies" || view === "series") {
        await page.locator(".poster-grid .tile").first().click();
        await page.waitForSelector(view==="series"?".episode":"[data-cmd=watch-subtitles]:enabled");
        await check(view+" detail");
        await page.keyboard.press("Escape");
      }
    }
    assert.deepEqual(errors,[]);
    return tested;
  } finally { await page.close(); }
}

(async()=>{
  const browser = await chromium.launch({channel:process.env.BROWSER_CHANNEL});
  try {
    await delayedResume(browser, false);
    await delayedResume(browser, true);
    let moves = 0;
    for (const locale of ["nl","en","de","fr"]) {
      for (const width of [1920,1280,960]) {
        if (width >= 1280) await remote(browser,width,locale);
        moves += await reachable(browser,width,locale);
      }
    }
    console.log("Directional transitions checked",moves);
  } finally { await browser.close(); }
})().catch(error=>{console.error(error);process.exitCode=1;});
