// Reads subtitle files, SRT or WebVTT (pure functions).
"use strict";

const Captions = (() => {
  // What old files are written in, by the language of the browser. The others use windows-1252.
  const OLD_ENCODINGS = {
    ar: "windows-1256", fa: "windows-1256", ur: "windows-1256", az: "windows-1254", tr: "windows-1254",
    be: "windows-1251", bg: "windows-1251", mk: "windows-1251", ru: "windows-1251", sr: "windows-1251", uk: "windows-1251",
    cs: "windows-1250", hr: "windows-1250", hu: "windows-1250", pl: "windows-1250", ro: "windows-1250", sk: "windows-1250",
    sl: "windows-1250", sq: "windows-1250", el: "windows-1253", he: "windows-1255", et: "windows-1257", lt: "windows-1257",
    lv: "windows-1257", vi: "windows-1258", th: "windows-874", ja: "shift_jis", ko: "euc-kr", zh: "gb18030", "zh-TW": "big5",
  };
  const ENTITIES = { amp: "&", lt: "<", gt: ">", nbsp: "\u00a0", lrm: "\u200e", rlm: "\u200f" };
  const TIMES = /^\s*((?:\d+:)?\d+:\d+(?:[.,]\d+)?)\s*-->\s*((?:\d+:)?\d+:\d+(?:[.,]\d+)?)/;

  function decode(bytes, language = "en") {
    if (bytes[0] === 0xff && bytes[1] === 0xfe) return new TextDecoder("utf-16le").decode(bytes);
    if (bytes[0] === 0xfe && bytes[1] === 0xff) return new TextDecoder("utf-16be").decode(bytes);
    try {
      return new TextDecoder("utf-8", { fatal: true }).decode(bytes);
    } catch {
      const encoding = OLD_ENCODINGS[language] || OLD_ENCODINGS[language.split("-")[0]] || "windows-1252";
      return new TextDecoder(encoding).decode(bytes);
    }
  }

  // In milliseconds
  function time(clock) {
    const [seconds, minutes, hours = 0] = clock.replace(",", ".").split(":").reverse().map(Number);
    return Math.round((hours * 3600 + minutes * 60 + seconds) * 1000);
  }

  // Keeps italics, bold and underlines, which devices know.
  function clean(text, isVtt) {
    const plain = text.replace(/\{\\[^}]*\}/g, "").replace(/<(?!\/?[ibu]>)\/?[a-z\d][^<>]*>/gi, "").replace(/<\/?[IBU]>/g, (tag) => tag.toLowerCase());
    return isVtt ? plain.replace(/&(\w+);/g, (all, name) => ENTITIES[name] ?? all) : plain;
  }

  // A list of [start, end, text], in order. Empty when these are not subtitles.
  function parse(source) {
    const lines = source.replace(/^\ufeff/, "").split(/\r\n|\r|\n/);
    const isVtt = lines[0].startsWith("WEBVTT");
    const cues = [];
    for (let i = 0; i < lines.length; i++) {
      const [, start, end] = lines[i].match(TIMES) || [];
      if (!start) continue;
      const text = [];
      while (lines[i + 1]?.trim() && !TIMES.test(lines[i + 1])) text.push(lines[++i].trim());
      // Without a blank line in between, the number of the next one is not text.
      if (TIMES.test(lines[i + 1] || "") && /^\d+$/.test(text.at(-1))) text.pop();
      const cue = [time(start), time(end), clean(text.join("\n"), isVtt).trim()];
      if (cue[2] && cue[1] > cue[0]) cues.push(cue);
    }
    return cues.sort((a, b) => a[0] - b[0]);
  }

  // Later by some seconds, or earlier when they are negative.
  function delayed(cues, seconds) {
    const shift = Math.round(seconds * 1000);
    return cues.map(([start, end, text]) => [Math.max(0, start + shift), end + shift, text]).filter(([, end]) => end > 0);
  }

  return { decode, parse, delayed };
})();

if (typeof module !== "undefined") module.exports = Captions;
