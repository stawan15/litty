use std::collections::HashMap;
use unicode_width::UnicodeWidthChar;
use crate::font::{Fonts, Glyph};
use crate::grid::{BOLD, Cell, CursorShape, Grid, ITALIC, Mark, UL_SHIFT, UL_STYLE, UNDERLINE, ansi, def_bg};
use crate::theme::theme;

/// How much of its text colour an unfocused pane keeps (the rest is blended toward the background).
const UNFOCUSED_PCT: u32 = 80;
// Tab bar.




fn failed(m: &Mark) -> bool {
    m.end.is_some() && m.exit != Some(0)
}

/// "exit 127 · 1.2s": shown after slow or failed commands.
fn badge(m: &Mark) -> Option<String> {
    let secs = m.took?.as_secs_f32();
    let mut parts = Vec::new();
    if failed(m) {
        parts.push(format!("exit {}", m.exit.unwrap_or(1)));
    }
    if secs >= 0.5 {
        parts.push(if secs < 60.0 { format!("{secs:.1}s") } else { format!("{}m{:02}s", secs as u32 / 60, secs as u32 % 60) });
    }
    (!parts.is_empty()).then(|| parts.join("  "))
}

/// Command line shown in a Litty Rail hover card, stripped of control characters.
fn rail_command(m: &Mark) -> String {
    let raw = m.command.as_deref().filter(|c| !c.is_empty()).unwrap_or("command");
    raw.chars().map(|c| if c.is_control() { ' ' } else { c }).take(200).collect()
}

#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub struct Rect {
    pub x: usize,
    pub y: usize,
    pub w: usize,
    pub h: usize,
}

impl Rect {
    pub fn contains(&self, x: f64, y: f64) -> bool {
        x >= self.x as f64 && y >= self.y as f64 && x < (self.x + self.w) as f64 && y < (self.y + self.h) as f64
    }
}

/// How to draw one pane's grid.
pub struct PaneView<'a> {
    pub rect: Rect,
    /// The pane with keyboard focus; others are dimmed and show an outline cursor.
    pub focused: bool,
    /// False during the "off" half of a blinking cursor.
    pub cursor_on: bool,
    pub find: Option<&'a str>,
    /// Update notice, drawn in the bottom-right corner of the pane.
    pub notice: Option<&'a str>,
    /// This pane is being recorded (tints the notice border for the Lit Pulse).
    pub recording: bool,
    /// Draw the subtle accent glint on the focused pane in a split layout.
    pub focus_frame: bool,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum TabHit {
    Tab(usize),
    Close(usize),
    New,
    None,
}

/// Lit Pulse state carried by a tab: recording wins over running, which wins over a failed command.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum TabStatus {
    #[default]
    Idle,
    Running,
    Failed,
    Recording,
}

/// A Litty Rail hover card: command line, status colour and absolute line to anchor it to.
#[derive(Clone, PartialEq, Debug)]
pub struct RailTip {
    pub text: String,
    pub color: u32,
    pub line: u64,
}

/// Everything outside the panes: dividers, rail, tab bar and transient overlays.
pub struct Chrome<'a> {
    pub dividers: &'a [Rect],
    pub rail: Option<&'a Grid>,
    pub tabs: &'a [String],
    pub statuses: &'a [TabStatus],
    pub active: usize,
    pub tab_hover: TabHit,
    pub rail_tip: Option<&'a RailTip>,
    /// Soft half of the recording pulse (driven by the window blink timer only while recording).
    pub pulse: bool,
    /// Bounds of the focused pane when splits are visible, for the divider glint.
    pub focused: Option<Rect>,
}

#[allow(clippy::too_many_arguments)]
fn blend_glyph(fb: &mut [u32], w: usize, clip: [usize; 4], g: &Glyph, ox: usize, oy: usize, ascent: i32, fg: u32) -> bool {
    let [cx0, cy0, cx1, cy1] = clip.map(|v| v as i32);
    let gx = ox as i32 + g.m.xmin;
    let gy = oy as i32 + ascent - g.m.ymin - g.m.height as i32;
    let (fr, fgc, fb_) = ((fg >> 16) & 255, (fg >> 8) & 255, fg & 255);
    let mut changed = false;
    for row in 0..g.m.height {
        let py = gy + row as i32;
        if py < cy0 || py >= cy1 {
            continue;
        }
        for col in 0..g.m.width {
            let px = gx + col as i32;
            let a = g.bmp[row * g.m.width + col] as u32;
            if a == 0 || px < cx0 || px >= cx1 {
                continue;
            }
            let dst = &mut fb[py as usize * w + px as usize];
            let out = if a == 255 {
                fg
            } else {
                let mix = |s: u32, d: u32| (s * a + d * (255 - a)) / 255;
                (mix(fr, (*dst >> 16) & 255) << 16) | (mix(fgc, (*dst >> 8) & 255) << 8) | mix(fb_, *dst & 255)
            };
            if *dst != out {
                *dst = out;
                changed = true;
            }
        }
    }
    changed
}

/// Blend a straight-alpha RGBA bitmap into the framebuffer at (ox, oy), inside `clip`.
fn blend_rgba(fb: &mut [u32], w: usize, clip: [usize; 4], bmp: &crate::emoji::Bitmap, ox: usize, oy: usize) -> bool {
    blend_image(fb, w, clip, &bmp.rgba, (bmp.side, bmp.side), ox, oy)
}

/// Blend straight-alpha RGBA pixels (`size` = width, height) at (ox, oy), only inside `clip`.
fn blend_image(fb: &mut [u32], w: usize, clip: [usize; 4], rgba: &[u8], size: (usize, usize), ox: usize, oy: usize) -> bool {
    let [cx0, cy0, cx1, cy1] = clip;
    let (iw, ih) = size;
    let mut changed = false;
    for row in cy0.saturating_sub(oy)..ih.min(cy1.saturating_sub(oy)) {
        let py = oy + row;
        for col in cx0.saturating_sub(ox)..iw.min(cx1.saturating_sub(ox)) {
            let px = ox + col;
            let p = &rgba[(row * iw + col) * 4..][..4];
            if p[3] == 0 {
                continue;
            }
            let (a, dst) = (p[3] as u32, &mut fb[py * w + px]);
            let mix = |s: u8, d: u32| (s as u32 * a + d * (255 - a)) / 255;
            let out = (mix(p[0], (*dst >> 16) & 255) << 16) | (mix(p[1], (*dst >> 8) & 255) << 8) | mix(p[2], *dst & 255);
            if *dst != out {
                *dst = out;
                changed = true;
            }
        }
    }
    changed
}

/// Blend `a` toward `b`: result = a*pct% + b*(100-pct)%.
pub(crate) fn mix_color(a: u32, b: u32, pct: u32) -> u32 {
    let ch = |shift: u32| {
        let (x, y) = ((a >> shift) & 255, (b >> shift) & 255);
        (x * pct + y * (100 - pct)) / 100
    };
    (ch(16) << 16) | (ch(8) << 8) | ch(0)
}

/// Copy the pixels of a rectangle into a scratch buffer for before/after damage comparison.
fn snapshot_rect(fb: &[u32], w: usize, x0: usize, y0: usize, x1: usize, y1: usize, out: &mut Vec<u32>) {
    out.clear();
    if x0 >= x1 || y0 >= y1 {
        return;
    }
    for py in y0..y1 {
        out.extend_from_slice(&fb[py * w + x0..py * w + x1]);
    }
}

fn rect_matches(fb: &[u32], w: usize, x0: usize, y0: usize, x1: usize, y1: usize, old: &[u32]) -> bool {
    if x0 >= x1 || y0 >= y1 {
        return true;
    }
    let row = x1 - x0;
    if old.len() != row * (y1 - y0) {
        return false;
    }
    let mut off = 0;
    for py in y0..y1 {
        if fb[py * w + x0..py * w + x1] != old[off..off + row] {
            return false;
        }
        off += row;
    }
    true
}

/// Emoji sequences on a line that the emoji font draws as one picture: (first cell, cells, text).
/// Flags are regional-indicator pairs; other sequences are an emoji followed by skin-tone
/// modifiers or joined by ZWJ. Cells keep the widths programs count for each part, so the cursor
/// never drifts: the picture fills the first two cells and the rest of the sequence stays blank.
fn emoji_sequences(line: &[Cell], out: &mut Vec<(usize, usize, String)>) {
    out.clear();
    let zwj = |c: &Cell| c.comb.contains(&'\u{200d}');
    let ri = |ch: char| ('\u{1F1E6}'..='\u{1F1FF}').contains(&ch);
    let skin = |ch: char| ('\u{1F3FB}'..='\u{1F3FF}').contains(&ch);
    if !line.iter().any(|c| ri(c.ch) || skin(c.ch) || zwj(c)) {
        return;
    }
    // The next cell that starts a character (skipping wide characters' spacer halves).
    let next = |x: usize| (x + 1..line.len()).find(|&i| line[i].ch != '\0').unwrap_or(line.len());
    let text = |c: &Cell| std::iter::once(c.ch).chain(c.comb.iter().copied().filter(|&m| m != '\0')).collect::<String>();
    let mut x = 0;
    while x < line.len() {
        let c = &line[x];
        let n = next(x);
        if ri(c.ch) {
            if n < line.len() && ri(line[n].ch) {
                out.push((x, next(n) - x, text(c) + &text(&line[n])));
                x = next(n);
            } else {
                x = n;
            }
            continue;
        }
        let (mut last, mut seq) = (x, text(c));
        while c.ch as u32 >= 0x203C && next(last) < line.len() {
            let n = next(last);
            let joined = zwj(&line[last]) && line[n].ch as u32 >= 0x203C;
            if !(joined || skin(line[n].ch)) {
                break;
            }
            seq += &text(&line[n]);
            last = n;
        }
        if last > x {
            out.push((x, next(last) - x, seq));
        }
        x = next(last);
    }
}

