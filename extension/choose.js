// What the icon opens: the device, the controls of what it plays, and the choice of what to play.
"use strict";

const $ = (selector) => document.querySelector(selector);
const message = (name) => browser.i18n.getMessage(name);
let port;
let tabId;
let view; // What the background script says: see `show` there

function clock(total) {
  const pad = (n) => String(n).padStart(2, "0");
  const hours = Math.floor(total / 3600);
  const minutes = Math.floor(total / 60) % 60;
  const seconds = pad(Math.floor(total % 60));
  return hours ? `${hours}:${pad(minutes)}:${seconds}` : `${minutes}:${seconds}`;
}

const post = (type, more) => port.postMessage({ type, device: view.device, ...more });

// ---------- The device ----------

// Changes only what is different, so that a device that turns up does not close the menu.
function renderDevices() {
  const { devices, searching, device } = view;
  const menu = $("#device");
  for (const option of [...menu.options]) {
    if (!devices.some(({ id }) => id === option.value)) option.remove();
  }
  for (const { id, name, model } of devices) {
    const option = [...menu.options].find((x) => x.value === id) || menu.appendChild(new Option("", id));
    if (option.text !== name) option.text = name;
    option.title = model;
  }
  if (menu.value !== device) menu.value = device;
  $("#devices").hidden = !devices.length;
  $("#none").hidden = searching || devices.length > 0;
}

$("#device").onchange = ({ target }) => port.postMessage({ type: "look", device: target.value });

// ---------- The controls ----------

const JUMP = 10; // seconds
const PLAY = "M8 5v14l11-7z";
const PAUSE = "M7 5h4v14H7zM13 5h4v14h-4z";
const [elapsed, total] = document.querySelectorAll("#timeline time");
const slider = $("#timeline input");
let isDragging = false;

function command(change) {
  // Shown at once, so that the next click starts from here.
  view.player.playback = { ...view.player.playback, position: currentPosition(), ...change, time: Date.now() };
  renderPlayer();
  post("command", { change });
}

// The device tells where it is only now and then: in between, time passes by itself.
function currentPosition() {
  if (!view?.player.playback) return 0;
  const { position, duration, paused, time } = view.player.playback;
  const now = Math.floor(position + (paused ? 0 : (Date.now() - time) / 1000));
  return duration ? Math.min(now, duration) : now;
}

function jump(seconds) {
  // Not to the very end, where the device would stop.
  const last = Math.max(0, view.player.playback.duration - 1);
  command({ position: Math.min(Math.max(0, currentPosition() + seconds), last) });
}

function label(button, text) {
  button.title = text;
  button.setAttribute("aria-label", text);
}

function renderTime() {
  if (!isDragging) slider.value = currentPosition();
  // Without a length, as for live streams, the slider stays at the beginning.
  elapsed.textContent = clock(isDragging ? Number(slider.value) : currentPosition());
  slider.setAttribute("aria-valuetext", `${elapsed.textContent} / ${total.textContent}`);
}

function renderPlayer() {
  const { playback, starting, failed } = view.player;
  const source = $("#source");
  const title = (starting || playback)?.title;
  $("#source span").textContent = title || message("chooseSource");
  source.title = title || "";
  source.classList.toggle("main", !title);
  source.disabled = !view.device || !view.sources.length;
  $("#failed").hidden = !failed;
  // The device in use can still be looked at during a search.
  $("#timeline").classList.toggle("busy", !!starting || (view.searching && !playback));
  const { paused = true, duration = 0, canSeek = false } = playback || {};
  $("#toggle path").setAttribute("d", paused ? PLAY : PAUSE);
  label($("#toggle"), message(paused ? "resume" : "pause"));
  $("#toggle").disabled = $("#stop").disabled = !playback;
  $("#back").disabled = $("#forward").disabled = slider.disabled = !canSeek;
  if (!canSeek) isDragging = false;
  slider.max = duration || 1;
  total.textContent = duration ? clock(duration) : "–:––";
  renderTime();
}

function startPlayer() {
  const seconds = new Intl.NumberFormat(browser.i18n.getUILanguage(), { style: "unit", unit: "second", unitDisplay: "long", signDisplay: "always" });
  label($("#back"), seconds.format(-JUMP));
  label($("#forward"), seconds.format(JUMP));
  label($("#stop"), message("stop"));
  $("#back").onclick = () => jump(-JUMP);
  $("#forward").onclick = () => jump(JUMP);
  $("#toggle").onclick = () => command({ paused: !view.player.playback.paused });
  $("#stop").onclick = () => post("stop");
  $("#source").onclick = () => openDialog();
  slider.setAttribute("aria-labelledby", "source");
  slider.oninput = () => {
    isDragging = true;
    renderTime();
  };
  slider.onchange = () => {
    isDragging = false;
    command({ position: Number(slider.value) });
  };
  slider.onpointerup = () => { isDragging = false; }; // Dropped where it was, it does not count as a change
  setInterval(renderTime, 500);
}

// ---------- The choice of what to play ----------

