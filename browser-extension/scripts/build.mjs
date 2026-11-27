// Bundle the extension and assemble one loadable directory per browser.
//   node scripts/build.mjs            development build
//   node scripts/build.mjs --release  release build
//
// Development builds ask for everything up front (so tests and day-to-day work
// never stop at a prompt), pin the unpacked extension's ID with a throwaway key
// and include the extension.reload / extension.stop test hooks.
//
// Release builds ask for no website access at install: it is optional and
// requested from the popup when the user clicks Allow. (Chrome's `debugger`
// permission cannot be optional, so Chrome builds declare it up front.) No dev
// key, no test hooks. The version comes from the
// workspace Cargo.toml so the app and the extension never disagree about it.
import { build } from "esbuild";
import { cpSync, existsSync, mkdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";

const release = process.argv.includes("--release");

// In the repository the workspace file is one level up; the source package
// puts a copy next to package.json.
const cargo = readFileSync(existsSync("Cargo.toml") ? "Cargo.toml" : "../Cargo.toml", "utf8");
const version = /\[workspace\.package\][^[]*?\nversion\s*=\s*"([^"]+)"/.exec(cargo)?.[1];
if (!version) throw new Error("could not read the workspace version from Cargo.toml");

// Public half of a throwaway dev key. It pins an unpacked Chromium install to
// the ID opkofllfnbfhjfjmgojogmenedhphgch, which is what the native-messaging
// manifest written by `beeust install` allows. Keeping it in the GitHub zip
// means users who load that zip get the same ID. A Chrome Web Store build must
// omit it (the store assigns its own ID, which then gets added to `beeust
// install`'s allowed list).
const KEY =
  "MIIBIjANBgkqhkiG9w0BAQEFAAOCAQ8AMIIBCgKCAQEAun34+0V5zbnGzLcobWmAGRX8KcpMLERWv0xRRDnHfDIR5Bht7gOtQkFSKITrci3pEUNtNeS766m2lEpT1bKxq5ZWA6i5McAoebPrD3YXql9+8pld+fYcri1YXYA66FiiuRIvPp8BlqLBbwq1ayPGe06J2COOMmkAq6TpZIq1Q3bbaUZNb4mC+Jxgi3hwjy0Qnqy1/zsJ+0gZz4Z3sqfedE1+POpJbDgrnoRN+2uUfPFIZKHriIQXEybWOPy8UAnNii9ciqONLq7AsSvD9cn8XBD/RiQMoRPKzSPCyFrn657geFYgNbUudTToz69ln2+TmzpXAU8cOqGowGximni1nQIDAQAB";

const ALL_SITES = "<all_urls>";

const targets = {
  chrome: (m) => {
    m.key = KEY;
    m.background = { service_worker: "background.js" };
    // Chrome does not allow `debugger` to be optional (a request for it is refused),
    // so it is a normal permission in every Chrome build.
    m.permissions.push("debugger");
  },
  firefox: (m) => {
    m.background = { scripts: ["background.js"] };
    m.browser_specific_settings = {
      gecko: {
        id: "browser@beeust.dev",
        strict_min_version: "140.0",
        // Page content is only ever handed to the agent app on the user's own computer.
        data_collection_permissions: { required: ["none"] },
      },
    };
  },
};

rmSync("build", { recursive: true, force: true });
rmSync("dist", { recursive: true, force: true });
await build({
  entryPoints: { background: "src/background.ts", content: "src/content.ts", popup: "src/popup.ts" },
  outdir: "build",
  bundle: true,
  format: "iife",
  target: "es2022",
  // Readable on purpose: store reviewers read this code. Release builds only
  // drop dead branches, so the development test hooks are not in the file.
  minify: false,
  minifySyntax: release,
  define: { __DEV__: String(!release) },
  logLevel: "warning",
});

const base = JSON.parse(readFileSync("manifest.base.json", "utf8"));
for (const [name, patch] of Object.entries(targets)) {
  const dir = `dist/${name}`;
  mkdirSync(dir, { recursive: true });
  for (const f of ["background.js", "content.js", "popup.js"]) cpSync(`build/${f}`, `${dir}/${f}`);
  cpSync("src/popup.html", `${dir}/popup.html`);
  cpSync("icons", `${dir}/icons`, { recursive: true });
  const manifest = structuredClone(base);
  manifest.version = version;
  // Firefox grants site access only through the user; Chromium treats the
  // same list the same way once it is optional.
  if (release) manifest.optional_host_permissions = [ALL_SITES];
  else manifest.host_permissions = [ALL_SITES];
  patch(manifest);
  if (name === "firefox" && !release) manifest.optional_host_permissions = [ALL_SITES];
  writeFileSync(`${dir}/manifest.json`, JSON.stringify(manifest, null, 2) + "\n");
  console.log(`built ${dir} ${version}${release ? " (release)" : ""}`);
}