/// Characters that can take part in programming ligatures (`=>`, `!=`, `->`, `<=`, ...).
fn is_symbol(c: char) -> bool {
    "=<>-!|&:+*/~#_.?%$\\^@;".contains(c)
}

/// Maximum shaped runs cached per style; clearing keeps memory bounded for long-lived panes.
const LIGATURE_CACHE_LIMIT: usize = 256;

/// Inputs of the tab bar as last drawn, so unchanged frames skip re-blending its glyphs.
struct TabCache {
    tabs: Vec<String>,
    statuses: Vec<TabStatus>,
    active: usize,
    hover: TabHit,
    pulse: bool,
    w: usize,
    bar_h: usize,
    theme: usize,
}

/// CPU renderer: keeps a persistent framebuffer and repaints only dirty rows.
pub struct Renderer {
    pub fonts: Fonts,
    pub fb: Vec<u32>,
    pub w: usize,
    pub h: usize,
    pub pad: usize,
    /// Height of the tab bar at the top (0 with a single tab).
    pub bar_h: usize,
    tmp: Vec<Cell>,
    /// Rows (first, last + 1) whose pixels changed since the last `take_damage`.
    damage: Option<(usize, usize)>,
    /// The window is hidden and its framebuffer freed (see `release`).
    released: bool,
    /// Glyphs are only drawn inside this (x0, y0, x1, y1): one that overhangs its cell would leave
    /// pixels behind that no later repaint of the row erases.
    clip: [usize; 4],
    /// Reused per-row scratch buffers to avoid allocating on every painted row.
    colors: Vec<(u32, u32)>,
    sequences: Vec<(usize, usize, String)>,
    ligature_ids: Vec<Option<u16>>,
    shape_text: String,
    /// Shaped ligature runs: style -> (run text -> glyph ids or None), bounded per style.
    ligature_cache: HashMap<u8, HashMap<String, Option<Vec<u16>>>>,
    tab_cache: Option<TabCache>,
    /// Reused scratch for the Litty Rail hover label so hover frames don't allocate.
    tip_buf: String,
    /// Marks are suppressed while repainting a region that is compared pixel-for-pixel instead.
    muted_marks: bool,
    backup: Vec<u32>,
    #[cfg(test)]
    painted_rows: usize,
}

impl Renderer {
    pub fn new(px: f32, pad: usize) -> Self {
        Renderer {
            fonts: Fonts::new(px),
            fb: Vec::new(),
            w: 0,
            h: 0,
            pad,
            bar_h: 0,
            tmp: Vec::new(),
            damage: None,
            released: false,
            clip: [0; 4],
            colors: Vec::new(),
            sequences: Vec::new(),
            ligature_ids: Vec::new(),
            shape_text: String::new(),
            ligature_cache: HashMap::new(),
            tab_cache: None,
            tip_buf: String::new(),
            muted_marks: false,
            backup: Vec::new(),
            #[cfg(test)]
            painted_rows: 0,
        }
    }

    /// One "point" in pixels; sizes of the gutter and rail scale with it.
    pub(crate) fn unit(&self) -> usize {
        (self.pad / 10).max(1)
    }

    pub fn resize(&mut self, w: usize, h: usize) {
        self.w = w;
        self.h = h;
        self.tab_cache = None;
        if self.released {
            return;
        }
        self.fb = vec![def_bg(); w * h];
        self.damage = Some((0, h));
        self.clip = [0, 0, w, h];
    }

    /// The window is hidden: free the framebuffer (a Retina window's is tens of MB). Nothing may
    /// be drawn until `restore`, which starts over with a blank one.
    pub fn release(&mut self) {
        (self.released, self.fb, self.tab_cache) = (true, Vec::new(), None);
    }

    pub fn restore(&mut self) {
        self.released = false;
        self.resize(self.w, self.h);
    }

    /// The area panes are laid out in: the window minus padding and the tab bar.
    pub fn area(&self) -> Rect {
        Rect {
            x: self.pad,
            y: self.pad + self.bar_h,
            w: self.w.saturating_sub(2 * self.pad),
            h: self.h.saturating_sub(2 * self.pad + self.bar_h),
        }
    }

    /// Whole cells that fit in `rect` (at least 1x1).
    pub fn grid_size(&self, rect: Rect) -> (usize, usize) {
        ((rect.w / self.fonts.cell_w).max(1), (rect.h / self.fonts.cell_h).max(1))
    }

    /// Forget everything drawn so far (layout changed): the next draws repaint from scratch.
    pub fn clear(&mut self) {
        self.fb.fill(def_bg());
        self.tab_cache = None;
        self.damage = Some((0, self.h));
    }

    /// The rows changed since the last call, for presenting only those.
    pub fn take_damage(&mut self) -> Option<(usize, usize)> {
        self.damage.take()
    }

    fn mark(&mut self, y0: usize, y1: usize) {
        if self.muted_marks {
            return;
        }
        let (y0, y1) = (y0.min(self.h), y1.min(self.h));
        if y0 < y1 {
            self.damage = Some(self.damage.map_or((y0, y1), |(a, b)| (a.min(y0), b.max(y1))));
        }
    }

    /// Top-left pixel of the cursor cell of a grid drawn in `rect`.
    pub fn cursor_px(&self, g: &Grid, rect: Rect) -> (usize, usize) {
        (rect.x + g.cx.min(g.cols - 1) * self.fonts.cell_w, rect.y + g.cy * self.fonts.cell_h)
    }

    /// Scrollback position (lines back from live) that centres the view at pixel row `y` of the rail.
    pub fn scroll_for_rail_y(&self, g: &Grid, y: f64) -> usize {
        let a = self.area();
        let (y0, y1) = (a.y as f64, (a.y + a.h).max(a.y + 1) as f64);
        let frac = ((y - y0) / (y1 - y0)).clamp(0.0, 1.0);
        let (hist, rows) = (g.history_len(), g.rows);
        let top = (frac * (hist + rows) as f64) as isize - rows as isize / 2;
        hist - top.clamp(0, hist as isize) as usize
    }

