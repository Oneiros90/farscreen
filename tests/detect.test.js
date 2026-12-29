"use strict";
const test = require("node:test");
const assert = require("node:assert");
const D = require("../extension/detect.js");

const top = (url) => ({ frameId: 0, parentFrameId: -1, url });
const video = (src, more) => ({ src, height: 720, duration: 60, drm: false, frameId: 0, ...more });
const find = (input) => D.findVideos({ streams: [], videos: [], ...input });
const urls = (input) => find(input).map((v) => v.url);
const stream = (url, more) => ({ url, kind: "hls", frameId: 0, stale: false, master: false, height: 0, children: [], drm: false, ...more });
const YT = "https://www.youtube.com/watch?v=abc-DE_1234";

test("recognises manifests, not segments", () => {
  assert.equal(D.manifestKind("https://a.example/x.m3u8?t=1", ""), "hls");
  assert.equal(D.manifestKind("https://a.example/x", "application/vnd.apple.mpegurl; charset=utf-8"), "hls");
  assert.equal(D.manifestKind("https://a.example/x.mpd", ""), "dash");
  assert.equal(D.manifestKind("https://a.example/seg1.ts", "video/mp2t"), null);
  assert.equal(D.manifestKind("https://a.example/a.mp4", "video/mp4"), null);
});

test("known pages are sent as one clean address", () => {
  assert.equal(D.knownPage(YT + "&list=RDx&index=2").url, YT);
  assert.equal(D.knownPage("https://m.youtube.com/shorts/abc-DE_1234").url, YT);
  assert.equal(D.knownPage("https://player.vimeo.com/video/123?h=abc").url, "https://vimeo.com/123/abc");
  assert.equal(D.knownPage("https://geo.dailymotion.com/player/x.html?video=x9ab").url, "https://www.dailymotion.com/video/x9ab");
  for (const url of ["https://www.youtube.com/", "https://notyoutube.com/watch?v=abc-DE_1234", "https://x.com/home",
    "https://vimeo.com/features", "https://www.twitch.tv/directory", "about:config",
    "https://www.youtube.com/embed/videoseries?list=PL1", "https://www.youtube.com/embed/live_stream?channel=UC1"]) assert.equal(D.knownPage(url), null);
});

test("a known page offers one video, whatever it loads", () => {
  assert.deepEqual(urls({ frames: [top(YT)], videos: [video("blob:https://www.youtube.com/1")] }), [YT]);
  assert.deepEqual(urls({ frames: [top("https://x.com/a/status/12")] }), []);
  assert.deepEqual(urls({ frames: [top("https://x.com/a/status/12")], videos: [video("blob:x")] }), ["https://x.com/a/status/12"]);
});

test("a master playlist hides its qualities, and a renewed token is not a second video", () => {
  const text = "#EXTM3U\n#EXT-X-MEDIA:TYPE=AUDIO,URI=\"a.m3u8?k=1\"\n#EXT-X-STREAM-INF:BANDWIDTH=1,RESOLUTION=1920x1080\nhd.m3u8?k=1\n#EXT-X-STREAM-INF:BANDWIDTH=1,RESOLUTION=640x360\nlow.m3u8\n";
  const master = (q) => stream("https://a.example/v/m.m3u8?" + q, D.parseHls(text, "https://a.example/v/m.m3u8"));
  const low = stream("https://a.example/v/hd.m3u8?k=2");
  const found = find({ frames: [top("https://a.example/")], streams: [low, master("k=1"), master("k=2")], videos: [video("blob:https://a.example/1")] });
  assert.deepEqual(found.map(({ url, kind, height }) => [url, kind, height]), [["https://a.example/v/m.m3u8?k=2", "hls", 1080]]);
});

test("several files are several videos", () => {
  const input = { frames: [top("https://a.example/")], videos: [video("https://a.example/1.mp4"), video("https://a.example/2.mp4"), video("https://a.example/1.mp4")] };
  assert.deepEqual(urls(input), ["https://a.example/1.mp4", "https://a.example/2.mp4"]);
});

test("an embedded player counts once, including what loads inside it", () => {
  const frames = [top("https://blog.example/post"), { frameId: 5, parentFrameId: 0, url: "https://player.vimeo.com/video/123" },
    { frameId: 6, parentFrameId: 5, url: "about:blank" }];
  const streams = [stream("https://cdn.example/x.m3u8", { frameId: 5 })];
  assert.deepEqual(urls({ frames, streams, videos: [video("blob:1", { frameId: 6 })] }), ["https://vimeo.com/123"]);
});

test("a scripted video falls back to the page; no video or a protected one offers nothing", () => {
  const frames = [top("https://a.example/p#x")];
  assert.deepEqual(urls({ frames, videos: [video("blob:https://a.example/1")] }), ["https://a.example/p"]);
  assert.deepEqual(urls({ frames }), []);
  assert.deepEqual(urls({ frames: [top("https://www.youtube.com/")], videos: [video("blob:https://www.youtube.com/1")] }), []);
  assert.deepEqual(urls({ frames, videos: [video("blob:https://a.example/1", { drm: true })], streams: [stream("https://a.example/x.mpd", { kind: "dash" })] }), []);
  assert.equal(D.parseHls('#EXTM3U\n#EXT-X-KEY:METHOD=SAMPLE-AES,KEYFORMAT="com.apple.streamingkeydelivery"', "https://a.example/").drm, true);
  assert.equal(D.parseHls("<html>", "https://a.example/"), null);
});

