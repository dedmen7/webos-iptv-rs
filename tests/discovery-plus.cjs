const assert = require("node:assert/strict");
const { chromium } = require("playwright");
const { fixture, chooseViewer, origin } = require("./search.cjs");
const { setup: playerFixture } = require("./family.cjs");

const films = [
  ["Early Flight", 2021, 84, 5, 1],
  ["Exit Dawn", 2018, 92, 3, 5],
  ["Rivers", 2024, 90, 2, 4],
  ["Over The Sun", 2019, 60, 4, 3],
  ["Nightfall", 2023, 81, 1, 2],
].map(([name, year, duration, views, added], i) => ({
  name, year, duration, stream_id: 100 + i, genre: "Thriller", category_id: "1",
  collection_id: i < 2 ? 88 : 0, views_7d: views, added: 1700000000 + added,
  container_extension: "mp4", rating: "7.4",
}));
const shows = [{series_id:200, name:"Coast", category_id:"1", genre:"Thriller", year:2020}];
const key = "f39a210b5d1ac46b:Movie:104";
const initial = {
  positions:{[key]:93},
  recent:{[key]:{id:"104", title:"Nightfall", kind:"movie"}},
};
const tab = (page,section) => page.click('#navigation [data-value="'+section+'"]');
const list = (page,id) => page.locator("#"+id+" .poster-card").evaluateAll(items=>items.map(x=>x.dataset.value));
const setup = async (browser,options) => {
  const result = await fixture(browser, options);
  await result.page.goto(origin);
  await chooseViewer(result.page);
  await result.page.waitForSelector(".result-row");
  return result;
};

async function titles(browser) {
  const {page,errors} = await setup(browser,{
    feeds:{get_vod_streams:films}, library:initial,
    settings:{watch_genres:{together:["thriller"]}},
  });
  await tab(page,"movies");
  await page.waitForSelector("#added-titles .poster-card");
  assert.equal((await list(page,"added-titles"))[0],"Movie:101");
  assert.equal((await list(page,"weekly-titles"))[0],"Movie:100");
  assert.deepEqual(new Set(await list(page,"quick-titles")),new Set(["Movie:100","Movie:103"]));
  assert.equal(await page.locator("#hidden-gems").count(),0,"no hidden gems without vote counts");
  await page.click('#recommended-titles .poster-card');
  await page.waitForSelector('[data-cmd=watch-subtitles]:enabled');
  assert.match(await page.innerText(".discovery-reason"),/Thriller/);
  await page.click(".detail .back-button");
  await page.click('.poster-grid [data-value="Movie:100"]');
  await page.waitForSelector("#collection-titles .poster-card");
  assert.deepEqual(await list(page,"collection-titles"),["Movie:101","Movie:100"]);
  await page.click(".detail .back-button");
  await page.click('.poster-grid [data-value="Movie:104"]');
  await page.waitForSelector('[data-cmd=watch-subtitles]:enabled');
  const hide = page.locator('[data-cmd=resume-visibility]');
  await hide.click();
  assert.equal(await hide.getAttribute("aria-pressed"),"true");
  await page.reload();
  await chooseViewer(page);
  await tab(page,"movies");
  await page.waitForSelector(".poster-grid");
  assert.equal(await page.locator("#continue-watching").count(),0);
  await page.click('.poster-grid [data-value="Movie:104"]');
  assert.match(await page.innerText("#resume-movie"),/1:33/,"hiding keeps the resume point");
  await hide.click();
  await page.click(".detail .back-button");
  await page.waitForSelector('#continue-watching [data-value="Movie:104"]');
  assert.deepEqual(errors,[]);
  await page.close();
}