    /// Draw the dirty rows of one pane's grid into `view.rect`.
    pub fn draw_pane(&mut self, g: &mut Grid, view: &PaneView) {
        let shift = std::mem::take(&mut g.scroll_shift);
        // Dirty flags are indexed by live-screen row. Scrolling the view shifts every row, so a
        // scroll change (or live output while scrolled back) repaints the view; otherwise the
        // scrolled-back view needs no repaint at all (e.g. for a blinking cursor, which is not
        // visible while scrolled back).
        let repaint_all = g.scroll != g.drawn_scroll || (g.scroll > 0 && g.dirty.iter().any(|&d| d));
        if repaint_all {
            g.dirty.fill(true);
        }
        g.drawn_scroll = g.scroll;
        let cursor_x = g.cx.min(g.cols.saturating_sub(1));
        let cursor = if g.cursor_visible && g.scroll == 0 {
            if view.focused {
                view.cursor_on.then_some((g.cy, cursor_x, g.cursor_shape, true))
            } else {
                // Unfocused panes always show the hollow cursor, regardless of blink/shape.
                Some((g.cy, cursor_x, g.cursor_shape, false))
            }
        } else {
            None
        };
        let old_cursor = g.drawn_cursor;
        if g.scroll == 0 && !repaint_all {
            if shift > 0 {
                // Streaming output scrolled the whole screen since the last frame: move the existing
                // pixels up and let only the changed rows repaint on top.
                if shift < g.rows {
                    self.shift_pane_up(g, view.rect, shift);
                }
                // Clear the old cursor highlight at the row it moved to.
                if let Some((row, ..)) = old_cursor
                    && row >= shift
                    && row - shift < g.rows
                {
                    g.dirty[row - shift] = true;
                }
                // Overlays drawn over the grid were shifted with the pixels; repaint their old rows.
                let ch = self.fonts.cell_h.max(1);
                if view.find.is_some() {
                    let bar_h = self.fonts.cell_h + 4 * self.unit();
                    let r1 = bar_h.div_ceil(ch).min(g.rows);
                    Self::mark_overlay_rows(g, shift, 0, r1);
                }
                if let Some(n) = view.notice {
                    let (_, by, _, bh) = self.notice_box(n, view.rect);
                    let top = by.saturating_sub(view.rect.y);
                    let r0 = top / ch;
                    let r1 = ((top + bh).div_ceil(ch)).min(g.rows);
                    Self::mark_overlay_rows(g, shift, r0, r1);
                }
            }
            if old_cursor != cursor {
                if let Some((row, ..)) = old_cursor {
                    let moved = if shift > 0 { row.checked_sub(shift) } else { Some(row) };
                    if let Some(r) = moved.filter(|&r| r < g.rows) {
                        g.dirty[r] = true;
                    }
                }
                if let Some((row, ..)) = cursor
                    && row < g.rows
                {
                    g.dirty[row] = true;
                }
            } else if shift > 0
                && let Some((row, ..)) = cursor
                && row < g.rows
            {
                // The cursor sits on a new row at the bottom after a scroll.
                g.dirty[row] = true;
            }
        }
        let images = !g.graphics.placements.is_empty();
        let mut drawn = vec![false; if images { g.rows } else { 0 }];
        let (cw_px, ch_px) = (self.fonts.cell_w, self.fonts.cell_h);
        let (pane_x0, pane_x1) = (view.rect.x.min(self.w), (view.rect.x + g.cols * cw_px).min(self.w));
        for y in 0..g.rows {
            if std::mem::take(&mut g.dirty[y]) {
                #[cfg(test)]
                {
                    self.painted_rows += 1;
                }
                let y0 = (view.rect.y + y * ch_px).min(self.h);
                let y1 = (y0 + ch_px).min(self.h);
                let mut backup = std::mem::take(&mut self.backup);
                snapshot_rect(&self.fb, self.w, pane_x0, y0, pane_x1, y1, &mut backup);
                self.muted_marks = true;
                self.draw_row(g, y, view);
                self.muted_marks = false;
                if !rect_matches(&self.fb, self.w, pane_x0, y0, pane_x1, y1, &backup) {
                    self.mark(y0, y1);
                }
                self.backup = backup;
                if images {
                    drawn[y] = true;
                }
            }
        }
        if images {
            self.draw_images(g, view.rect, &drawn);
        }
        // Progress a program reports (OSC 9;4): a thin bar along the top of the pane.
        if let Some((state, pct)) = g.progress {
            let (color, pct) = match state {
                2 => (theme().fail_text, if pct == 0 { 100 } else { pct }),
                3 => (mix_color(theme().accent, def_bg(), 40), 100),
                4 => (theme().tab_text, pct),
                _ => (theme().accent, pct),
            };
            let w = g.cols * self.fonts.cell_w * pct as usize / 100;
            self.fill(view.rect.x, view.rect.y, w, 2 * self.unit(), color);
        }
        g.drawn_cursor_row = g.cy;
        g.drawn_cursor = cursor;
        if let Some(q) = view.find {
            self.draw_find_bar(g, q, view.rect);
        }
        if let Some(n) = view.notice {
            self.draw_notice(n, view.rect, view.recording);
        }
        // Focused-pane identity in splits: a small accent glint on the top-left edge.
        if view.focused && view.focus_frame {
            let u = self.unit().max(1);
            let w = (10 * self.fonts.cell_w).min(view.rect.w);
            self.fill(view.rect.x, view.rect.y, w, u, theme().accent);
        }
    }

    /// Move the pane's cell area up by `shift` text rows (whole-screen scroll in the grid).
    fn shift_pane_up(&mut self, g: &Grid, rect: Rect, shift: usize) {
        let (cw, ch) = (self.fonts.cell_w, self.fonts.cell_h);
        let x0 = rect.x.min(self.w);
        let x1 = (rect.x + g.cols * cw).min(self.w);
        let y0 = rect.y.min(self.h);
        let y1 = (rect.y + g.rows * ch).min(self.h);
        if x0 >= x1 || y0 >= y1 || shift == 0 || shift >= g.rows {
            return;
        }
        let dy = shift * ch;
        if dy >= y1 - y0 {
            return;
        }
        let width = x1 - x0;
        for py in y0..y1 - dy {
            let src = (py + dy) * self.w + x0;
            let dst = py * self.w + x0;
            self.fb.copy_within(src..src + width, dst);
        }
        self.mark(y0, y1 - dy);
    }

    /// Rows occupied by an overlay in the previous frame, after it moved up by `shift` rows.
    fn mark_overlay_rows(g: &mut Grid, shift: usize, r0: usize, r1: usize) {
        if r1 <= shift || r0 >= g.rows {
            return;
        }
        for row in r0.saturating_sub(shift)..(r1 - shift).min(g.rows) {
            g.dirty[row] = true;
        }
    }

    /// Images (Kitty graphics) over the rows just drawn, each at the cell it is anchored to.
    fn draw_images(&mut self, g: &mut Grid, rect: Rect, drawn: &[bool]) {
        let (cw, ch) = (self.fonts.cell_w, self.fonts.cell_h);
        let view_top = g.abs_row(0);
        let (alt, rows, cols) = (g.in_alt, g.rows, g.cols);
        let crate::graphics::Graphics { images, placements, .. } = &mut g.graphics;
        for p in placements.iter_mut().filter(|p| p.alt == alt) {
            let Some(img) = images.get(&p.image) else { continue };
            // Scale once to the size it is shown at (natural size needs no copy).
            if p.px != (img.w, img.h) && p.scaled.is_none() {
                p.scaled = Some(crate::graphics::scale(&img.rgba, img.w, img.h, p.px.0, p.px.1));
            }
            let pixels = p.scaled.as_deref().unwrap_or(&img.rgba);
            let (ox, top) = (rect.x + p.col * cw, p.line as i64 - view_top as i64);
            for r in 0..p.rows as i64 {
                let vy = top + r;
                if vy < 0 || vy >= rows as i64 || !drawn[vy as usize] {
                    continue;
                }
                let band_y = rect.y + vy as usize * ch;
                let clip = [rect.x, band_y, (rect.x + cols * cw).min(self.w), (band_y + ch).min(self.h)];
                // The image's top may be above the pane (scrolled): offset within the band.
                let oy = band_y as i64 - r * ch as i64;
                let changed = if oy >= 0 {
                    blend_image(&mut self.fb, self.w, clip, pixels, p.px, ox, oy as usize)
                } else {
                    let skip = (-oy) as usize;
                    if skip < p.px.1 {
                        blend_image(&mut self.fb, self.w, clip, &pixels[skip * p.px.0 * 4..], (p.px.0, p.px.1 - skip), ox, 0)
                    } else {
                        false
                    }
                };
                if changed {
                    self.mark(band_y, band_y + ch);
                }
            }
        }
    }

    /// Everything outside the panes: dividers, the Litty Rail, the tab bar and overlays.
    pub fn draw_chrome(&mut self, c: &Chrome) {
        let u = self.unit();
        for d in c.dividers {
            let (w, h) = (d.w.min(u), d.h.min(u));
            let (x, y) = (d.x + (d.w - w) / 2, d.y + (d.h - h) / 2);
            // The rect is a gap between panes: draw a hairline through its middle along its length.
            if d.w < d.h { self.fill(x, d.y, w, d.h, theme().divider) } else { self.fill(d.x, y, d.w, h, theme().divider) }
        }
        // Litty identity: the divider segments touching the focused pane glow with the accent.
        if let Some(f) = c.focused {
            for d in c.dividers {
                let (w, h) = (d.w.min(u), d.h.min(u));
                let (x, y) = (d.x + (d.w - w) / 2, d.y + (d.h - h) / 2);
                if d.w < d.h {
                    if f.x + f.w == d.x || f.x == d.x + d.w {
                        let y0 = d.y.max(f.y);
                        let y1 = (d.y + d.h).min(f.y + f.h);
                        if y1 > y0 {
                            self.fill(x, y0, w, y1 - y0, theme().accent);
                        }
                    }
                } else if f.y + f.h == d.y || f.y == d.y + d.h {
                    let x0 = d.x.max(f.x);
                    let x1 = (d.x + d.w).min(f.x + f.w);
                    if x1 > x0 {
                        self.fill(x0, y, x1 - x0, h, theme().accent);
                    }
                }
            }
        }
        if let Some(g) = c.rail {
            self.draw_rail(g, c.rail_tip);
        }
        if self.bar_h > 0 {
            self.draw_tabs(c.tabs, c.statuses, c.active, c.tab_hover, c.pulse);
        }
    }