const ADDED = "added"; // The subtitles from elsewhere
const ADD = "add"; // Not a choice: it asks for a file
const MAX_SUBTITLES = 5 * 1024 * 1024; // bytes, as in the background script
const CAN_ADD = ["hls", "file"]; // The others have to be converted, and lose them

let chosen; // The address of the video
let listed; // What the list and the menus are about
let touched; // The tracks chosen by hand
let selected; // The subtitles in the menu
let justAdded;

const sourceOf = (url) => view.sources.find((source) => source.url === url);
const currentSource = () => view.player.starting || view.player.playback?.source;

// A name, and a line that tells videos with similar names apart.
function describe({ url, kind, name, height, duration, title }) {
  const { hostname, pathname, search } = new URL(url);
  if (kind === "page") return [title || name, hostname + pathname + search];
  let file = pathname.split("/").filter(Boolean).pop() || hostname;
  try { file = decodeURIComponent(file); } catch { /* Shown as it is */ }
  const details = [kind !== "file" && kind.toUpperCase(), duration && clock(duration), height && `${height}p`, hostname];
  return [title || file, details.filter(Boolean).join(" · ")];
}

function sourceRow(source) {
  const item = document.createElement("li");
  const button = document.createElement("button");
  button.append(...describe(source).map((text) => {
    const line = document.createElement("span");
    line.dir = "auto";
    line.textContent = text;
    return line;
  }));
  button.title = source.url;
  button.dataset.url = source.url;
  button.onclick = () => {
    if (chosen === source.url) return;
    chosen = source.url;
    justAdded = false;
    renderDialog();
  };
  item.append(button);
  return item;
}

function fillMenu(kind, tracks, ...wishes) {
  const menu = $("#" + kind);
  const wanted = [...wishes, tracks.find((t) => t.selected)?.id].find((id) => id === "" || tracks.some((t) => t.id === id));
  menu.replaceChildren(...tracks.map(({ id, name }) => new Option(name, id, false, id === wanted)));
}

function renderTracks() {
  const source = sourceOf(chosen);
  const { audio = [], subtitles = [], added, kind } = source;
  const current = currentSource()?.url === chosen ? currentSource() : null;
  fillMenu("audio", audio, touched.audio, current?.audioId, view.preferred.audio);
  const tracks = [{ id: "", name: message("off") }, ...subtitles];
  if (CAN_ADD.includes(kind)) {
    if (added) tracks.push({ id: ADDED, name: added.name });
    tracks.push({ id: ADD, name: message("addSubtitles") + "…" });
  }
  fillMenu("subtitles", tracks, justAdded ? ADDED : touched.subtitles, current?.subtitlesId, added && ADDED, view.preferred.subtitles);
  $("#delay").value = added?.delay ?? 0;
  $("#audio").parentElement.hidden = audio.length < 2;
  $("#subtitles").parentElement.hidden = tracks.length < 2;
}

function renderSubtitles() {
  const { value } = $("#subtitles");
  selected = value;
  $("#delay").parentElement.hidden = value !== ADDED;
  $("#unreadable").hidden = $("#undownloaded").hidden = true;
  renderDownload();
}

// ---------- Downloading the subtitles ----------

const downloadable = new Map(); // The video and the track -> whether it can be downloaded, null until it is known
let isDownloading = false;

const keyOf = (url, subtitles) => JSON.stringify([url, subtitles]);

// The button is there only when it works.
function renderDownload() {
  const { value } = $("#subtitles");
  const key = keyOf(chosen, value);
  if (value && value !== ADDED && !downloadable.has(key)) {
    downloadable.set(key, null);
    post("check", { url: chosen, subtitles: value });
  }
  $("#download").hidden = value !== ADDED && !downloadable.get(key);
  $("#download").disabled = isDownloading;
  $("#download").classList.toggle("busy", isDownloading);
}

function onChecked({ url, subtitles, isDownloadable }) {
  downloadable.set(keyOf(url, subtitles), isDownloadable);
  if (!$("#dialog").hidden) renderDownload();
}

function download() {
  isDownloading = true;
  $("#undownloaded").hidden = true;
  renderDownload();
  post("download", { url: chosen, subtitles: $("#subtitles").value, delay: $("#delay").valueAsNumber || 0 });
}

function onDownloaded({ file }) {
  isDownloading = false;
  renderDownload();
  $("#undownloaded").hidden = !!file;
  if (!file) return;
  const link = document.createElement("a");
  link.href = URL.createObjectURL(new Blob([file.text], { type: "application/x-subrip" }));
  link.download = file.name;
  link.click();
  setTimeout(() => URL.revokeObjectURL(link.href), 60000);
}

// ---------- The rest of the choice ----------

// The menus are filled only when what they are about changes, so that nothing closes them or undoes a choice.
function renderDialog() {
  if ($("#dialog").hidden) return;
  if (!sourceOf(chosen)) chosen = view.sources[0]?.url;
  if (!chosen) {
    closeDialog();
    return;
  }
  const list = $("#dialog ul");
  const sources = JSON.stringify(view.sources);
  if (list.dataset.sources !== sources) {
    list.dataset.sources = sources;
    list.replaceChildren(...view.sources.map(sourceRow));
  }
  for (const button of list.querySelectorAll("button")) button.setAttribute("aria-pressed", button.dataset.url === chosen);
  const about = JSON.stringify([chosen, sourceOf(chosen).added?.name, justAdded]);
  if (listed !== about) {
    listed = about;
    renderTracks();
    renderSubtitles();
  }
}

