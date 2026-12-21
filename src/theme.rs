//! Colours. Cells store plain RGB, so when the settings change the theme, `Grid::recolor` maps them over.

use std::sync::atomic::{AtomicPtr, Ordering};

pub struct Theme {
    pub fg: u32,
    pub bg: u32,
    pub ansi: [u32; 16],
    pub sel_bg: u32,
    pub match_bg: u32,
    pub cur_match_bg: u32,
    pub match_tick: u32,
    pub fail_tint: u32,
    pub fail_text: u32,
    pub accent: u32,
    pub divider: u32,
    pub cursor_bar: u32,
    pub bar_bg: u32,
    pub tab_text: u32,
    pub tab_text_active: u32,
    /// Vivid native-tab title colours for running, failed and recording states.
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    pub tab_running: u32,
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    pub tab_failed: u32,
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    pub tab_recording: u32,
    pub rail_track: u32,
    pub rail_thumb: u32,
    pub badge_ok: u32,
    /// Background of small floating panels (find bar, update notice).
    pub panel_bg: u32,
    /// The block cursor's colour, when the config sets one (otherwise it inverts the cell).
    pub cursor_block: Option<u32>,
}

/// Tokyo Night, with secondary text and chrome lifted for legibility on dark backgrounds.
pub const DARK: Theme = Theme {
    fg: 0xc0caf5,
    bg: 0x1a1b26,
    ansi: [
        0x414868, 0xf7768e, 0x9ece6a, 0xe0af68, 0x7aa2f7, 0xbb9af7, 0x7dcfff, 0xa9b1d6, 0x606b96, 0xf7768e, 0x9ece6a, 0xe0af68, 0x7aa2f7,
        0xbb9af7, 0x7dcfff, 0xc0caf5,
    ],
    sel_bg: 0x33467c,
    match_bg: 0x54432a,
    cur_match_bg: 0xe0af68,
    match_tick: 0xe0af68,
    fail_tint: 0x29212d,
    fail_text: 0xf7768e,
    accent: 0x7aa2f7,
    divider: 0x343956,
    cursor_bar: 0xc0caf5,
    bar_bg: 0x16161e,
    tab_text: 0x606b96,
    tab_text_active: 0xc0caf5,
    tab_running: 0x5cc8ff,
    tab_failed: 0xff5c7a,
    tab_recording: 0xffc857,
    rail_track: 0x242738,
    rail_thumb: 0x5b6590,
    badge_ok: 0x606b96,
    panel_bg: 0x2a2f46,
    cursor_block: None,
};

/// Tokyo Night Day, darkened so body text and the ANSI palette stay readable on a light background.
pub const LIGHT: Theme = Theme {
    fg: 0x24428f,
    bg: 0xe1e2e7,
    ansi: [
        0x4f5263, 0xbd1743, 0x426326, 0x775a28, 0x1a59b8, 0x7d36d4, 0x006485, 0x4e5f96, 0x5b627a, 0xbd1743, 0x426326, 0x775a28, 0x1a59b8,
        0x7d36d4, 0x006485, 0x24428f,
    ],
    sel_bg: 0xa9b8e8,
    match_bg: 0xf2dfb5,
    cur_match_bg: 0x7a5216,
    match_tick: 0x775a28,
    fail_tint: 0xefd7dc,
    fail_text: 0xbd1743,
    accent: 0x1a59b8,
    divider: 0xb4bad0,
    cursor_bar: 0x24428f,
    bar_bg: 0xd0d5e3,
    tab_text: 0x5f688c,
    tab_text_active: 0x24428f,
    tab_running: 0x005fcc,
    tab_failed: 0xbd1743,
    tab_recording: 0x9a4d00,
    rail_track: 0xc9cdd9,
    rail_thumb: 0x6f7697,
    badge_ok: 0x5f688c,
    panel_bg: 0xc7cde0,
    cursor_block: None,
};

/// Lit: litty's signature deep-ink palette with a luminous aqua accent and warm paper foreground.
pub const LIT: Theme = Theme {
    fg: 0xe6efe9,
    bg: 0x0b1014,
    ansi: [
        0x283942, 0xff6b7a, 0x62e6a6, 0xffc857, 0x69b7ff, 0xc792ea, 0x58e6c8, 0xd6e2dd, 0x4f6776, 0xff8c98, 0x8ff0c2, 0xffe08a, 0x8cc9ff,
        0xdab5ff, 0x86f3db, 0xf4fbf7,
    ],
    sel_bg: 0x1f4a4a,
    match_bg: 0x3d3418,
    cur_match_bg: 0xffc857,
    match_tick: 0xffc857,
    fail_tint: 0x2a1a20,
    fail_text: 0xff6b7a,
    accent: 0x58e6c8,
    divider: 0x20323a,
    cursor_bar: 0xd6f5ea,
    bar_bg: 0x070b0e,
    tab_text: 0x56707b,
    tab_text_active: 0xe6efe9,
    tab_running: 0x5cf2d4,
    tab_failed: 0xff6b7a,
    tab_recording: 0xffc857,
    rail_track: 0x122026,
    rail_thumb: 0x3f7f76,
    badge_ok: 0x58757e,
    panel_bg: 0x142731,
    cursor_block: None,
};

static THEME: AtomicPtr<Theme> = AtomicPtr::new(std::ptr::null_mut());

