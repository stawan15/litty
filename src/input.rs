//! Keyboard and mouse event encoding for legacy xterm and the Kitty keyboard protocol.

use crate::grid::Grid;
use crate::kitty;
use winit::event::{ElementState, KeyEvent};
use winit::keyboard::{Key, KeyLocation, ModifiersState, NamedKey};
use winit::platform::modifier_supplement::KeyEventExtModifierSupplement;

/// xterm mouse report for the given button `code` (0/1/2 buttons, 3 none, 64/65 wheel, +32 motion).
pub fn mouse_report(g: &Grid, code: u8, mods: ModifiersState, col: usize, row: usize, release: bool) -> Vec<u8> {
    let m = mods.alt_key() as u8 * 8 + mods.control_key() as u8 * 16;
    if g.mouse_sgr {
        format!("\x1b[<{};{};{}{}", code + m, col + 1, row + 1, if release { 'm' } else { 'M' }).into_bytes()
    } else if col >= 223 || row >= 223 {
        Vec::new()
    } else {
        let c = if release { 3 + m } else { code + m };
        vec![0x1b, b'[', b'M', 32 + c, 33 + col as u8, 33 + row as u8]
    }
}

/// The Kitty keyboard protocol's name for a key.
fn kitty_key(e: &KeyEvent) -> Option<kitty::Key> {
    use kitty::Key::{Control, Func, Other, Text};
    let numpad = e.location == KeyLocation::Numpad;
    let right = e.location == KeyLocation::Right;
    Some(match &e.key_without_modifiers() {
        Key::Named(n) if numpad => Other(match n {
            NamedKey::Enter => 57414,
            NamedKey::ArrowLeft => 57417,
            NamedKey::ArrowRight => 57418,
            NamedKey::ArrowUp => 57419,
            NamedKey::ArrowDown => 57420,
            NamedKey::PageUp => 57421,
            NamedKey::PageDown => 57422,
            NamedKey::Home => 57423,
            NamedKey::End => 57424,
            NamedKey::Insert => 57425,
            NamedKey::Delete => 57426,
            NamedKey::Clear => 57427,
            _ => return None,
        }),
        Key::Named(n) => match n {
            NamedKey::Escape => Control(27),
            NamedKey::Enter => Control(13),
            NamedKey::Tab => Control(9),
            NamedKey::Backspace => Control(127),
            NamedKey::Space => Text(32, None),
            NamedKey::Insert => Func(2, '~'),
            NamedKey::Delete => Func(3, '~'),
            NamedKey::PageUp => Func(5, '~'),
            NamedKey::PageDown => Func(6, '~'),
            NamedKey::ArrowUp => Func(1, 'A'),
            NamedKey::ArrowDown => Func(1, 'B'),
            NamedKey::ArrowRight => Func(1, 'C'),
            NamedKey::ArrowLeft => Func(1, 'D'),
            NamedKey::Home => Func(1, 'H'),
            NamedKey::End => Func(1, 'F'),
            NamedKey::F1 => Func(1, 'P'),
            NamedKey::F2 => Func(1, 'Q'),
            NamedKey::F3 => Func(13, '~'),
            NamedKey::F4 => Func(1, 'S'),
            NamedKey::F5 => Func(15, '~'),
            NamedKey::F6 => Func(17, '~'),
            NamedKey::F7 => Func(18, '~'),
            NamedKey::F8 => Func(19, '~'),
            NamedKey::F9 => Func(20, '~'),
            NamedKey::F10 => Func(21, '~'),
            NamedKey::F11 => Func(23, '~'),
            NamedKey::F12 => Func(24, '~'),
            NamedKey::CapsLock => Other(57358),
            NamedKey::NumLock => Other(57360),
            NamedKey::Shift => Other(if right { 57447 } else { 57441 }),
            NamedKey::Control => Other(if right { 57448 } else { 57442 }),
            NamedKey::Alt => Other(if right { 57449 } else { 57443 }),
            NamedKey::Super => Other(if right { 57450 } else { 57444 }),
            _ => return None,
        },
        Key::Character(s) => {
            let mut chars = s.chars();
            let c = chars.next().filter(|_| chars.next().is_none())?;
            if numpad {
                let code = match c {
                    '0'..='9' => 57399 + c as u32 - '0' as u32,
                    '.' => 57409,
                    '/' => 57410,
                    '*' => 57411,
                    '-' => 57412,
                    '+' => 57413,
                    '=' => 57415,
                    _ => return None,
                };
                return Some(Other(code));
            }
            let shifted = e.text.as_ref().and_then(|t| t.chars().next()).map(|c| c as u32);
            Text(c.to_lowercase().next().unwrap_or(c) as u32, shifted)
        }
        _ => return None,
    })
}

