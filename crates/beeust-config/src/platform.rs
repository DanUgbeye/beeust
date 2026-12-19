//! Which desktop Beeust is running on, and what that desktop needs before an
//! agent can act. Input and capture go through the XDG portals, but the screen
//! glow, window list and pointer come from an overlay provider serving
//! `org.beeust.Shell` (see docs/shell-protocol.md): the GNOME Shell extension
//! on GNOME, `beeust-overlay` on KDE Plasma and on X11 desktops. This is where every "why can't I
//! act here?" message comes from.

use std::fmt;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SessionType {
    Wayland,
    X11,
    Unknown,
}

/// The desktop shell, from `XDG_CURRENT_DESKTOP`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Shell {
    Gnome,
    Kde,
    Cosmic,
    /// sway, Hyprland, river, niri, Wayfire, labwc…
    Wlroots(String),
    /// A desktop we know of that isn't one of the above (Cinnamon, XFCE, MATE,
    /// Budgie, GNOME Flashback, Pantheon, LXQt…), named as the user knows it.
    Other(String),
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Platform {
    pub session: SessionType,
    pub shell: Shell,
}

/// Whether Beeust's computer-use tools can work on this platform.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Support {
    /// Works once the overlay provider is running.
    Supported,
    /// Not yet, but on the roadmap (docs/linux-support.md).
    Planned,
    Unsupported,
    /// `XDG_CURRENT_DESKTOP` isn't set (an agent started from systemd, ssh or
    /// a stripped environment), so we can't tell. Treated like GNOME: the
    /// overlay being reachable is what really decides.
    Unknown,
}

/// What serves `org.beeust.Shell` on this desktop.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Provider {
    /// The Beeust GNOME Shell extension, part of the compositor.
    GnomeExtension,
    /// `beeust-overlay`, an ordinary client drawing on layer-shell surfaces.
    Overlay,
    None,
}

impl Platform {
    pub fn detect() -> Self {
        let var = |k| std::env::var(k).unwrap_or_default();
        Self::from_env(&var("XDG_SESSION_TYPE"), &var("XDG_CURRENT_DESKTOP"), &var("WAYLAND_DISPLAY"), &var("DISPLAY"))
    }

    pub fn from_env(session_type: &str, current_desktop: &str, wayland_display: &str, display: &str) -> Self {
        let session = match session_type.to_ascii_lowercase().as_str() {
            "wayland" => SessionType::Wayland,
            "x11" => SessionType::X11,
            // tty/unspecified (e.g. started from an IDE or ssh with forwarded env).
            _ if !wayland_display.is_empty() => SessionType::Wayland,
            _ if !display.is_empty() => SessionType::X11,
            _ => SessionType::Unknown,
        };
        Self { session, shell: classify(current_desktop) }
    }

    pub fn support(&self) -> Support {
        match (&self.shell, self.session) {
            (Shell::Gnome, SessionType::Wayland) => Support::Supported,
            // GNOME 49+ has no X11 session, so GNOME on X11 is an old setup.
            (Shell::Gnome, _) => Support::Unsupported,
            (Shell::Kde, SessionType::Wayland) => Support::Supported,
            // XTest input and GetImage capture, with beeust-overlay for the glow.
            (_, SessionType::X11) => Support::Supported,
            (Shell::Cosmic | Shell::Wlroots(_), _) => Support::Planned,
            (Shell::Unknown, SessionType::Wayland | SessionType::Unknown) => Support::Unknown,
            _ => Support::Unsupported,
        }
    }

    /// Whether to offer the GNOME setup steps: on GNOME on Wayland, and when
    /// we can't tell what the desktop is.
    pub fn may_be_gnome(&self) -> bool {
        self.provider() == Provider::GnomeExtension
    }

    pub fn provider(&self) -> Provider {
        match (self.support(), &self.shell) {
            (Support::Supported, Shell::Kde) => Provider::Overlay,
            (Support::Supported, _) if self.session == SessionType::X11 => Provider::Overlay,
            (Support::Supported | Support::Unknown, _) => Provider::GnomeExtension,
            _ => Provider::None,
        }
    }

