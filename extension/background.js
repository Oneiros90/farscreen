// Watches each tab for videos, shows the icon, and has the helper play the chosen video on another screen.
"use strict";

const MAX_STREAMS = 60; // per tab
const MAX_PLAYLIST = 2 * 1024 * 1024; // characters
const REFRESH_DELAY = 250; // ms
// A stream requested this shortly before the page changed address belongs to the new address.
const NEW_STREAM_AGE = 2000; // ms
const HELPER = "farscreen";

// tabId -> { streams, videos: Map(frameId -> [...]), frames, found, sent: Set of addresses, timer, starting: a device, failed,
//            added: subtitles from elsewhere, { name, cues, delay: in seconds, isChosen } }
const tabs = new Map();

function state(tabId) {
  if (!tabs.has(tabId)) tabs.set(tabId, { streams: [], videos: new Map(), frames: [], found: [], sent: new Set(), timer: 0 });
  return tabs.get(tabId);
}

// The tab may be closing, or show a page where content scripts do not run.
const tell = (tabId, message, options) => browser.tabs.sendMessage(tabId, message, options).catch(() => {});

// ---------- Finding videos ----------

function onResponse(response) {
  const { tabId, frameId, url, statusCode, responseHeaders = [] } = response;
  if (tabId < 0 || statusCode >= 400) return;
  const type = responseHeaders.find((h) => h.name.toLowerCase() === "content-type");
  const kind = Detect.manifestKind(url, type?.value);
  if (!kind) return;
  const known = state(tabId).streams.find((x) => x.url === url);
  const stream = { master: false, height: 0, children: [], drm: false, ...known, url, kind, frameId, time: Date.now(), stale: false };
  // Live playlists are asked for again every few seconds.
  if (known || kind === "dash") {
    addStream(tabId, stream);
    return;
  }
  Platform.readPlaylist(response).then((text) => {
    // One that cannot be read may still play.
    const playlist = text === null ? {} : Detect.parseHls(text.slice(0, MAX_PLAYLIST), url);
    if (playlist) addStream(tabId, { ...stream, ...playlist });
  });
}

function addStream(tabId, stream) {
  const s = state(tabId);
  s.streams = [...s.streams.filter((x) => x.url !== stream.url), stream].slice(-MAX_STREAMS);
  refreshSoon(tabId);
}

// Catches videos inside shadow roots that appeared after the page was scanned.
function onMediaRequest({ tabId, frameId }) {
  if (tabId >= 0) tell(tabId, { type: "scan" }, { frameId });
}

function onCommitted({ tabId, frameId }) {
  if (frameId === 0) {
    forget(tabId);
  } else {
    const s = state(tabId);
    s.videos.delete(frameId);
    s.streams = s.streams.filter((x) => x.frameId !== frameId);
  }
  refreshSoon(tabId);
}

// Changing address without loading a page may mean a new video, or just a new address for this one.
function onHistoryChange({ tabId, frameId }) {
  if (frameId !== 0) return;
  for (const stream of state(tabId).streams) {
    if (Date.now() - stream.time > NEW_STREAM_AGE) stream.stale = true;
  }
  tell(tabId, { type: "scan" });
  refreshSoon(tabId);
}

function forget(tabId) {
  clearTimeout(tabs.get(tabId)?.timer);
  tabs.delete(tabId);
  Platform.forget(tabId);
}

function refreshSoon(tabId) {
  const s = state(tabId);
  clearTimeout(s.timer);
  s.timer = setTimeout(refresh, REFRESH_DELAY, tabId);
}

const wasSent = (s) => s.found.some((v) => s.sent.has(v.url));

async function refresh(tabId) {
  const s = tabs.get(tabId);
  const frames = await browser.webNavigation.getAllFrames({ tabId }).catch(() => null);
  if (tabs.get(tabId) !== s) return;
  if (!frames) {
    updateIcon(tabId);
    return;
  }
  const hadVideos = s.found.length > 0;
  const videos = [...s.videos].flatMap(([frameId, list]) => list.map((v) => ({ ...v, frameId })));
  const page = { frames, streams: s.streams, videos };
  s.frames = frames;
  s.found = Detect.findVideos(page);
  // Coming back after sending a video suggests that it did not play well, so offer the other sources too.
  if (wasSent(s)) {
    const known = new Set(s.found.map((v) => v.url));
    s.found.push(...Detect.findSources(page).filter((v) => !known.has(v.url)));
  }
  show(tabId);
  if (!hadVideos && s.found.length && popups.has(tabId)) search(tabId);
  Platform.save(tabId, s);
  updateIcon(tabId);
}

// While a video plays on a device, every page leads to its controls.
function updateIcon(tabId) {
  const isShown = !!playing || !!tabs.get(tabId)?.found.length;
  Platform.showIcon(tabId, isShown)?.catch(() => {}); // The tab was closed
}

async function updateIcons() {
  for (const { id } of await browser.tabs.query({})) updateIcon(id);
}

// ---------- The helper ----------

