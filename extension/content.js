// Reports the page's <video> elements to the background script, and acts on the page for it.
"use strict";

globalThis.browser ??= chrome; // Firefox has both

(() => {
  const EVENTS = ["loadstart", "loadedmetadata", "playing", "emptied", "encrypted", "resize"];
  const SCAN_DELAY = 300; // ms
  const MIN_WIDTH = 160;
  const MIN_HEIGHT = 90;

  const watched = new WeakSet();
  let reported = "[]";
  let timer = 0;

  // Media events do not leave a shadow root, so each one gets its own listeners.
  function watch(root) {
    if (watched.has(root)) return;
    watched.add(root);
    for (const name of EVENTS) root.addEventListener(name, scanSoon, true);
  }

  // Firefox and Chrome open closed shadow roots to extensions, each in its own way.
  function shadowOf(el) {
    if ("openOrClosedShadowRoot" in el) return el.openOrClosedShadowRoot;
    const { dom } = chrome;
    return el instanceof HTMLElement ? dom.openOrClosedShadowRoot(el) : null;
  }

  // Every <video> under a root, including those in shadow DOM.
  function findVideos(root = document) {
    watch(root);
    return [...root.querySelectorAll("*")].flatMap((el) => {
      if (el.localName === "video") return [el];
      const shadow = shadowOf(el);
      return shadow ? findVideos(shadow) : [];
    });
  }

  function isWorthSending(v) {
    const { width, height } = v.getBoundingClientRect();
    const isDecorative = v.muted && v.loop && !v.controls;
    const isAudioOnly = v.readyState > 0 && !v.videoWidth;
    return v.currentSrc && width >= MIN_WIDTH && height >= MIN_HEIGHT && !isDecorative && !isAudioOnly;
  }

  function scan() {
    // Protected videos are always reported, because they rule out the rest of their frame.
    const videos = findVideos().filter((v) => v.mediaKeys || isWorthSending(v)).map((v) => ({
      src: v.currentSrc,
      height: v.videoHeight,
      duration: Number.isFinite(v.duration) ? Math.round(v.duration) : 0,
      drm: !!v.mediaKeys,
    }));
    const report = JSON.stringify(videos);
    if (report === reported) return;
    reported = report;
    // The background may not be listening yet, or any more.
    browser.runtime.sendMessage({ type: "videos", videos }).catch(() => {});
  }

  function scanSoon() {
    clearTimeout(timer);
    timer = setTimeout(scan, SCAN_DELAY);
  }

  // The Back button revives this script without running it again, but the background has forgotten the page.
  window.addEventListener("pageshow", ({ persisted }) => {
    if (!persisted) return;
    reported = "[]";
    scan();
  });

  browser.runtime.onMessage.addListener((message, sender, answer) => {
    switch (message.type) {
      case "scan": scanSoon(); break;
      case "pause": findVideos().forEach((v) => v.pause()); break;
      case "read":
        // Firefox keeps the `fetch` that names the page to the site apart from that of extensions.
        (globalThis.content ?? globalThis).fetch(message.url, { cache: "force-cache" }).then((r) => (r.ok ? r.text() : null)).catch(() => null).then(answer);
        return true; // The answer comes later
    }
  });

  scan();
})();
