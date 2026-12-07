// Every link and file name the page depends on, in one place.
//
// Downloads use GitHub's "latest release" URLs, so the site never needs rebuilding for a new
// version. That only works if the release workflow uploads assets under these fixed names
// (no version number in the file name).
const repo = 'https://github.com/DanUgbeye/beeust';
const latest = `${repo}/releases/latest/download`;

export const site = {
  name: 'Beeust',
  version: 'v0.3.0',
  description:
    'Let Claude Code, Codex, Cursor and any MCP agent see and control your Ubuntu desktop, with a glowing border, a Stop button and apps you can put off-limits.',
  repo,
  releases: `${repo}/releases`,
  privacy: `${repo}/blob/main/PRIVACY.md`,
  downloads: {
    deb: `${latest}/beeust_amd64.deb`,
    appImage: `${latest}/beeust-x86_64.AppImage`,
    chrome: `${latest}/beeust-browser-chrome.zip`,
    firefox: `${latest}/beeust-browser-firefox.xpi`,
  },
  // Put the files in site/public/media/ and fill these in. While `loop` is empty the hero shows a
  // placeholder. `loop` is a short muted clip for the hero; `full` is the narrated version
  // opened by "Watch the demo" (can be the same file).
  video: {
    loop: '',
    full: '',
    poster: '',
    length: '0:45',
  },
};