    fn draw_row(&mut self, g: &Grid, y: usize, view: &PaneView) {
        let (cw, ch) = (self.fonts.cell_w, self.fonts.cell_h);
        let (ox, oy) = (view.rect.x, view.rect.y + y * ch);
        self.clip = [ox, oy, (ox + g.cols * cw).min(self.w), (oy + ch).min(self.h)];
        let id = g.abs_row(y);
        let cursor_row = g.cursor_visible && g.scroll == 0 && y == g.cy;
        // Only the block cursor recolours its cell; other shapes are drawn over the text.
        let has_cursor = cursor_row && view.focused && view.cursor_on && g.cursor_shape == CursorShape::Block;
        let focused = view.focused;
        let cursor_x = g.cx.min(g.cols - 1);
        let sel = g.sel_cols(y);
        let matches = g.row_matches(id);
        let current = g.matches.get(g.cur_match).copied();
        let mark = g.mark_at(id);
        let tint = mark.is_some_and(|m| failed(m) && id >= m.out.unwrap_or(m.start));
        let colors = |x: usize, c: &Cell| {
            let mut fg = c.fg;
            // Bold text uses the bright variant of the 8 base colours.
            if c.attrs & BOLD != 0 {
                if let Some(i) = ansi()[..8].iter().position(|&a| a == fg) {
                    fg = ansi()[i + 8];
                }
            }
            let mut bg = if tint && c.bg == def_bg() { theme().fail_tint } else { c.bg };
            if let Some(m) = matches.iter().find(|m| x >= m.1 && x < m.1 + m.2) {
                (fg, bg) = if Some(*m) == current { (def_bg(), theme().cur_match_bg) } else { (fg, theme().match_bg) };
            }
            let (fg, bg) = if has_cursor && x == cursor_x {
                theme().cursor_block.map_or((c.bg, c.fg), |cur| (def_bg(), cur))
            } else if sel.is_some_and(|(a, b)| x >= a && x < b) {
                (fg, theme().sel_bg)
            } else {
                (fg, bg)
            };
            let (fg, bg) = if g.reverse_screen { (bg, fg) } else { (fg, bg) };
            // Unfocused panes are dimmed.
            if focused { (fg, bg) } else { (mix_color(fg, bg, UNFOCUSED_PCT), bg) }
        };
        let thick = (ch / 16).clamp(1, 3);
        let mut tmp = std::mem::take(&mut self.tmp);
        let line = g.view_row(y, &mut tmp);

        // Backgrounds first so wide/overhanging glyphs are not painted over by the next cell.
        let mut cols = std::mem::take(&mut self.colors);
        cols.clear();
        cols.extend(line.iter().enumerate().map(|(x, c)| colors(x, c)));
        let mut x = 0;
        while x < cols.len() {
            let bg = cols[x].1;
            let run = cols[x..].iter().take_while(|c| c.1 == bg).count();
            self.fill(ox + x * cw, oy, run * cw, ch, bg);
            x += run;
        }
        let mut ligatures = std::mem::take(&mut self.ligature_ids);
        if self.fonts.ligatures {
            self.shape_ligatures(line, &mut ligatures);
        } else {
            ligatures.clear();
        }
        let mut sequences = std::mem::take(&mut self.sequences);
        emoji_sequences(line, &mut sequences);
        let mut seq_idx = 0;
        let mut covered = 0;
        for (x, c) in line.iter().enumerate() {
            let (fg, bg) = cols[x];
            let style = c.attrs & (BOLD | ITALIC);
            if seq_idx < sequences.len() && sequences[seq_idx].0 == x {
                let (_, span, seq) = &sequences[seq_idx];
                let span = *span;
                let side = (2 * cw).min(ch);
                if let Some(bmp) = self.fonts.emoji.sequence(seq, side) {
                    let (ex, ey) = (ox + x * cw + (2 * cw - side) / 2, oy + (ch - side) / 2);
                    if blend_rgba(&mut self.fb, self.w, self.clip, bmp, ex, ey) {
                        self.mark(ey, ey + side);
                    }
                    covered = x + span;
                }
                seq_idx += 1;
            }
            if x < covered {
                // Part of an emoji sequence drawn as one picture.
            } else if self.draw_special(c.ch, ox + x * cw, oy, cw, ch, fg, bg) {
                // Box and block characters are drawn to fit the cell.
            } else if c.ch as u32 >= 0x231A && UnicodeWidthChar::width(c.ch) == Some(2) && self.draw_emoji(c.ch, ox + x * cw, oy) {
                // A colour emoji bitmap.
            } else if let Some(&id) = ligatures.get(x).and_then(Option::as_ref) {
                self.glyph_id(id, style, ox + x * cw, oy, fg);
            } else if c.ch != ' ' && c.ch != '\0' {
                self.glyph(c.ch, style, ox + x * cw, oy, fg);
                // Combining marks have zero advance and negative xmin: they expect the pen at
                // the end of the base glyph.
                if c.comb[0] != '\0' {
                    let adv = self.fonts.glyph(c.ch, style).m.advance_width.round() as usize;
                    for &m in c.comb.iter().filter(|&&m| m != '\0') {
                        self.glyph(m, style, ox + x * cw + adv, oy, fg);
                    }
                }
            }
            if c.attrs & UNDERLINE != 0 {
                self.underline(c, ox + x * cw, oy, thick, fg);
            }
        }
        if cursor_row {
            let (cx0, u) = (ox + cursor_x * cw, self.unit());
            if !focused {
                // Hollow block so an inactive pane still shows where its cursor is.
                let cell_fg = mix_color(line[cursor_x].fg, def_bg(), UNFOCUSED_PCT);
                self.fill(cx0, oy, cw, u, cell_fg);
                self.fill(cx0, oy + ch - u, cw, u, cell_fg);
                self.fill(cx0, oy, u, ch, cell_fg);
                self.fill(cx0 + cw - u, oy, u, ch, cell_fg);
            } else if view.cursor_on {
                match g.cursor_shape {
                    CursorShape::Block => {}
                    CursorShape::Underline => self.fill(cx0, oy + ch - 2 * u, cw, 2 * u, theme().cursor_bar),
                    CursorShape::Bar => self.fill(cx0, oy, 2 * u, ch, theme().cursor_bar),
                }
            }
        }
        // Exit status / duration on the command line, if there is room.
        if let Some(text) = mark.filter(|m| m.out.is_some_and(|o| o == id + 1)).and_then(badge) {
            let n = text.chars().count();
            if n + 2 <= line.len() && line[line.len() - n - 2..].iter().all(|c| c.ch == ' ' && c.bg == def_bg()) {
                let color = if mark.is_some_and(failed) { theme().fail_text } else { theme().badge_ok };
                self.text(&text, ox + (line.len() - n - 1) * cw, oy, color);
            }
        }
        self.tmp = tmp;
        self.colors = cols;
        self.ligature_ids = ligatures;
        self.sequences = sequences;
        self.clip = [0, 0, self.w, self.h];
    }

    /// Find the command mark under the pointer on the Litty Rail, for its hover card.
    pub fn rail_tip(&self, g: &Grid, cursor: (f64, f64)) -> Option<RailTip> {
        let u = self.unit();
        let rw = 4 * u;
        if self.w < self.pad + rw || cursor.0 < self.w.saturating_sub(self.pad) as f64 {
            return None;
        }
        let (y0, y1) = (self.pad + self.bar_h, self.h.saturating_sub(self.pad));
        if y1 <= y0 {
            return None;
        }
        let hist = g.history_len();
        if hist == 0 {
            return None;
        }
        let th = y1 - y0;
        let total = hist + g.rows;
        let base = g.pushed.saturating_sub(hist as u64);
        let at = |line: u64| y0 + ((line.saturating_sub(base)) as usize * th / total).min(th - 1);
        let mut best: Option<(usize, RailTip)> = None;
        for m in &g.marks {
            let (line, text, color) = if m.end.is_none() && m.out.is_some() {
                let line = m.out.unwrap_or(m.start);
                (line, format!("▶ {} · running", rail_command(m)), theme().tab_running)
            } else if failed(m) {
                let detail = badge(m).unwrap_or_else(|| format!("exit {}", m.exit.unwrap_or(1)));
                (m.start, format!("✕ {} · {detail}", rail_command(m)), theme().tab_failed)
            } else {
                continue;
            };
            if line < base || line >= g.pushed + g.rows as u64 {
                continue;
            }
            let dist = (cursor.1 - (at(line) as f64 + u as f64)).abs();
            if dist <= (12 * u) as f64 && best.as_ref().is_none_or(|(d, _)| dist < *d as f64) {
                best = Some((dist as usize, RailTip { text, color, line }));
            }
        }
        best.map(|(_, tip)| tip)
    }

    /// Right rail: scroll position over the whole history, failed/running command ticks,
    /// find matches and the Litty Rail hover card.
    fn draw_rail(&mut self, g: &Grid, tip: Option<&RailTip>) {
        let u = self.unit();
        let rw = 4 * u;
        if self.w < self.pad + rw {
            return;
        }
        let rx = self.w - self.pad + self.pad.saturating_sub(rw) / 2;
        let (y0, y1) = (self.bar_h.min(self.h), self.h);
        let x1 = (rx + rw).min(self.w);
        let mut backup = std::mem::take(&mut self.backup);
        snapshot_rect(&self.fb, self.w, rx, y0, x1, y1, &mut backup);
        self.muted_marks = true;
        self.draw_rail_inner(g);
        self.muted_marks = false;
        if !rect_matches(&self.fb, self.w, rx, y0, x1, y1, &backup) {
            self.mark(y0, y1);
        }
        self.backup = backup;
        if let Some(tip) = tip {
            self.draw_rail_tip(g, tip);
        }
    }

