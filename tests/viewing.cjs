const {chromium} = require("playwright");
const assert = require("node:assert/strict");
const {setup, feeds} = require("./family.cjs");

const nav = (p,name)=>p.click('#navigation [data-value="'+name+'"]');
const cmd = name=>'[data-cmd="'+name+'"]';
const movie = '.poster-grid [data-value="Movie:100"]';
const press=async (p,...keys)=>{for(const key of keys) await p.keyboard.press(key);};
const snapshot=async(p,id)=>{
  if(process.env.PREVIEW_DIR) await p.screenshot({path:process.env.PREVIEW_DIR+"/"+id+".png"});
};
const time=async(p,at)=>p.locator("#video").evaluate((v,t)=>{
  v.currentTime=t;
  v.dispatchEvent(new Event("timeupdate"));
},at);
const setHour=async(p,hour,minute=0)=>{
  const at=await p.evaluate(([h,m])=>new Date().setHours(h,m,0,0),[hour,minute]);
  await p.clock.setFixedTime(at);
};

async function live(browser) {
  const {page:p,errors}=await setup(browser,{settings:{playback_webhook:"https://host/api/webhook/test"}});
  const events=[];
  await p.route("**/api/webhook/test?*",r=>{
    events.push(new URL(r.request().url()).searchParams);
    return r.fulfill({body:"ok"});
  });
  const stamp=offset=>new Date(Date.now()+offset).toISOString().slice(0,19).replace(/\D/g,"")+" +0000";
  await p.route("**/xmltv.php?*",r=>r.fulfill({contentType:"application/xml",body:
    '<tv><programme channel="channel0" start="'+stamp(-300000)+'" stop="'+stamp(600000)+'"><title>Wave One</title><category>Sport</category></programme></tv>'}));
  await p.click(".result-row");
  await press(p,"ArrowUp");
  await p.click("#live-guide-switch");
  const first=".guide-channel[data-value='1']";
  await p.waitForSelector(".guide-programme:has-text('Wave One')");
  await p.focus(first);
  await press(p,"ArrowLeft","ArrowUp");
  await p.waitForSelector(cmd("live-guide-sports")+":focus");
  await press(p,"Enter");
  await p.waitForSelector(".guide-result-tile:has-text('Wave One')");
  await press(p,"ArrowDown","Enter");
  await p.waitForSelector(cmd("live-guide-archive")+":visible");
  assert.match(await p.innerText(cmd("live-guide-archive")),/begin/);
  await press(p,"Escape","Escape");
  await p.waitForSelector(cmd("live-guide-sports")+":focus");
  await press(p,"ArrowRight","Enter");
  await p.waitForSelector("#player[data-mini]");
  await p.waitForSelector("#live-now .live-current-channel:visible");
  const rect=await p.locator("#live-now").boundingBox();
  assert.ok(rect.x > 640 && rect.y + rect.height < 330);
  await snapshot(p,"mini");
  assert.equal(await p.isVisible("#secondary"),false);
  await press(p,"ArrowRight","Enter","ArrowDown","ArrowDown","Enter");
  await p.waitForSelector("#player[data-multi] #secondary:visible");
  assert.equal(await p.evaluate(()=>document.querySelector("#secondary").muted),true);
  assert.notEqual(await p.evaluate(()=>document.querySelector("#secondary").src),await p.evaluate(()=>document.querySelector("#video").src));
  await snapshot(p,"multi");
  await press(p,"Escape");
  await p.waitForSelector("#secondary",{state:"detached"});
  assert.equal(await p.locator("video").count(),1);
  assert.ok(await p.isVisible("#video"));
  await p.waitForTimeout(1200);
  assert.ok(events.some(e=>e.get("scene")==="sport" && e.get("kind")==="live"));
  assert.ok(events.every(e=>Array.from(e.keys()).sort().join()==="kind,scene,sent,state"));
  await press(p,"ArrowUp");
  await p.click("#live-guide-switch");
  await p.click(cmd("live-guide-multi"));
  await p.locator(".guide-channel").nth(2).click();
  await p.waitForSelector("#player[data-multi]");
  await p.evaluate(()=>window.dispatchEvent(new Event("memorypressure")));
  assert.ok(await p.isHidden("#secondary"));
  assert.ok(await p.isVisible("#video"));
  await press(p,"ArrowUp");
  await p.click("#live-guide-switch");
  await p.click(cmd("live-guide-multi"));
  await p.click(".guide-programme:has-text('Wave One')");
  await p.click(cmd("live-guide-archive"));
  await p.waitForFunction(()=>document.querySelector("#video").src.includes("/timeshift/"));
  await p.waitForTimeout(1200);
  assert.equal(events.at(-1).get("kind"),"live");
  assert.ok(!events.some(e=>e.get("scene")==="movie"));
  await p.click("#player-back");
  await p.click(".guide-detail "+cmd("live-guide-tune"));
  await p.waitForFunction(()=>document.querySelector("#video").src.includes("/live/"));
  assert.ok(await p.isVisible("#video"));
  assert.deepEqual(errors,[]);
  await p.close();
}