async function returnToRow(browser) {
  const {page,errors}=await setup(browser,{feeds:{get_vod_streams:films}});
  try {
    await tab(page,"movies");
    const first = '.poster-grid [data-value="Movie:100"]';
    const next = '#related-movies [data-value="Movie:101"]';
    await page.click(first);
    await page.waitForSelector(next);
    await page.locator(next).focus();
    await page.keyboard.press("Enter");
    await page.waitForSelector('#related-movies [data-value="Movie:100"]');
    await page.keyboard.press("Escape");
    assert.equal(await page.locator(next + ":focus").count(),1,"restore the related row, not the matching collection card");
    for (let i=0; i<12; ++i) {
      const row = i % 2 ? '#related-movies [data-value="Movie:100"]' : next;
      await page.locator(row).focus();
      await page.keyboard.press("Enter");
      await page.waitForSelector(i % 2 ? next : '#related-movies [data-value="Movie:100"]');
    }
    for (let i=0; i<6 && await page.locator(".detail").count(); ++i) {
      await page.keyboard.press("Escape");
    }
    assert.equal(await page.locator(first + ":focus").count(),1,"keep the catalog reachable after a long chain of suggestions");
    await page.click(first);
    await page.click('#collection-titles [data-value="Movie:100"]');
    await page.keyboard.press("Escape");
    assert.equal(await page.locator(first + ":focus").count(),1,"selecting the open title should not grow history");
    assert.deepEqual(errors,[]);
  } finally { await page.close(); }
}

async function personalSuggestions(browser) {
  const scope = "f39a210b5d1ac46b";
  const {page,errors}=await setup(browser,{
    feeds:{get_vod_streams:films.map(row=>row.stream_id === 104 ? {...row,year:2097} : row)},
    library:{
      watched:[scope+":Movie:102"],
      opinions:{[scope]:[{kind:"movie",id:"103",title:["over the sun",2019],genres:[],credits:[],reaction:"Pass"}]},
    },
  });
  try {
    await tab(page,"movies");
    await page.click('.poster-grid [data-value="Movie:100"]');
    await page.waitForSelector("#related-movies .poster-card");
    assert.deepEqual(await list(page,"related-movies"),["Movie:101"],
      "skip finished, dismissed and unreleased titles");
    assert.deepEqual(errors,[]);
  } finally { await page.close(); }
}

async function favoriteReason(browser) {
  const rows = films.map((item, index) => ({...item,genre:index < 3 ? "Thriller" : "Comedy"}));
  for (const [locale,expected] of [
    ["nl","Omdat Early Flight op je lijst staat"],
    ["en","Because Early Flight is on your list"],
  ]) {
    const {page,errors}=await setup(browser,{
      locale, feeds:{get_vod_streams:rows},
      library:{favorites:{"f39a210b5d1ac46b:Movie:100":{id:"100",title:"Early Flight",kind:"movie",genres:["thriller"]}}},
      settings:{watch_genres:{together:["comedy"]}},
    });
    try {
      await tab(page,"movies");
      await page.waitForSelector("#because-watched .poster-card", {timeout:3000});
      assert.equal((await page.innerText("#because-watched")).split("\n")[0],expected);
      assert.deepEqual(errors,[]);
    } finally { await page.close(); }
  }
}

async function follow(browser) {
  let phase=0;
  const feeds={get_series:shows,get_series_info:{episodes:{1:[{id:301,episode_num:1}]}}};
  const {page,errors}=await setup(browser,{feeds,beforeFeed(action){
    if(action==="get_series_info")phase++;
  }});
  await tab(page,"series");
  await page.click('.poster-grid [data-value="Series:200"]');
  await page.waitForSelector(".episode");
  const button=page.locator("[data-cmd=follow-series]");
  await button.click();
  assert.equal(await button.getAttribute("aria-pressed"),"true");
  await page.click(".detail .back-button");
  await page.waitForSelector("#followed-titles .poster-card");
  assert.equal(phase,1,"do not refetch the baseline on every render");
  feeds.get_series_info.episodes[1].push({id:302,episode_num:2});
  await page.addInitScript(()=>{const now=Date.now();Date.now=()=>now+86400000;});
  await page.reload();
  await chooseViewer(page);
  const checked=page.waitForResponse("**/player_api.php*get_series_info*");
  await tab(page,"series");
  await (await checked).finished();
  await page.waitForSelector(".poster-grid");
  assert.equal(phase,2);
  await page.waitForSelector("#followed-updates .poster-card");
  assert.match(await page.innerText("#followed-updates"), /S01E02/);
  await tab(page,"movies");
  await tab(page,"series");
  await page.waitForSelector("#followed-updates .poster-card");
  await page.click("#followed-updates .poster-card");
  await page.waitForSelector(".episode");
  assert.equal(await page.locator(".episode").count(),2);
  await button.click();
  assert.equal(await button.getAttribute("aria-pressed"),"false");
  await page.click(".detail .back-button");
  assert.equal(await page.locator("#followed-titles,#followed-updates").count(),0);
  assert.deepEqual(errors,[]);
  await page.close();
}