// The program that finds the devices and talks to them, which an extension cannot do.
const helper = {
  port: null,
  calls: new Map(), // id -> { resolve, reject }
  lastId: 0,

  call(type, message) {
    if (!this.port) this.connect();
    return new Promise((resolve, reject) => {
      const id = ++this.lastId;
      this.calls.set(id, { resolve, reject });
      this.port.postMessage({ ...message, id, type });
    });
  },

  connect() {
    const port = browser.runtime.connectNative(HELPER);
    port.onMessage.addListener((message) => {
      if (message.type === "device") addDevice(message.device);
      else if (message.type === "ended") setPlaying(null);
      else {
        const call = this.calls.get(message.id);
        this.calls.delete(message.id);
        if (message.ok) call?.resolve(message);
        else call?.reject(new Error(message.error));
      }
    });
    port.onDisconnect.addListener(() => {
      this.port = null;
      setPlaying(null);
      // Firefox and Chrome report it each in its own place and words.
      const message = (port.error || browser.runtime.lastError)?.message;
      const failure = Object.assign(new Error(message), { missing: /no such native application|native messaging host/i.test(message) });
      for (const { reject } of this.calls.values()) reject(failure);
      this.calls.clear();
    });
    this.port = port;
  },
};

// ---------- Devices ----------

const MAX_DEVICES = 20;
let devices = []; // The last one used comes first
let playing = null; // The device in use
let playback = null; // Its video, once it plays: { title, paused, position, duration, canSeek, time: when it was there }
let searching = false;
let preferred = {}; // The last audio and subtitles chosen by hand, for the next episode

// The search describes a device anew each time, and its name or ID may have changed.
const isSame = (a, b) => a.id === b.id || a.location === b.location;

const remembered = browser.storage.local.get({ devices: [], preferred: {} }).then((stored) => {
  preferred = stored.preferred;
  devices = stored.devices.filter((device, i, all) => all.findIndex((x) => isSame(x, device)) === i);
});
const remember = () => browser.storage.local.set({ devices, preferred });

function addDevice(device) {
  const at = devices.findIndex((x) => isSame(x, device));
  if (at < 0) devices.push(device);
  else devices[at] = device;
  device.found = true;
  showAll();
}

// While searching, those of the last time too. The one in use may be too busy to answer.
const shownDevices = () => devices.filter((device) => searching || device.found || device.id === playing?.id);

function setPlaying(device, video = null) {
  playing = device;
  playback = video;
  updateIcons();
  showAll();
  if (playing) return;
  // Nothing is left to show on a page without videos.
  for (const [tabId, popup] of popups) {
    if (!state(tabId).found.length) popup.postMessage({ close: true });
  }
}

async function search(tabId) {
  if (searching) return;
  await remembered;
  searching = true;
  for (const device of devices) device.found = false;
  showAll();
  try {
    await helper.call("find", { known: devices.map((device) => device.location) });
    // Those that did not answer are not shown, but may be back next time.
    devices.splice(MAX_DEVICES);
    remember();
  } catch (error) {
    if (error.missing) openPage(tabId, "missing.html");
    else console.error(error);
  }
  searching = false;
  showAll();
}

async function openPage(tabId, url) {
  popups.get(tabId)?.postMessage({ close: true });
  const { index } = await browser.tabs.get(tabId);
  browser.tabs.create({ url, index: index + 1, openerTabId: tabId });
}

async function play(tabId, { url, device: deviceId, audio, subtitles }) {
  const s = state(tabId);
  const device = devices.find((x) => x.id === deviceId);
  const video = s.found.find((v) => v.url === url);
  if (!device || !video) return;
  Object.assign(s, { starting: deviceId, failed: false });
  playback = null; // The helper drops the last one at once
  showAll();
  const { title } = await browser.tabs.get(tabId);
  const added = subtitles === ADDED && s.added;
  try {
    await helper.call("play", {
      device: { id: device.id, location: device.location },
      video: {
        url: Detect.sendable(url), kind: video.kind, duration: video.duration, title, audio,
        subtitles: added ? "" : subtitles, captions: added ? Captions.delayed(added.cues, added.delay) : [],
        referer: Detect.refererOf(url, s), userAgent: navigator.userAgent,
      },
    });
    // The search may have described it anew in the meantime.
    const used = devices.find((x) => isSame(x, device)) || device;
    devices = [used, ...devices.filter((x) => x !== used)];
    remember();
    setPlaying(used, { title, paused: false, position: 0, duration: video.duration || 0, canSeek: false, time: Date.now() });
    askSoon(0);
    tell(tabId, { type: "pause" });
    popups.get(tabId)?.postMessage({ close: true });
  } catch (error) {
    console.error(error);
    s.failed = true;
    setPlaying(null);
  }
  s.starting = null;
  s.sent.add(url);
  refreshSoon(tabId);
}

function stop() {
  helper.call("stop").catch(console.error);
  setPlaying(null);
}

// ---------- The controls ----------

