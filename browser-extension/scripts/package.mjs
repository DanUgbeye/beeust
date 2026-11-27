// Build the release and package it for distribution:
//   npm run package
//
// Writes browser-extension/release/:
//   beeust-browser-chrome-<version>.zip    for Chrome, Edge, Brave (GitHub release, or the Web Store later)
//   beeust-browser-firefox-<version>.zip   upload to addons.mozilla.org, or sign for self-hosting
//   beeust-browser-source-<version>.zip    what Mozilla asks for to review a bundled extension
//
// Before anything is written it checks the release bundles for the things that
// must never ship: the development hooks, required sensitive permissions, or
// missing icons. Needs the `zip` command.
import { execFileSync } from "node:child_process";
import { existsSync, mkdirSync, readFileSync, rmSync, statSync } from "node:fs";
import { resolve } from "node:path";

const run = (cmd, args, opts = {}) => execFileSync(cmd, args, { stdio: "inherit", ...opts });

run("node", ["scripts/build.mjs", "--release"]);

const problems = [];
const must = (ok, what) => ok || problems.push(what);

for (const target of ["chrome", "firefox"]) {
  const dir = `dist/${target}`;
  const manifest = JSON.parse(readFileSync(`${dir}/manifest.json`, "utf8"));
  const where = (msg) => `${target}: ${msg}`;

  must(!manifest.host_permissions, where("host_permissions must be optional in a release (found required ones)"));
  must(manifest.optional_host_permissions?.includes("<all_urls>"), where("all-sites access must be requested on first use"));
  must(!(manifest.optional_permissions ?? []).includes("debugger"), where("`debugger` cannot be optional (Chrome refuses to grant it)"));
  must((manifest.permissions ?? []).includes("debugger") === (target === "chrome"), where("`debugger` must be declared in Chrome and only in Chrome"));
  must(manifest.version && /^\d+\.\d+\.\d+$/.test(manifest.version), where("version is missing or not x.y.z"));
  must(manifest.action?.default_popup === "popup.html", where("no popup"));

  const files = [...Object.values(manifest.icons ?? {}), ...Object.values(manifest.action?.default_icon ?? {}), "popup.html", "popup.js", "background.js", "content.js"];
  for (const f of files) must(existsSync(`${dir}/${f}`) && statSync(`${dir}/${f}`).size > 100, where(`missing or empty file ${f}`));

  for (const f of ["background.js", "content.js", "popup.js"]) {
    const text = readFileSync(`${dir}/${f}`, "utf8");
    for (const banned of ["extension.reload", "extension.stop", "__DEV__"]) {
      must(!text.includes(banned), where(`${f} contains the development hook "${banned}"`));
    }
    must(!/127\.0\.0\.1:8765/.test(text), where(`${f} mentions the test fixture server`));
  }
}

const chrome = JSON.parse(readFileSync("dist/chrome/manifest.json", "utf8"));
const firefox = JSON.parse(readFileSync("dist/firefox/manifest.json", "utf8"));
must(chrome.version === firefox.version, "chrome and firefox versions differ");
must(firefox.browser_specific_settings?.gecko?.id === "browser@beeust.dev", "firefox add-on id changed");

if (problems.length) {
  console.error("\nNot packaging, because:\n" + problems.map((p) => `  - ${p}`).join("\n"));
  process.exit(1);
}

const version = chrome.version;
const out = resolve("release");
rmSync(out, { recursive: true, force: true });
mkdirSync(out, { recursive: true });

for (const target of ["chrome", "firefox"]) {
  // -X leaves out file times and owners, so identical input gives an identical zip.
  run("zip", ["-q", "-r", "-X", `${out}/beeust-browser-${target}-${version}.zip`, "."], { cwd: `dist/${target}` });
}

// The source package: everything needed to rebuild the bundle, nothing else.
// Tracked and not-yet-committed files both count, so a build made before
// committing is not silently missing sources.
const files = execFileSync("git", ["ls-files", "--cached", "--others", "--exclude-standard", "--", "."], { encoding: "utf8" })
  .split("\n")
  .filter((f) => f && !f.startsWith("release/"));
const withParent = ["../Cargo.toml", "../LICENSE-MIT", "../LICENSE-APACHE"];
// What the build reads must be in the package, or reviewers cannot rebuild it.
for (const needed of ["package.json", "package-lock.json", "BUILD.md", "manifest.base.json", "scripts/build.mjs", "src/background.ts", "src/content.ts", "src/popup.ts", "src/popup.html", "icons/icon-128.png", "tsconfig.json"]) {
  if (!files.includes(needed)) {
    console.error(`\nNot packaging: the source package would be missing ${needed}`);
    process.exit(1);
  }
}
run("zip", ["-q", "-X", `${out}/beeust-browser-source-${version}.zip`, ...files, ...withParent]);

console.log(`\nPackaged ${version}:`);
for (const f of ["chrome", "firefox", "source"]) {
  const p = `${out}/beeust-browser-${f}-${version}.zip`;
  console.log(`  ${p.replace(process.cwd() + "/", "")}  (${Math.round(statSync(p).size / 1024)} KB)`);
}
