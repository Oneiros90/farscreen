"use strict";
const test = require("node:test");
const assert = require("node:assert");
const C = require("../extension/captions.js");

test("reads SRT", () => {
  const text = "\ufeff1\r\n00:00:01,500 --> 00:00:03,000\r\n<I>Tom</I> & <font color=\"red\">Jerry</font>\r\n{\\an8}2 < 3\r\n\r\n2\r\n01:00:00,000 --> 01:00:01,000\r\nEnd\r\n";
  assert.deepEqual(C.parse(text), [[1500, 3000, "<i>Tom</i> & Jerry\n2 < 3"], [3600000, 3601000, "End"]]);
});

test("reads WebVTT", () => {
  const text = "WEBVTT - x\n\nNOTE no\n\nSTYLE\n::cue { color: red }\n\nintro\n00:01.000 --> 00:02.250 line:0 align:start\n<v Ann>Fish &amp; <c.red>chips</c>\n\n1:00:00.000 --> 1:00:01.000\n<b>B</b>\n";
  assert.deepEqual(C.parse(text), [[1000, 2250, "Fish & chips"], [3600000, 3601000, "<b>B</b>"]]);
});

test("forgives missing blank lines, wrong order and empty subtitles", () => {
  const text = "1\n00:00:05,000 --> 00:00:06,000\nLater\n2\n00:00:01,000 --> 00:00:02,000\nSooner\n\n3\n00:00:03,000 --> 00:00:04,000\n\n4\n00:00:09,000 --> 00:00:08,000\nBackwards";
  assert.deepEqual(C.parse(text), [[1000, 2000, "Sooner"], [5000, 6000, "Later"]]);
});

test("a number may be the whole text", () => {
  assert.deepEqual(C.parse("1\n00:00:01,000 --> 00:00:02,000\n42\n"), [[1000, 2000, "42"]]);
});

test("tells what is not a subtitle file", () => {
  assert.deepEqual(C.parse("<!doctype html><p>Not found</p>"), []);
  assert.deepEqual(C.parse(""), []);
});

test("guesses the encoding", () => {
  assert.equal(C.decode(new TextEncoder().encode("perché")), "perché");
  assert.equal(C.decode(Uint8Array.of(0x70, 0xe9)), "pé");
  assert.equal(C.decode(Uint8Array.of(0xcf, 0xf0), "ru-RU"), "Пр");
  assert.equal(C.decode(Uint8Array.of(0xff, 0xfe, 0x41, 0x00)), "A");
});

test("moves them in time", () => {
  const cues = [[500, 1000, "a"], [2000, 3000, "b"]];
  assert.deepEqual(C.delayed(cues, 1.5), [[2000, 2500, "a"], [3500, 4500, "b"]]);
  assert.deepEqual(C.delayed(cues, -2.5), [[0, 500, "b"]]);
});

test("finds the pieces of a track, when they make a file", () => {
  const list = (more = "", end = "#EXT-X-ENDLIST") => `#EXTM3U\n${more}\n#EXTINF:6,\na.vtt?t=1\r\n#EXTINF:6,\n/b.vtt\n#EXTINF:6,\n/b.vtt\n${end}\n`;
  assert.deepEqual(C.pieces(list(), "https://a.example/s/list"), ["https://a.example/s/a.vtt?t=1", "https://a.example/b.vtt"]);
  assert.ok(C.pieces(list("#EXT-X-KEY:METHOD=NONE"), "https://a.example/"));
  assert.equal(C.pieces(list("", ""), "https://a.example/"), null); // Live
  assert.equal(C.pieces(list('#EXT-X-KEY:METHOD=AES-128,URI="k"'), "https://a.example/"), null);
  assert.equal(C.pieces(list('#EXT-X-MAP:URI="i.mp4"'), "https://a.example/"), null);
  assert.equal(C.pieces("<!doctype html>", "https://a.example/"), null);
});

test("joins pieces whose times count from the start of the video", () => {
  const piece = (cues) => `WEBVTT\nX-TIMESTAMP-MAP=MPEGTS:900000,LOCAL:00:00:00.000\n\n${cues}`;
  const texts = ["WEBVTT\n\n", piece("00:05.000 --> 00:06.000\nA\n\n00:06.000 --> 00:07.000\nB\n"), piece("00:06.000 --> 00:07.000\nB\n\n00:07.000 --> 00:08.000\nB\n\n00:20.000 --> 00:21.000\nB\n")];
  assert.deepEqual(C.join(texts), [[5000, 6000, "A"], [6000, 8000, "B"], [20000, 21000, "B"]]);
});

test("joins pieces whose times count from their own start, even when the clock starts again", () => {
  const piece = (ticks, local, text) => `WEBVTT\r\nX-TIMESTAMP-MAP=LOCAL:${local},MPEGTS:${ticks}\r\n\r\n10:00:01.000 --> 10:00:02.000\r\n${text}\r\n`;
  const start = 2 ** 33 - 90000;
  assert.deepEqual(C.join([piece(start, "10:00:00.000", "A"), piece(450000, "10:00:00.000", "B")]), [[1000, 2000, "A"], [7000, 8000, "B"]]);
});

test("writes SRT that reads the same", () => {
  const cues = [[1500, 3000, "<i>Tom</i> & Jerry\n2 < 3"], [3723004, 3724000, "End"]];
  assert.equal(C.srt(cues), "1\n00:00:01,500 --> 00:00:03,000\n<i>Tom</i> & Jerry\n2 < 3\n\n2\n01:02:03,004 --> 01:02:04,000\nEnd\n");
  assert.deepEqual(C.parse(C.srt(cues)), cues);
});
