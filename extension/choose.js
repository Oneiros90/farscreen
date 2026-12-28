// What the icon opens: the devices, and the videos when the page has more than one.
"use strict";

function clock(total) {
  const pad = (n) => String(n).padStart(2, "0");
  const hours = Math.floor(total / 3600);
  const minutes = Math.floor(total / 60) % 60;
  const seconds = pad(total % 60);
  return hours ? `${hours}:${pad(minutes)}:${seconds}` : `${minutes}:${seconds}`;
}

// A name, and a line that tells videos with similar names apart.
function describe({ url, kind, name, height, duration }) {
  const { hostname, pathname, search } = new URL(url);
  if (kind === "page") return [name, hostname + pathname + search];
  let file = pathname.split("/").filter(Boolean).pop() || hostname;
  try { file = decodeURIComponent(file); } catch { /* Shown as it is */ }
  const details = [kind !== "file" && kind.toUpperCase(), duration && clock(duration), height && `${height}p`, hostname];
  return [file, details.filter(Boolean).join(" · ")];
}

function row(lines, onClick) {
  const item = document.createElement("li");
  const button = document.createElement("button");
  button.append(...lines.map((text) => {
    const line = document.createElement("span");
    line.dir = "auto";
    line.textContent = text;
    return line;
  }));
  button.addEventListener("click", onClick);
  item.append(button);
  return { item, button };
}

const $ = (selector) => document.querySelector(selector);
let port;
let view;
let chosen; // The address of the video to play
let listed; // The address of the video whose tracks are in the menus

function videoRow(video) {
  const { item, button } = row(describe(video), () => {
    chosen = video.url;
    render();
  });
  button.title = video.url;
  button.setAttribute("aria-pressed", video.url === chosen);
  return item;
}

function deviceRow(device) {
  const { item, button } = row([device.name, device.model], () => port.postMessage({
    type: "play", url: chosen, device: device.id, audio: $("#audio").value, subtitles: $("#subtitles").value,
  }));
  button.disabled = !!view.starting;
  button.setAttribute("aria-busy", view.starting === device.id);
  button.setAttribute("aria-current", view.playing === device.id && !view.starting);
  return item;
}

// ---------- The controls of the video that is playing ----------

const JUMP = 10; // seconds
const PLAY = "M8 5v14l11-7z";
const PAUSE = "M7 5h4v14H7zM13 5h4v14h-4z";
const [elapsed, total] = document.querySelectorAll("#timeline time");
const slider = $("#timeline input");
let isDragging = false;

function command(change) {
  // Shown at once, so that the next click starts from here.
  view.playback = { ...view.playback, position: currentPosition(), ...change, time: Date.now() };
  renderPlayer();
  port.postMessage({ type: "command", change });
}

// The device tells where it is only now and then: in between, time passes by itself.
function currentPosition() {
  const { position, duration, paused, time } = view.playback;
  const now = Math.floor(position + (paused ? 0 : (Date.now() - time) / 1000));
  return duration ? Math.min(now, duration) : now;
}

function jump(seconds) {
  // Not to the very end, where the device would stop.
  const last = Math.max(0, view.playback.duration - 1);
  command({ position: Math.min(Math.max(0, currentPosition() + seconds), last) });
}

function label(button, text) {
  button.title = text;
  button.setAttribute("aria-label", text);
}

function renderTime() {
  if (!view?.playback) return;
  if (!isDragging) slider.value = currentPosition();
  elapsed.textContent = clock(Number(slider.value));
  slider.setAttribute("aria-valuetext", `${elapsed.textContent} / ${total.textContent}`);
}

function renderPlayer() {
  const { playback } = view;
  $("#player").hidden = !playback;
  if (!playback) return;
  const { title, device, paused, duration, canSeek } = playback;
  $("#player h1").textContent = $("#player h1").title = title;
  $("#player p").textContent = device;
  $("#toggle path").setAttribute("d", paused ? PLAY : PAUSE);
  label($("#toggle"), browser.i18n.getMessage(paused ? "resume" : "pause"));
  $("#timeline").hidden = !duration;
  $("#back").disabled = $("#forward").disabled = slider.disabled = !canSeek;
  slider.max = duration;
  total.textContent = clock(duration);
  renderTime();
}