/// Modifier bits as the Kitty keyboard protocol (and config keybinds) count them.
pub fn kitty_mods(m: ModifiersState) -> u8 {
    m.shift_key() as u8 * kitty::SHIFT + m.alt_key() as u8 * kitty::ALT + m.control_key() as u8 * kitty::CTRL + m.super_key() as u8 * kitty::SUPER
}

/// Bytes for a key under the Kitty keyboard protocol `flags`; None to use the legacy encoding.
pub fn kitty_bytes(e: &KeyEvent, mods: ModifiersState, flags: u8) -> Option<Vec<u8>> {
    let kind = match (e.state, e.repeat) {
        (ElementState::Released, _) => kitty::Kind::Release,
        (_, true) => kitty::Kind::Repeat,
        _ => kitty::Kind::Press,
    };
    let mut bits = kitty_mods(mods);
    // A modifier key's own event reports the state after it: set while pressed, clear on release
    // (winit updates the modifiers after the key event).
    if let Key::Named(n) = &e.logical_key {
        let own = match n {
            NamedKey::Shift => kitty::SHIFT,
            NamedKey::Alt => kitty::ALT,
            NamedKey::Control => kitty::CTRL,
            NamedKey::Super => kitty::SUPER,
            _ => 0,
        };
        bits = if kind == kitty::Kind::Release { bits & !own } else { bits | own };
    }
    // Only what the key actually types: with Ctrl or Cmd it types nothing, and Option composes
    // characters on macOS that are not the key's own text.
    let text = e.text.as_deref().filter(|_| !mods.alt_key() && !mods.control_key() && !mods.super_key());
    match kitty_key(e) {
        Some(key) => kitty::encode(key, bits, kind, flags, text),
        None => (kind == kitty::Kind::Release).then(Vec::new),
    }
}