    fn draw_rail_inner(&mut self, g: &Grid) {
        let u = self.unit();
        let rw = 4 * u;
        if self.w < self.pad + rw {
            return;
        }
        let rx = self.w - self.pad + self.pad.saturating_sub(rw) / 2;
        let (y0, y1) = (self.pad + self.bar_h, self.h.saturating_sub(self.pad));
        if y1 <= y0 {
            return;
        }
        let th = y1 - y0;
        self.fill(rx, self.bar_h, rw, self.h - self.bar_h, def_bg());
        let hist = g.history_len();
        if hist == 0 {
            return;
        }
        let total = hist + g.rows;
        let base = g.pushed.saturating_sub(hist as u64);
        let at = |line: u64| y0 + ((line.saturating_sub(base)) as usize * th / total).min(th - 1);
        self.fill(rx, y0, rw, th, theme().rail_track);
        for m in g.marks.iter().filter(|m| failed(m)) {
            if m.start >= base && m.start < g.pushed + g.rows as u64 {
                self.fill(rx, at(m.start), rw, (2 * u).min(th), theme().tab_failed);
            }
        }
        for m in g.marks.iter().filter(|m| m.end.is_none() && m.out.is_some()) {
            let line = m.out.unwrap_or(m.start);
            if line >= base && line < g.pushed + g.rows as u64 {
                self.fill(rx, at(line), rw, (3 * u).min(th), theme().tab_running);
            }
        }
        for &(id, ..) in g.matches.iter().filter(|m| m.0 + hist as u64 >= g.pushed) {
            self.fill(rx, at(id), rw, u, theme().match_tick);
        }
        let ty = y0 + (hist - g.scroll) * th / total;
        let len = (g.rows * th / total).max(12 * u).min(th);
        let color = if g.scroll > 0 { theme().accent } else { theme().rail_thumb };
        // Thumb is drawn inset so ticks stay visible on both sides.
        self.fill(rx + u, ty.min(y1 - len), rw - 2 * u, len, color);
    }

    fn draw_rail_tip(&mut self, g: &Grid, tip: &RailTip) {
        let (u, cw, ch) = (self.unit(), self.fonts.cell_w, self.fonts.cell_h);
        let rw = 4 * u;
        if self.w < self.pad + rw {
            return;
        }
        let rx = self.w - self.pad + self.pad.saturating_sub(rw) / 2;
        let (y0, y1) = (self.pad + self.bar_h, self.h.saturating_sub(self.pad));
        let hist = g.history_len();
        if hist == 0 || y1 <= y0 {
            return;
        }
        let total = hist + g.rows;
        let th = y1 - y0;
        let base = g.pushed.saturating_sub(hist as u64);
        let anchor = y0 + ((tip.line.saturating_sub(base)) as usize * th / total).min(th - 1);
        let max_chars = (rx.saturating_sub(self.pad + 8 * u) / cw).clamp(8, 56);
        self.tip_buf.clear();
        let count = tip.text.chars().count();
        if count <= max_chars {
            self.tip_buf.push_str(&tip.text);
        } else {
            self.tip_buf.extend(tip.text.chars().take(max_chars.saturating_sub(1)));
            self.tip_buf.push('…');
        }
        let bw = self.tip_buf.chars().count() * cw + 8 * u;
        let bh = ch + 4 * u;
        let bx = rx.saturating_sub(bw + 2 * u).max(self.pad);
        let by = anchor.saturating_sub(bh / 2).clamp(y0, y1.saturating_sub(bh).max(y0));
        self.clip = [0, 0, self.w, self.h];
        self.fill(bx, by, bw, bh, tip.color);
        self.fill(bx + u, by + u, bw.saturating_sub(2 * u), bh.saturating_sub(2 * u), theme().panel_bg);
        let label = std::mem::take(&mut self.tip_buf);
        self.text(&label, bx + 4 * u, by + 2 * u, theme().fg);
        self.tip_buf = label;
    }

    pub fn tab_bar_height(&self) -> usize {
        self.fonts.cell_h + 6 * self.unit()
    }

    /// Width of each tab and of the "+" button that follows the last tab.
    fn tab_widths(&self, n: usize) -> (usize, usize) {
        let plus = self.bar_h;
        ((self.w.saturating_sub(plus) / n.max(1)).min(26 * self.fonts.cell_w), plus)
    }

    /// What is under pixel `x` in the tab bar.
    pub fn tab_hit(&self, x: usize, n: usize) -> TabHit {
        let (tw, plus) = self.tab_widths(n);
        if tw == 0 {
            return TabHit::None;
        }
        let i = x / tw;
        if i < n {
            // The last two cells of a tab are its close button.
            if x % tw >= tw.saturating_sub(2 * self.fonts.cell_w) { TabHit::Close(i) } else { TabHit::Tab(i) }
        } else if x < n * tw + plus {
            TabHit::New
        } else {
            TabHit::None
        }
    }

    fn draw_tabs(&mut self, titles: &[String], statuses: &[TabStatus], active: usize, hover: TabHit, pulse: bool) {
        let theme_id = theme() as *const _ as usize;
        if let Some(c) = &self.tab_cache
            && c.active == active
            && c.hover == hover
            && c.pulse == pulse
            && c.w == self.w
            && c.bar_h == self.bar_h
            && c.theme == theme_id
            && c.tabs.as_slice() == titles
            && c.statuses.as_slice() == statuses
        {
            return;
        }
        let y1 = self.bar_h.min(self.h);
        let mut backup = std::mem::take(&mut self.backup);
        snapshot_rect(&self.fb, self.w, 0, 0, self.w, y1, &mut backup);
        self.muted_marks = true;
        self.draw_tabs_inner(titles, statuses, active, hover, pulse);
        self.muted_marks = false;
        if !rect_matches(&self.fb, self.w, 0, 0, self.w, y1, &backup) {
            self.mark(0, y1);
        }
        self.backup = backup;
        self.tab_cache = Some(TabCache {
            tabs: titles.to_vec(),
            statuses: statuses.to_vec(),
            active,
            hover,
            pulse,
            w: self.w,
            bar_h: self.bar_h,
            theme: theme_id,
        });
    }

    fn draw_tabs_inner(&mut self, titles: &[String], statuses: &[TabStatus], active: usize, hover: TabHit, pulse: bool) {
        let (u, cw, ch) = (self.unit(), self.fonts.cell_w, self.fonts.cell_h);
        let (tw, plus) = self.tab_widths(titles.len());
        self.fill(0, 0, self.w, self.bar_h, theme().bar_bg);
        let ty = (self.bar_h - ch) / 2;
        // Hover feedback: a subtle tint toward the foreground for inactive tabs and controls.
        let hover_bg = mix_color(theme().bar_bg, theme().fg, 88);
        for (i, title) in titles.iter().enumerate() {
            let x = i * tw;
            let on = i == active;
            let close_hover = hover == TabHit::Close(i);
            let status = statuses.get(i).copied().unwrap_or_default();
            let status_color = match status {
                TabStatus::Running => Some(theme().tab_running),
                TabStatus::Failed => Some(theme().tab_failed),
                TabStatus::Recording => Some(theme().tab_recording),
                TabStatus::Idle => None,
            };
            // Lit Pulse: recording gently breathes; running/failed stay bright and steady.
            let dimmed = status == TabStatus::Recording && !pulse;
            let line_color = match status_color {
                Some(c) if dimmed => mix_color(c, theme().bar_bg, 45),
                Some(c) => c,
                None => theme().accent,
            };
            if on {
                self.fill(x, 0, tw, self.bar_h, def_bg());
                self.fill(x, 0, tw, 2 * u, line_color);
            } else {
                if hover == TabHit::Tab(i) || close_hover {
                    self.fill(x, 0, tw, self.bar_h, hover_bg);
                }
                if status != TabStatus::Idle {
                    // Inactive status tabs keep a slim top line so states stay visible at a glance.
                    self.fill(x, 0, tw, 2 * u, line_color);
                }
            }
            let room = (tw / cw).saturating_sub(5).max(1);
            let label: String = if title.chars().count() > room {
                title.chars().take(room - 1).chain(['…']).collect()
            } else {
                title.clone()
            };
            let color = match status_color {
                Some(c) if dimmed => mix_color(c, theme().bar_bg, 55),
                Some(c) => c,
                None if on => theme().tab_text_active,
                None => theme().tab_text,
            };
            self.text(&label, x + 2 * cw, ty, color);
            // The close button is visible on the active tab too, and turns red under the pointer.
            let close_color = if close_hover {
                theme().tab_failed
            } else if on {
                theme().tab_text_active
            } else {
                theme().tab_text
            };
            self.text("×", x + tw.saturating_sub(2 * cw), ty, close_color);
        }
        let px = titles.len() * tw;
        let new_hover = hover == TabHit::New;
        if new_hover && px < self.w {
            self.fill(px, 0, plus.min(self.w - px), self.bar_h, hover_bg);
        }
        let plus_color = if new_hover { theme().tab_text_active } else { theme().tab_text };
        self.text("+", px + (plus.saturating_sub(cw)) / 2, ty, plus_color);
    }