    /// How far the user can trust the glow, for `screen_info` and the docs.
    pub fn glow_trust(&self) -> &'static str {
        match self.provider() {
            Provider::GnomeExtension => "drawn by GNOME Shell itself",
            Provider::Overlay if self.session == SessionType::X11 => {
                "drawn by beeust-overlay on X11, where any app can read the screen, fake input, or draw \
                 over or imitate the glow: treat the glow and block list as best-effort"
            }
            Provider::Overlay => {
                "drawn by beeust-overlay, an ordinary always-on-top app: other apps could draw over it or imitate it"
            }
            Provider::None => "none",
        }
    }

    /// One sentence for an agent or user: what's missing for the screen glow
    /// and window list on this desktop, and what to do about it.
    pub fn overlay_hint(&self) -> String {
        const BROWSER: &str = "Browser control (the browser_* tools) works on any desktop.";
        match (self.support(), &self.shell) {
            (Support::Supported, _) if self.provider() == Provider::Overlay => "Beeust's overlay \
                 (beeust-overlay, which draws the glow on this desktop) isn't running: start it with \
                 `beeust-overlay &` (or in Beeust Settings), or log out and back in so it starts by itself. \
                 It comes with the beeust package; if `beeust-overlay` isn't found, reinstall or update Beeust."
                .into(),
            (Support::Supported, _) => "The Beeust GNOME Shell extension isn't running: enable it with \
                 `gnome-extensions enable beeust@beeust.dev` (or in Beeust Settings), or log out and back \
                 in after installing or updating Beeust."
                .into(),
            (Support::Unknown, _) => "Couldn't tell which desktop this is (XDG_CURRENT_DESKTOP isn't set). \
                 Beeust needs GNOME on Wayland with the Beeust Shell extension running: enable it with \
                 `gnome-extensions enable beeust@beeust.dev`, or log out and back in after installing."
                .into(),
            (_, Shell::Gnome) => format!(
                "Beeust needs GNOME on Wayland, but this is GNOME on X11. Log out, pick the \"GNOME\" \
                 session (not \"on Xorg\") from the gear on the login screen, and log back in. {BROWSER}"
            ),
            (Support::Planned, _) => format!(
                "Beeust can't control the screen on {self} yet (it's planned; today it needs GNOME or \
                 KDE Plasma on Wayland, or an X11 desktop). {BROWSER}"
            ),
            _ => format!(
                "Beeust can't control the screen on {self}; it needs GNOME or KDE Plasma on Wayland, or an \
                 X11 desktop. {BROWSER}"
            ),
        }
    }
}

impl fmt::Display for Platform {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let shell = match &self.shell {
            Shell::Gnome => "GNOME",
            Shell::Kde => "KDE Plasma",
            Shell::Cosmic => "COSMIC",
            Shell::Wlroots(n) | Shell::Other(n) => n,
            Shell::Unknown => "an unrecognised desktop",
        };
        match self.session {
            SessionType::Wayland => write!(f, "{shell} on Wayland"),
            SessionType::X11 => write!(f, "{shell} on X11"),
            SessionType::Unknown => f.write_str(shell),
        }
    }
}

impl SessionType {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Wayland => "wayland",
            Self::X11 => "x11",
            Self::Unknown => "unknown",
        }
    }
}

impl Support {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Supported => "supported",
            Self::Planned => "planned",
            Self::Unsupported => "unsupported",
            Self::Unknown => "unknown",
        }
    }
}