function openDialog(url = currentSource()?.url, known = {}) {
  port.postMessage({ type: "look", device: view.device }); // It must not change now
  chosen = url;
  listed = null;
  touched = known;
  justAdded = false;
  $("main").hidden = true;
  $("#dialog").hidden = false;
  $("#unreadable").hidden = true;
  renderDialog();
  $("#dialog [aria-pressed=true]")?.focus();
}

function closeDialog() {
  $("#dialog").hidden = true;
  $("main").hidden = false;
  $("#source").focus();
}

// How it went with the file. The list with its subtitles comes right after.
function onSubtitles({ url, outcome }) {
  $("#unreadable").hidden = outcome === "added";
  if (outcome !== "added" || url !== chosen) return;
  justAdded = true;
  listed = null; // Even if the name is the same
}

// The popup before this one closed to have a file chosen.
function onResumed({ url, touched: known, selected: before, outcome }) {
  openDialog(url, known);
  if (url !== chosen) return; // The page has changed
  if (outcome === "added") {
    justAdded = true;
    renderDialog();
  } else {
    $("#subtitles").value = before;
    renderSubtitles();
  }
  $("#unreadable").hidden = outcome !== "unreadable";
}

// Chrome keeps the popup open while a file is chosen, Firefox does not: see `pickFile` in platform.js.
function pickFile() {
  const background = browser.extension.getBackgroundPage?.();
  if (background) {
    window.close(); // Before the rest, which an open popup would block
    background.chooseSubtitles(tabId, { url: chosen, device: view.device, touched, selected });
    return;
  }
  try {
    $("#file").showPicker();
  } catch {
    $("#file").hidden = false; // Too long after the click for the browser, which wants another one
  }
}

function startDialog() {
  $("#audio").onchange = ({ target }) => { touched.audio = target.value; };
  $("#subtitles").onchange = ({ target }) => {
    if (target.value === ADD) {
      target.value = selected; // Until there is a file
      pickFile();
      return;
    }
    if (target.value === ADDED) delete touched.subtitles;
    else touched.subtitles = target.value;
    renderSubtitles();
  };
  label($("#download"), message("download"));
  $("#download").onclick = download;
  $("#file").onchange = async ({ target }) => {
    const [file] = target.files;
    if (!file) return;
    const data = [...new Uint8Array(await file.slice(0, MAX_SUBTITLES + 1).arrayBuffer())];
    target.value = ""; // So that the same file can be chosen again
    target.hidden = true;
    post("subtitles", { url: chosen, file: { name: file.name, data } });
  };
  $("#cancel").onclick = closeDialog;
  $("#apply").onclick = () => {
    post("play", {
      url: chosen, audio: $("#audio").value, subtitles: $("#subtitles").value, delay: $("#delay").valueAsNumber || 0, prefer: touched,
    });
    closeDialog();
  };
}

// ---------- Without the helper ----------

const RELEASE = "https://github.com/Oneiros90/farscreen/releases/latest/download/farscreen";
const INSTALL = navigator.platform.startsWith("Win")
  // Without variables, which PowerShell and the old prompt would read differently.
  ? `powershell -c "cd ([IO.Path]::GetTempPath()); irm ${RELEASE}-Windows-x86_64.exe -OutFile farscreen.exe; .\\farscreen.exe install"`
  : `curl -fsSLo /tmp/farscreen ${RELEASE}-$(uname -s)-$(uname -m) && chmod +x /tmp/farscreen && /tmp/farscreen install`;

$("#copy code").textContent = INSTALL;
$("#copy").onclick = async () => {
  await navigator.clipboard.writeText(INSTALL);
  $("#copy small").textContent = message("copied");
};

// Nothing else works without it, so how to install it takes the place of everything.
function renderMissing() {
  $("#missing").hidden = !view.isMissing;
  $("main").hidden = view.isMissing || !$("#dialog").hidden;
  if (view.isMissing) $("#dialog").hidden = true;
}

// ---------- All together ----------

startPlayer();
startDialog();
(async () => {
  [{ id: tabId }] = await browser.tabs.query({ active: true, currentWindow: true });
  port = browser.runtime.connect({ name: String(tabId) });
  port.onMessage.addListener((news) => {
    if (news.subtitles) {
      onSubtitles(news.subtitles);
      return;
    }
    if (news.resumed) {
      onResumed(news.resumed);
      return;
    }
    if (news.checked) {
      onChecked(news.checked);
      return;
    }
    if (news.downloaded) {
      onDownloaded(news.downloaded);
      return;
    }
    view = { ...view, ...news };
    if (news.devices) renderDevices();
    renderPlayer();
    if (news.sources) renderDialog();
    renderMissing();
  });
})();
