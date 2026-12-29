// Pure functions: which videos a page offers, and the address each is sent as.
"use strict";

const Detect = (() => {
  const HLS_TYPE = /^(?:application|audio)\/(?:vnd\.apple\.mpegurl|x-mpegurl|mpegurl)$/i;
  const DRM_KEY = /KEYFORMAT="(?:com\.apple\.streamingkeydelivery|com\.microsoft\.playready|urn:uuid:edef8ba9[^"]*)"/i;
  const GITHUB_MIN_VALIDITY = 4 * 60 * 1000; // ms, out of the five minutes GitHub grants

  const pathMatch = (u, pattern) => u.pathname.match(pattern)?.[1];

  // Players that name their video by ID. A page and an embed both become the address of the video page.
  const PLAYERS = [
    {
      name: "YouTube",
      hosts: ["youtube.com", "youtube-nocookie.com"],
      // "videoseries" and "live_stream" look like IDs but stand for a playlist and a channel.
      id: (u) => (u.pathname === "/watch" ? u.searchParams.get("v")
        : pathMatch(u, /^\/(?:embed|shorts|live)\/(?!videoseries|live_stream)([\w-]{11})(?:\/|$)/)),
      page: (id) => `https://www.youtube.com/watch?v=${id}`,
    },
    {
      name: "Vimeo",
      hosts: ["player.vimeo.com"],
      id: (u) => pathMatch(u, /^\/video\/(\d+)/),
      // Unlisted videos carry a second code, without which the page does not open.
      page: (id, u) => `https://vimeo.com/${[id, u.searchParams.get("h")].filter(Boolean).map(encodeURIComponent).join("/")}`,
    },
    {
      name: "Dailymotion",
      hosts: ["dailymotion.com"],
      id: (u) => (u.pathname.startsWith("/player") ? u.searchParams.get("video") : pathMatch(u, /^\/(?:embed\/)?video\/(\w+)/)),
      page: (id) => `https://www.dailymotion.com/video/${id}`,
    },
  ];

  // Other sites whose page address yt-dlp resolves better than the raw streams.
  // `sure` pages always hold a video; the others only count once one is seen.
  const SITES = [
    { host: "vimeo.com", path: /^\/(?:channels\/[^/]+\/|groups\/[^/]+\/videos\/)?\d+(?:\/|$)/, sure: true },
    { host: "twitch.tv", path: /^\/(?!directory|settings|subscriptions|inventory|wallet|search)\w+/ },
    { host: "tiktok.com", path: /^\/@[^/]+\/video\/\d+/ },
    { host: "instagram.com", path: /^\/(?:[^/]+\/)?(?:p|reel|tv)\/[\w-]+/ },
    { host: "facebook.com", path: /^\/(?:watch|reel\/\d+|[^/]+\/videos\/)/ },
    { host: "x.com", path: /^\/[^/]+\/status\/\d+/ },
  ];
  const KNOWN_HOSTS = [...PLAYERS.flatMap((p) => p.hosts), ...SITES.map((s) => s.host)];

  function parse(url) {
    try {
      const u = new URL(url);
      return /^https?:$/.test(u.protocol) ? u : null;
    } catch { return null; }
  }

  const isHost = (u, host) => u.hostname === host || u.hostname.endsWith("." + host);
  const withoutQuery = (url) => url.split(/[?#]/)[0];

  // The address without credentials or fragment.
  function clean(u) {
    const copy = new URL(u);
    copy.username = copy.password = copy.hash = "";
    return copy.href;
  }

  // "hls", "dash" or null for a network response.
  function manifestKind(url, contentType = "") {
    const u = parse(url);
    if (!u) return null;
    const type = contentType.split(";")[0].trim().toLowerCase();
    if (HLS_TYPE.test(type) || /\.m3u8$/i.test(u.pathname)) return "hls";
    if (type === "application/dash+xml" || /\.mpd$/i.test(u.pathname)) return "dash";
    return null;
  }

  // The sounds or the subtitles to choose from. The helper builds the same IDs.
  function tracks(text, type, baseUrl) {
    const found = new Map();
    for (const [line] of text.matchAll(/^#EXT-X-MEDIA:.*$/gm)) {
      const value = (name) => line.match(new RegExp(`[:,]${name}=(?:"([^"]*)"|([^,\\s]*))`))?.slice(1).find(Boolean) || "";
      const id = `${value("LANGUAGE")}|${value("NAME")}`;
      // Each quality may list the same tracks again.
      if (value("TYPE") !== type || found.has(id)) continue;
      const track = { id, name: value("NAME") || value("LANGUAGE"), selected: value("DEFAULT") === "YES" };
      found.set(id, baseUrl ? { ...track, url: URL.parse(value("URI"), baseUrl)?.href } : track);
    }
    return [...found.values()];
  }

  // Is it a master playlist, which playlists and tracks does it list, how tall is its best picture.
  function parseHls(text, baseUrl) {
    if (!text.trimStart().startsWith("#EXTM3U")) return null;
    const master = /^#EXT-X-STREAM-INF/m.test(text);
    const heights = [...text.matchAll(/^#EXT-X-STREAM-INF:.*RESOLUTION=\d+x(\d+)/gim)].map((m) => Number(m[1]));
    const listed = [...text.matchAll(/^#EXT-X-(?:MEDIA|I-FRAME-STREAM-INF):.*URI="([^"]+)"|^([^#\s].*)$/gm)]
      .map((m) => URL.parse((m[1] || m[2]).trim(), baseUrl))
      .filter(Boolean);
    return {
      master,
      height: Math.max(0, ...heights),
      children: master ? listed.map((u) => withoutQuery(u.href)) : [],
      drm: DRM_KEY.test(text),
      audio: tracks(text, "AUDIO"),
      subtitles: tracks(text, "SUBTITLES", baseUrl), // With their addresses, to download them
    };
  }

  // The canonical address of a known video page or embedded player, or null.
  function knownPage(url) {
    const u = parse(url);
    if (!u) return null;
    for (const player of PLAYERS.filter((p) => p.hosts.some((host) => isHost(u, host)))) {
      const id = player.id(u);
      if (id) return { url: player.page(encodeURIComponent(id), u), name: player.name, sure: true };
    }
    const site = SITES.find((s) => isHost(u, s.host) && s.path.test(u.pathname));
    return site ? { url: clean(u), name: site.host, sure: !!site.sure } : null;
  }

  // Reddit plays signed files, but offers every video as a public stream too. The stream is the
  // one that devices handle reliably.
  function preferred(url) {
    const u = parse(url);
    const reddit = ["packaged-media.redd.it", "v.redd.it"].includes(u.hostname) && pathMatch(u, /^\/(\w+)\//);
    return reddit ? `https://v.redd.it/${reddit}/HLSPlaylist.m3u8` : clean(u);
  }

  // A stale stream, seen before the page last changed address, is still the current one while
  // a player is there and nothing newer has come.
  function currentStreams({ streams, videos }) {
    const fresh = streams.filter((s) => !s.stale);
    return fresh.length || !videos.length ? fresh : streams;
  }

  // Embedded players, streams and files, one entry per video.
  function directSources({ frames, streams, videos }) {
    const embeds = new Map();
    for (const f of frames) {
      const page = f.frameId !== 0 && knownPage(f.url);
      if (page) embeds.set(f.frameId, page);
    }
    // An embed is sent as its own page, so what it loads inside is not listed again.
    const parents = new Map(frames.map((f) => [f.frameId, f.parentFrameId]));
    const isEmbedded = (id) => id !== undefined && (embeds.has(id) || isEmbedded(parents.get(id)));
    const drmFrames = new Set(videos.filter((v) => v.drm).map((v) => v.frameId));
    const isUsable = (x) => !x.drm && !drmFrames.has(x.frameId) && !isEmbedded(x.frameId);

    const found = new Map();
    for (const { url, name } of embeds.values()) found.set(url, { url, kind: "page", name });

    const current = currentStreams({ streams, videos }).filter(isUsable);
    const variants = new Set(current.flatMap((s) => s.children));
    for (const s of current) {
      if (!s.master && variants.has(withoutQuery(s.url))) continue;
      // The same stream asked for again with a fresh token is still one video.
      const key = s.children.join() || withoutQuery(preferred(s.url));
      found.set(key, { url: preferred(s.url), kind: s.kind, height: s.height, audio: s.audio, subtitles: s.subtitles });
    }
    for (const v of videos) {
      if (!isUsable(v) || !parse(v.src)) continue;
      const url = preferred(v.src);
      const kind = manifestKind(url) || "file";
      // A playlist played natively was already seen on the network.
      if (kind !== "file" && current.length) continue;
      found.set(withoutQuery(url), { url, kind, height: kind === "file" ? v.height : 0, duration: v.duration });
    }
    return [...found.values()];
  }

  // The page itself, where yt-dlp looks for the video. Null for the feeds of known sites,
  // whose address names no video.
  function pageSource(top) {
    const { url, name } = knownPage(top.href) ||
      (KNOWN_HOSTS.some((host) => isHost(top, host)) ? {} : { url: clean(top), name: top.hostname });
    return url ? { url, kind: "page", name } : null;
  }

  const topAddress = (frames) => parse(frames.find((f) => f.frameId === 0)?.url);
  const hasDrm = (videos) => videos.some((v) => v.drm);

  // The videos on a page, each by its best source.
  // frames: [{frameId, parentFrameId, url}]
  // streams: [{url, kind, frameId, stale, master, height, children, drm}], manifests seen on the network
  // videos: [{src, height, duration, drm, frameId}], <video> elements
  function findVideos(page) {
    const { frames, videos } = page;
    const top = topAddress(frames);
    if (!top) return [];
    const known = knownPage(top.href);
    if (known && (known.sure || videos.length || currentStreams(page).length)) {
      return hasDrm(videos) ? [] : [pageSource(top)];
    }
    const direct = directSources(page);
    if (direct.length || hasDrm(videos)) return direct;
    // A video built by script has no address of its own.
    return videos.some((v) => v.src.startsWith("blob:")) ? [pageSource(top)].filter(Boolean) : [];
  }

  // Every source of the same videos, for when the best one did not play.
  function findSources(page) {
    const top = topAddress(page.frames);
    return !top || hasDrm(page.videos) ? [] : [...directSources(page), pageSource(top)].filter(Boolean);
  }

  // GitHub signs the videos in a page for five minutes. Close to the end, use the permanent
  // address, which gives a new signature but works only for public videos.
  function renewed(url, now) {
    const u = parse(url);
    const id = u.hostname === "private-user-images.githubusercontent.com" &&
      pathMatch(u, /-([0-9a-f]{8}(?:-[0-9a-f]{4}){3}-[0-9a-f]{12})\.\w+$/i);
    if (!id) return url;
    let expires = 0;
    try {
      const payload = u.searchParams.get("jwt").split(".")[1].replace(/-/g, "+").replace(/_/g, "/");
      expires = JSON.parse(atob(payload)).exp * 1000;
    } catch { /* Unreadable: treat it as expired */ }
    return expires - now > GITHUB_MIN_VALIDITY ? url : `https://github.com/user-attachments/assets/${id}`;
  }

  // The address to send. Other programs refuse the backslashes and stray percent signs that browsers tolerate.
  const sendable = (url, now = Date.now()) => renewed(url, now).replace(/\\/g, "%5C").replace(/%(?![0-9a-f]{2})/gi, "%25");

  // The site that a browser would name when asking for this video.
  function refererOf(url, { frames, streams, videos }) {
    const inFrames = [...videos].flatMap(([frameId, list]) => list.map((v) => ({ url: v.src, frameId })));
    const frameId = [...streams, ...inFrames].find((x) => parse(x.url) && preferred(x.url) === url)?.frameId;
    const address = parse(frames.find((f) => f.frameId === frameId)?.url) || topAddress(frames);
    return address ? address.origin + "/" : "";
  }

  return { manifestKind, parseHls, knownPage, findVideos, findSources, sendable, refererOf };
})();

if (typeof module !== "undefined") module.exports = Detect;
