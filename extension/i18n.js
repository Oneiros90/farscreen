// Fills in the texts marked with data-i18n, in the language and direction of the browser.
"use strict";

globalThis.browser ??= chrome; // Firefox has both

document.documentElement.lang = browser.i18n.getUILanguage();
document.documentElement.dir = browser.i18n.getMessage("@@bidi_dir");
for (const el of document.querySelectorAll("[data-i18n]")) {
  el.textContent = browser.i18n.getMessage(el.dataset.i18n);
}