async function sportsPages(browser){
  const {page:p,errors}=await setup(browser,{hour:12});
  const now=await p.evaluate(()=>Date.now());
  const stamp=offset=>new Date(now+offset*60000).toISOString().slice(0,19).replace(/\D/g,"")+" +0000";
  const xml=Array.from({length:70},(_,i)=>
    '<programme channel="channel0" start="'+stamp(i*6)+'" stop="'+stamp(i*6+6)+'"><title>Wave '+i+'</title><category>Sport</category></programme>'
  ).join("");
  await p.route("**/xmltv.php?*",r=>r.fulfill({contentType:"application/xml",body:"<tv>"+xml+"</tv>"}));
  await p.click(".result-row");
  await press(p,"ArrowUp");
  await p.click("#live-guide-switch");
  await p.waitForSelector(".guide-programme:has-text('Wave 0')");
  await p.click(cmd("live-guide-sports"));
  const events=p.locator(".guide-result-tile");
  assert.equal(await events.count(),12);
  await press(p,"ArrowDown");
  await events.last().focus();
  await press(p,"ArrowRight");
  await p.waitForSelector(".guide-result-tile:focus:has-text('Wave 12')");
  await press(p,"PageDown","PageDown","PageDown","PageDown");
  await p.waitForSelector(".guide-result-tile:focus:has-text('Wave 60')");
  assert.equal(await events.count(),10);
  await press(p,"Enter","Escape");
  await p.waitForSelector(".guide-result-tile:focus:has-text('Wave 60')");
  await press(p,"PageUp");
  await p.waitForSelector(".guide-result-tile:focus:has-text('Wave 48')");
  assert.deepEqual(errors,[]);
  await p.close();
}

async function explore(browser) {
  const data=structuredClone(feeds);
  for(const item of data.get_vod_streams) Object.assign(item,{cast:"Actor One, Actor Two",genre:"Drama"});
  data.get_vod_info.info={plot:"Example",cast:"Actor One",director:"Director One",youtube_trailer:"Ri1PaT8a-b_"};
  const {page:p,errors}=await setup(browser,{feeds:data,settings:{watch_genres:{together:["drama"]}}});
  let requests=0;
  await p.route("https://www.youtube-nocookie.com/**",r=>{requests++;return r.fulfill({body:"",contentType:"text/html"})});
  await nav(p,"movies");
  await p.waitForSelector(movie);
  await p.click("#evening-open");
  await p.click('#evening [data-cmd=weekend]');
  await p.waitForSelector(".evening-card");
  assert.equal(await p.locator(".evening-card").count(),3);
  await press(p,"Escape");
  if(await p.isVisible("#evening")) await press(p,"Escape");
  await p.click(movie);
  const person=cmd("credit-person")+":has-text('Actor One')";
  await p.click(person);
  await p.waitForSelector(".explore-heading");
  assert.ok(await p.isVisible('[data-value="Movie:101"]'));
  assert.equal(await p.isVisible('[data-value="Movie:100"]'),false);
  await press(p,"Escape");
  await p.waitForSelector(person+":focus");
  assert.equal(requests,0);
  await p.click(cmd("show-trailer"));
  await p.waitForSelector(".trailer-preview svg");
  await p.waitForLoadState("load");
  assert.equal(requests,1);
  await press(p,"Escape");
  await p.waitForSelector(cmd("show-trailer")+":focus");
  assert.equal(await p.locator("iframe").count(),0);
  assert.deepEqual(errors,[]);
  await p.close();
}