pub fn key_bytes(e: &KeyEvent, mods: ModifiersState, app_cursor: bool) -> Option<Vec<u8>> {
    // xterm modifier parameter: 1 + shift + 2*alt + 4*ctrl.
    let m = 1 + mods.shift_key() as u8 + 2 * mods.alt_key() as u8 + 4 * mods.control_key() as u8;
    let alt_only = mods.alt_key() && !mods.shift_key() && !mods.control_key();
    let csi1 = |c: char, ss3: bool| {
        match (m > 1, ss3) {
            (true, _) => format!("\x1b[1;{m}{c}"),
            (false, true) => format!("\x1bO{c}"),
            (false, false) => format!("\x1b[{c}"),
        }
        .into_bytes()
    };
    let tilde = |n: u8| if m > 1 { format!("\x1b[{n};{m}~") } else { format!("\x1b[{n}~") }.into_bytes();

    let mut out = match &e.logical_key {
        Key::Named(n) => match n {
            // Keys that carry their own modifier encoding never get the Alt/ESC prefix.
            NamedKey::ArrowUp => return Some(csi1('A', app_cursor)),
            NamedKey::ArrowDown => return Some(csi1('B', app_cursor)),
            NamedKey::ArrowRight if alt_only => return Some(b"\x1bf".to_vec()),
            NamedKey::ArrowLeft if alt_only => return Some(b"\x1bb".to_vec()),
            NamedKey::ArrowRight => return Some(csi1('C', app_cursor)),
            NamedKey::ArrowLeft => return Some(csi1('D', app_cursor)),
            NamedKey::Home => return Some(csi1('H', app_cursor)),
            NamedKey::End => return Some(csi1('F', app_cursor)),
            NamedKey::F1 => return Some(csi1('P', true)),
            NamedKey::F2 => return Some(csi1('Q', true)),
            NamedKey::F3 => return Some(csi1('R', true)),
            NamedKey::F4 => return Some(csi1('S', true)),
            NamedKey::F5 => return Some(tilde(15)),
            NamedKey::F6 => return Some(tilde(17)),
            NamedKey::F7 => return Some(tilde(18)),
            NamedKey::F8 => return Some(tilde(19)),
            NamedKey::F9 => return Some(tilde(20)),
            NamedKey::F10 => return Some(tilde(21)),
            NamedKey::F11 => return Some(tilde(23)),
            NamedKey::F12 => return Some(tilde(24)),
            NamedKey::PageUp => return Some(tilde(5)),
            NamedKey::PageDown => return Some(tilde(6)),
            NamedKey::Delete => return Some(tilde(3)),
            NamedKey::Insert => return Some(tilde(2)),
            NamedKey::Enter => b"\r".to_vec(),
            NamedKey::Backspace => vec![0x7f],
            NamedKey::Tab if mods.shift_key() => b"\x1b[Z".to_vec(),
            NamedKey::Tab => b"\t".to_vec(),
            NamedKey::Escape => vec![0x1b],
            NamedKey::Space if mods.control_key() => vec![0],
            _ => e.text.as_ref()?.as_bytes().to_vec(),
        },
        Key::Character(_) => {
            // With Option held, macOS composes special characters; use the bare key as Meta.
            let key = if mods.alt_key() { e.key_without_modifiers() } else { e.logical_key.clone() };
            let Key::Character(s) = key else { return None };
            let c = s.chars().next()?;
            if mods.control_key() && s.chars().count() == 1 && c.is_ascii() {
                match c.to_ascii_lowercase() {
                    'a'..='z' => vec![c.to_ascii_lowercase() as u8 & 0x1f],
                    '[' => vec![0x1b],
                    '\\' => vec![0x1c],
                    ']' => vec![0x1d],
                    _ => return None,
                }
            } else if mods.alt_key() {
                s.as_bytes().to_vec()
            } else {
                e.text.as_ref()?.as_bytes().to_vec()
            }
        }
        _ => return None,
    };
    if mods.alt_key() {
        out.insert(0, 0x1b);
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mouse_report_formats_sgr_and_legacy() {
        let mut g = Grid::new(80, 24);
        let none = ModifiersState::empty();
        // Legacy X10 encoding: 1-based coords + 32.
        assert_eq!(mouse_report(&g, 0, none, 4, 9, false), b"\x1b[M \x25\x2a");
        assert_eq!(mouse_report(&g, 0, none, 4, 9, true), b"\x1b[M#\x25\x2a");
        // Coordinates >= 223 cannot be encoded in legacy X10.
        assert!(mouse_report(&g, 0, none, 223, 0, false).is_empty());

        g.mouse_sgr = true;
        let mods = ModifiersState::ALT | ModifiersState::CONTROL;
        assert_eq!(mouse_report(&g, 0, mods, 4, 9, false), b"\x1b[<24;5;10M");
        assert_eq!(mouse_report(&g, 0, mods, 4, 9, true), b"\x1b[<24;5;10m");
    }

    #[test]
    fn kitty_mods_maps_all_modifiers() {
        let all = ModifiersState::SHIFT | ModifiersState::ALT | ModifiersState::CONTROL | ModifiersState::SUPER;
        assert_eq!(kitty_mods(ModifiersState::empty()), 0);
        assert_eq!(kitty_mods(all), kitty::SHIFT | kitty::ALT | kitty::CTRL | kitty::SUPER);
    }
}