const showKey = "f39a210b5d1ac46b:Series:200";
const episodeKey = "f39a210b5d1ac46b:Episode:302";
function episodeLibrary({ finished = true, watch = {} } = {}) {
  const series = { id:"200", kind:"series", title:"Coast" };
  const progress = { series, episode_id:"302", season:1, episode:2, finished };
  return {
    series:{ [showKey]:progress },
    watching:{ [showKey]:{ updated:101, duration:3600, ...watch } },
    positions:finished ? {} : { [episodeKey]:3540 },
  };
}
const episodes = () => ({ get_series:[...shows], get_series_info:{ episodes:{ 1:[
  {id:301,episode_num:1}, {id:302,episode_num:2}, {id:402,episode_num:2},
] } } });

async function episodeArrival(browser) {
  const feeds = episodes();
  feeds.get_series_info.episodes[1].push({id:304,episode_num:4},{id:303,episode_num:3,title:"A spoiler"});
  const library = episodeLibrary({watch:{has_next:false,next_episode_check:Math.floor(Date.now()/1000)+36000}});
  const other = showKey.replace(":Series:", ".tom:Series:");
  library.series[other] = library.series[showKey];
  library.watching[other] = { has_next:true, new_episode:[3,7] };
  let release, requests = 0;
  const gate = new Promise(resolve=>{ release=resolve; });
  const {page,errors} = await playerFixture(browser,{feeds,library,beforeFeed(action) {
    if(action==="get_series_info") { requests++; return gate; }
  }});
  try {
    await tab(page,"series");
    const first = page.locator(".poster-grid .poster-card").first();
    await first.focus();
    assert.equal(await page.locator("#episode-rows").count(),0,"no empty shelf before the provider responds");
    const before = await first.evaluate(el=>{window.savedCard=el;return el.getBoundingClientRect().top;});
    release();
    const card = page.locator("#new-episodes .poster-card");
    await card.waitFor();
    assert.equal(await page.locator("#search-results > #episode-rows:first-child").count(),1,"new episodes come first");
    assert.equal(await card.count(),1);
    assert.match(await card.innerText(),/Coast/);
    assert.match(await card.innerText(),/S01E03/);
    assert.doesNotMatch(await card.innerText(),/spoiler|S03E07/);
    assert.equal(await page.evaluate(()=>document.activeElement===window.savedCard),true);
    assert.ok(Math.abs((await first.boundingBox()).y-before)<=1, "late results leave the selection in place");
    assert.equal(await page.locator("#continue-watching [data-value='Series:200']").count(),0);
    await tab(page,"movies");
    assert.equal(await page.locator("#new-episodes").count(),0);
    await tab(page,"series");
    await card.waitFor();
    assert.equal(requests,1,"reuse confirmed episodes on return");
    await card.focus();
    await page.keyboard.press("Enter");
    await page.waitForSelector("#player");
    await page.waitForFunction(()=>document.querySelector("#video").currentSrc.includes("/303."));
    assert.equal(requests,1,"play the announced episode without requesting the same list again");
    await page.locator("#video").evaluate(video=>{
      video.currentTime=16;
      video.dispatchEvent(new Event("timeupdate"));
    });
    await page.click("#player-back");
    await page.waitForSelector("#player",{state:"hidden"});
    await tab(page,"series");
    await page.waitForSelector("#continue-watching [data-value='Series:200']");
    assert.equal(await page.locator("#new-episodes").count(),0,"starting the new episode clears the alert");
    assert.deepEqual(errors,[]);
  } finally { release(); await page.close(); }
}

