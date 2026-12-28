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
  if (view.playing === device.id && !view.starting) {
    const stop = document.createElement("button");
    stop.className = "stop";
    stop.textContent = browser.i18n.getMessage("stop");
    stop.addEventListener("click", () => port.postMessage({ type: "stop" }));
    item.append(stop);
  }
  return item;
}

function fillMenu(kind, tracks) {
  const wanted = [view.preferred[kind], tracks.find((t) => t.selected)?.id].find((id) => id === "" || tracks.some((t) => t.id === id));
  const menu = $("#" + kind);
  menu.replaceChildren(...tracks.map(({ id, name }) => new Option(name, id, false, id === wanted)));
  menu.onchange = () => port.postMessage({ type: "prefer", tracks: { [kind]: menu.value } });
}

// The menus are filled once per video, so that a device that turns up does not close them.
function renderTracks() {
  if (listed === chosen) return;
  listed = chosen;
  const { audio = [], subtitles = [] } = view.videos.find((v) => v.url === chosen) || {};
  fillMenu("audio", audio);
  fillMenu("subtitles", [{ id: "", name: browser.i18n.getMessage("off") }, ...subtitles]);
  $("#audio").parentElement.hidden = audio.length < 2;
  $("#subtitles").parentElement.hidden = !subtitles.length;
  $("#tracks").hidden = audio.length < 2 && !subtitles.length;
}

function render() {
  const { videos, devices, retry, failed, starting, searching } = view;
  if (!videos.some((v) => v.url === chosen)) chosen = videos[0]?.url;
  $("#videos").hidden = videos.length < 2;
  $("#videos h1").textContent = browser.i18n.getMessage(retry ? "retryTitle" : "chooseTitle");
  $("#videos ul").replaceChildren(...videos.map(videoRow));
  renderTracks();
  $("#devices ul").replaceChildren(...devices.map(deviceRow));
  $("#none").hidden = searching || devices.length > 0;
  $("#failed").hidden = !failed || !!starting;
  $("progress").hidden = !searching && !starting;
}

(async () => {
  const [{ id }] = await browser.tabs.query({ active: true, currentWindow: true });
  port = browser.runtime.connect({ name: String(id) });
  port.onMessage.addListener((message) => {
    if (message.close) {
      window.close();
      return;
    }
    view = message;
    render();
  });
})();
