// What Chrome does in its own way. extension/platform.js is its counterpart.
"use strict";

globalThis.browser ??= chrome;

const OWN = "#farscreen"; // Marks the requests made here. Sites never see it.

const Platform = {
  ready: Promise.resolve(),

  // Chrome stops the worker when it is idle, so what it knows about the tabs is kept in memory by the browser.
  restore(tabs) {
    browser.action.disable();
    this.ready = browser.storage.session.get().then((saved) => {
      for (const [tabId, { videos, sent, ...rest }] of Object.entries(saved)) {
        tabs.set(Number(tabId), { ...rest, videos: new Map(videos), sent: new Set(sent), timer: 0 });
      }
    });
  },
  save(tabId, { streams, videos, frames, found, sent }) {
    browser.storage.session.set({ [tabId]: { streams, videos: [...videos], frames, found, sent: [...sent] } }).catch(console.error);
  },
  forget(tabId) {
    browser.storage.session.remove(String(tabId));
  },
  whenReady(listener) {
    return (...args) => { this.ready.then(() => listener(...args)); };
  },

  // The toolbar icon is always there: it turns grey when the page has no video.
  showIcon: (tabId, isShown) => (isShown ? browser.action.enable(tabId) : browser.action.disable(tabId)),

  // Calls the listener with every response, once it is over.
  onResponse(listener) {
    browser.webRequest.onCompleted.addListener((response) => {
      if (!response.url.endsWith(OWN)) listener(response);
    }, { urls: ["<all_urls>"] }, ["responseHeaders"]);
  },

  // Chrome does not let an extension read a response, so the page that asked for a playlist reads it again,
  // from the cache when it can. Null if it is refused.
  async readPlaylist({ tabId, frameId, url }) {
    const text = await browser.tabs.sendMessage(tabId, { type: "read", url: url + OWN }, { frameId }).catch(() => null);
    // A playlist played without scripts may be off limits for them, but not for the extension.
    return text ?? fetch(url + OWN, { cache: "force-cache" }).then((r) => (r.ok ? r.text() : null)).catch(() => null);
  },
};