/// Set the theme, with the config's colour overrides (again when the settings change).
pub fn init(light: bool, lit: bool, colors: &[(usize, u32)]) {
    use crate::config::{BACKGROUND, CURSOR, FOREGROUND, SELECTION};
    let base = if lit { &LIT } else if light { &LIGHT } else { &DARK };
    let theme = if colors.is_empty() {
        base
    } else {
        let mut t = Theme { ..*base };
        for &(slot, c) in colors {
            match slot {
                FOREGROUND => (t.fg, t.tab_text_active) = (c, c),
                BACKGROUND => t.bg = c,
                SELECTION => t.sel_bg = c,
                CURSOR => (t.cursor_bar, t.cursor_block) = (c, Some(c)),
                n => t.ansi[n] = c,
            }
        }
        Box::leak(Box::new(t))
    };
    THEME.store(theme as *const Theme as *mut Theme, Ordering::Release);
}

pub fn theme() -> &'static Theme {
    // SAFETY: only 'static themes (the built-in ones or leaked) are stored.
    unsafe { THEME.load(Ordering::Acquire).as_ref() }.unwrap_or(&DARK)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn luminance(c: u32) -> f32 {
        let channel = |v: u32| {
            let x = v as f32 / 255.0;
            if x <= 0.04045 { x / 12.92 } else { ((x + 0.055) / 1.055).powf(2.4) }
        };
        0.2126 * channel((c >> 16) & 255) + 0.7152 * channel((c >> 8) & 255) + 0.0722 * channel(c & 255)
    }

    fn contrast(a: u32, b: u32) -> f32 {
        let (x, y) = (luminance(a), luminance(b));
        (x.max(y) + 0.05) / (x.min(y) + 0.05)
    }

    #[test]
    fn themes_keep_text_and_controls_readable() {
        // Body text comfortably passes 4.5:1 in both themes.
        assert!(contrast(DARK.fg, DARK.bg) >= 7.0, "dark fg on bg: {}", contrast(DARK.fg, DARK.bg));
        assert!(contrast(LIGHT.fg, LIGHT.bg) >= 7.0, "light fg on bg: {}", contrast(LIGHT.fg, LIGHT.bg));
        // Every light ANSI colour is readable on the light background.
        for (i, &c) in LIGHT.ansi.iter().enumerate() {
            assert!(contrast(c, LIGHT.bg) >= 4.5, "light ansi[{i}] on bg: {}", contrast(c, LIGHT.bg));
        }
        // Dark secondary chrome keeps at least 3:1, and bright black is lifted off the background.
        assert!(contrast(DARK.tab_text, DARK.bar_bg) >= 3.0, "dark inactive tab: {}", contrast(DARK.tab_text, DARK.bar_bg));
        assert!(contrast(DARK.badge_ok, DARK.bg) >= 3.0, "dark badge: {}", contrast(DARK.badge_ok, DARK.bg));
        assert!(contrast(DARK.ansi[8], DARK.bg) >= 3.0, "dark ansi[8]: {}", contrast(DARK.ansi[8], DARK.bg));
        assert!(contrast(DARK.ansi[0], DARK.bg) > 1.5, "dark ansi[0]: {}", contrast(DARK.ansi[0], DARK.bg));
        // Light secondary chrome, selection and current-match text stay legible.
        assert!(contrast(LIGHT.tab_text, LIGHT.bar_bg) >= 3.0, "light inactive tab: {}", contrast(LIGHT.tab_text, LIGHT.bar_bg));
        // Lit signature palette: readable body, secondary and status colours.
        assert!(contrast(LIT.fg, LIT.bg) >= 7.0, "lit fg on bg: {}", contrast(LIT.fg, LIT.bg));
        assert!(contrast(LIT.tab_text, LIT.bar_bg) >= 3.0, "lit inactive tab: {}", contrast(LIT.tab_text, LIT.bar_bg));
        for (i, &c) in LIT.ansi.iter().enumerate() {
            assert!(contrast(c, LIT.bg) >= (if i == 0 || i == 8 { 1.5 } else { 4.5 }), "lit ansi[{i}] on bg: {}", contrast(c, LIT.bg));
        }
        // Native tab status colours stay vivid and readable in every theme.
        for (name, a, b) in [
            ("dark running", DARK.tab_running, DARK.bg),
            ("dark failed", DARK.tab_failed, DARK.bg),
            ("dark recording", DARK.tab_recording, DARK.bg),
            ("light running", LIGHT.tab_running, LIGHT.bg),
            ("light failed", LIGHT.tab_failed, LIGHT.bg),
            ("light recording", LIGHT.tab_recording, LIGHT.bg),
            ("lit running", LIT.tab_running, LIT.bg),
            ("lit failed", LIT.tab_failed, LIT.bg),
            ("lit recording", LIT.tab_recording, LIT.bg),
        ] {
            assert!(contrast(a, b) >= 4.5, "{name} tab status: {}", contrast(a, b));
        }
        assert!(contrast(LIGHT.fg, LIGHT.sel_bg) >= 4.5, "light selection text: {}", contrast(LIGHT.fg, LIGHT.sel_bg));
        assert!(contrast(LIGHT.bg, LIGHT.cur_match_bg) >= 4.5, "light current match: {}", contrast(LIGHT.bg, LIGHT.cur_match_bg));
        assert!(contrast(LIGHT.fail_text, LIGHT.fail_tint) >= 4.5, "light failed text: {}", contrast(LIGHT.fail_text, LIGHT.fail_tint));
        // Selection and floating panels are distinguishable from the background.
        assert!(contrast(LIGHT.sel_bg, LIGHT.bg) >= 1.45, "light selection vs bg: {}", contrast(LIGHT.sel_bg, LIGHT.bg));
        assert!(contrast(DARK.panel_bg, DARK.bg) >= 1.25, "dark panel vs bg: {}", contrast(DARK.panel_bg, DARK.bg));
        assert!(contrast(LIGHT.panel_bg, LIGHT.bg) >= 1.2, "light panel vs bg: {}", contrast(LIGHT.panel_bg, LIGHT.bg));
    }
}