async function stoppedInCredits(browser) {
  const feeds = episodes();
  const library = episodeLibrary({finished:false});
  let requests=0;
  const {page,errors} = await setup(browser,{feeds,library,beforeFeed(action){
    if(action==="get_series_info")requests++;
  }});
  try {
    const checked=page.waitForResponse("**/player_api.php*get_series_info*");
    await tab(page,"series");
    await (await checked).finished();
    await page.waitForTimeout(100);
    assert.equal(await page.locator("#new-episodes").count(),0,"a different edition is not a new episode");
    await tab(page,"movies");
    await tab(page,"series");
    await page.waitForSelector(".poster-grid");
    assert.equal(requests,1,"opening Series repeatedly does not poll the provider");
    await tab(page,"movies");
    feeds.get_series_info.episodes[2]=[{id:401,episode_num:1}];
    await page.evaluate(()=>{const now=Date.now.bind(Date);Date.now=()=>now()+16*60*1000;});
    await tab(page,"series");
    const alert=page.locator("#new-episodes .poster-card");
    await alert.waitFor();
    assert.match(await alert.innerText(),/S02E01/);
    assert.equal(requests,2);
    await alert.click();
    await page.waitForSelector('.episode[data-value="302"][data-resume]');
    assert.equal(requests,2,"opening the updated list must reuse the arrival check");
    assert.equal(await page.isVisible("#player"),false,"never skip the saved ending");
    assert.deepEqual(errors,[]);
  } finally { await page.close(); }
}

async function leaveBeforeUpdate(browser) {
  const feeds = episodes();
  feeds.get_series_info.episodes[1].push({id:303,episode_num:3});
  let release;
  const gate = new Promise(resolve=>{release=resolve;});
  const {page,errors} = await setup(browser,{
    feeds, library:episodeLibrary({watch:{has_next:false}}),
    beforeFeed(action){ if(action==="get_series_info")return gate; },
  });
  try {
    const pending=page.waitForRequest("**/player_api.php*get_series_info*");
    await tab(page,"series");
    await pending;
    await tab(page,"movies");
    release();
    await page.waitForSelector(".poster-grid");
    assert.equal(await page.locator("#new-episodes,#episode-flash").count(),0);
    await tab(page,"series");
    await page.waitForSelector("#new-episodes .poster-card");
    assert.deepEqual(errors,[]);
  } finally { release(); await page.close(); }
}

async function followedAndWatched(browser) {
  const feeds=episodes();
  feeds.get_series_info.episodes[1].push({id:303,episode_num:3});
  const library=episodeLibrary({watch:{has_next:false}});
  library.follows={ [showKey]:{ latest:[1,2], next:0, updated:false } };
  for(let i=1;i<=5;i++) {
    const key=showKey.slice(0,-1)+i;
    library.series[key]={...library.series[showKey], series:{kind:"series",title:"Show "+i,id:String(200+i)}};
    library.watching[key]={updated:i+200,has_next:false};
    feeds.get_series.push({...shows[0],name:"Show "+i,series_id:200+i});
  }
  const calls=[];
  const {page,errors}=await setup(browser,{feeds,library,beforeFeed(action,url){
    if(action==="get_series_info") calls.push(url.searchParams.get("series_id"));
  }});
  try {
    await tab(page,"series");
    await page.waitForSelector("#new-episodes .poster-card:nth-child(3)");
    assert.equal(calls[0],"200","prioritize a series the viewer follows");
    assert.equal(calls.length,3,"keep a bounded batch");
    assert.equal(new Set(calls).size,3);
    assert.equal(await page.locator('#episode-rows [data-value="Series:200"]').count(),1);
    assert.equal(await page.locator('#follow-rows [data-value="Series:200"]').count(),0);
    await page.focus('[data-cmd="catalog-section"][data-value=home]');
    await page.keyboard.press("ArrowDown");
    await page.waitForSelector("#new-episodes .poster-card:focus");
    assert.deepEqual(errors,[]);
  } finally {await page.close();}
}

async function secondAlert(browser) {
  const feeds=episodes();
  feeds.get_series.push({...shows[0],name:"Grove",series_id:201});
  feeds.get_series_info.episodes[1].push({id:303,episode_num:3});
  const library=episodeLibrary({watch:{has_next:true,new_episode:[1,3]}});
  const next=showKey.slice(0,-1)+"1";
  library.series[next]={...library.series[showKey],series:{id:"201",title:"Grove",kind:"series"}};
  library.watching[next]={has_next:false,updated:102};
  let release;
  const gate=new Promise(resolve=>{release=resolve;});
  const {page,errors}=await setup(browser,{feeds,library,beforeFeed(action){
    if(action==="get_series_info")return gate;
  }});
  try {
    await tab(page,"series");
    const first=page.locator('#new-episodes [data-value="Series:200"]');
    await first.focus();
    release();
    await page.waitForSelector("#episode-flash");
    assert.match(await page.innerText("#episode-flash"),/Grove/);
    assert.ok(await first.evaluate(el=>document.activeElement===el));
    await page.keyboard.press("ArrowUp");
    await page.waitForSelector('#new-episodes [data-value="Series:201"]');
    assert.equal(await page.locator("#new-episodes .poster-card").count(),2);
    assert.deepEqual(errors,[]);
  } finally {release();await page.close();}
}