    fn draw_find_bar(&mut self, g: &Grid, query: &str, rect: Rect) {
        let (u, cw, ch) = (self.unit(), self.fonts.cell_w, self.fonts.cell_h);
        let status = if g.matches.is_empty() {
            if query.is_empty() { String::new() } else { "no matches".into() }
        } else {
            format!("{}/{}", g.cur_match + 1, g.matches.len())
        };
        let label = format!("find: {query}|  {status}");
        let (bw, bh) = (label.chars().count() * cw + 8 * u, ch + 4 * u);
        let bx = (rect.x + rect.w / cw * cw).saturating_sub(2 * u + bw).max(rect.x);
        let by = rect.y;
        let (x0, y0, x1, y1) = (bx.min(self.w), by.min(self.h), (bx + bw).min(self.w), (by + bh).min(self.h));
        let mut backup = std::mem::take(&mut self.backup);
        snapshot_rect(&self.fb, self.w, x0, y0, x1, y1, &mut backup);
        self.muted_marks = true;
        self.fill(bx, by, bw, bh, theme().accent);
        self.fill(bx + u, by + u, bw - 2 * u, bh - 2 * u, theme().panel_bg);
        self.text(&label, bx + 4 * u, by + 2 * u, theme().fg);
        self.muted_marks = false;
        if !rect_matches(&self.fb, self.w, x0, y0, x1, y1, &backup) {
            self.mark(y0, y1);
        }
        self.backup = backup;
    }

    /// Draw `ch` as a colour emoji in the two cells at (x, y); false if the emoji font lacks it.
    fn draw_emoji(&mut self, ch: char, x: usize, y: usize) -> bool {
        let (cw, ch_px) = (self.fonts.cell_w, self.fonts.cell_h);
        let side = (2 * cw).min(ch_px);
        let Some(bmp) = self.fonts.emoji.bitmap(ch, side) else { return false };
        let (ex, ey) = (x + (2 * cw - side) / 2, y + (ch_px - side) / 2);
        if blend_rgba(&mut self.fb, self.w, self.clip, bmp, ex, ey) {
            self.mark(ey, ey + side);
        }
        true
    }

    /// Where the notice for `text` sits in `rect`: (x, y, width, height) in pixels.
    pub fn notice_box(&self, text: &str, rect: Rect) -> (usize, usize, usize, usize) {
        let (u, cw, ch) = (self.unit(), self.fonts.cell_w, self.fonts.cell_h);
        let fit = rect.w.saturating_sub(14 * u) / cw;
        let (bw, bh) = (text.chars().count().min(fit) * cw + 8 * u, ch + 4 * u);
        // Inside the rows of the grid (not its leftover pixels), so repainting the rows erases it.
        let bx = (rect.x + rect.w / cw * cw).saturating_sub(2 * u + bw).max(rect.x);
        let by = (rect.y + rect.h / ch * ch).saturating_sub(bh).max(rect.y);
        (bx, by, bw, bh)
    }

    fn draw_notice(&mut self, text: &str, rect: Rect, recording: bool) {
        let u = self.unit();
        let (bx, by, bw, bh) = self.notice_box(text, rect);
        let label: String = text.chars().take((bw - 8 * u) / self.fonts.cell_w).collect();
        let (x0, y0, x1, y1) = (bx.min(self.w), by.min(self.h), (bx + bw).min(self.w), (by + bh).min(self.h));
        let mut backup = std::mem::take(&mut self.backup);
        snapshot_rect(&self.fb, self.w, x0, y0, x1, y1, &mut backup);
        self.muted_marks = true;
        let border = if recording { theme().tab_recording } else { theme().tab_text };
        self.fill(bx, by, bw, bh, border);
        self.fill(bx + u, by + u, bw - 2 * u, bh - 2 * u, theme().panel_bg);
        self.text(&label, bx + 4 * u, by + 2 * u, theme().fg);
        self.muted_marks = false;
        if !rect_matches(&self.fb, self.w, x0, y0, x1, y1, &backup) {
            self.mark(y0, y1);
        }
        self.backup = backup;
    }

    /// A right-click menu opened at `at`: its box, and each item's (top, bottom) in pixels.
    /// Items titled "-" are separators.
    #[cfg_attr(target_os = "macos", allow(dead_code))]
    pub fn menu_layout(&self, items: &[&str], at: (usize, usize)) -> (Rect, Vec<(usize, usize)>) {
        let (u, cw, ch) = (self.unit(), self.fonts.cell_w, self.fonts.cell_h);
        let w = items.iter().map(|t| t.chars().count()).max().unwrap_or(0) * cw + 12 * u;
        let (mut y, mut rows) = (2 * u, Vec::new());
        for t in items {
            let h = if *t == "-" { 5 * u } else { ch + 3 * u };
            rows.push((y, y + h));
            y += h;
        }
        let h = y + 2 * u;
        // Kept inside the window.
        let x = at.0.min(self.w.saturating_sub(w));
        let y = at.1.min(self.h.saturating_sub(h));
        (Rect { x, y, w, h }, rows.into_iter().map(|(a, b)| (y + a, y + b)).collect())
    }

    /// Draw the menu; disabled items are dimmed and `hover` is highlighted.
    #[cfg_attr(target_os = "macos", allow(dead_code))]
    pub fn draw_menu(&mut self, items: &[(&str, bool)], at: (usize, usize), hover: Option<usize>) {
        let u = self.unit();
        let titles: Vec<&str> = items.iter().map(|i| i.0).collect();
        let (b, rows) = self.menu_layout(&titles, at);
        let (x0, y0, x1, y1) = (b.x.min(self.w), b.y.min(self.h), (b.x + b.w).min(self.w), (b.y + b.h).min(self.h));
        let mut backup = std::mem::take(&mut self.backup);
        snapshot_rect(&self.fb, self.w, x0, y0, x1, y1, &mut backup);
        self.muted_marks = true;
        self.fill(b.x, b.y, b.w, b.h, theme().divider);
        self.fill(b.x + u, b.y + u, b.w - 2 * u, b.h - 2 * u, theme().panel_bg);
        for (i, (&(title, enabled), &(y0, y1))) in items.iter().zip(&rows).enumerate() {
            if title == "-" {
                self.fill(b.x + 4 * u, (y0 + y1) / 2, b.w - 8 * u, u, theme().divider);
                continue;
            }
            if hover == Some(i) && enabled {
                self.fill(b.x + 2 * u, y0, b.w - 4 * u, y1 - y0, theme().sel_bg);
            }
            let color = if enabled { theme().fg } else { theme().tab_text };
            self.text(title, b.x + 6 * u, y0 + (y1 - y0 - self.fonts.cell_h) / 2, color);
        }
        self.muted_marks = false;
        if !rect_matches(&self.fb, self.w, x0, y0, x1, y1, &backup) {
            self.mark(y0, y1);
        }
        self.backup = backup;
    }

    /// The underline of one cell at (x, y), in its SGR 4:n style and SGR 58 colour.
    fn underline(&mut self, c: &Cell, x: usize, y: usize, thick: usize, fg: u32) {
        let (cw, ch) = (self.fonts.cell_w, self.fonts.cell_h);
        let color = c.underline_color(fg);
        let uy = (self.fonts.ascent as usize + 2).min(ch - thick);
        match (c.attrs & UL_STYLE) >> UL_SHIFT {
            // Double: two lines with a line's gap between them.
            1 => {
                let uy = uy.min(ch.saturating_sub(3 * thick));
                self.fill(x, y + uy, cw, thick, color);
                self.fill(x, y + uy + 2 * thick, cw, thick, color);
            }
            // Curly: one period of a wave per cell, so neighbouring cells join.
            2 => {
                let amp = (2 * thick).max(2);
                let uy = uy.min(ch.saturating_sub(thick + amp));
                for i in 0..cw {
                    let phase = std::f32::consts::TAU * (i as f32 + 0.5) / cw as f32;
                    let dy = ((1.0 - phase.cos()) / 2.0 * amp as f32).round() as usize;
                    self.fill(x + i, y + uy + dy, 1, thick, color);
                }
            }
            // Dotted: square dots, spaced by the screen column so they line up across cells.
            3 => {
                for i in (0..cw).filter(|i| (x + i) / thick % 2 == 0) {
                    self.fill(x + i, y + uy, 1, thick, color);
                }
            }
            // Dashed: one dash per cell with a gap at each edge.
            4 => self.fill(x + cw / 6, y + uy, cw - cw / 3, thick, color),
            _ => self.fill(x, y + uy, cw, thick, color),
        }
    }

    /// Draw a single line of text at pixel (x, y) using the monospace grid.
    fn text(&mut self, s: &str, x: usize, y: usize, color: u32) {
        let cw = self.fonts.cell_w;
        for (i, c) in s.chars().enumerate() {
            if c != ' ' {
                self.glyph(c, 0, x + i * cw, y, color);
            }
        }
    }

