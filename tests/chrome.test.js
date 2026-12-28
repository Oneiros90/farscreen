"use strict";
const test = require("node:test");
const assert = require("node:assert");
const { createHash } = require("node:crypto");
const { execFileSync } = require("node:child_process");
const fs = require("node:fs");
const path = require("node:path");

const root = path.join(__dirname, "..");
const read = (file) => fs.readFileSync(path.join(root, file), "utf8");
const manifest = JSON.parse(read("chrome/manifest.json"));

test("both versions have the same number", () => {
  assert.equal(manifest.version, JSON.parse(read("extension/manifest.json")).version);
  assert.equal(manifest.version, read("helper/Cargo.toml").match(/^version = "(.+)"/m)[1]);
});

test("the helper answers the extension with this key", () => {
  const hash = createHash("sha256").update(Buffer.from(manifest.key, "base64")).digest("hex").slice(0, 32);
  const id = [...hash].map((digit) => String.fromCharCode(97 + parseInt(digit, 16))).join("");
  assert.ok(read("helper/src/install.rs").includes(`CHROME_EXTENSION: &str = "${id}"`));
});

test("the version for Chrome has every file it names", () => {
  execFileSync("node", ["scripts/chrome.mjs"], { cwd: root });
  const files = [...Object.values(manifest.icons), manifest.background.service_worker, manifest.action.default_popup,
    ...Object.values(manifest.action.default_icon), ...manifest.content_scripts.flatMap((s) => s.js),
    ...[...read("chrome/worker.js").matchAll(/"([\w.]+\.js)"/g)].map((m) => m[1])];
  for (const file of files) assert.ok(fs.existsSync(path.join(root, "dist/chrome", file)), file);
});

test("both platforms offer the same functions", () => {
  const names = (file) => [...read(file).matchAll(/^ {2}(?:async )?(\w+)(?:\(|: \()/gm)].map((m) => m[1]).sort();
  assert.deepEqual(names("extension/platform.js"), names("chrome/platform.js"));
});
