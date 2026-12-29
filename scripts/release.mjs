// Releases this version: `npm run release`, from a Mac. With --check it stops after the build, and publishes nothing.
// GitHub often has no Mac to lend, so the helper for macOS is built here and waits in a draft. The tag then starts the
// release workflow, which adds the other systems, publishes the draft and submits the extension to the stores.
import { execFileSync } from "node:child_process";
import { copyFileSync, mkdirSync, mkdtempSync, readFileSync, rmSync } from "node:fs";
import { homedir, tmpdir } from "node:os";
import path from "node:path";

const run = (command, args, options) => execFileSync(command, args, { stdio: "inherit", ...options });
const ask = (command, ...args) => execFileSync(command, args, { encoding: "utf8" }).trim();
const stop = (reason) => {
  console.error(reason);
  process.exit(1);
};

const tag = `v${JSON.parse(readFileSync("extension/manifest.json", "utf8")).version}`;
const commit = ask("git", "rev-parse", "HEAD");
if (process.platform !== "darwin") stop("Only a Mac can build the helper for macOS.");
if (!process.argv.includes("--check")) {
  run("git", ["fetch", "--quiet", "origin", "main"]);
  if (ask("git", "status", "--porcelain")) stop("There are changes to commit.");
  if (commit !== ask("git", "rev-parse", "origin/main")) stop("This is not the main branch that is on GitHub.");
  if (ask("git", "ls-remote", "--tags", "origin", tag)) stop(`${tag} is already released: raise the version.`);
  const ci = JSON.parse(ask("gh", "run", "list", "--workflow", "ci.yml", "--commit", commit, "--json", "conclusion"));
  if (!ci.some(({ conclusion }) => conclusion === "success")) stop("The CI has not passed for this commit yet.");
}

run("npm", ["test"]);
const cargo = (...args) => run("cargo", args, {
  cwd: "helper",
  // The folders of this computer would end up in the program
  env: { ...process.env, RUSTFLAGS: `--remap-path-prefix=${homedir()}=/build` },
});
cargo("fmt", "--check");
cargo("clippy", "--locked", "--all-targets", "--", "-D", "warnings");
cargo("test", "--locked");
mkdirSync("dist", { recursive: true });
const files = Object.entries({ arm64: "aarch64", x86_64: "x86_64" }).map(([name, architecture]) => {
  const target = `${architecture}-apple-darwin`;
  cargo("build", "--release", "--locked", "--target", target);
  const file = `dist/farscreen-Darwin-${name}`;
  copyFileSync(`helper/target/${target}/release/farscreen`, file);
  return file;
});
// Installs and removes itself in a new home, as it does for the browsers. The one for Intel may not run here.
const home = mkdtempSync(path.join(tmpdir(), "farscreen-"));
const own = path.resolve(`dist/farscreen-Darwin-${process.arch === "arm64" ? "arm64" : "x86_64"}`);
for (const action of ["install", "uninstall"]) run(own, [action], { env: { ...process.env, HOME: home } });
rmSync(home, { recursive: true });
if (process.argv.includes("--check")) {
  console.log(`Built, and not published: ${files.join(", ")}`);
  process.exit();
}

const draft = JSON.parse(ask("gh", "release", "list", "--json", "tagName,isDraft")).some(({ tagName }) => tagName === tag);
if (draft) run("gh", ["release", "upload", tag, ...files, "--clobber"]);
else run("gh", ["release", "create", tag, ...files, "--draft", "--generate-notes", "--target", commit]);
run("git", ["tag", "--force", tag, commit]);
run("git", ["push", "origin", tag]);
console.log(`${tag} is on its way: https://github.com/Oneiros90/farscreen/actions/workflows/release.yml`);