    /// For each cell, the glyph id chosen by shaping when a run of ASCII text (same style)
    /// contains adjacent symbol characters; other cells are None and use the normal path.
    fn shape_ligatures(&mut self, line: &[Cell], ids: &mut Vec<Option<u16>>) {
        ids.clear();
        ids.resize(line.len(), None);
        let is_ascii = |c: &Cell| (' '..='~').contains(&c.ch) && c.comb[0] == '\0';
        let mut x = 0;
        while x < line.len() {
            if !is_ascii(&line[x]) {
                x += 1;
                continue;
            }
            let style = line[x].attrs & (BOLD | ITALIC);
            let end = (x..line.len()).find(|&i| !is_ascii(&line[i]) || line[i].attrs & (BOLD | ITALIC) != style).unwrap_or(line.len());
            let run = &line[x..end];
            if run.windows(2).any(|w| is_symbol(w[0].ch) && is_symbol(w[1].ch)) {
                self.shape_text.clear();
                self.shape_text.extend(run.iter().map(|c| c.ch));
                let text = &self.shape_text;
                let cached = self.ligature_cache.get(&style).and_then(|m| m.get(text.as_str()));
                if let Some(shaped) = cached {
                    if let Some(shaped) = shaped {
                        for (i, id) in shaped.iter().enumerate() {
                            ids[x + i] = Some(*id);
                        }
                    }
                } else {
                    let shaped = self.fonts.shape(text, style);
                    if let Some(shaped) = &shaped {
                        for (i, id) in shaped.iter().enumerate() {
                            ids[x + i] = Some(*id);
                        }
                    }
                    let map = self.ligature_cache.entry(style).or_default();
                    if map.len() >= LIGATURE_CACHE_LIMIT {
                        map.clear();
                    }
                    map.insert(text.clone(), shaped);
                }
            }
            x = end;
        }
    }

    pub(crate) fn fill(&mut self, x: usize, y: usize, w: usize, h: usize, color: u32) {
        let x1 = (x + w).min(self.w);
        if x >= x1 {
            return;
        }
        for py in y..(y + h).min(self.h) {
            let line = &mut self.fb[py * self.w + x..py * self.w + x1];
            if line.iter().any(|&p| p != color) {
                line.fill(color);
                self.mark(py, py + 1);
            }
        }
    }

    fn glyph(&mut self, ch: char, style: u8, ox: usize, oy: usize, fg: u32) {
        let ascent = self.fonts.ascent;
        let g = self.fonts.glyph(ch, style);
        let (y0, h) = (oy as i32 + ascent - g.m.ymin - g.m.height as i32, g.m.height);
        if blend_glyph(&mut self.fb, self.w, self.clip, g, ox, oy, ascent, fg) {
            self.mark((y0.max(0) as usize).max(self.clip[1]), ((y0 + h as i32).max(0) as usize).min(self.clip[3]));
        }
    }

