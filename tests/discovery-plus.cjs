const assert = require("node:assert/strict");
const { chromium } = require("playwright");
const { fixture, chooseViewer, origin } = require("./search.cjs");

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
    for(const test of [returnToRow,personalSuggestions,favoriteReason,titles,follow,online,gems]){
      try { await test(browser);console.log(test.name,"passed"); }
      catch(error){ console.error(test.name,error);process.exitCode=1; }
    }
  }finally{await browser.close()}
})()
