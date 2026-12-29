"use strict";
const test = require("node:test");
const assert = require("node:assert");
const fs = require("node:fs");
const path = require("node:path");

const extension = path.join(__dirname, "../extension");
const locales = path.join(extension, "_locales");
const read = (locale) => JSON.parse(fs.readFileSync(path.join(locales, locale, "messages.json"), "utf8"));
const english = Object.keys(read("en"));

for (const locale of fs.readdirSync(locales)) {
  test(`${locale} is complete`, () => {
    const messages = read(locale);
    assert.deepEqual(Object.keys(messages), english);
    for (const { message } of Object.values(messages)) assert.ok(message);
    // The stricter limits of the two stores
    assert.ok(messages.name.message.length <= 50);
    assert.ok(messages.description.message.length <= 132);
  });
}

test("every message is used, and every message used exists", () => {
  const files = fs.readdirSync(extension).filter((f) => /\.(js|html|json)$/.test(f));
  const source = files.map((f) => fs.readFileSync(path.join(extension, f), "utf8")).join("\n");
  const used = [...source.matchAll(/__MSG_(\w+)__|data-i18n="(\w+)"|"(copied|stop|pause|resume|off|addSubtitles|chooseSource|download)"/g)].map((m) => m[1] || m[2] || m[3]);
  assert.deepEqual([...new Set(used)].sort(), [...english].sort());
});
