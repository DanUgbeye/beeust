// Assemble one loadable extension directory per browser from the tsc output.
// Chrome and Firefox differ only in the manifest: how the background is
// declared, and Chrome's pinned dev key vs Firefox's add-on id.
import { cpSync, mkdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";

// Public half of a throwaway dev key. It pins the unpacked extension's ID to
// opkofllfnbfhjfjmgojogmenedhphgch so the native-messaging manifest's
// allowed_origins is the same on every machine. The Chrome Web Store assigns
// its own key at release; the release build must not ship this one.
const DEV_KEY =
  "MIIBIjANBgkqhkiG9w0BAQEFAAOCAQ8AMIIBCgKCAQEAun34+0V5zbnGzLcobWmAGRX8KcpMLERWv0xRRDnHfDIR5Bht7gOtQkFSKITrci3pEUNtNeS766m2lEpT1bKxq5ZWA6i5McAoebPrD3YXql9+8pld+fYcri1YXYA66FiiuRIvPp8BlqLBbwq1ayPGe06J2COOMmkAq6TpZIq1Q3bbaUZNb4mC+Jxgi3hwjy0Qnqy1/zsJ+0gZz4Z3sqfedE1+POpJbDgrnoRN+2uUfPFIZKHriIQXEybWOPy8UAnNii9ciqONLq7AsSvD9cn8XBD/RiQMoRPKzSPCyFrn657geFYgNbUudTToz69ln2+TmzpXAU8cOqGowGximni1nQIDAQAB";

const targets = {
  chrome: (m) => {
    m.key = DEV_KEY;
    m.background = { service_worker: "background.js", type: "module" };
  },
  firefox: (m) => {
    m.background = { scripts: ["background.js"], type: "module" };
    m.browser_specific_settings = { gecko: { id: "browser@beeust.dev", strict_min_version: "128.0" } };
  },
};

const base = JSON.parse(readFileSync("manifest.base.json", "utf8"));
rmSync("dist", { recursive: true, force: true });
for (const [name, patch] of Object.entries(targets)) {
  const dir = `dist/${name}`;
  mkdirSync(dir, { recursive: true });
  cpSync("build/background.js", `${dir}/background.js`);
  const manifest = structuredClone(base);
  patch(manifest);
  writeFileSync(`${dir}/manifest.json`, JSON.stringify(manifest, null, 2) + "\n");
  console.log(`built ${dir}`);
}