/// `XDG_CURRENT_DESKTOP` is a colon-separated list, most specific first:
/// "ubuntu:GNOME", "Budgie:GNOME", "GNOME-Flashback:GNOME", "KDE". Take the
/// first entry we recognise, skipping distro tags like "ubuntu" or "pop", so
/// Budgie and Flashback (which aren't GNOME Shell) aren't mistaken for GNOME.
fn classify(current_desktop: &str) -> Shell {
    for entry in current_desktop.split(':').map(str::trim) {
        let shell = match entry.to_ascii_lowercase().as_str() {
            "gnome" | "gnome-classic" => Shell::Gnome,
            "kde" | "plasma" => Shell::Kde,
            "cosmic" => Shell::Cosmic,
            "sway" => Shell::Wlroots("Sway".into()),
            "hyprland" => Shell::Wlroots("Hyprland".into()),
            "river" => Shell::Wlroots("river".into()),
            "niri" => Shell::Wlroots("niri".into()),
            "wayfire" => Shell::Wlroots("Wayfire".into()),
            "labwc" => Shell::Wlroots("labwc".into()),
            "x-cinnamon" | "cinnamon" => Shell::Other("Cinnamon".into()),
            "xfce" => Shell::Other("Xfce".into()),
            "mate" => Shell::Other("MATE".into()),
            "budgie" => Shell::Other("Budgie".into()),
            "gnome-flashback" => Shell::Other("GNOME Flashback".into()),
            "pantheon" => Shell::Other("Pantheon".into()),
            "unity" => Shell::Other("Unity".into()),
            "lxqt" => Shell::Other("LXQt".into()),
            "lxde" => Shell::Other("LXDE".into()),
            "deepin" | "dde" => Shell::Other("Deepin".into()),
            "enlightenment" => Shell::Other("Enlightenment".into()),
            _ => continue,
        };
        return shell;
    }
    Shell::Unknown
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(session: &str, desktop: &str) -> Platform {
        Platform::from_env(session, desktop, "", "")
    }

    #[test]
    fn classifies_desktops() {
        assert_eq!(p("wayland", "ubuntu:GNOME").shell, Shell::Gnome);
        assert_eq!(p("wayland", "GNOME-Classic:GNOME").shell, Shell::Gnome);
        assert_eq!(p("wayland", "KDE").shell, Shell::Kde);
        assert_eq!(p("wayland", "COSMIC").shell, Shell::Cosmic);
        assert_eq!(p("wayland", "Hyprland").shell, Shell::Wlroots("Hyprland".into()));
        assert_eq!(p("x11", "X-Cinnamon").shell, Shell::Other("Cinnamon".into()));
        // Not GNOME Shell, even though GNOME is listed.
        assert_eq!(p("x11", "Budgie:GNOME").shell, Shell::Other("Budgie".into()));
        assert_eq!(p("x11", "GNOME-Flashback:GNOME").shell, Shell::Other("GNOME Flashback".into()));
        assert_eq!(p("wayland", "").shell, Shell::Unknown);
        assert_eq!(p("wayland", "pop").shell, Shell::Unknown);
    }

    #[test]
    fn session_type_falls_back_to_display_vars() {
        assert_eq!(Platform::from_env("tty", "GNOME", "wayland-0", ":0").session, SessionType::Wayland);
        assert_eq!(Platform::from_env("", "XFCE", "", ":0").session, SessionType::X11);
        assert_eq!(Platform::from_env("", "", "", "").session, SessionType::Unknown);
    }

    #[test]
    fn support_levels() {
        assert_eq!(p("wayland", "ubuntu:GNOME").support(), Support::Supported);
        assert_eq!(p("x11", "ubuntu:GNOME").support(), Support::Unsupported);
        assert_eq!(p("wayland", "KDE").support(), Support::Supported);
        assert_eq!(p("x11", "KDE").support(), Support::Supported);
        assert_eq!(p("x11", "KDE").provider(), Provider::Overlay);
        assert_eq!(p("wayland", "KDE").provider(), Provider::Overlay);
        assert_eq!(p("wayland", "ubuntu:GNOME").provider(), Provider::GnomeExtension);
        assert_eq!(p("", "").provider(), Provider::GnomeExtension);
        assert_eq!(p("wayland", "sway").provider(), Provider::None);
        assert_eq!(p("x11", "XFCE").support(), Support::Supported);
        assert_eq!(p("x11", "XFCE").provider(), Provider::Overlay);
        assert_eq!(p("wayland", "sway").support(), Support::Planned);
        assert_eq!(p("wayland", "").support(), Support::Unknown);
        assert_eq!(p("", "").support(), Support::Unknown);
        assert_eq!(p("x11", "").support(), Support::Supported);
        assert!(p("", "").may_be_gnome() && p("wayland", "GNOME").may_be_gnome() && !p("wayland", "KDE").may_be_gnome());
    }

    #[test]
    fn hints_name_the_desktop() {
        assert!(p("wayland", "GNOME").overlay_hint().contains("gnome-extensions enable"));
        assert!(p("x11", "GNOME").overlay_hint().contains("on Xorg"));
        let kde = p("wayland", "KDE").overlay_hint();
        assert!(kde.contains("beeust-overlay") && !kde.contains("gnome-extensions"));
        let sway = p("wayland", "sway").overlay_hint();
        assert!(sway.contains("Sway on Wayland") && sway.contains("planned"));
        assert!(p("x11", "X-Cinnamon").overlay_hint().contains("beeust-overlay"));
        assert!(p("x11", "X-Cinnamon").glow_trust().contains("best-effort"));
        assert!(p("", "").overlay_hint().contains("XDG_CURRENT_DESKTOP"));
    }
}
