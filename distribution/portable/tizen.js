(function () {
  var tv = window.tizen;
  if (!tv) return;
  window.sierusExit = function() {
    try { tv.application.getCurrentApplication().exit(); } catch (_) {}
  };
  if (!tv.tvinputdevice) return;
  var keys = ["ChannelUp", "ChannelDown", "ColorF1Green", "ColorF2Yellow",
    "MediaPlay", "MediaPause", "MediaPlayPause", "MediaRewind", "MediaFastForward", "MediaStop",
    "0", "1", "2", "3", "4", "5", "6", "7", "8", "9"];
  // An unsupported key on a particular model must not disable the other keys.
  function individually() {
    keys.forEach(function (name) {
      try { tv.tvinputdevice.registerKey(name); } catch (_) {}
    });
  }
  try {
    tv.tvinputdevice.registerKeyBatch(keys, function () {}, individually);
  } catch (_) { individually(); }
})();
