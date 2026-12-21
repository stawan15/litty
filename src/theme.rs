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
    /// Background of small floating panels (find bar, update notice, rail hover card, menu).
    pub panel_bg: u32,
    /// Hairline border around floating panels and active tab pills.
    pub panel_border: u32,
    /// Subtle tonal shift applied to unfocused split panes so focus reads without muddying text.
    pub unfocused_bg: u32,
    /// Quiet left-gutter marker on idle prompt lines.
    pub gutter_dim: u32,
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
    fail_tint: 0x251d28,
    fail_text: 0xf7768e,
    accent: 0x7aa2f7,
    divider: 0x2c324a,
    cursor_bar: 0xc0caf5,
    bar_bg: 0x16161e,
    tab_text: 0x606b96,
    tab_text_active: 0xc0caf5,
    tab_running: 0x5cc8ff,
    tab_failed: 0xff5c7a,
    tab_recording: 0xffc857,
    rail_track: 0x222536,
    rail_thumb: 0x5b6590,
    badge_ok: 0x6e79a4,
    panel_bg: 0x24283b,
    panel_border: 0x3b4261,
    unfocused_bg: 0x15161f,
    gutter_dim: 0x3b4261,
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
    fail_tint: 0xecd8dc,
    fail_text: 0xbd1743,
    accent: 0x1a59b8,
    divider: 0xb4bad0,
    cursor_bar: 0x24428f,
    bar_bg: 0xd0d5e3,
    tab_text: 0x555e82,
    tab_text_active: 0x24428f,
    tab_running: 0x005fcc,
    tab_failed: 0xbd1743,
    tab_recording: 0x9a4d00,
    rail_track: 0xc9cdd9,
    rail_thumb: 0x6f7697,
    badge_ok: 0x555e82,
    panel_bg: 0xf2f3f7,
    panel_border: 0xb4bad0,
    unfocused_bg: 0xd7dae2,
    gutter_dim: 0xadb4c8,
    cursor_block: None,
};

/// Lit (Quiet Ink): deep ink canvas, warm paper text, luminous aqua accent and hamster-amber highlight.
pub const LIT: Theme = Theme {
    fg: 0xe6ece8,
    bg: 0x0c1116,
    ansi: [
        0x2e3f49, 0xff7385, 0x68e3a8, 0xf4b266, 0x6fb7ff, 0xc795eb, 0x58e6c8, 0xd4e0db, 0x587180, 0xff94a2, 0x92eec2, 0xf8c98a, 0x92cbff,
        0xdab6f5, 0x89f1db, 0xf3f9f5,
    ],
    sel_bg: 0x1c3d3f,
    match_bg: 0x352a19,
    cur_match_bg: 0xf4b266,
    match_tick: 0xf4b266,
    fail_tint: 0x1f1519,
    fail_text: 0xff7a8b,
    accent: 0x58e6c8,
    divider: 0x1e2b33,
    cursor_bar: 0xd6f5ea,
    bar_bg: 0x080c10,
    tab_text: 0x647d88,
    tab_text_active: 0xe6ece8,
    tab_running: 0x58e6c8,
    tab_failed: 0xff7385,
    tab_recording: 0xf4b266,
    rail_track: 0x131d24,
    rail_thumb: 0x4b7470,
    badge_ok: 0x6f8b91,
    panel_bg: 0x151e26,
    panel_border: 0x273640,
    unfocused_bg: 0x090d11,
    gutter_dim: 0x283842,
    cursor_block: None,
};

/// Lit Paper (Warm Paper): warm light companion to Lit, pairing deep ink text with teal and amber.
pub const LIT_LIGHT: Theme = Theme {
    fg: 0x222c32,
    bg: 0xf7f3ec,
    ansi: [
        0x4c585f, 0xb02342, 0x2f6b3a, 0x8a520c, 0x155ea8, 0x7332b0, 0x0b6e75, 0x4c5a61, 0x5e6a70, 0xb02342, 0x2f6b3a, 0x8a520c, 0x155ea8,
        0x7332b0, 0x0b6e75, 0x222c32,
    ],
    sel_bg: 0xcbe3de,
    match_bg: 0xf4dfb8,
    cur_match_bg: 0x9a5b0c,
    match_tick: 0xb4690e,
    fail_tint: 0xf3e4e4,
    fail_text: 0xb02342,
    accent: 0x0f766e,
    divider: 0xd8d0c3,
    cursor_bar: 0x0f766e,
    bar_bg: 0xebe4d9,
    tab_text: 0x5a6468,
    tab_text_active: 0x222c32,
    tab_running: 0x0b6e82,
    tab_failed: 0xb02342,
    tab_recording: 0xa6530a,
    rail_track: 0xe3dcd0,
    rail_thumb: 0x768287,
    badge_ok: 0x586468,
    panel_bg: 0xfffcf7,
    panel_border: 0xd3cabd,
    unfocused_bg: 0xf0ebe2,
    gutter_dim: 0xc9c0b2,
    cursor_block: None,
};

static THEME: AtomicPtr<Theme> = AtomicPtr::new(std::ptr::null_mut());

