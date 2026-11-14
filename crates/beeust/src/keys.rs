//! Key names / characters → X11 keysyms (what the portal expects).

use anyhow::{Result, anyhow};
use xkeysym::Keysym;

pub fn char_to_keysym(c: char) -> u32 {
    match c {
        '\n' | '\r' => Keysym::Return.raw(),
        '\t' => Keysym::Tab.raw(),
        c => Keysym::from_char(c).raw(),
    }
}

pub fn name_to_keysym(name: &str) -> Result<u32> {
    let lower = name.to_ascii_lowercase();
    let sym = match lower.as_str() {
        "ctrl" | "control" => Keysym::Control_L,
        "shift" => Keysym::Shift_L,
        "alt" | "option" => Keysym::Alt_L,
        "super" | "meta" | "win" | "cmd" | "command" => Keysym::Super_L,
        "enter" | "return" => Keysym::Return,
        "esc" | "escape" => Keysym::Escape,
        "tab" => Keysym::Tab,
        "space" => Keysym::space,
        "backspace" => Keysym::BackSpace,
        "delete" | "del" => Keysym::Delete,
        "insert" | "ins" => Keysym::Insert,
        "up" => Keysym::Up,
        "down" => Keysym::Down,
        "left" => Keysym::Left,
        "right" => Keysym::Right,
        "home" => Keysym::Home,
        "end" => Keysym::End,
        "pageup" | "page_up" => Keysym::Page_Up,
        "pagedown" | "page_down" => Keysym::Page_Down,
        "capslock" => Keysym::Caps_Lock,
        "printscreen" | "print" => Keysym::Print,
        "menu" => Keysym::Menu,
        _ => {
            let mut chars = name.chars();
            if let (Some(c), None) = (chars.next(), chars.next()) {
                return Ok(char_to_keysym(c));
            }
            if let Some(n) = lower.strip_prefix('f').and_then(|n| n.parse::<u32>().ok()) {
                if (1..=24).contains(&n) {
                    return Ok(Keysym::F1.raw() + n - 1);
                }
            }
            return Err(anyhow!("unknown key: {name}"));
        }
    };
    Ok(sym.raw())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_common_keys() {
        assert_eq!(name_to_keysym("ctrl").unwrap(), 0xffe3);
        assert_eq!(name_to_keysym("F4").unwrap(), 0xffc1);
        assert_eq!(name_to_keysym("a").unwrap(), 'a' as u32);
        assert_eq!(char_to_keysym('é'), 0xe9);
        assert_eq!(char_to_keysym('€'), 0x20ac);
        assert!(name_to_keysym("nope").is_err());
    }
}

/// A chord as people write it: "ctrl+shift+t" → "Ctrl + Shift + T".
pub fn display_combo(combo: &str) -> String {
    combo.split('+').map(|k| display_key(k.trim())).collect::<Vec<_>>().join(" + ")
}

fn display_key(name: &str) -> String {
    let lower = name.to_ascii_lowercase();
    let fixed = match lower.as_str() {
        "ctrl" | "control" => "Ctrl",
        "shift" => "Shift",
        "alt" | "option" => "Alt",
        "super" | "meta" | "win" | "cmd" | "command" => "Super",
        "enter" | "return" => "Enter",
        "esc" | "escape" => "Esc",
        "backspace" => "Backspace",
        "delete" | "del" => "Delete",
        "insert" | "ins" => "Insert",
        "pageup" | "page_up" => "Page Up",
        "pagedown" | "page_down" => "Page Down",
        "capslock" => "Caps Lock",
        "printscreen" | "print" => "Print Screen",
        _ => "",
    };
    if !fixed.is_empty() {
        return fixed.to_owned();
    }
    // Letters, digits, F-keys ("f4" → "F4") and the rest ("tab" → "Tab").
    let mut chars = lower.chars();
    match chars.next() {
        Some(first) if lower.len() == 1 || (first == 'f' && chars.clone().all(|c| c.is_ascii_digit())) => lower.to_uppercase(),
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

#[cfg(test)]
mod display_tests {
    use super::*;

    #[test]
    fn chords_read_like_sentences() {
        assert_eq!(display_combo("ctrl+shift+t"), "Ctrl + Shift + T");
        assert_eq!(display_combo("super"), "Super");
        assert_eq!(display_combo("alt+F4"), "Alt + F4");
        assert_eq!(display_combo("Return"), "Enter");
        assert_eq!(display_combo("ctrl+c"), "Ctrl + C");
        assert_eq!(display_combo("Page_Up"), "Page Up");
        assert_eq!(display_combo("tab"), "Tab");
    }
}
