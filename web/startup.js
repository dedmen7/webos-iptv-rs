
async function startOrbis(encodedModule) {
  if (typeof WebAssembly === "undefined") return;

  try {
    if (!window.crypto || !window.crypto.subtle || !window.indexedDB) {
      throw new Error("Secure storage unavailable");
    }
    const binary = atob(encodedModule);
    const bytes = new Uint8Array(binary.length);
    for (let i = 0; i < bytes.length; i++) {
      bytes[i] = binary.charCodeAt(i);
    }
    await wasm_bindgen({ module_or_path: bytes });
  } catch (error) {
    console.error("SIERUS startup", error);
    const system = window.webOSSystem || window.PalmSystem || {};
    const lang = (system.locale || navigator.language || "en").split(/[-_]/)[0].toLowerCase();
    const messages = {
      en: "SIERUS could not start.",
      nl: "SIERUS kon niet starten.",
      de: "SIERUS konnte nicht gestartet werden.",
      fr: "SIERUS n’a pas pu démarrer.",
    };
    document.getElementById("initial").setAttribute("data-error", "");
    document.getElementById("initial-message").textContent = messages[lang] || messages.en;
  }
}

// Keep the platform bridge alive until Luna responds or the request expires.
window.orbisSetup = function(method, token, data) {
  return new Promise(function(resolve) {
    var bridge;
    var timeout = setTimeout(function() { finish(""); }, 5500);
    function finish(answer) {
      clearTimeout(timeout);
      if (bridge) {
        bridge.onservicecallback = null;
        try { bridge.cancel(); } catch (_) {}
      }
      resolve(answer);
    }
    try {
      bridge = new window.PalmServiceBridge();
      bridge.onservicecallback = finish;
      bridge.call("luna://com.dedmen7.orbisiptv.setup/" + method, JSON.stringify({token: token, data: data}));
    } catch (_) { finish(""); }
  });
};

window.sierusBackup = function(file) {
  return new Promise(function(resolve) {
    if (file) {
      var link = document.createElement("a");
      link.download = "sierus.sierus";
      var url = URL.createObjectURL(new Blob([file], {type: "application/octet-stream"}));
      link.href = url;
      document.body.appendChild(link);
      link.click();
      link.remove();
      setTimeout(function() { URL.revokeObjectURL(url); }, 10000);
      return resolve("");
    }
    var field = document.getElementById("backup-file");
    field.value = "";
    // The file chooser opens inside the document click handler owned by Rust.
    field.onclick = function(event) { event.stopPropagation(); };
    field.onchange = function() {
      var selected = field.files[0];
      field.value = "";
      if (!selected || selected.size > 2097152) return resolve("");
      var reader = new FileReader();
      reader.onload = function() { resolve(reader.result); };
      reader.onerror = function() { resolve(""); };
      reader.readAsText(selected);
    };
    field.oncancel = function() { resolve(""); };
    field.click();
  });
};

// A MediaSource blob URL is temporary. Keep the provider URL for route timing and retries.
(function () {
  var active;
  var resumeSource;
  function detach(video) {
    if (resumeSource && resumeSource.parentNode === video) {
      resumeSource.onerror = null;
      resumeSource.remove();
      resumeSource = null;
    }
    if (active && active.video === video) {
      var old = active;
      active = null;
      old.engine.destroy();
      video.removeAttribute("data-pair");
    }
  }

  window.sierusPair = function(video, picture, audio, data, time) {
    try {
      const session = {video, url: picture, failed: false};
      const engine = presentation(video, [picture, audio], JSON.parse(data), time, stage => {
        if (active !== session) return;
        session.failed = true;
        video.setAttribute("data-pair", stage);
        video.dispatchEvent(new Event("error"));
      });
      if (!engine) return false;
      detach(video);
      session.engine = engine;
      active = session;
      video.setAttribute("data-pair", "active");
      video.src = engine.url;
      return true;
    } catch (_) { detach(video); return false; }
  };
  window.sierusSource = function(video, current) {
    if (active && active.video === video) return active.url;
    if (!current && resumeSource && resumeSource.parentNode === video) return resumeSource.src;
    return current ? video.currentSrc : video.src;
  };
  window.sierusFailed = function(video) {
    return !!video.error || !!(active && active.video === video && active.failed);
  };
  window.sierusPreferHls = function() {
    return typeof window.Hls === "function";
  };
  // LG reads the start position from a source element before buffering begins.
  window.sierusResume = function(video, url, startMs) {
    if (!video.canPlayType("video/mp4")) return false;
    detach(video);
    var source = document.createElement("source");
    var options = { option: { transmission: { playTime: { start: startMs } } } };
    source.type = "video/mp4;mediaOption=" + encodeURIComponent(JSON.stringify(options));
    source.src = url;
    source.setAttribute("data-resume", "");
    source.onerror = function() {
      if (resumeSource !== source || source.parentNode !== video) return;
      video.dispatchEvent(new Event("error"));
    };
    video.removeAttribute("src");
    resumeSource = source;
    video.insertBefore(source, video.firstChild);
    video.load();
    return true;
  };
  window.sierusSet = function(video, url) {
    detach(video);
    if (!url) {
      video.removeAttribute("src");
      return;
    }
    var Hls = window.Hls;
    if (!Hls || !/\.m3u8(?:[?#]|$)/i.test(url) ||
        video.canPlayType("application/vnd.apple.mpegurl") || !Hls.isSupported()) {
      video.src = url;
      return;
    }
    attachHls(video, url, Hls);
  };
  // Some M3U entries only carry a station ID. Give native MP4 playback first refusal.
  window.sierusTryHls = function(video) {
    var Hls = window.Hls;
    if (!Hls || active || !video.error || video.error.code !== 4 ||
        video.canPlayType("application/vnd.apple.mpegurl") || !Hls.isSupported()) return false;
    var url = video.src;
    if (!/^https?:/i.test(url) || /\.[a-z][a-z0-9]{1,5}(?:[?#]|$)/i.test(url.split(/[?#]/)[0].split("/").pop())) return false;
    return attachHls(video, url, Hls);
  };
  function attachHls(video, url, Hls) {
    try {
      var engine = new Hls({ enableWorker: false, maxBufferLength: 15, maxMaxBufferLength: 30 });
      var session = { video: video, engine: engine, url: url, failed: false };
      active = session;
      engine.on(Hls.Events.ERROR, function(_, detail) {
        if (!detail.fatal || session !== active || session.failed) return;
        session.failed = true;
        setTimeout(function() {
          if (session === active && !video.error) video.dispatchEvent(new Event("error"));
        }, 0);
      });
      engine.loadSource(url);
      engine.attachMedia(video);
      return true;
    } catch (_) {
      detach(video);
      video.src = url;
      return false;
    }
  }
  window.sierusReload = function(video) {
    if (active && active.video === video) window.sierusSet(video, active.url);
    else video.load();
  };
})();