const ASK_DELAY = 2000; // ms, also what a device gets to obey before it is asked how it is going
let lastAsked = 0; // Goes up to ignore the answers that a command has made old
let askTimer = 0;
let wanted = {}; // What the user asked for and the device has not been told yet
let commanding = false;

function updatePlayback(change) {
  playback = { ...playback, ...change, time: Date.now() };
  // Only this, because the lists drawn again would lose the click or the focus on them.
  for (const popup of popups.values()) popup.postMessage({ playback: shownPlayback() });
}

const shownPlayback = () => playback && { ...playback, device: playing.name };

// Asks the device how the video is going, for as long as someone is looking.
function askSoon(delay) {
  clearTimeout(askTimer);
  askTimer = setTimeout(ask, delay, ++lastAsked);
}

async function ask(turn) {
  if (!playback || !popups.size) return;
  const { answer } = await helper.call("status").catch(() => ({})); // It may be too busy to answer
  if (turn !== lastAsked || !playback) return;
  // Halfway through a jump, the position is still the old one.
  if (answer && answer.paused !== null) updatePlayback(answer);
  askSoon(ASK_DELAY);
}

// Shows the change at once, then tells the device. Of many changes in a hurry, only the last one counts.
async function command(change) {
  if (!playback) return;
  const position = playback.position + (playback.paused ? 0 : (Date.now() - playback.time) / 1000);
  updatePlayback({ position, ...change });
  Object.assign(wanted, change);
  clearTimeout(askTimer);
  lastAsked++;
  if (commanding) return;
  commanding = true;
  while (playback && Object.keys(wanted).length) {
    const next = wanted;
    wanted = {};
    try {
      if ("position" in next) await helper.call("seek", { position: next.position });
      if ("paused" in next) await helper.call(next.paused ? "pause" : "resume");
    } catch (error) {
      console.error(error);
    }
  }
  wanted = {};
  commanding = false;
  askSoon(ASK_DELAY);
}

// ---------- The popup ----------

const ADDED = "added"; // Stands for the subtitles from elsewhere among those of the video
const popups = new Map(); // tabId -> port

function show(tabId) {
  const s = state(tabId);
  popups.get(tabId)?.postMessage({
    videos: s.found, retry: wasSent(s), failed: !!s.failed, starting: s.starting, devices: shownDevices(), playing: playing?.id, searching, preferred,
    playback: shownPlayback(), added: s.added && { ...s.added, cues: undefined },
  });
}

function prefer(tabId, tracks) {
  const { added } = state(tabId);
  if (added && "subtitles" in tracks) {
    added.isChosen = tracks.subtitles === ADDED;
    Platform.save(tabId, state(tabId));
    if (added.isChosen) return; // They are of this video only
  }
  Object.assign(preferred, tracks);
  remember();
}

function setDelay(tabId, delay) {
  const s = state(tabId);
  if (!s.added) return;
  s.added.delay = delay;
  Platform.save(tabId, s);
}

function showAll() {
  for (const tabId of popups.keys()) show(tabId);
}

function onConnect(port) {
  const tabId = Number(port.name);
  popups.set(tabId, port);
  state(tabId).failed = false;
  port.onDisconnect.addListener(() => {
    if (popups.get(tabId) === port) popups.delete(tabId);
  });
  port.onMessage.addListener((message) => {
    if (message.type === "play") play(tabId, message);
    else if (message.type === "prefer") prefer(tabId, message.tracks);
    else if (message.type === "delay") setDelay(tabId, message.delay);
    else if (message.type === "add") openPage(tabId, `subtitles.html?tab=${tabId}`);
    else if (message.type === "command") command(message.change);
    else if (message.type === "stop") stop();
  });
  show(tabId);
  if (state(tabId).found.length) search(tabId);
  askSoon(0);
}

function onMessage(message, sender) {
  if (message.type === "subtitles" && sender.url?.startsWith(browser.runtime.getURL(""))) {
    const { tabId, name, cues } = message;
    if (!tabs.has(tabId)) return;
    state(tabId).added = { name, cues, delay: 0, isChosen: true };
    refreshSoon(tabId);
  }
  if (message.type !== "videos") return;
  state(sender.tab.id).videos.set(sender.frameId, message.videos);
  refreshSoon(sender.tab.id);
}

Platform.restore(tabs);
Platform.onResponse(Platform.whenReady(onResponse));
browser.webRequest.onBeforeRequest.addListener(Platform.whenReady(onMediaRequest), { urls: ["<all_urls>"], types: ["media"] });
browser.webNavigation.onCommitted.addListener(Platform.whenReady(onCommitted));
browser.webNavigation.onHistoryStateUpdated.addListener(Platform.whenReady(onHistoryChange));
browser.tabs.onCreated.addListener(Platform.whenReady(({ id }) => updateIcon(id)));
browser.tabs.onRemoved.addListener(Platform.whenReady(forget));
browser.runtime.onConnect.addListener(Platform.whenReady(onConnect));
browser.runtime.onMessage.addListener(Platform.whenReady(onMessage));
