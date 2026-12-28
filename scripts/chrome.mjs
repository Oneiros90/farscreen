// Puts the version for Chrome together in dist/chrome: the files of extension/, then those of chrome/ over them.
// With --store it goes to dist/chrome-store, without the key: the Chrome Web Store has its own.
// With --profile it also prepares dist/chrome-profile, where a Chrome started for a test finds the helper.
import { cpSync, existsSync, mkdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { homedir } from "node:os";
import path from "node:path";

const isStore = process.argv.includes("--store");
const target = isStore ? "dist/chrome-store" : "dist/chrome";
rmSync(target, { recursive: true, force: true });
for (const source of ["extension", "chrome"]) cpSync(source, target, { recursive: true });
rmSync(`${target}/icons/action.svg`); // Only Firefox takes it
if (isStore) {
  const { key, ...manifest } = JSON.parse(readFileSync("chrome/manifest.json", "utf8"));
  writeFileSync(`${target}/manifest.json`, JSON.stringify(manifest, null, 2) + "\n");
}

// On macOS and Linux, Chrome looks for the helper in its profile, and a test has a new one each time.
// Windows has the registry instead, which is the same for all.
if (process.argv.includes("--profile")) {
  const profile = "dist/chrome-profile";
  rmSync(profile, { recursive: true, force: true });
  mkdirSync(`${profile}/NativeMessagingHosts`, { recursive: true });
  const forFirefox = path.join(homedir(), process.platform === "darwin"
    ? "Library/Application Support/Mozilla/NativeMessagingHosts/farscreen.json"
    : ".mozilla/native-messaging-hosts/farscreen.json"); // Every installation has this one
  if (existsSync(forFirefox)) {
    const { allowed_extensions, ...host } = JSON.parse(readFileSync(forFirefox, "utf8"));
    const [, id] = readFileSync("helper/src/install.rs", "utf8").match(/CHROME_EXTENSION: &str = "(\w+)"/);
    host.allowed_origins = [`chrome-extension://${id}/`];
    writeFileSync(`${profile}/NativeMessagingHosts/farscreen.json`, JSON.stringify(host, null, 2) + "\n");
  } else if (process.platform !== "win32") {
    console.log("The helper is not installed: run `cargo run -- install` in helper/ first.");
  }
}