async function timer(browser) {
  const incoming=structuredClone(feeds);
  incoming.get_vod_streams[0].genre="Drama";
  const {page:p,errors}=await setup(browser,{feeds:incoming,hour:22});
  await setHour(p,22);
  await nav(p,"settings");
  await p.click("#home-sleep");
  await p.click("#home-night");
  assert.match(await p.innerText("#home-sleep"),/15 min/);
  await nav(p,"movies");
  await p.click(movie);
  await p.click(".detail [data-cmd=watch]");
  const video=p.locator("#video");
  await video.evaluate(v=>v.dispatchEvent(new Event("loadedmetadata")));
  await time(p,120);
  await p.waitForFunction(()=>document.querySelector("#video").volume<0.7);
  for(let i=1;i<=2;i++){
    await p.clock.setFixedTime(await p.evaluate(()=>Date.now()+1000));
    await time(p,120+i);
    await p.waitForTimeout(1100);
  }
  await setHour(p,22,15);
  await p.waitForSelector("#player[hidden]",{state:"attached"});
  assert.equal(await video.evaluate(v=>v.volume),1);
  await nav(p,"settings");
  assert.match(await p.innerText("#home-sleep"),/Uit/);
  assert.match(await p.innerText("#year-review"),/Films 1/);
  assert.match(await p.innerText("#year-review"),/Drama/);
  assert.match(await p.innerText("#home-night"),/Aan/);
  await p.reload();
  await p.waitForSelector("#viewer-grid [aria-pressed=true]:focus");
  await press(p,"Enter");
  await nav(p,"settings");
  assert.match(await p.innerText("#home-night"),/Aan/);
  assert.deepEqual(errors,[]);
  await p.close();
}

async function children(browser) {
  const {page:p,errors}=await setup(browser,{hour:17});
  await setHour(p,17,59);
  await nav(p,"movies");
  await p.click(movie);
  await p.click(cmd("kids-allow"));
  await p.waitForSelector("#parent-pin:not([hidden])");
  await press(p,..."13571357");
  await p.waitForSelector("[data-cmd=kids-allow][aria-pressed=true]");
  await press(p,"Escape");
  await nav(p,"settings");
  await p.click("#home-limit");
  await p.click("#home-bed");
  await p.reload();
  await p.click("#viewer-kids");
  await p.click(movie);
  await p.click(".detail [data-cmd=watch]");
  await p.waitForSelector("#player:visible");
  await setHour(p,18);
  await p.waitForSelector("#viewer-kids:focus");
  assert.equal(await p.isVisible("#video"),false);
  assert.match(await p.innerText("#viewer-error"),/kijktijd/);
  await press(p,"Enter");
  await p.waitForSelector("#viewer-kids:focus");
  assert.equal(await p.isVisible("#video"),false);
  await p.click("#viewer-grid [aria-pressed=true]");
  await p.waitForSelector("#parent-pin:not([hidden])");
  assert.deepEqual(errors,[]);
  await p.close();
}

async function credits(browser) {
  const data=structuredClone(feeds);
  data.get_series_info.episodes[1][0].info={credits_start:6440};
  const {page:p,errors}=await setup(browser,{feeds:data});
  await nav(p,"series");
  await p.click('.poster-grid [data-value="Series:200"]');
  await p.click(cmd("series-start"));
  await p.waitForSelector("#player-next-episode:visible");
  await p.locator("#video").evaluate(v=>v.dispatchEvent(new Event("loadedmetadata")));
  await time(p,6400);
  assert.ok(await p.isHidden("#skip-intro"));
  await time(p,6445);
  await p.waitForSelector("#skip-intro:visible");
  await time(p,6300);
  await p.waitForSelector("#skip-intro[hidden]",{state:"attached"});
  await time(p,6448);
  await p.focus("#skip-intro");
  await press(p,"Enter");
  await p.waitForFunction(()=>document.querySelector("#video").src.includes("302."));
  assert.deepEqual(errors,[]);
  await p.close();
}

(async()=>{
  const browser=await chromium.launch({channel:process.env.BROWSER_CHANNEL});
  try {
    for(const test of [credits,live,sportsPages,explore,timer,children]) if(!process.env.CASE || process.env.CASE===test.name){
      try { await test(browser); console.log(test.name,"passed"); }
      catch(e){
        console.error(test.name,e);
        for(const c of browser.contexts()) for(const p of c.pages()){
          await snapshot(p,test.name+"-error");
          console.error(await p.evaluate(()=>[document.activeElement?.outerHTML.slice(0,130),document.body.innerText.slice(-250)]).catch(()=>null));
        }
        process.exitCode=1;
      }
    }
  } finally { await browser.close(); }
})();
