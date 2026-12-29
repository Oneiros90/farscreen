// Watches each tab for videos, shows the icon, and has the helper play the chosen video on another screen.
"use strict";

const MAX_STREAMS = 60; // per tab
const MAX_PLAYLIST = 2 * 1024 * 1024; // characters
const REFRESH_DELAY = 250; // ms
// A stream requested this shortly before the page changed address belongs to the new address.
const NEW_STREAM_AGE = 2000; // ms
const HELPER = "farscreen";

// tabId -> { streams, videos: Map(frameId -> [...]), frames, found, sent: Set of addresses, timer,
//            added: subtitles from elsewhere, { name, cues, delay: in seconds } }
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
  interrupted.delete(tabId);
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
  Platform.save(tabId, s);
  updateIcon(tabId);
}

// While a video plays on a device, every page leads to its controls.
function updateIcon(tabId) {
  const isShown = isPlaying() || !!tabs.get(tabId)?.found.length;
  Platform.showIcon(tabId, isShown)?.catch(() => {}); // The tab was closed
}

async function updateIcons() {
  for (const { id } of await browser.tabs.query({})) updateIcon(id);
}

// ---------- The helper ----------

// The program that finds the devices and talks to them, which an extension cannot do.
const helper = {
  port: null,
  isMissing: false,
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
      else if (message.type === "ended") setPlayback((devices.find((x) => isSame(x, message.device)) || message.device).id, null);
      else {
        const call = this.calls.get(message.id);
        this.calls.delete(message.id);
        if (message.ok) call?.resolve(message);
        else call?.reject(new Error(message.error));
      }
    });
    port.onDisconnect.addListener(() => {
      this.port = null;
      for (const id of players.keys()) setPlayback(id, null);
      // Firefox and Chrome report it each in its own place and words.
      const message = (port.error || browser.runtime.lastError)?.message;
      this.isMissing = /no such native application|native messaging host/i.test(message);
      for (const { reject } of this.calls.values()) reject(new Error(message));
      this.calls.clear();
      showAll();
    });
    this.port = port;
  },
};

// ---------- Devices ----------

const MAX_DEVICES = 20;
let devices = []; // The last one used comes first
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
  else {
    const { id } = devices[at];
    if (id !== device.id && players.has(id)) {
      players.set(device.id, players.get(id));
      players.delete(id);
    }
    devices[at] = device;
  }
  device.found = true;
  showAll();
}

// While searching, those of the last time too. One in use may be too busy to answer.
const shownDevices = () => devices.filter((device) => searching || device.found || isInUse(device.id));

async function search() {
  if (searching) return;
  await remembered;
  searching = true;
  helper.isMissing = false; // It may have been installed since
  for (const device of devices) device.found = false;
  showAll();
  try {
    await helper.call("find", { known: devices.map((device) => device.location) });
    // Those that did not answer are not shown, but may be back next time.
    devices.splice(MAX_DEVICES);
    remember();
  } catch (error) {
    console.error(error);
  }
  searching = false;
  showAll();
}

// ---------- What each device is playing ----------

const ASK_DELAY = 2000; // ms, also what a device gets to obey before it is asked how it is going

// The ID of a device -> {
//   playback: { title, paused, position, duration, canSeek, time: when it was there, source: null when it comes from elsewhere },
//   starting: a source, failed,
//   wanted: what the user asked for and the device has not been told yet, commanding,
//   timer, lastAsked: goes up to ignore the answers that a command has made old }
// A source is a video of a tab, with its title, what was chosen for it, and what the helper needs.
const players = new Map();

function playerOf(id) {
  if (!players.has(id)) players.set(id, { playback: null, starting: null, failed: false, wanted: {}, commanding: false, timer: 0, lastAsked: 0 });
  return players.get(id);
}

const isInUse = (id) => !!(players.get(id)?.playback?.source || players.get(id)?.starting);
const isPlaying = () => [...players.values()].some((player) => player.playback?.source);
const addressOf = (id) => {
  const { location } = devices.find((device) => device.id === id) || {};
  return { device: { id, location } };
};

function setPlayback(id, playback) {
  const player = playerOf(id);
  const wasPlaying = isPlaying();
  player.playback = playback && { ...playback, time: Date.now() };
  if (isPlaying() !== wasPlaying) updateIcons();
  showPlayer(id);
}

