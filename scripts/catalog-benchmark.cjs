// Fresh synthetic Xtream catalogs, with no external requests or poster downloads.
const assert = require("node:assert/strict");
const { chromium } = require("playwright");
const { fixture, chooseViewer, origin } = require("../tests/search.cjs");
const runs = Number(process.env.RUNS || 15);
const catalogs = [
  ["movies", "Movie", "get_vod_streams", "stream_id", 10000],
  ["series", "Series", "get_series", "series_id", 5000],
];

async function sample(browser, [view, kind, action, , size], feed) {
  const { page, errors } = await fixture(browser, {feeds:{[action]:feed}});
  try {
    await page.goto(origin);
    await chooseViewer(page);
    await page.waitForSelector(".result-row");
    const result = await page.evaluate(async ({view, kind, size}) => {
      async function timeUntil(trigger, selector) {
        const start = performance.now();
        trigger();
        return new Promise((resolve, reject) => {
          function check() {
            const elapsed = performance.now()-start;
            if (document.querySelector(selector)?.offsetWidth) return resolve(elapsed);
            if (elapsed > 12000) return reject(new Error("Missing " + selector));
            requestAnimationFrame(check);
          }
          requestAnimationFrame(check);
        });
      }
      const open = await timeUntil(
        () => document.querySelector('#navigation [data-value="'+view+'"]').click(),
        "#search-results .pagination"
      );
      document.dispatchEvent(new KeyboardEvent("keydown",{key:"/",bubbles:true,cancelable:true}));
      const input = document.getElementById("search");
      const search = await timeUntil(() => {
        input.value = "Zenith";
        input.dispatchEvent(new Event("input",{bubbles:true}));
      }, '#search-keyboard-results [data-value="'+kind+':'+size+'"]');
      return {open,search};
    }, {view,kind,size});
    assert.deepEqual(errors,[]);
    return result;
  } finally { await page.close(); }
}

(async () => {
  const browser = await chromium.launch({channel:process.env.BROWSER_CHANNEL});
  try {
    for (const spec of catalogs) {
      const [view, kind, , field, size] = spec;
      const feed = Array.from({length:size}, (_,i) => ({
        [field]:i+1, name: i+1 === size ? "Zenith" : kind+" Title "+(i+1),
        genre:"Drama", year:"2025", category_id:"1", container_extension:"mp4",
      }));
      await sample(browser,spec,feed);
      const rows = [];
      for (let i=0;i<runs;i++) rows.push(await sample(browser,spec,feed));
      for (const metric of ["open","search"]) {
        const values = rows.map(r=>Math.round(r[metric])).sort((a,b)=>a-b);
        const summary = [0.5,0.9].map(p=>values[Math.ceil(p*runs)-1]);
        console.log(view, metric, summary.join("/"),JSON.stringify(values));
      }
    }
  } finally { await browser.close(); }
})().catch(err => {console.error(err); process.exitCode = 1;});
