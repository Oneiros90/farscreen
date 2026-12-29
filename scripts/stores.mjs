// Submits this version to a store: `node scripts/stores.mjs firefox` or `chrome`, after `npm run build`.
// With --check it only tries the keys, and sends nothing.
// Without a store it only shows the texts that would be sent. The keys come from the environment: see docs/publishing.md.
// A version that the store already has is not sent again, so it can be repeated after a failure.
import { execFileSync } from "node:child_process";
import { createHmac, createSign, randomUUID } from "node:crypto";
import { mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { setTimeout as wait } from "node:timers/promises";

const store = process.argv[2];
const isCheck = process.argv.includes("--check");
const read = (file) => readFileSync(file, "utf8");
const { version, browser_specific_settings: { gecko } } = JSON.parse(read("extension/manifest.json"));

function section(file, title) {
  const [, text] = read(file).split(new RegExp(`^#+ ${title.replaceAll(".", "\\.")}$`, "m"));
  if (!text?.trim()) throw new Error(`${file} has nothing about "${title}"`);
  return text.split(/^#+ /m)[0].trim();
}

/** The quoted lines of a section, which are the texts for the stores. */
function quoted(title) {
  const lines = section("docs/publishing.md", title).split("\n");
  return lines.map((line) => line.startsWith(">") ? line.slice(2) : "").join("\n").replace(/\n{3,}/g, "\n\n").trim();
}

function secret(name) {
  const value = process.env[name]?.trim();
  if (!value) throw new Error(`${name} is missing: see "The keys of the stores" in docs/publishing.md`);
  return value;
}

/** The answer of a store, or null when it does not have what was asked. */
async function ask(url, { headers, ...options }) {
  const response = await fetch(url, { ...options, headers });
  const text = await response.text();
  if (response.status === 404 && !options.method) return null;
  if (!response.ok) throw new Error(`${new URL(url).pathname} answered ${response.status}: ${text}`);
  return JSON.parse(text);
}

function token(header, claims, sign) {
  const now = Math.floor(Date.now() / 1000);
  const content = [{ typ: "JWT", ...header }, { iat: now, exp: now + 300, ...claims }]
    .map((part) => Buffer.from(JSON.stringify(part)).toString("base64url")).join(".");
  return `${content}.${sign(content)}`;
}

const texts = {
  notes: section("CHANGELOG.md", version),
  reviewers: quoted("Notes to reviewers"),
  description: quoted("Description"),
  policy: read("PRIVACY.md"),
};

async function firefox() {
  const [key, password] = [secret("AMO_KEY"), secret("AMO_SECRET")];
  const addon = `https://addons.mozilla.org/api/v5/addons/addon/${gecko.id}/`;
  const call = (path, method, body) => ask(addon + path, {
    method, body: body && JSON.stringify(body),
    headers: {
      Authorization: `JWT ${token({ alg: "HS256" }, { iss: key, jti: randomUUID() },
        (content) => createHmac("sha256", password).update(content).digest("base64url"))}`,
      "Content-Type": "application/json",
    },
  });
  const listing = await call("");
  if (!listing) throw new Error(`addons.mozilla.org does not have ${gecko.id}`);
  const had = await call(`versions/v${version}/`);
  if (isCheck) return console.log(`The keys of addons.mozilla.org work. The add-on is ${listing.status}, ${version} is ${had ? had.file?.status ?? "there" : "not there"}.`);
  if (had) {
    console.log(`addons.mozilla.org already has ${version}.`);
  } else {
    mkdirSync("dist", { recursive: true });
    writeFileSync("dist/amo.json", JSON.stringify({
      version: { release_notes: { "en-US": texts.notes }, approval_notes: texts.reviewers, compatibility: ["firefox"] },
    }));
    execFileSync("npx", ["web-ext", "sign", "--source-dir", "extension", "--artifacts-dir", "dist", "--channel", "listed",
      "--amo-metadata", "dist/amo.json", "--approval-timeout", "0", "--no-input"], {
      stdio: "inherit", env: { ...process.env, WEB_EXT_API_KEY: key, WEB_EXT_API_SECRET: password },
    });
  }
  await call("", "PATCH", { description: { "en-US": texts.description } });
  await call("eula_policy/", "PATCH", { privacy_policy: { "en-US": texts.policy } });
}

async function chrome() {
  const publisher = secret("CHROME_PUBLISHER");
  const account = JSON.parse(secret("CHROME_ACCOUNT"));
  const [, id] = read("helper/src/install.rs").match(/CHROME_EXTENSION: &str = "(\w+)"/);
  const audience = "https://oauth2.googleapis.com/token";
  const { access_token } = await ask(audience, {
    method: "POST",
    body: new URLSearchParams({
      grant_type: "urn:ietf:params:oauth:grant-type:jwt-bearer",
      assertion: token({ alg: "RS256" },
        { iss: account.client_email, aud: audience, scope: "https://www.googleapis.com/auth/chromewebstore" },
        (content) => createSign("RSA-SHA256").update(content).sign(account.private_key, "base64url")),
    }),
  });
  const item = `publishers/${publisher}/items/${id}`;
  const call = (action, method, body, prefix = "") => ask(`https://chromewebstore.googleapis.com/${prefix}v2/${item}:${action}`, {
    method, body, headers: { Authorization: `Bearer ${access_token}` },
  });
  const status = await call("fetchStatus");
  if (!status) throw new Error("The Chrome Web Store does not have this item: check CHROME_PUBLISHER and the access of the account");
  const { publishedItemRevisionStatus: published, submittedItemRevisionStatus: submitted } = status;
  if (isCheck) {
    // No braces: GitHub hides them, as lines of the key
    const show = (revision) => revision
      ? `${revision.distributionChannels?.map((channel) => channel.crxVersion).join(", ") || "a version without number"}, ${revision.state}`
      : "nothing";
    return console.log(`The keys of the Chrome Web Store work. Published: ${show(published)}. Submitted: ${show(submitted)}.`);
  }
  const had = [published, submitted].find((revision) => revision?.distributionChannels?.some((channel) => channel.crxVersion === version));
  if (had) return console.log(`The Chrome Web Store already has ${version}: ${had.state}.`);
  // The store may leave out the number of a version that it has not reviewed yet
  if (submitted?.state === "PENDING_REVIEW") throw new Error(`Another submission is waiting for its review: ${JSON.stringify(submitted)}`);
  let { uploadState } = await call("upload", "POST", readFileSync(`dist/farscreen-chrome-${version}.zip`), "upload/");
  for (let tries = 0; uploadState === "IN_PROGRESS" && tries < 60; tries++) {
    await wait(5000);
    uploadState = (await call("fetchStatus")).lastAsyncUploadState;
  }
  if (uploadState !== "SUCCEEDED") throw new Error(`The upload ended with ${uploadState}: the developer dashboard may say why`);
  const { state, warningInfo } = await call("publish", "POST");
  if (warningInfo) console.log("Warnings:", JSON.stringify(warningInfo, null, 2));
  console.log(`The Chrome Web Store took ${version}: ${state}.`);
}

if (!store) console.log(JSON.stringify({ version, ...texts }, null, 2));
else if (store === "firefox") await firefox();
else if (store === "chrome") await chrome();
else throw new Error(`There is no store called ${store}`);