    /// Draw a glyph chosen by id (from a shaped run) instead of by character.
    fn glyph_id(&mut self, id: u16, style: u8, ox: usize, oy: usize, fg: u32) {
        let ascent = self.fonts.ascent;
        let g = self.fonts.glyph_by_id(id, style);
        let (y0, h) = (oy as i32 + ascent - g.m.ymin - g.m.height as i32, g.m.height);
        if blend_glyph(&mut self.fb, self.w, self.clip, g, ox, oy, ascent, fg) {
            self.mark((y0.max(0) as usize).max(self.clip[1]), ((y0 + h as i32).max(0) as usize).min(self.clip[3]));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chrome<'a>(rail: Option<&'a Grid>, titles: &'a [String], hover: TabHit) -> Chrome<'a> {
        Chrome {
            dividers: &[],
            rail,
            tabs: titles,
            statuses: &[],
            active: 0,
            tab_hover: hover,
            rail_tip: None,
            pulse: true,
            focused: None,
        }
    }

    fn frame(notices: &[&str]) -> Vec<u32> {
        let mut r = Renderer::new(28.0, 20);
        r.resize(800, 500);
        let rect = r.area();
        let (cols, rows) = r.grid_size(rect);
        let mut g = Grid::new(cols, rows);
        for n in notices {
            g.dirty.fill(true);
            r.draw_pane(&mut g, &PaneView { rect, focused: true, cursor_on: true, find: None, notice: Some(n), recording: false, focus_frame: false });
        }
        r.fb
    }

    #[test]
    fn emoji_sequences_are_found_without_moving_cells() {
        let mut g = Grid::new(30, 1);
        let mut vt = vte::Parser::new();
        // Flag, thumbs up + skin tone, family (man ZWJ woman ZWJ girl), then plain text.
        vt.advance(&mut g, "🇹🇭👍🏽👨\u{200d}👩\u{200d}👧x".as_bytes());
        let mut seqs = Vec::new();
        emoji_sequences(g.row(0), &mut seqs);
        let found: Vec<(usize, usize, usize)> = seqs.iter().map(|(x, span, s)| (*x, *span, s.chars().count())).collect();
        assert_eq!(found, [(0, 2, 2), (2, 4, 2), (6, 6, 5)]);
        assert_eq!(g.row(0)[12].ch, 'x', "cells keep the widths programs count");
        let mut e = crate::emoji::Emoji::default();
        if cfg!(target_os = "macos") || std::path::Path::new("/usr/share/fonts/truetype/noto/NotoColorEmoji.ttf").exists() {
            for (_, _, s) in &seqs {
                assert!(e.sequence(s, 40).is_some(), "no single glyph for {s:?}");
            }
        }
    }

    #[test]
    fn a_shorter_notice_leaves_nothing_of_the_longer_one() {
        let long = "0.3.2 · Enter: update on quit · Esc: skip";
        assert!(frame(&[long, "downloading 0.3.2…"]) == frame(&["downloading 0.3.2…"]));
    }

    #[test]
    fn scrolled_back_view_does_not_repaint_on_idle_frames() {
        let mut r = Renderer::new(28.0, 20);
        r.resize(400, 200);
        let rect = r.area();
        let (cols, rows) = r.grid_size(rect);
        let mut g = Grid::new(cols, rows);
        let mut p = vte::Parser::new();
        for i in 0..(rows * 3) {
            p.advance(&mut g, format!("line {i}\r\n").as_bytes());
        }
        g.scroll_view(10);
        g.dirty.fill(true);
        let view = PaneView { rect, focused: true, cursor_on: true, find: None, notice: None, recording: false, focus_frame: false };
        r.draw_pane(&mut g, &view);
        assert!(r.take_damage().is_some(), "the scroll change repaints the view");
        // A cursor blink redraw without any grid change must not touch the history rows.
        r.draw_pane(&mut g, &view);
        assert_eq!(r.take_damage(), None, "idle scrolled-back view must not repaint");
    }

    #[test]
    fn streaming_scroll_matches_a_full_repaint_and_only_repaints_a_few_rows() {
        let mut r = Renderer::new(28.0, 20);
        r.resize(400, 400);
        let rect = r.area();
        let (cols, rows) = r.grid_size(rect);
        assert!(rows >= 8, "need enough rows for the scroll test, got {rows}");
        let mut a = Grid::new(cols, rows);
        let mut b = Grid::new(cols, rows);
        let mut pa = vte::Parser::new();
        let mut pb = vte::Parser::new();
        let setup = "one\r\ntwo\r\nthree\r\nfour\r\nfive\r\nsix\r\nseven\r\neight\r\nnine\r\nten\r\neleven\r\ntwelve\r\n";
        pa.advance(&mut a, setup.as_bytes());
        pb.advance(&mut b, setup.as_bytes());
        let view = PaneView { rect, focused: true, cursor_on: true, find: None, notice: None, recording: false, focus_frame: false };
        r.draw_pane(&mut a, &view);
        r.take_damage();
        // Streaming output: scroll one line and print.
        let more = "alpha\r\n";
        pa.advance(&mut a, more.as_bytes());
        pb.advance(&mut b, more.as_bytes());
        r.painted_rows = 0;
        r.draw_pane(&mut a, &view);
        r.take_damage();
        assert!(r.painted_rows <= 3, "streaming repainted {} of {rows} rows", r.painted_rows);
        // The incremental framebuffer must match a fresh full render of the same terminal state.
        let mut r2 = Renderer::new(28.0, 20);
        r2.resize(400, 400);
        b.dirty.fill(true);
        r2.draw_pane(&mut b, &view);
        assert!(r.fb == r2.fb, "incremental scroll render differs from full repaint");
    }

    #[test]
    fn streaming_scroll_with_notice_matches_full_repaint() {
        let mut r = Renderer::new(28.0, 20);
        r.resize(400, 400);
        let rect = r.area();
        let (cols, rows) = r.grid_size(rect);
        let setup = "1\r\n2\r\n3\r\n4\r\n5\r\n6\r\n7\r\n8\r\n9\r\n10\r\n11\r\n12\r\n";
        let mut a = Grid::new(cols, rows);
        let mut b = Grid::new(cols, rows);
        let (mut pa, mut pb) = (vte::Parser::new(), vte::Parser::new());
        pa.advance(&mut a, setup.as_bytes());
        pb.advance(&mut b, setup.as_bytes());
        let view = PaneView { rect, focused: true, cursor_on: true, find: None, notice: Some("notice"), recording: false, focus_frame: false };
        r.draw_pane(&mut a, &view);
        r.take_damage();
        pa.advance(&mut a, b"alpha\r\nbeta\r\n");
        pb.advance(&mut b, b"alpha\r\nbeta\r\n");
        r.draw_pane(&mut a, &view);
        r.take_damage();
        let mut r2 = Renderer::new(28.0, 20);
        r2.resize(400, 400);
        b.dirty.fill(true);
        r2.draw_pane(&mut b, &view);
        assert!(r.fb == r2.fb, "notice residue after incremental scroll");
    }

    #[test]
    fn shaped_ligature_runs_are_cached() {
        let mut r = Renderer::new(28.0, 20);
        if !r.fonts.ligatures {
            return; // Maple Mono not installed
        }
        r.resize(400, 200);
        let rect = r.area();
        let (cols, rows) = r.grid_size(rect);
        let mut g = Grid::new(cols, rows);
        let mut p = vte::Parser::new();
        p.advance(&mut g, b"fn main() { a => b }");
        let view = PaneView { rect, focused: true, cursor_on: true, find: None, notice: None, recording: false, focus_frame: false };
        r.draw_pane(&mut g, &view);
        let entries: usize = r.ligature_cache.get(&0).map_or(0, |m| m.len());
        assert_eq!(entries, 1, "the symbol run should be shaped and cached once");
        // Repainting the same row uses the cache and leaves the same entry.
        g.dirty.fill(true);
        r.draw_pane(&mut g, &view);
        assert_eq!(r.ligature_cache.get(&0).map_or(0, |m| m.len()), entries);
    }

    #[test]
    fn identical_redraws_and_chrome_do_not_damage() {
        let mut r = Renderer::new(28.0, 20);
        r.resize(800, 500);
        let rect = r.area();
        let (cols, rows) = r.grid_size(rect);
        let mut g = Grid::new(cols, rows);
        let mut p = vte::Parser::new();
        p.advance(&mut g, b"hello world");
        let view = PaneView { rect, focused: true, cursor_on: true, find: None, notice: None, recording: false, focus_frame: false };
        r.draw_pane(&mut g, &view);
        r.take_damage();
        // Repainting identical cells (forced by the grid) must not report damage.
        g.dirty.fill(true);
        r.draw_pane(&mut g, &view);
        assert_eq!(r.take_damage(), None, "identical glyphs damaged the frame");

        // Cursor blink still repaints its row, then a repeat is a no-op.
        let off = PaneView { cursor_on: false, ..view };
        r.draw_pane(&mut g, &off);
        assert!(r.take_damage().is_some(), "cursor blink must repaint");
        r.draw_pane(&mut g, &off);
        assert_eq!(r.take_damage(), None);

        // Tab bar: unchanged chrome is a no-op, hover changes it, repeat hover is a no-op.
        r.bar_h = r.tab_bar_height();
        let titles = vec!["one".to_string(), "two".to_string()];
        r.draw_chrome(&chrome(None, &titles, TabHit::None));
        r.take_damage();
        r.draw_chrome(&chrome(None, &titles, TabHit::None));
        assert_eq!(r.take_damage(), None, "static tab bar damaged the frame");
        r.draw_chrome(&chrome(None, &titles, TabHit::Close(0)));
        assert!(r.take_damage().is_some(), "tab hover must repaint");
        r.draw_chrome(&chrome(None, &titles, TabHit::Close(0)));
        assert_eq!(r.take_damage(), None);
    }

    #[test]
    fn static_rail_does_not_damage() {
        let mut r = Renderer::new(28.0, 20);
        r.resize(400, 300);
        let rect = r.area();
        let (cols, rows) = r.grid_size(rect);
        let mut g = Grid::new(cols, rows);
        let mut p = vte::Parser::new();
        for i in 0..(rows * 3) {
            p.advance(&mut g, format!("line {i}\r\n").as_bytes());
        }
        r.draw_chrome(&chrome(Some(&g), &[], TabHit::None));
        r.take_damage();
        r.draw_chrome(&chrome(Some(&g), &[], TabHit::None));
        assert_eq!(r.take_damage(), None, "static rail damaged the frame");
    }

    #[test]
    fn colour_emoji_are_drawn_in_colour() {
        if !std::path::Path::new("/System/Library/Fonts/Apple Color Emoji.ttc").exists() {
            return; // only macOS ships the font at this path
        }
        let mut r = Renderer::new(28.0, 20);
        r.resize(400, 200);
        let rect = r.area();
        let (cols, rows) = r.grid_size(rect);
        let mut g = Grid::new(cols, rows);
        let mut p = vte::Parser::new();
        p.advance(&mut g, "a😀b🎉c".as_bytes());
        r.draw_pane(&mut g, &PaneView { rect, focused: true, cursor_on: false, find: None, notice: None, recording: false, focus_frame: false });
        // The default palette is blue-ish grey, so a strongly yellow/red pixel can only be emoji.
        let coloured = r.fb.iter().filter(|&&px| ((px >> 16) & 255) as i32 - (px & 255) as i32 > 100).count();
        assert!(coloured > 100, "only {coloured} coloured pixels");
        if let Ok(path) = std::env::var("DUMP_PPM") {
            let mut out = format!("P6\n{} {}\n255\n", r.w, r.h).into_bytes();
            out.extend(r.fb.iter().flat_map(|&px| [(px >> 16) as u8, (px >> 8) as u8, px as u8]));
            std::fs::write(path, out).unwrap();
        }
    }
    #[test]
    fn lit_pulse_tab_bar_colors_and_recording_pulse() {
        let mut r = Renderer::new(28.0, 20);
        r.resize(800, 300);
        r.bar_h = r.tab_bar_height();
        let titles = vec!["one".to_string(), "two".to_string()];
        let running = [TabStatus::Running, TabStatus::Idle];
        let mut c = chrome(None, &titles, TabHit::None);
        c.statuses = &running;
        r.draw_chrome(&c);
        assert_eq!(r.fb[0], theme().tab_running, "running tab uses the vivid running colour");
        r.take_damage();
        r.draw_chrome(&c);
        assert_eq!(r.take_damage(), None, "unchanged tab status must not repaint");

        let failed = [TabStatus::Failed, TabStatus::Idle];
        c.statuses = &failed;
        r.draw_chrome(&c);
        assert!(r.take_damage().is_some(), "status change must repaint");
        assert_eq!(r.fb[0], theme().tab_failed);

        let recording = [TabStatus::Recording, TabStatus::Idle];
        c.statuses = &recording;
        c.pulse = true;
        r.draw_chrome(&c);
        r.take_damage();
        let bright = r.fb[0];
        c.pulse = false;
        r.draw_chrome(&c);
        assert!(r.take_damage().is_some(), "recording pulse half must repaint");
        let dim = r.fb[0];
        assert_ne!(bright, dim, "recording pulse toggles the tab accent brightness");
    }

    #[test]
    fn litty_rail_hover_card_shows_failed_command_details() {
        let mut r = Renderer::new(28.0, 20);
        r.resize(600, 500);
        let rect = r.area();
        let (cols, rows) = r.grid_size(rect);
        let mut g = Grid::new(cols, rows);
        let mut p = vte::Parser::new();
        for i in 0..(rows * 3) {
            p.advance(&mut g, format!("line {i}\r\n").as_bytes());
        }
        p.advance(&mut g, b"\x1b]133;A\x07$ false\r\n\x1b]133;C;cmdline_url=false\x07out\r\n\x1b]133;D;2\x07");
        let tip = (r.pad + r.bar_h..r.h - r.pad)
            .find_map(|y| r.rail_tip(&g, (r.w as f64, y as f64)))
            .expect("hovering a failed-command rail tick shows a card");
        assert!(tip.text.contains("false"), "card names the command: {}", tip.text);
        assert!(tip.text.contains("exit 2"), "card shows the exit status: {}", tip.text);
        assert_eq!(tip.color, theme().tab_failed);

        let mut r2 = Renderer::new(28.0, 20);
        r2.resize(600, 500);
        let mut c = chrome(Some(&g), &[], TabHit::None);
        r2.draw_chrome(&c);
        r2.take_damage();
        c.rail_tip = Some(&tip);
        r2.draw_chrome(&c);
        assert!(r2.take_damage().is_some(), "hover card must repaint its rows");
    }

    #[test]
    fn focused_split_pane_gets_accent_glint_and_divider() {
        let mut r = Renderer::new(28.0, 20);
        r.resize(500, 400);
        let rect = r.area();
        let (cols, rows) = r.grid_size(rect);
        let mut g = Grid::new(cols, rows);
        let view = PaneView {
            rect,
            focused: true,
            cursor_on: true,
            find: None,
            notice: None,
            recording: false,
            focus_frame: true,
        };
        r.draw_pane(&mut g, &view);
        assert_eq!(r.fb[rect.y * r.w + rect.x], theme().accent, "focused split pane glint");

        let mut r2 = Renderer::new(28.0, 20);
        r2.resize(500, 400);
        let d = Rect { x: 200, y: 20, w: 6, h: 100 };
        let f = Rect { x: 0, y: 20, w: 200, h: 100 };
        let c = Chrome {
            dividers: &[d],
            rail: None,
            tabs: &[],
            statuses: &[],
            active: 0,
            tab_hover: TabHit::None,
            rail_tip: None,
            pulse: true,
            focused: Some(f),
        };
        r2.draw_chrome(&c);
        assert_eq!(r2.fb[50 * r2.w + (d.x + 2)], theme().accent, "divider touching the focused pane glows");
    }

}
