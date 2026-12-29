"use strict";
const test = require("node:test");
const assert = require("node:assert");
const { execFileSync } = require("node:child_process");
const path = require("node:path");

test("this version has every text for the stores", () => {
  const texts = JSON.parse(execFileSync("node", ["scripts/stores.mjs"], { cwd: path.join(__dirname, ".."), encoding: "utf8" }));
  for (const name of ["version", "notes", "reviewers", "description", "policy"]) assert.ok(texts[name], name);
  assert.doesNotMatch(texts.reviewers + texts.description, /^>/m);
});
