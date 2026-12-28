// Puts the version for Chrome together in dist/chrome: the files of extension/, then those of chrome/ over them.
// With --store it goes to dist/chrome-store, without the key: the Chrome Web Store has its own.
import { cpSync, readFileSync, rmSync, writeFileSync } from "node:fs";

const isStore = process.argv.includes("--store");
const target = isStore ? "dist/chrome-store" : "dist/chrome";
rmSync(target, { recursive: true, force: true });
for (const source of ["extension", "chrome"]) cpSync(source, target, { recursive: true });
rmSync(`${target}/icons/action.svg`); // Only Firefox takes it
if (isStore) {
  const { key, ...manifest } = JSON.parse(readFileSync("chrome/manifest.json", "utf8"));
  writeFileSync(`${target}/manifest.json`, JSON.stringify(manifest, null, 2) + "\n");
}
