// What Firefox does in its own way. chrome/platform.js is its counterpart.
"use strict";

const Platform = {
  // The background page lives as long as Firefox, so there is nothing to save.
  restore() {},
  save() {},
  forget() {},
  whenReady: (listener) => listener,

  showIcon: (tabId, isShown) => (isShown ? browser.pageAction.show(tabId) : browser.pageAction.hide(tabId)),

  // Calls the listener with every response, before its content passes.
  onResponse(listener) {
    browser.webRequest.onHeadersReceived.addListener(listener, { urls: ["<all_urls>"] }, ["blocking", "responseHeaders"]);
  },

  // Reads a playlist as it passes by, unchanged, without asking the site for it again.
  readPlaylist({ requestId }) {
    const filter = browser.webRequest.filterResponseData(requestId);
    const decoder = new TextDecoder();
    let text = "";
    filter.ondata = ({ data }) => {
      filter.write(data);
      text += decoder.decode(data, { stream: true });
    };
    return new Promise((resolve) => {
      filter.onstop = () => {
        filter.close();
        resolve(text);
      };
    });
  },
};