// Asks a device how it is going, for as long as someone is looking.
function askSoon(id, delay) {
  const player = playerOf(id);
  clearTimeout(player.timer);
  player.timer = setTimeout(ask, delay, id, ++player.lastAsked);
}

async function ask(id, turn) {
  const player = playerOf(id);
  if (player.starting || ![...popups.values()].some((popup) => popup.device === id)) return;
  const { answer } = await helper.call("status", addressOf(id)).catch(() => ({})); // It may be off, or too busy to answer
  if (turn !== player.lastAsked) return;
  if (answer?.state === "idle") {
    if (player.playback) setPlayback(id, null);
  } else if (answer && answer.state !== "busy") { // Halfway through a jump, the position is still the old one
    const { state, position, duration, canSeek } = answer;
    const source = player.playback?.source || null;
    const title = source?.title || answer.title || "Video";
    setPlayback(id, { title, source, paused: state === "paused", position, duration, canSeek });
  }
  askSoon(id, ASK_DELAY);
}

// Shows the change at once, then tells the device. Of many changes in a hurry, only the last one counts.
async function command(id, change) {
  const player = playerOf(id);
  const { playback } = player;
  if (!playback) return;
  const position = playback.position + (playback.paused ? 0 : (Date.now() - playback.time) / 1000);
  setPlayback(id, { ...playback, position, ...change });
  Object.assign(player.wanted, change);
  clearTimeout(player.timer);
  player.lastAsked++;
  if (player.commanding) return;
  player.commanding = true;
  while (player.playback && Object.keys(player.wanted).length) {
    const next = player.wanted;
    player.wanted = {};
    try {
      if ("position" in next) await helper.call("seek", { ...addressOf(id), position: next.position });
      if ("paused" in next) await helper.call(next.paused ? "pause" : "resume", addressOf(id));
    } catch (error) {
      console.error(error);
    }
  }
  player.wanted = {};
  player.commanding = false;
  askSoon(id, ASK_DELAY);
}

function stop(id) {
  const player = playerOf(id);
  clearTimeout(player.timer);
  player.lastAsked++;
  helper.call("stop", addressOf(id)).catch(console.error);
  setPlayback(id, null);
  askSoon(id, ASK_DELAY);
}

// ---------- Sources ----------

const ADDED = "added"; // Stands for the subtitles from elsewhere among those of the video

// The videos of the tab, then those that devices are playing from other tabs.
function sourcesOf(tabId) {
  const s = state(tabId);
  const own = s.found.map((video) => ({ ...video, added: s.added }));
  const others = [...players.values()].map((player) => player.playback?.source).filter(Boolean);
  return own.concat(others.filter((source, i) =>
    !own.some((video) => video.url === source.url) && others.findIndex((x) => x.url === source.url) === i));
}

const MAX_SUBTITLES = 5 * 1024 * 1024; // bytes

function parseSubtitles(name, data) {
  const cues = data.length > MAX_SUBTITLES ? [] : Captions.parse(Captions.decode(data, browser.i18n.getUILanguage()));
  if (!cues.length) throw new Error("not subtitles");
  return { name, cues, delay: 0 };
}

// From a file that the popup has read: its name, and its bytes in a list.
function addSubtitles(tabId, { url, file }) {
  const answer = (outcome) => popups.get(tabId)?.port.postMessage({ subtitles: { url, outcome } });
  let added;
  try {
    added = parseSubtitles(file.name, Uint8Array.from(file.data));
  } catch (error) {
    console.error(error);
    answer("unreadable");
    return;
  }
  answer("added");
  setAdded(tabId, url, added);
}

function setAdded(tabId, url, added) {
  const s = state(tabId);
  if (s.found.some((video) => video.url === url)) {
    s.added = added;
    Platform.save(tabId, s);
  } else {
    const source = sourcesOf(tabId).find((x) => x.url === url);
    if (source) source.added = added;
  }
  show(tabId);
}

const interrupted = new Map(); // tabId -> what a popup was doing when it closed to have a file chosen

// Only for Firefox, whose popup calls it as it closes. The task is what the next popup needs to go on from there.
async function chooseSubtitles(tabId, task) {
  const kept = structuredClone(task); // The popup takes its objects with it
  let outcome = "cancelled";
  try {
    const file = await Platform.pickFile(tabId);
    if (file) {
      setAdded(tabId, kept.url, parseSubtitles(file.name, new Uint8Array(await file.arrayBuffer())));
      outcome = "added";
    }
  } catch (error) {
    console.error(error);
    outcome = "unreadable";
  }
  interrupted.set(tabId, { ...kept, outcome });
  if (popups.has(tabId)) goOn(tabId);
  else {
    const tab = await browser.tabs.get(tabId);
    // If it cannot, it goes on at the next click on the icon.
    if (tab.active) await Platform.openPopup(tab.windowId);
  }
}

