// Adds subtitles to the video of a tab. It is a page because Firefox closes a popup that asks for a file.
"use strict";

const MAX_SIZE = 5 * 1024 * 1024; // bytes
const tabId = Number(new URLSearchParams(location.search).get("tab"));
const failed = document.querySelector("#failed");

// Takes a name and something that has the content: a file or an answer.
async function add(read) {
  failed.hidden = true;
  try {
    const { name, content } = await read();
    const data = new Uint8Array(await content.arrayBuffer());
    const cues = data.length > MAX_SIZE ? [] : Captions.parse(Captions.decode(data, browser.i18n.getUILanguage()));
    if (!cues.length) throw new Error("not subtitles");
    await browser.runtime.sendMessage({ type: "subtitles", tabId, name, cues });
  } catch (error) {
    console.error(error);
    failed.hidden = false;
    return;
  }
  await browser.tabs.update(tabId, { active: true }).catch(() => {}); // Closed in the meantime
  browser.tabs.remove((await browser.tabs.getCurrent()).id);
}

document.querySelector("[type=file]").addEventListener("change", ({ target }) => {
  const [file] = target.files;
  if (file) add(async () => ({ name: file.name, content: file }));
});

document.querySelector("form").addEventListener("submit", (event) => {
  event.preventDefault();
  const url = new URL(document.querySelector("[type=url]").value);
  add(async () => {
    if (!/^https?:$/.test(url.protocol)) throw new Error("not a web address");
    const content = await fetch(url, { credentials: "omit" });
    if (!content.ok) throw new Error(`the site answered ${content.status}`);
    let name = url.pathname.split("/").pop() || url.hostname;
    try { name = decodeURIComponent(name); } catch { /* Shown as it is */ }
    return { name, content };
  });
});
