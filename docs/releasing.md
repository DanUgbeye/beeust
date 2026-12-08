# Releasing

What you do for each release, and the one-time account steps. Everything marked **(you)** needs your accounts; the rest is already scripted.

## 0. Publish a GitHub release (app and extension)
`.github/workflows/release.yml` builds and publishes everything when you push a version tag.

1. Do **1. Prepare** below (bump the version, run the checks), commit and push to `main`.
2. Tag the commit with the same version and push the tag:
   ```bash
   git tag v0.3.0 && git push origin v0.3.0
   ```
3. The workflow refuses to run if the tag doesn't match `Cargo.toml`. It then builds, in parallel:
   - `beeust_amd64.deb`, built in a Debian 13 container by `packaging/build-deb.sh`: both binaries, the Settings app's desktop entry and icons, and the GNOME extension installed system-wide. Its dependencies come from the library symbols the binaries actually use (glibc 2.39, GTK 4.12, libadwaita 1.5 as of 0.3.0), so it installs on Ubuntu 24.04 or newer and Debian 13. The build prints the `Depends:` line; if it ever asks for newer versions, 24.04 users can't install it, so update the site's FAQ and the release notes in `release.yml`.
   - `beeust-browser-chrome.zip` and `beeust-browser-source-<version>.zip` from `npm run package`.
   - `beeust-browser-firefox.xpi`, signed by Mozilla, only when the `AMO_JWT_ISSUER` and `AMO_JWT_SECRET` repository secrets are set (see 3 below; **(you)** add them once under Settings → Secrets and variables → Actions). Without them the release has no `.xpi` and the workflow warns.
   - `SHA256SUMS` for all of the above.
4. It publishes the release with install notes and GitHub's generated changelog.

The asset names have no version in them on purpose: the landing page links to `releases/latest/download/<name>`, so it always serves the newest release. If you rename an asset, change `site/src/config.ts` too.

To try the `.deb` build locally without touching your checkout:
```bash
docker run --rm -v "$PWD":/src:ro -v /tmp/beeust-deb:/out debian:trixie bash -c \
  'mkdir /work && cp -r /src/. /work && rm -rf /work/target && cd /work && packaging/build-deb.sh && cp dist/*.deb /out/'
```

## 1. Prepare
1. Bump `version` under `[workspace.package]` in `Cargo.toml`. The extension and the app share it, and the extension manifest reads it from there.
2. Update `docs/store-listing.md` and `PRIVACY.md` if permissions or behaviour changed.
3. Run the checks: `cargo test --workspace`, then the end-to-end test on a development build (see the header of `browser-extension/scripts/e2e-browser.py`).
4. Package:
   ```bash
   cd browser-extension && npm ci && npm run package
   ```
   This refuses to produce anything if a release bundle contains development hooks, required sensitive permissions, missing icons or mismatched versions. It writes three zips to `browser-extension/release/`.

## 2. Firefox: public listing on addons.mozilla.org (you)
1. Sign in at https://addons.mozilla.org/developers/ and choose **Submit a New Add-on → On this site**.
2. Upload `beeust-browser-firefox-<version>.zip`. When asked whether the add-on uses a build step, answer yes and upload `beeust-browser-source-<version>.zip`; `browser-extension/BUILD.md` is the build instruction.
3. Fill the listing from `docs/store-listing.md` and link `PRIVACY.md` as the privacy policy. Add screenshots: the glow and pill on a tab, and the popup.
4. The manifest declares `data_collection_permissions: { required: ["none"] }` because page content only goes to an app on the user's own computer. If Mozilla's review disagrees, change it in `browser-extension/scripts/build.mjs` to the category they name (probably `websiteContent`) and resubmit.
5. Updates are served automatically to users once a new version is approved.

## 3. Firefox: signed file for your own site or GitHub (you)
Mozilla signs without listing it publicly, so Firefox accepts the file on a normal install.
1. Create API keys at https://addons.mozilla.org/developers/addon/api/key/.
2. Run (versions must be unique per upload, so bump first):
   ```bash
   cd browser-extension
   npx web-ext sign --channel=unlisted --source-dir dist/firefox \
     --api-key "$AMO_JWT_ISSUER" --api-secret "$AMO_JWT_SECRET"
   ```
3. Attach the `.xpi` in `web-ext-artifacts/` to the GitHub release. Users click it to install.

## 4. Chrome, Edge and Brave: zip on GitHub
1. Create a GitHub release for the tag and attach `beeust-browser-chrome-<version>.zip`.
2. Users unzip it to a folder they keep, open `chrome://extensions`, switch on Developer mode, choose **Load unpacked** and pick the folder. The zip keeps the pinned key, so the extension always has the ID `opkofllfnbfhjfjmgojogmenedhphgch`, which is the one `beeust install` allows.
3. Limits to state in the release notes: Chrome shows a developer-mode notice on launch for unpacked extensions, and does not update them by itself.

## 5. Later: Chrome Web Store (you)
1. Build for the store without the pinned key (remove `m.key = KEY` for that build in `scripts/build.mjs`); the store assigns its own ID.
2. Add that ID to `CHROME_EXTENSION_IDS` in `crates/beeust/src/native_host.rs`, release a new app version, and tell users to run `beeust install` again.
3. Expect the review to ask about `debugger` and all-sites access: the justifications are in `docs/store-listing.md`.

## What users do
1. Install Beeust (see the README), then run `beeust install` and restart their browser.
2. Install the extension (store, signed file or unzipped folder). A welcome page opens; they press **Allow access**.