async function hiddenFollow(browser) {
  const library=episodeLibrary({watch:{has_next:true,new_episode:[1,3]}});
  library.hidden_resume=[showKey];
  library.follows={ [showKey]:{ latest:[1,4],next:Math.floor(Date.now()/1000)+600,updated:true } };
  const {page,errors}=await setup(browser,{feeds:episodes(),library});
  try {
    await tab(page,"series");
    await page.waitForSelector(".poster-grid");
    assert.equal(await page.locator("#episode-rows .poster-card").count(),1);
    assert.match(await page.innerText("#episode-rows"),/S01E04/);
    assert.deepEqual(errors,[]);
  } finally {await page.close();}
}

async function savedShow(browser) {
  const feeds=episodes();
  feeds.get_series=[{...shows[0],series_id:201,name:"Grove"}];
  feeds.get_series_info.episodes[1].push({id:303,episode_num:3});
  const library=episodeLibrary({finished:false,watch:{has_next:true,new_episode:[1,3]}});
  const {page,errors}=await setup(browser,{feeds,library});
  try {
    await tab(page,"series");
    await page.click("#new-episodes .poster-card");
    await page.waitForSelector('.episode[data-value="302"][data-resume]');
    assert.ok(!await page.isVisible("#player"));
    assert.deepEqual(errors,[]);
  } finally {await page.close();}
}

async function gems(browser) {
  const values = [[72,1000], [91,50000], [71,2345], [83,49999]];
  const rows = films.slice(0,values.length).map((movie,i)=>({...movie,imdb_id:"tt000010"+i}));
  const index = Buffer.alloc(8+rows.length*26);
  index.write("SIR2");
  index.writeUInt32LE(rows.length,4);
  rows.forEach((film,i)=>{
    const [rating,votes]=values[i];
    index.writeBigUInt64LE((BigInt(film.stream_id)<<16n)|BigInt(film.year),8+i*12);
    index.writeUInt32LE((votes<<7)|rating,16+i*12);
  });
  const {page,errors}=await fixture(browser,{feeds:{get_vod_streams:rows}});
  await page.addInitScript(data=>{window.sierusPersonalRatings=data;},index.toString("base64"));
  await page.goto(origin);
  await chooseViewer(page);
  await tab(page,"movies");
  await page.waitForSelector("#hidden-gems .poster-card");
  assert.deepEqual(await list(page,"hidden-gems"),["Movie:103","Movie:100"]);
  assert.deepEqual(errors,[]);
  await page.close();
}

async function online(browser) {
  let requests=0;
  const {page,errors}=await setup(browser,{
    feeds:{get_vod_streams:films.map(({views_7d,...rest})=>rest)},
    settings:{tmdb_token:"fixture"},
  });
  await page.route("**/trending/movie/week*",route=>{
    requests++;
    return route.fulfill({ json:{results:[
      {id:1,title:"Nightfall",release_date:"2022-01-01"},
      {id:2,title:"Rivers",release_date:"2024-01-01"},
      {id:3,title:"Exit Dawn",release_date:"2018-03-01"},
    ]}});
  });
  await tab(page,"movies");
  await page.waitForSelector("#weekly-titles .poster-card");
  assert.deepEqual(await list(page,"weekly-titles"),["Movie:102","Movie:101"]);
  assert.match(await page.innerText("#weekly-titles"),/TMDB/i);
  await tab(page,"live");
  await tab(page,"movies");
  await page.waitForSelector("#weekly-titles .poster-card");
  assert.equal(requests,1);
  assert.deepEqual(errors,[]);
  await page.close();
}

(async()=>{
  const browser=await chromium.launch({channel:process.env.BROWSER_CHANNEL});
  try {
    for(const test of [returnToRow,personalSuggestions,favoriteReason,titles,follow,episodeArrival,stoppedInCredits,leaveBeforeUpdate,followedAndWatched,secondAlert,hiddenFollow,savedShow,online,gems]){
      try { await test(browser);console.log(test.name,"passed"); }
      catch(error){ console.error(test.name,error);process.exitCode=1; }
    }
  }finally{await browser.close()}
})()
