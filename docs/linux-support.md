# Linux support beyond Debian and GNOME: plan

Status as of 2026-12-14 (branch `linux-support`). Tick items here as they land (`[x]` = done and verified, with how).

Beeust today: Ubuntu 24.04+ and Debian 13, GNOME 46–50 on Wayland, shipped as a `.deb`.

The work splits into two parts that barely touch each other:

- **Part A: other distros, same desktop (GNOME on Wayland).** The code is already portable: XDG portals, PipeWire, GTK4/libadwaita and a GNOME Shell extension all exist on every major distro. What's tied to Debian is packaging, CI, install docs and wording. Cheap; do first.
- **Part B: other desktops.** Input and capture go through the RemoteDesktop/ScreenCast portals, which KDE also implements. The GNOME-only piece is the Shell extension behind the `org.beeust.Shell` D-Bus interface (glow, window list, pointer, monitor changes, action hints). Each desktop needs its own provider of that interface. X11 also needs its own input and capture.

## Support matrix (target)

| Distro | Versions | Desktop out of the box | Package | Part |
|---|---|---|---|---|
| Ubuntu | 24.04, 25.10, 26.04 | GNOME / Wayland | `.deb` (exists) | — |
| Debian | 13 | GNOME / Wayland | `.deb` (exists) | — |
| Fedora Workstation | 43, 44 | GNOME 49/50 / Wayland only | `.rpm` | A |
| Fedora Silverblue | 43, 44 | GNOME / Wayland | `.rpm` via `rpm-ostree install` | A |
| RHEL / AlmaLinux / Rocky | 10 | GNOME 47 / Wayland only | `.rpm` (no EPEL needed) | A |
| openSUSE Tumbleweed | rolling | GNOME or KDE | `.rpm` | A (+B1 for KDE) |
| openSUSE Leap | 16.0 | GNOME 48 | `.rpm` | A |
| Arch, EndeavourOS, Manjaro | rolling | user's choice | AUR `PKGBUILD` | A |
| Linux Mint | 22 | Cinnamon / X11 | `.deb` (includes `beeust-overlay`) | B2 |
| Kubuntu 26.04, KDE neon, Fedora KDE, Tumbleweed KDE, Arch | current | Plasma 6 / Wayland | main package (includes `beeust-overlay`) + `gtk4-layer-shell` | B1 |
| Pop!_OS | 24.04 | COSMIC | `.deb` (exists) | B3 |
| NixOS | 25.11 | any | flake / nixpkgs | A (stretch) |

Out of scope: Flatpak and Snap for the app itself. Beeust installs a GNOME Shell extension system-wide, registers browser native-messaging hosts and writes agent configs in `$HOME`, none of which a sandboxed app can do. AppImage has the same problem with the extension and adds nothing that the `.rpm` and AUR don't cover.

---

## Part A: other distros (GNOME on Wayland)

### A1. RPM package (Fedora, RHEL-family, openSUSE)
- [x] `[package.metadata.generate-rpm]` in `crates/beeust/Cargo.toml`, with the same file list as the `.deb`, plus licences. Requires come from sonames (`auto-req`), so one `.rpm` resolves on Fedora and openSUSE even though their package names differ. *Done: built in fedora:43; recommends `gnome-shell >= 46`.*
- [x] `packaging/build-rpm.sh` builds in `fedora:43` and prints the requires. *Done: it also skips the `fedora-cisco-openh264` repo, whose mirror timed out and broke the build.*
- [x] `packaging/in-container.sh` runs any packaging script on a clean copy of the checkout, so local container builds never touch the developer's `target/`. *Done: used for every container build below.*
- [x] Install test: `dnf install ./beeust.x86_64.rpm` resolves and `beeust status` runs on fedora:43 and fedora:44. *Done: installed on clean fedora:43 and fedora:44; every library resolves and `beeust status` runs.*
- [x] Install test: `zypper install ./beeust.x86_64.rpm` on opensuse/tumbleweed and opensuse/leap:16.0. *Done: installed on opensuse/tumbleweed and opensuse/leap:16.0, with the same checks.*
- [x] Install test: almalinux:10 (with EPEL if libadwaita is missing). Record the result in the matrix. *Done: installs without EPEL, with the same checks; added to the CI matrix.*
- [x] Record the highest required `GLIBC_` version and the oldest distro that satisfies it in `docs/releasing.md`. *Done: GLIBC_2.39, the same as the `.deb`.*

