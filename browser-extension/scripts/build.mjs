// Bundle the extension and assemble one loadable directory per browser.
//   node scripts/build.mjs            development build (adds extension.reload)
//   node scripts/build.mjs --release  release build
// Chrome and Firefox differ only in the manifest: how the background is
// declared, Chrome's pinned dev key vs Firefox's add-on id, and the debugger
// permission that only Chromium browsers have.
import { build } from "esbuild";
import { cpSync, mkdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";

const release = process.argv.includes("--release");

// Public half of a throwaway dev key. It pins the unpacked extension's ID to
// opkofllfnbfhjfjmgojogmenedhphgch so the native-messaging manifest's
// allowed_origins is the same on every machine. The Chrome Web Store assigns
// its own key at release; the release build must not ship this one.
const DEV_KEY =
  "MIIBIjANBgkqhkiG9w0BAQEFAAOCAQ8AMIIBCgKCAQEAun34+0V5zbnGzLcobWmAGRX8KcpMLERWv0xRRDnHfDIR5Bht7gOtQkFSKITrci3pEUNtNeS766m2lEpT1bKxq5ZWA6i5McAoebPrD3YXql9+8pld+fYcri1YXYA66FiiuRIvPp8BlqLBbwq1ayPGe06J2COOMmkAq6TpZIq1Q3bbaUZNb4mC+Jxgi3hwjy0Qnqy1/zsJ+0gZz4Z3sqfedE1+POpJbDgrnoRN+2uUfPFIZKHriIQXEybWOPy8UAnNii9ciqONLq7AsSvD9cn8XBD/RiQMoRPKzSPCyFrn657geFYgNbUudTToz69ln2+TmzpXAU8cOqGowGximni1nQIDAQAB";

const targets = {
  chrome: (m) => {
    if (!release) m.key = DEV_KEY;
    m.permissions.push("debugger");
    m.background = { service_worker: "background.js" };
  },
  firefox: (m) => {
    m.background = { scripts: ["background.js"] };
    // Firefox never grants site access at install; this lets the toolbar
    // button ask the user for it.
    m.optional_host_permissions = ["<all_urls>"];
    m.browser_specific_settings = { gecko: { id: "browser@beeust.dev", strict_min_version: "128.0" } };
  },
};

rmSync("build", { recursive: true, force: true });
rmSync("dist", { recursive: true, force: true });
await build({
  entryPoints: { background: "src/background.ts", content: "src/content.ts" },
  outdir: "build",
  bundle: true,
  format: "iife",
  target: "es2022",
  minify: release,
  define: { __DEV__: String(!release) },
  logLevel: "warning",
});

const base = JSON.parse(readFileSync("manifest.base.json", "utf8"));
for (const [name, patch] of Object.entries(targets)) {
  const dir = `dist/${name}`;
  mkdirSync(dir, { recursive: true });
  for (const f of ["background.js", "content.js"]) cpSync(`build/${f}`, `${dir}/${f}`);
  const manifest = structuredClone(base);
  patch(manifest);
  writeFileSync(`${dir}/manifest.json`, JSON.stringify(manifest, null, 2) + "\n");
  console.log(`built ${dir}${release ? " (release)" : ""}`);
}