test("a stream outlives a change of address while its player is there", () => {
  const frames = [top("https://a.example/watch?e=1")];
  const old = stream("https://cdn.example/playlist/5?token=1", { stale: true });
  const player = [video("blob:https://a.example/1")];
  assert.deepEqual(urls({ frames, streams: [old], videos: player }), [old.url]);
  assert.deepEqual(urls({ frames, streams: [old] }), []);
  assert.deepEqual(urls({ frames, streams: [old, stream("https://cdn.example/playlist/6")], videos: player }), ["https://cdn.example/playlist/6"]);
});

test("after sending, every other source is offered", () => {
  const streams = [stream("https://cdn.example/x.m3u8")];
  const input = { streams, videos: [video("blob:https://a.example/1")] };
  const sources = (frames) => D.findSources({ ...input, frames }).map((v) => v.url);
  assert.deepEqual(sources([top("https://a.example/p")]), ["https://cdn.example/x.m3u8", "https://a.example/p"]);
  assert.deepEqual(sources([top("https://vimeo.com/123")]), ["https://cdn.example/x.m3u8", "https://vimeo.com/123"]);
});

test("Reddit files are sent as their stream", () => {
  const input = { frames: [top("https://www.reddit.com/r/a/comments/1/b/")], videos: [
    video("https://packaged-media.redd.it/fp72334nefwc1/pb/m2-res_480p.mp4?m=DASHPlaylist.mpd&v=1&e=1&s=2"), video("https://v.redd.it/fp72334nefwc1/DASH_96.mp4")] };
  assert.deepEqual(urls(input), ["https://v.redd.it/fp72334nefwc1/HLSPlaylist.m3u8"]);
});

test("addresses survive strict parsers", () => {
  const target = (url) => D.sendable(url);
  assert.equal(target("https://a.example/v.mp4?a=1&b=2+3"), "https://a.example/v.mp4?a=1&b=2+3");
  assert.equal(target("https://a.example/100%.mp4?x=a\\b%20c"), "https://a.example/100%25.mp4?x=a%5Cb%20c");
});

test("a GitHub video whose link is expiring is sent by its permanent address", () => {
  const jwt = (exp) => "a." + Buffer.from(JSON.stringify({ exp, path: "/~~?>" })).toString("base64url") + ".b";
  const id = "98152024-b4b3-4528-baaf-95bf3c7f8180";
  const url = `https://private-user-images.githubusercontent.com/1/2-${id}.mp4?jwt=${jwt(1000)}`;
  const target = (now, from = url) => D.sendable(from, now);
  assert.equal(target(700e3), url);
  assert.equal(target(900e3), "https://github.com/user-attachments/assets/" + id);
  assert.equal(target(0, url.split("?")[0]), "https://github.com/user-attachments/assets/" + id);
});

test("a video is asked for in the name of the frame that shows it", () => {
  const page = {
    frames: [top("https://a.example/film?id=1"), { frameId: 5, parentFrameId: 0, url: "https://player.b.example/e/1" }],
    streams: [stream("https://cdn.example/m.m3u8", { frameId: 5 })],
    videos: new Map([[0, [video("https://a.example/v.mp4")]]]),
  };
  assert.equal(D.refererOf("https://cdn.example/m.m3u8", page), "https://player.b.example/");
  assert.equal(D.refererOf("https://a.example/v.mp4", page), "https://a.example/");
  assert.equal(D.refererOf("https://elsewhere.example/", page), "https://a.example/");
});

test("tracks are listed once, whatever the quality", () => {
  const text = `#EXTM3U
#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID="lo",NAME="Italian",DEFAULT=YES,LANGUAGE="ita",URI="i1"
#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID="lo",NAME="English",DEFAULT=NO,LANGUAGE="eng",URI="e1"
#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID="hi",NAME="Italian",DEFAULT=YES,LANGUAGE="ita",URI="i2"
#EXT-X-MEDIA:TYPE=SUBTITLES,GROUP-ID="s",NAME="English [CC]",LANGUAGE="eng",URI="s1"
#EXT-X-STREAM-INF:BANDWIDTH=1,AUDIO="lo",SUBTITLES="s"
v1`;
  const { audio, subtitles } = D.parseHls(text, "https://a.example/m");
  assert.deepEqual(audio, [{ id: "ita|Italian", name: "Italian", selected: true }, { id: "eng|English", name: "English", selected: false }]);
  assert.deepEqual(subtitles, [{ id: "eng|English [CC]", name: "English [CC]", selected: false, url: "https://a.example/s1" }]);
});
