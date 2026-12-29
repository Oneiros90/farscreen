// What Firefox does in its own way. chrome/platform.js is its counterpart.
"use strict";

let onIconClick = null; // Hears of a click on the icon only while the icon has no popup
browser.pageAction.onClicked.addListener(() => onIconClick?.());

const Platform = {
  // The background page lives as long as Firefox, so there is nothing to save.
  restore() {
    browser.browserAction.disable();
  },
  save() {},
  forget() {},
  whenReady: (listener) => listener,

  // The icon in the address bar. The one in the menu of the extensions goes with it.
  showIcon: (tabId, isShown) => Promise.all(isShown
    ? [browser.pageAction.show(tabId), browser.browserAction.enable(tabId)]
    : [browser.pageAction.hide(tabId), browser.browserAction.disable(tabId)]),

  // Asks for a subtitle file, or null. A popup cannot: the first click in the window for the files closes it, and
  // the choice is lost. This page can only after a click on the icon, so the popup calls this from a click of its
  // own, as it closes: opening an icon without a popup counts as a click on it.
  pickFile(tabId) {
    return new Promise((resolve, reject) => {
      const restorePopup = () => {
        onIconClick = null;
        browser.pageAction.setPopup({ tabId, popup: null });
      };
      onIconClick = () => {
        restorePopup();
        const input = document.createElement("input");
        Object.assign(input, { type: "file", accept: ".srt,.vtt" });
        input.addEventListener("change", () => resolve(input.files[0]));
        input.addEventListener("cancel", () => resolve(null));
        input.click();
      };
      browser.pageAction.setPopup({ tabId, popup: "" });
      browser.pageAction.openPopup().catch((error) => {
        restorePopup();
        reject(error);
      });
    });
  },

  // Without a click only the other icon can do it, since version 149, and once the window has the focus back.
  async openPopup(windowId) {
    for (let attempt = 1; ; attempt++) {
      try {
        return await browser.browserAction.openPopup({ windowId });
      } catch (error) {
        if (attempt === 5) throw error;
        await new Promise((resolve) => { setTimeout(resolve, 200); });
      }
    }
  },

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