function startPlayer() {
  const seconds = new Intl.NumberFormat(browser.i18n.getUILanguage(), { style: "unit", unit: "second", unitDisplay: "long", signDisplay: "always" });
  label($("#back"), seconds.format(-JUMP));
  label($("#forward"), seconds.format(JUMP));
  label($("#stop"), browser.i18n.getMessage("stop"));
  $("#back").onclick = () => jump(-JUMP);
  $("#forward").onclick = () => jump(JUMP);
  $("#toggle").onclick = () => command({ paused: !view.playback.paused });
  $("#stop").onclick = () => port.postMessage({ type: "stop" });
  slider.setAttribute("aria-labelledby", "title");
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

// ---------- The choice ----------

const ADDED = "added"; // The subtitles from elsewhere
const ADD = "add"; // The choice that asks for them
const CAN_ADD = ["hls", "file"]; // The others have to be converted, and lose them

function fillMenu(kind, tracks) {
  const added = kind === "subtitles" && view.added?.isChosen && ADDED;
  const wanted = [added, view.preferred[kind], tracks.find((t) => t.selected)?.id].find((id) => id === "" || tracks.some((t) => t.id === id));
  const menu = $("#" + kind);
  menu.replaceChildren(...tracks.map(({ id, name }) => new Option(name, id, false, id === wanted)));
  menu.onchange = () => {
    if (menu.value === ADD) port.postMessage({ type: "add" });
    else port.postMessage({ type: "prefer", tracks: { [kind]: menu.value } });
    renderDelay();
  };
}

function renderDelay() {
  $("#delay").parentElement.hidden = $("#subtitles").value !== ADDED;
}

function subtitleTracks({ kind, subtitles = [] }) {
  const message = (name) => browser.i18n.getMessage(name);
  const tracks = [{ id: "", name: message("off") }, ...subtitles];
  if (!CAN_ADD.includes(kind)) return tracks;
  if (view.added) tracks.push({ id: ADDED, name: view.added.name });
  return [...tracks, { id: ADD, name: message("addSubtitles") + "…" }];
}

// The menus are filled once per video, so that a device that turns up does not close them.
function renderTracks() {
  if (listed === chosen) return;
  listed = chosen;
  const video = view.videos.find((v) => v.url === chosen) || {};
  const { audio = [] } = video;
  const subtitles = subtitleTracks(video);
  fillMenu("audio", audio);
  fillMenu("subtitles", subtitles);
  $("#delay").value = view.added?.delay ?? 0;
  renderDelay();
  $("#audio").parentElement.hidden = audio.length < 2;
  $("#subtitles").parentElement.hidden = subtitles.length < 2;
  $("#tracks").hidden = audio.length < 2 && subtitles.length < 2;
}

function render() {
  const { videos, devices, retry, failed, starting, searching } = view;
  if (!videos.some((v) => v.url === chosen)) chosen = videos[0]?.url;
  renderPlayer();
  $("#devices").hidden = !videos.length;
  $("#videos").hidden = videos.length < 2;
  $("#videos h1").textContent = browser.i18n.getMessage(retry ? "retryTitle" : "chooseTitle");
  $("#videos ul").replaceChildren(...videos.map(videoRow));
  renderTracks();
  $("#devices ul").replaceChildren(...devices.map(deviceRow));
  $("#none").hidden = searching || devices.length > 0;
  $("#failed").hidden = !failed || !!starting;
  $("progress").hidden = !searching && !starting;
}

startPlayer();
$("#delay").oninput = () => port.postMessage({ type: "delay", delay: $("#delay").valueAsNumber || 0 });
(async () => {
  const [{ id }] = await browser.tabs.query({ active: true, currentWindow: true });
  port = browser.runtime.connect({ name: String(id) });
  port.onMessage.addListener((message) => {
    if (message.close) {
      window.close();
      return;
    }
    const isPlayback = Object.keys(message).join() === "playback";
    view = { ...view, ...message };
    if (isPlayback) renderPlayer();
    else render();
  });
})();