### A2. Arch (AUR)
- [x] `packaging/arch/PKGBUILD` builds from the release tag's source tarball: `cargo build --frozen`, build the GNOME extension, install the same files as the `.deb`. *Done: built from the v0.3.0 tag in `archlinux:latest`, `check()` passed.*
- [x] `depends=(gtk4 libadwaita pipewire)`, `optdepends=(gnome-shell)`, `makedepends=(cargo clang nodejs npm)`. *Done: the final list adds what `namcap` asked for (cairo, glib2, pango, libpipewire, hicolor-icon-theme), and every name was checked against the Arch repos.*
- [x] Verified with `makepkg` in an `archlinux` container (non-root build user) and `namcap`. *Done: `pacman -U` installed it, `beeust status` ran, and the file list matches the `.deb`.*
- [ ] Publish as `beeust` on the AUR (maintainer action: needs the owner's AUR account and SSH key; see `docs/releasing.md`).
- [ ] Optional later: `beeust-bin` repackaging the release binaries for faster installs.

### A3. Release CI
- [x] `rpm` job in `.github/workflows/release.yml` (fedora:43 container), uploading `beeust.x86_64.rpm`. *Done: not yet run on GitHub.*
- [x] Install-smoke matrix after the build: the `.deb` on ubuntu:24.04, ubuntu:26.04 and debian:trixie; the `.rpm` on fedora:43, fedora:44, opensuse/tumbleweed and opensuse/leap:16.0. Each runs `beeust status`. *Done: `install-test` job; release waits on it.*
- [x] Release notes give the install command for each family (`apt`, `dnf`, `zypper`, AUR).
- [x] The workflow prints the PKGBUILD `sha256sums` for the new tag, so the AUR bump is copy-paste. *Done: in the release run's summary.*

### A4. Docs, wording and site
- [x] README title and intro say "Linux (GNOME on Wayland)" instead of "Ubuntu". Build steps for `apt`, `dnf`, `zypper` and `pacman`.
- [x] Crate description, the module doc in `main.rs` and the MCP server instructions say "Linux desktop".
- [x] Site: `config.ts` gets an `rpm` download and an AUR link. Hero, CTA and FAQ list the distros. Layout title. *Done: checked in the dev server; don't deploy it before a release has the `.rpm` and the AUR package exists, or those links 404.*
- [x] `docs/releasing.md` covers the `.rpm` and the AUR bump.

### A5. Distro quirks to verify on real installs (needs VMs, not containers)
- [ ] Fedora: SELinux doesn't block the portal session or the native-messaging host.
- [ ] Fedora/openSUSE: the GNOME remote-desktop portal dialog appears and the restore token persists across logins.
- [ ] Browser native messaging works with the distro Firefox and Chromium RPMs (`/usr/lib64` vs `/usr/lib` doesn't matter for user-level manifests, but check). Flatpak browsers (Fedora's default suggestion for Chrome) need `flatpak override` or the portal; document what works.
- [ ] Silverblue: `rpm-ostree install ./beeust.x86_64.rpm`, reboot, extension enabled.
- [ ] The system-wide extension in `/usr/share/gnome-shell/extensions` loads on GNOME 47 (RHEL 10) through 50.

- [ ] `.cargo/config.toml` hard-codes a Debian GCC include path (`x86_64-linux-gnu/15`) for bindgen. It's harmless where the path is missing (Fedora, Arch and the Debian 13 CI all built without it), but it should go once nobody's machine needs it.

### A6. Later
- [ ] Fedora COPR and openSUSE OBS repositories (`dnf install beeust` with automatic updates). Needs a `.spec` that builds from source with vendored crates.
- [ ] aarch64 builds of the `.deb` and `.rpm` (ARM laptops, Asahi Fedora).
- [ ] Nix flake.

---

## Part B: other desktops

### B0. Desktop detection and backend boundary (prerequisite for everything below)
- [x] `platform` module: detect the session type (`XDG_SESSION_TYPE`, `WAYLAND_DISPLAY`, `DISPLAY`) and desktop (`XDG_CURRENT_DESKTOP`: GNOME, KDE, COSMIC, sway, Hyprland, X-Cinnamon, XFCE, MATE…). *Done: `beeust_config::platform`, with unit tests.*
- [x] Error messages, `screen_info` and `--border-test` name the missing piece for *this* desktop instead of always saying "run `gnome-extensions enable`". On unsupported desktops, say plainly that the desktop isn't supported yet. *Done: checked over MCP stdio with GNOME, KDE and Cinnamon environments.*
- [x] `screen_info` reports the detected desktop, the session type and whether an overlay provider is reachable. *Done: the `desktop` field; overlay reachability is still only implied by the errors.*
- [x] Document `org.beeust.Shell` as an open contract (`docs/shell-protocol.md`): methods, coordinate spaces, the heartbeat and auto-off rule, and the JSON window schema. Every desktop backend is "something that serves this interface". The Rust server doesn't change per desktop for overlay features. *Done: `docs/shell-protocol.md`.*
- [x] Settings app: onboarding and status show the right step for the detected desktop and hide the GNOME extension step elsewhere. *Done: onboarding rendered through GTK Broadway with a simulated KDE session.*
- [x] ~~Split `Desktop` (input and capture) behind a trait now.~~ *Moved to B2: its API is small (connect, capture, pointer, buttons, scroll, keysyms), so the split is best designed with the X11 implementation in hand rather than ahead of it.*

### B1. KDE Plasma 6 on Wayland
Input and capture: `xdg-desktop-portal-kde` implements RemoteDesktop and ScreenCast, including restore tokens, so `desktop.rs` is unchanged.
- [x] Overlay provider `beeust-overlay` (new crate) serves `org.beeust.Shell` on the session bus. *Done: passes `crates/beeust-overlay/tests/kwin-headless.sh` in a real KWin 6.8 (headless, in a container).*
  - [x] Glow, pill and hints: a layer-shell surface per monitor (`gtk4-layer-shell`), with an empty input region so it's click-through. *Done: the screenshots show session and acting glow, the pill, the hint, and off.*
  - [x] Window list, focus and pointer: rather than installing a KWin script, each query loads a short-lived one through `org.kde.KWin /Scripting` (the kdotool approach), which calls back `org.beeust.KWinBridge.Report` with a random token. Reports from anything but KWin's own bus connection are refused. *Done: correct app id (`foot.desktop`), name, geometry and focus; a forged report is refused.*
  - [x] Layout generation from GDK's monitor list.
  - [x] Fail dark: off 30 s after the last SetState, and at once when the client that lit it leaves the bus. *Done: both shown in screenshots by `tests/kwin-owner.py`.*
- [x] Autostart through `/etc/xdg/autostart/dev.beeust.Overlay.desktop`. Now `NotShowIn=GNOME` for X11 too; the overlay exits by itself on desktops where `Platform::provider()` isn't `Overlay`.
- [x] Packaging. First its own package, because it linked `gtk4-layer-shell`, which Ubuntu 24.04, Leap 16 and RHEL 10 don't have. Since B2 it's part of the main `beeust` package (one download for every desktop; on GNOME the autostart entry never runs it), because `gtk4-layer-shell` isn't linked but loaded at run time on Wayland (`src/layer.rs`: re-exec once with `LD_PRELOAD`, as the library documents, because it must load before libwayland), and only recommended, and only suggested by the package, so it installs on Ubuntu 24.04 / Mint 22, Leap 16 and RHEL 10 too (where it works on X11 only). The CI install test checks its libraries on every distro. *Done: built in debian:trixie and fedora:43; with the main package it installs on clean Ubuntu 26.04, Debian 13, Fedora 43 and 44, and Tumbleweed, with every library resolved and the autostart entry in place. The main package alone still installs on Ubuntu 24.04 and Leap 16, and the overlay correctly refuses to install on 24.04.*
- [x] Platform and Settings: KDE on Wayland is "supported", `screen_info` reports the glow's trust level, and Settings shows a "Beeust overlay" step with a Start button instead of the GNOME extension.
- [x] Safety note: on KDE the glow is drawn by an ordinary client, not the compositor, so another app could draw over or imitate it. Documented in the README, Settings and `screen_info`.
- [ ] Verify on a real Plasma 6 install (VM): the portal consent dialog, the restore token, absolute pointer motion and keys through the portal, autostart at login, and HiDPI/fractional scaling with more than one monitor.
- [ ] A Stop button on the KDE pill, like the browser's. It needs a small input region on the pill only, plus the same end-request file the GNOME indicator uses.
- [ ] Ripple at the click point, and a hint that follows the pointer, as on GNOME.

### B2. X11 (Cinnamon, XFCE, MATE, KDE/X11, older setups)
- [x] Put input and capture (`desktop::Desktop`) behind an enum with `Portal` and `X11` variants, chosen from `beeust_config::platform`. *Done: `desktop.rs` is the wrapper (shared PNG encoding and redaction), `portal.rs` the old portal code, `x11.rs` the new backend.*
- [x] Input with XTest (`x11rb`, pure Rust, no new system libraries): pointer motion, buttons, scroll (buttons 4–7), keysyms with Shift for upper levels and a borrowed spare keycode for characters off the layout (given back at session end). *Done: in the headless test, `type_text` of ``Hello, World! ~`@#$%^&*()_+{}|:"<>? ünïcødé €`` arrives in xterm byte for byte. Found and fixed a deadlock on key release on the way.*
- [x] Capture with `GetImage` on the root window, cropped to the primary RandR monitor, after a 200 ms settle since the last input. (Plain `GetImage`, not MIT-SHM: one 1280×800 grab is a few ms locally; revisit if 4K is slow.) The pointer isn't drawn in X11 screenshots.
- [x] Overlay provider (`beeust-overlay` in X11 mode, `x11draw.rs` + `ewmh.rs`): four override-redirect strips per monitor plus the pill and hint windows, each with an empty Shape input region, raised every second while lit. No compositor means no transparency, so the pulse is a change of shade. Window list from `_NET_CLIENT_LIST_STACKING`, focus `_NET_ACTIVE_WINDOW`, workspace and minimised state, frame extents, app ids from `_GTK_APPLICATION_ID` / `WM_CLASS` matched to installed desktop files. Pointer from `QueryPointer`. Layout generation from GDK's monitor list. *Done: `crates/beeust-overlay/tests/x11-headless.sh` (Xvfb + Openbox + xterm in a container): GetWindows reports `xterm.desktop`/"XTerm"/geometry/focus, glow and pill in session and acting states, off afterwards, a hint clamped on screen, and a full MCP session (start, screen_info, list_windows, screenshot, click, type_text, key, scroll, end). PASS.*
- [x] Consent: there's no system dialog on X11, so Beeust asks in Settings: an "Allow agents to control this X11 desktop" switch (`allow_x11`, off by default) in onboarding and the main page. Until it's on, `start_session` refuses with how to turn it on. *Done: shown in the headless test.*
- [x] Safety note in README and `screen_info`: on X11 any app can read the screen and fake input, so the glow and block list are best-effort. Shown to agents and users as a lower safety level, never hidden. GNOME on X11 stays unsupported (GNOME users have Wayland).
- [ ] Verify on a real Linux Mint 22 Cinnamon install (VM): Muffin's stacking with the override-redirect glow, fullscreen video and games over it, HiDPI, two monitors, a non-US keyboard layout, autostart at login.
- [ ] MIT-SHM capture if plain `GetImage` turns out slow at 4K.

### B3. wlroots compositors (Sway, Hyprland, river) and COSMIC
- [ ] Investigate. These have no RemoteDesktop portal (wlroots) or only a partial one (COSMIC). Input would need `virtual-pointer`/`virtual-keyboard` protocols, capture `ext-image-copy-capture` or `wlr-screencopy`, the glow layer-shell, and windows `ext-foreign-toplevel-list`. Decide per compositor once B1 and B2 exist; demand decides the order.

### B4. Cross-cutting
- [ ] A test matrix of VMs or nested sessions per desktop (`gnome-shell --devkit`, `kwin_wayland --virtual`, `Xvfb` with a window manager) for automated `--border-test` style checks. *Partly: `tests/kwin-headless.sh` and `tests/x11-headless.sh` exist and pass in an Arch container; not in CI yet.*
- [ ] README support table per desktop with its safety level.
