// The LG has one hardware playback pipeline. Feed it two timestamped buffers on one MediaSource.
function presentation(video, urls, plan, start, failed) {
  const format = plan.format;
  const cfg = new Uint8Array(format.config);
  const hex = n => ("0" + n.toString(16)).slice(-2);
  const codec = format.hevc ? "hvc1." + (cfg[1] & 31) + "." +
    cfg.slice(2, 6).reduce((n, byte) => {
      for (let bit = 0; bit < 8; bit++) n = (n >>> 1) | (((byte >> (7 - bit)) & 1) << 31);
      return n >>> 0;
    }, 0).toString(16) + "." + (cfg[1] & 32 ? "H" : "L") + cfg[12] :
    "avc1." + hex(cfg[1]) + hex(cfg[2]) + hex(cfg[3]);
  const types = ['video/mp4; codecs="' + codec + '"', 'audio/mp4; codecs="ac-3"'];
  if (!window.MediaSource || !types.every(type => MediaSource.isTypeSupported(type))) return null;

  const media = new MediaSource();
  const url = URL.createObjectURL(media);
  let stopped = false, request, timer, trackList, wanted = start, last = start, ready = false;
  let firstSeek = start > 0;
  let observed = 0, progressAt = 0;
  const watchdog = setInterval(() => {
    const time = video.currentTime;
    if (video.paused || video.ended || document.hidden || !ready || !progressAt || Math.abs(time - observed) > 0.05) {
      observed = time;
      progressAt = performance.now();
    } else if (performance.now() - progressAt > 9500) {
      fail("stalled");
    }
  }, 1000);
  function destroy() {
    stopped = true;
    clearTimeout(timer);
    clearInterval(watchdog);
    if (request) request.abort();
    video.removeEventListener("seeking", seeking);
    URL.revokeObjectURL(url);
  }
  function fail(stage) {
    if (!stopped) {
      destroy();
      failed(stage);
    }
  }
  function wait(buffer, action) {
    return new Promise((resolve, reject) => {
      const timeout = setTimeout(() => finish(false), 3500);
      function finish(ok) {
        clearTimeout(timeout);
        buffer.onupdateend = buffer.onerror = buffer.onabort = null;
        if (ok && !stopped) resolve(); else reject(Error("append"));
      }
      buffer.onupdateend = () => finish(true);
      buffer.onabort = buffer.onerror = () => finish(false);
      try { action(); } catch (_) { finish(false); }
    });
  }
  function append(buffer, bytes) {
    if (!bytes) throw Error("packets");
    if (bytes.length) return wait(buffer, () => buffer.appendBuffer(bytes));
  }
  function seeking() {
    if (!ready || !trackList || stopped) return;
    const to = video.currentTime;
    progressAt = 0;
    const resume = firstSeek && Math.abs(to - start) < 0.25;
    firstSeek = false;
    if (wanted !== null) {
      wanted = to;
      return;
    }
    if (resume || trackList.every(s => {
      const ranges = s.buffer.buffered;
      for (let i = 0; i < ranges.length; i++) {
        if (to >= ranges.start(i) && to < ranges.end(i)) return true;
      }
      return false;
    })) return;
    wanted = to;
    if (request) request.abort();
  }
  function trimBefore(track, now) {
    const points = track.map.points;
    const time = index => (points[index][0] + track.delay) / 1000;
    let keep = Math.max(0, track.next - 1);
    while (keep > 0 && time(keep) > now - 0.8) keep--;
    // Keep one rewind step when the extra interleaved ranges fit the per-track budget.
    const normal = keep;
    while (keep > 0 && time(keep) > now - 11.5 &&
           points[normal][1] - points[keep - 1][1] <= 8 * 1024 * 1024) {
      keep--;
    }
    // Removal can discard video up to the next keyframe.
    const boundary = keep > 0 ? time(keep) - 0.05 : 0;
    return track.audio ? Math.min(now - 3, boundary) : boundary;
  }
  function reset(track, time) {
    let n = 0;
    const points = track.map.points;
    while (n + 1 < points.length && points[n + 1][0] + track.delay <= time * 1000) n++;
    track.next = n;
    track.from = Math.min(time, (points[n][0] + track.delay) / 1000);
    track.until = track.from;
    if (track.mux) track.mux.free();
    track.mux = new wasm_bindgen.Fragmenter(track.map.track, track.audio ? 0 : format.frame_ns, track.delay);
  }
  async function fill(track, retry) {
    const map = track.map, first = map.points[track.next];
    let n = track.next + 1;
    while (n < map.points.length && map.points[n][0] - first[0] < 3100) n++;
    const end = n < map.points.length ? map.points[n][1] : map.end;
    const length = end - first[1];
    if (length <= 0 || length > 32 * 1024 * 1024) throw Error("length");
    const controller = new AbortController();
    request = controller;
    let timeout = setTimeout(() => controller.abort(), retry ? 4600 : 2100);
    let received = 0;
    let retryEmpty = false;
    try {
      const interval = first[1] + "-" + (end - 1);
      const response = await fetch(track.url, {
        credentials: "omit", signal: controller.signal, headers: {Range: "bytes=" + interval}
      });
      const range = response.headers.get("Content-Range");
      if (response.status !== 206 || (range && range !== "bytes " + interval + "/" + map.size)) throw Error("range");
      const reader = response.body.getReader();
      clearTimeout(timeout);
      timeout = setTimeout(() => controller.abort(), 8500);
      while (!stopped && wanted === null) {
        const batch = await reader.read();
        if (stopped || wanted !== null) return;
        if (batch.done) break;
        received += batch.value.length;
        if (received > length) throw Error("overflow");
        for (let offset = 0; offset < batch.value.length; offset += 262144) {
          const slice = batch.value.subarray(offset, offset + 262144);
          const fragment = track.mux.append(slice, false);
          if (!fragment || fragment.length) await append(track.buffer, fragment);
          if (stopped || wanted !== null) return;
        }
      }
      if (stopped || wanted !== null) return;
      if (received !== length) throw Error("short");
      await append(track.buffer, track.mux.append(new Uint8Array(0), true));
      track.next = n;
      track.until = n < map.points.length ? (map.points[n][0] + track.delay) / 1000 : format.duration / 1000;
      const spans = track.buffer.buffered;
      if (!spans.length || Math.abs(spans.end(spans.length - 1) - track.until) > 1.2) throw Error("clock");
    } catch (e) {
      if (retry || received || stopped || wanted !== null || (e.name !== "AbortError" && e.name !== "TypeError")) throw e;
      retryEmpty = true;
    } finally {
      clearTimeout(timeout);
      request = null;
      controller.abort();
    }
    // Never replay bytes that have already reached the fragmenter.
    if (retryEmpty && !stopped && wanted === null) await fill(track, true);
  }
  async function run() {
    const duration = format.duration / 1000;
    media.duration = duration;
    trackList = types.map((type, i) => ({
      map: i ? plan.sound : plan.picture, audio: i === 1,
      buffer: media.addSourceBuffer(type), url: urls[i], delay: i ? plan.delay : 0
    }));
    try {
      while (!stopped) {
        if (wanted !== null) {
          last = wanted;
          wanted = null;
          for (const track of trackList) {
            if (track.buffer.buffered.length) await wait(track.buffer, () => track.buffer.remove(0, duration + 1));
            if (stopped) return;
            reset(track, last);
          }
          if (!ready) {
            const pic = trackList[0];
            await append(pic.buffer, pic.mux.video_init(format.width, format.height, cfg, format.hevc));
            ready = true;
          }
        }
        const now = video.readyState ? video.currentTime : last;
        const remaining = trackList.filter(s => s.next < s.map.points.length);
        if (!remaining.length) {
          if (media.readyState === "open") media.endOfStream();
        } else {
          const track = remaining.sort((a,b) => a.until - b.until)[0];
          if (track.until < now + 6.7) {
            const removeTo = trimBefore(track, now);
            if (removeTo > 0 && track.buffer.buffered.length && track.buffer.buffered.start(0) + 1 < removeTo) {
              await wait(track.buffer, () => track.buffer.remove(0, removeTo));
            }
            if (stopped || wanted !== null) continue;
            try { await fill(track); } catch (e) { if (wanted === null) throw e; }
            continue;
          }
        }
        await new Promise(resolve => setTimeout(resolve, 220));
      }
    } finally {
      trackList.forEach(s => { if (s.mux) s.mux.free(); });
    }
  }
  timer = setTimeout(() => fail("open"), 3500);
  media.onsourceopen = () => {
    if (stopped || trackList) return;
    clearTimeout(timer);
    run().catch(e => fail(["range","clock","length","short","packets","append"].indexOf(e.message) >= 0 ? e.message : "pipeline"));
  };
  video.addEventListener("seeking", seeking);
  return {url, destroy};
}