function goOn(tabId) {
  const popup = popups.get(tabId);
  const task = interrupted.get(tabId);
  interrupted.delete(tabId);
  if (task) Object.assign(popup, { device: task.device, isChosen: true });
  show(tabId);
  if (task) popup?.port.postMessage({ resumed: task });
}

// ---------- Downloading subtitles ----------

const AT_ONCE = 6; // How many pieces are asked for together

async function readAddress(url) {
  const answer = await fetch(url, { credentials: "omit" });
  if (!answer.ok) throw new Error(`the site answered ${answer.status}`);
  return new Uint8Array(await answer.arrayBuffer());
}

async function readText(url, { tabId, frameId }) {
  try {
    const data = await readAddress(url);
    if (data.length > MAX_SUBTITLES) throw new Error("too large");
    return Captions.decode(data);
  } catch (error) {
    // Some sites answer only their own pages.
    const text = await tell(tabId, { type: "read", url }, { frameId });
    if (typeof text !== "string") throw error;
    return text;
  }
}

// Where to read a track of a video, its name, and the addresses of its pieces. It fails when it cannot be downloaded.
async function findTrack(tabId, url, id) {
  const source = sourcesOf(tabId).find((x) => x.url === url);
  const track = source?.subtitles?.find((x) => x.id === id);
  if (!track?.url) throw new Error("no such track");
  const page = { tabId: source.tabId ?? tabId };
  page.frameId = tabs.get(page.tabId)?.streams.find((stream) => stream.url === url)?.frameId ?? 0;
  const text = await readText(track.url, page);
  const pieces = text.startsWith("WEBVTT") ? [track.url] : Captions.pieces(text, track.url);
  if (!pieces) throw new Error("not a whole track in plain text");
  return { page, pieces, name: track.name };
}

const isWebVtt = (text) => /^\ufeff?WEBVTT/.test(text);

async function checkTrack(tabId, { url, subtitles }) {
  let isDownloadable = false;
  try {
    const { page, pieces } = await findTrack(tabId, url, subtitles);
    isDownloadable = isWebVtt(await readText(pieces[0], page));
  } catch (error) {
    console.info(error);
  }
  popups.get(tabId)?.port.postMessage({ checked: { url, subtitles, isDownloadable } });
}

async function readTrack(tabId, url, id) {
  const { page, pieces, name } = await findTrack(tabId, url, id);
  const texts = [];
  let next = 0;
  const work = async () => {
    while (next < pieces.length) {
      const at = next++;
      texts[at] = await readText(pieces[at], page);
      if (!isWebVtt(texts[at])) throw new Error("not WebVTT");
    }
  };
  await Promise.all(Array.from({ length: AT_ONCE }, work));
  return { name, cues: Captions.join(texts) };
}

// The popup saves the file, since it needs no permission for that.
async function downloadSubtitles(tabId, { url, subtitles, delay }) {
  let file = null;
  try {
    const source = sourcesOf(tabId).find((x) => x.url === url);
    if (subtitles === ADDED) {
      const { name, cues } = source.added;
      file = { name: name.replace(/\.(srt|vtt)$/i, ""), text: Captions.srt(Captions.delayed(cues, delay)) };
    } else {
      const title = source.title || (await browser.tabs.get(tabId)).title;
      const { name, cues } = await readTrack(tabId, url, subtitles);
      if (!cues.length) throw new Error("no subtitles");
      file = { name: `${title} - ${name}`, text: Captions.srt(cues) };
    }
    // What the systems do not accept in a name, and a length they all do
    file.name = `${file.name.replace(/[\\/:*?"<>|\p{Cc}\s]+/gu, " ").trim().slice(0, 120)}.srt`;
  } catch (error) {
    console.error(error);
  }
  popups.get(tabId)?.port.postMessage({ downloaded: { file } });
}

// ---------- Playing ----------

