// Exercise the paired playback loop with deterministic fragments and no network.
const assert = require("node:assert/strict");
const vm = require("node:vm");
const fs = require("node:fs");
const path = require("node:path");
const script = fs.readFileSync(path.join(__dirname, "../web/presentation.js"), "utf8");

async function rewind(bytesPerGroup) {
  const buffers = [], requests = [], errors = [];
  let wake;
  const video = new EventTarget();
  Object.assign(video, {currentTime: 0, readyState: 4, paused: false});
  class Buffer {
    from = 0;
    until = 0;
    get buffered() {
      return {length: Number(this.until > this.from), start: () => this.from, end: () => this.until};
    }
    appendBuffer(chunk) {
      if (!this.buffered.length) this.from = chunk.start;
      this.until = chunk.end;
      queueMicrotask(() => this.onupdateend());
    }
    remove(start, end) {
      assert.equal(start, 0);
      this.from = Math.min(end, this.until);
      queueMicrotask(() => this.onupdateend());
    }
  }
  class MediaSource {
    constructor() { queueMicrotask(() => this.onsourceopen()); }
    static isTypeSupported() { return true; }
    addSourceBuffer() {
      const buffer = new Buffer();
      buffers.push(buffer);
      return buffer;
    }
  }
  class Fragmenter {
    free() {}
    video_init() { return []; }
    append(part, done) { return done ? [] : part; }
  }
  const context = {
    MediaSource, window: {MediaSource}, wasm_bindgen: {Fragmenter}, AbortController,
    URL: {createObjectURL: () => "blob:local", revokeObjectURL() {}},
    setInterval() {}, clearInterval() {}, clearTimeout() {},
    setTimeout(callback, ms) { if (ms === 220) wake = callback; },
    async fetch(url, {headers}) {
      const [from, to] = headers.Range.slice(6).split("-").map(Number);
      requests.push([url, from]);
      let done = false;
      const value = {length: to + 1 - from, subarray() {
        return { length: 1, start: from / bytesPerGroup * 2, end: (to + 1) / bytesPerGroup * 2 };
      }};
      const read = async () => done ? {done} : (done = true, {value});
      return {status: 206, headers: {get() {}}, body: {getReader: () => ({read})}};
    },
  };
  const present = vm.runInNewContext(script + "\npresentation", context);
  const map = {points: Array.from({length: 50}, (_, i) => [i * 2000, i * bytesPerGroup]), end: 50 * bytesPerGroup};
  const engine = present(video, ["image", "sound"], {
    format: {duration: 100000, config: [1,2,3,4]}, picture: map, sound: map, delay: 0,
  }, 0, error => errors.push(error));
  const tick = async time => {
    video.currentTime = time;
    if (wake) { const go = wake; wake = null; go(); }
    await new Promise(resolve => setImmediate(resolve));
    assert.deepEqual(errors, []);
  };
  for (let time = 0; time <= 40; time += 2) await tick(time);
  const retained = buffers.map(b => 40 - b.from);
  const count = requests.length;
  video.currentTime = 30;
  video.dispatchEvent(new Event("seeking"));
  await tick(30);
  engine.destroy();
  return {retained, extra: requests.length - count};
}

(async () => {
  const normal = await rewind(1024 * 1024);
  console.log("Seconds retained and requests on a 10 s rewind", normal);
  assert.equal(normal.extra, 0, "reuse both buffered tracks for one rewind");
  assert.ok(normal.retained.every(time => time >= 10 && time < 18));
  const large = await rewind(7 * 1024 * 1024);
  assert.ok(large.retained.every(time => time < 10), "do not retain large groups indefinitely");
  assert.ok(large.extra > 0, "refill both tracks on a cache miss");
})().catch(err => {console.error(err); process.exitCode = 1;});