/// Set the theme, with the config's colour overrides (again when the settings change).
pub fn init(light: bool, lit: bool, colors: &[(usize, u32)]) {
    use crate::config::{BACKGROUND, CURSOR, FOREGROUND, SELECTION};
    let base = match (lit, light) {
        (true, true) => &LIT_LIGHT,
        (true, false) => &LIT,
        (false, true) => &LIGHT,
        (false, false) => &DARK,
    };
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
    unsafe { THEME.load(Ordering::Acquire).as_ref() }.unwrap_or(&LIT)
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
        // Lit Paper (warm light companion): readable body, ANSI, secondary and status colours.
        assert!(contrast(LIT_LIGHT.fg, LIT_LIGHT.bg) >= 7.0, "lit-light fg on bg: {}", contrast(LIT_LIGHT.fg, LIT_LIGHT.bg));
        assert!(contrast(LIT_LIGHT.tab_text, LIT_LIGHT.bar_bg) >= 3.0, "lit-light inactive tab: {}", contrast(LIT_LIGHT.tab_text, LIT_LIGHT.bar_bg));
        for (i, &c) in LIT_LIGHT.ansi.iter().enumerate() {
            assert!(contrast(c, LIT_LIGHT.bg) >= 4.5, "lit-light ansi[{i}] on bg: {}", contrast(c, LIT_LIGHT.bg));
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
            ("lit-light running", LIT_LIGHT.tab_running, LIT_LIGHT.bg),
            ("lit-light failed", LIT_LIGHT.tab_failed, LIT_LIGHT.bg),
            ("lit-light recording", LIT_LIGHT.tab_recording, LIT_LIGHT.bg),
        ] {
            assert!(contrast(a, b) >= 4.5, "{name} tab status: {}", contrast(a, b));
        }
        assert!(contrast(LIGHT.fg, LIGHT.sel_bg) >= 4.5, "light selection text: {}", contrast(LIGHT.fg, LIGHT.sel_bg));
        assert!(contrast(LIGHT.bg, LIGHT.cur_match_bg) >= 4.5, "light current match: {}", contrast(LIGHT.bg, LIGHT.cur_match_bg));
        assert!(contrast(LIGHT.fail_text, LIGHT.fail_tint) >= 4.5, "light failed text: {}", contrast(LIGHT.fail_text, LIGHT.fail_tint));
        assert!(contrast(LIT_LIGHT.fg, LIT_LIGHT.sel_bg) >= 4.5, "lit-light selection text: {}", contrast(LIT_LIGHT.fg, LIT_LIGHT.sel_bg));
        assert!(contrast(LIT_LIGHT.bg, LIT_LIGHT.cur_match_bg) >= 4.5, "lit-light current match: {}", contrast(LIT_LIGHT.bg, LIT_LIGHT.cur_match_bg));
        assert!(contrast(LIT_LIGHT.fail_text, LIT_LIGHT.fail_tint) >= 4.5, "lit-light failed text: {}", contrast(LIT_LIGHT.fail_text, LIT_LIGHT.fail_tint));
        assert!(contrast(LIT.badge_ok, LIT.bg) >= 4.5, "lit badge: {}", contrast(LIT.badge_ok, LIT.bg));
        assert!(contrast(LIT_LIGHT.badge_ok, LIT_LIGHT.bg) >= 4.5, "lit-light badge: {}", contrast(LIT_LIGHT.badge_ok, LIT_LIGHT.bg));
        // Selection and floating panels are distinguishable from the background.
        assert!(contrast(LIGHT.sel_bg, LIGHT.bg) >= 1.45, "light selection vs bg: {}", contrast(LIGHT.sel_bg, LIGHT.bg));
        assert!(contrast(DARK.panel_bg, DARK.bg) >= 1.15, "dark panel vs bg: {}", contrast(DARK.panel_bg, DARK.bg));
        assert!(contrast(DARK.panel_border, DARK.panel_bg) >= 1.2, "dark panel border: {}", contrast(DARK.panel_border, DARK.panel_bg));
        assert!(contrast(LIT.panel_border, LIT.panel_bg) >= 1.2, "lit panel border: {}", contrast(LIT.panel_border, LIT.panel_bg));
        assert!(contrast(LIT_LIGHT.panel_border, LIT_LIGHT.panel_bg) >= 1.2, "lit-light panel border: {}", contrast(LIT_LIGHT.panel_border, LIT_LIGHT.panel_bg));
        assert!(contrast(LIGHT.panel_bg, LIGHT.bg) >= 1.1, "light panel vs bg: {}", contrast(LIGHT.panel_bg, LIGHT.bg));
        // Unfocused panes shift cleanly away from the active canvas.
        for (name, a, b) in [
            ("dark unfocused", DARK.unfocused_bg, DARK.bg),
            ("light unfocused", LIGHT.unfocused_bg, LIGHT.bg),
            ("lit unfocused", LIT.unfocused_bg, LIT.bg),
            ("lit-light unfocused", LIT_LIGHT.unfocused_bg, LIT_LIGHT.bg),
        ] {
            assert!(a != b, "{name} must differ from bg");
        }
    }
}