async function play(tabId, { device: id, url, audio, subtitles, delay, prefer }) {
  const s = state(tabId);
  const found = sourcesOf(tabId).find((x) => x.url === url);
  const device = devices.find((x) => x.id === id);
  if (!device || !found) return;
  Object.assign(preferred, prefer);
  const isOwn = s.found.some((video) => video.url === url);
  const source = { ...found, audioId: audio, subtitlesId: subtitles, added: found.added && { ...found.added, delay } };
  if (isOwn) {
    const { title } = await browser.tabs.get(tabId);
    Object.assign(source, { tabId, title, referer: Detect.refererOf(url, s) });
    s.added = source.added;
  }
  const player = playerOf(id);
  Object.assign(player, { starting: source, failed: false });
  clearTimeout(player.timer);
  player.lastAsked++;
  setPlayback(id, null); // The helper drops the last one at once
  const { added } = source;
  const isAdded = subtitles === ADDED && added;
  let failure = null;
  try {
    await helper.call("play", {
      device: { id, location: device.location },
      video: {
        url: Detect.sendable(url), kind: source.kind, duration: source.duration, title: source.title, audio,
        subtitles: isAdded ? "" : subtitles, captions: isAdded ? Captions.delayed(added.cues, added.delay) : [],
        referer: source.referer, userAgent: navigator.userAgent,
      },
    });
  } catch (error) {
    console.error(error);
    failure = error;
  }
  if (isOwn) {
    s.sent.add(url);
    refreshSoon(tabId);
  }
  if (player.starting !== source) return; // Another one has taken its place
  Object.assign(player, { starting: null, failed: !!failure });
  // The search may have described it anew in the meantime.
  const used = devices.find((x) => isSame(x, device)) || device;
  if (failure) {
    setPlayback(used.id, null);
    return;
  }
  devices = [used, ...devices.filter((x) => x !== used)];
  remember();
  setPlayback(used.id, { title: source.title, source, paused: false, position: 0, duration: source.duration || 0, canSeek: false });
  askSoon(used.id, 0);
  tell(source.tabId, { type: "pause" });
}

// ---------- The popup ----------

const popups = new Map(); // tabId -> { port, device: the ID of the one it shows, isChosen: by hand }

const withoutCues = (source) => source && { ...source, added: source.added && { ...source.added, cues: undefined } };

function shownPlayer(id) {
  const { playback = null, starting = null, failed = false } = players.get(id) || {};
  return { playback: playback && { ...playback, source: withoutCues(playback.source) }, starting: withoutCues(starting), failed };
}

// The one chosen by hand, or else one that is playing, or else the last one used.
function pickDevice(popup) {
  const shown = shownDevices();
  if (popup.isChosen && shown.some((device) => device.id === popup.device)) return;
  const { id = null } = shown.find((device) => isInUse(device.id)) || shown[0] || {};
  if (id === popup.device) return;
  popup.device = id;
  if (id) askSoon(id, 0);
}

function show(tabId) {
  const popup = popups.get(tabId);
  if (!popup) return;
  pickDevice(popup);
  const s = state(tabId);
  popup.port.postMessage({
    isMissing: helper.isMissing, devices: shownDevices(), searching, device: popup.device, player: shownPlayer(popup.device),
    sources: sourcesOf(tabId).map(withoutCues), preferred,
  });
}

function showAll() {
  for (const tabId of popups.keys()) show(tabId);
}

// Only what changes while a video plays.
function showPlayer(id) {
  for (const popup of popups.values()) {
    if (popup.device === id) popup.port.postMessage({ player: shownPlayer(id) });
  }
}

function onConnect(port) {
  const tabId = Number(port.name);
  const popup = { port, device: null, isChosen: false };
  popups.set(tabId, popup);
  for (const player of players.values()) player.failed = false;
  port.onDisconnect.addListener(() => {
    if (popups.get(tabId) === popup) popups.delete(tabId);
  });
  port.onMessage.addListener((message) => {
    if (message.type === "look") {
      Object.assign(popup, { device: message.device, isChosen: true });
      show(tabId);
      askSoon(message.device, 0);
    } else if (message.type === "play") play(tabId, message);
    else if (message.type === "command") command(message.device, message.change);
    else if (message.type === "stop") stop(message.device);
    else if (message.type === "subtitles") addSubtitles(tabId, message);
    else if (message.type === "check") checkTrack(tabId, message);
    else if (message.type === "download") downloadSubtitles(tabId, message);
  });
  remembered.then(() => goOn(tabId));
  search();
}

function onMessage(message, sender) {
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
