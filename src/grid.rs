use std::collections::VecDeque;
use std::time::{Duration, Instant};
use unicode_width::UnicodeWidthChar;
use vte::{Params, Perform};

pub const BOLD: u8 = 1;
pub const ITALIC: u8 = 2;
pub const UNDERLINE: u8 = 4;
/// Set on the last cell of a row whose text continues on the next row (soft wrap), so resizing
/// can re-join and re-wrap lines.
pub const WRAPPED: u8 = 8;
/// Underline style (SGR 4:n) when UNDERLINE is set: 0 single, 1 double, 2 curly, 3 dotted, 4 dashed.
pub const UL_STYLE: u8 = 0x70;
pub const UL_SHIFT: u8 = 4;
/// The cell's `ul` holds an underline colour (SGR 58); otherwise the underline takes the text colour.
pub const UL_COLOR: u8 = 0x80;

/// Kitty keyboard flags litty implements: disambiguate, event types, alternate keys, all keys as
/// escape codes, associated text.
const KBD_FLAGS: u8 = 31;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum CursorShape {
    Block,
    Underline,
    Bar,
}

/// A command block from shell integration (OSC 133): prompt, then output, then exit status.
/// Lines are absolute ids (see `Grid::pushed`).
#[derive(Clone, Debug)]
pub struct Mark {
    /// First line of the prompt.
    pub start: u64,
    /// First line of output; set when the command starts running.
    pub out: Option<u64>,
    /// Line where the next prompt began; set when the command finishes.
    pub end: Option<u64>,
    pub exit: Option<i32>,
    pub started: Option<Instant>,
    pub took: Option<Duration>,
    /// The command line, when the shell reports it (`OSC 133;C;cmdline_url=...`).
    pub command: Option<String>,
}

/// A slow command that just finished; taken by the app (Dock bounce, tray, notification).
#[derive(Clone, Debug, PartialEq)]
pub struct Finished {
    pub command: Option<String>,
    pub exit: i32,
    pub took: Duration,
}

/// Commands slower than this ask for attention if the window is in the background.
const LONG_COMMAND: Duration = Duration::from_secs(8);

/// `n` consecutive cells sharing one style. Colours use 24 bits, so the underline colour's red and
/// green ride in the top bytes of `fg` and `bg` and blue in `ul_b`: a Run stays 12 bytes.
#[derive(Clone, Copy, PartialEq)]
struct Run {
    n: u16,
    fg: u32,
    bg: u32,
    attrs: u8,
    ul_b: u8,
}

impl Run {
    fn of(c: &Cell) -> Run {
        let [r, g, b] = c.ul;
        Run { n: 1, fg: c.fg | (r as u32) << 24, bg: c.bg | (g as u32) << 24, attrs: c.attrs, ul_b: b }
    }

    /// (fg, bg, attrs, ul) as stored in a Cell.
    fn style(&self) -> (u32, u32, u8, [u8; 3]) {
        (self.fg & 0xffffff, self.bg & 0xffffff, self.attrs, [(self.fg >> 24) as u8, (self.bg >> 24) as u8, self.ul_b])
    }
}

/// A scrolled-off line stored as text plus style runs: ~10x smaller than a `Vec<Cell>`.
#[derive(Default)]
struct HLine {
    text: String,
    runs: Vec<Run>,
}

impl HLine {
    fn encode(&mut self, cells: &[Cell]) {
        self.text.clear();
        self.runs.clear();
        for c in cells {
            if c.ch != '\0' {
                self.text.push(c.ch);
                self.text.extend(c.comb.iter().filter(|&&m| m != '\0'));
            }
            let run = Run::of(c);
            match self.runs.last_mut() {
                Some(r) if Run { n: r.n, ..run } == *r => r.n += 1,
                _ => self.runs.push(run),
            }
        }
    }

    fn decode(&self, out: &mut Vec<Cell>) {
        let mut styles = self.runs.iter().flat_map(|r| std::iter::repeat_n(r.style(), r.n as usize));
        let mut base = None;
        for ch in self.text.chars() {
            if ch.width() == Some(0) {
                if let Some(cell) = base.and_then(|i| out.get_mut(i)) {
                    let cell: &mut Cell = cell;
                    if let Some(slot) = cell.comb.iter_mut().find(|s| **s == '\0') {
                        *slot = ch;
                    }
                }
                continue;
            }
            let (fg, bg, attrs, ul) = styles.next().unwrap_or((def_fg(), def_bg(), 0, [0; 3]));
            base = Some(out.len());
            out.push(Cell { ch, comb: ['\0'; 2], fg, bg, attrs, ul });
            if ch.width() == Some(2) {
                let (fg, bg, attrs, ul) = styles.next().unwrap_or((def_fg(), def_bg(), 0, [0; 3]));
                out.push(Cell { ch: '\0', comb: ['\0'; 2], fg, bg, attrs, ul });
            }
        }
    }
}

// Tokyo Night palette.

/// The cursor shape and blinking chosen in the config file (a steady block by default).
pub(crate) fn default_cursor() -> (CursorShape, bool) {
    let c = crate::config::get();
    (
        match c.cursor {
            1 => CursorShape::Underline,
            2 => CursorShape::Bar,
            _ => CursorShape::Block,
        },
        c.cursor_blink,
    )
}

pub fn def_fg() -> u32 {
    crate::theme::theme().fg
}

pub fn def_bg() -> u32 {
    crate::theme::theme().bg
}

pub fn ansi() -> &'static [u32; 16] {
    &crate::theme::theme().ansi
}

fn xterm256(n: u8) -> u32 {
    match n {
        0..=15 => ansi()[n as usize],
        16..=231 => {
            let i = n - 16;
            let f = |v: u8| if v == 0 { 0 } else { 55 + v as u32 * 40 };
            (f(i / 36) << 16) | (f(i / 6 % 6) << 8) | f(i % 6)
        }
        _ => {
            let v = 8 + (n - 232) as u32 * 10;
            (v << 16) | (v << 8) | v
        }
    }
}

/// Base char plus up to two combining marks (Thai vowels/tone marks). `'\0'` is the spacer
/// half of a double-width char.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Cell {
    pub ch: char,
    pub comb: [char; 2],
    pub fg: u32,
    pub bg: u32,
    pub attrs: u8,
    /// Underline colour as RGB bytes when `attrs` has UL_COLOR (fits in padding: a Cell stays 24 bytes).
    pub ul: [u8; 3],
}

impl Cell {
    fn blank(fg: u32, bg: u32) -> Self {
        Cell { ch: ' ', comb: ['\0'; 2], fg, bg, attrs: 0, ul: [0; 3] }
    }

    /// The underline colour: SGR 58 if set, else `fg` (the drawn text colour).
    pub fn underline_color(&self, fg: u32) -> u32 {
        if self.attrs & UL_COLOR == 0 { fg } else { u32::from_be_bytes([0, self.ul[0], self.ul[1], self.ul[2]]) }
    }
}

pub struct Grid {
    pub cols: usize,
    pub rows: usize,
    pub cells: Vec<Cell>,
    pub cx: usize,
    pub cy: usize,
    pub dirty: Vec<bool>,
    pub cursor_visible: bool,
    pub cursor_shape: CursorShape,
    pub cursor_blink: bool,
    /// Renderer bookkeeping for incremental drawing of this grid.
    pub drawn_cursor_row: usize,
    pub drawn_scroll: usize,
    /// Whole-screen lines scrolled up since the last draw, for shifting framebuffer rows.
    pub scroll_shift: usize,
    /// The cursor as last painted: (row, col, shape, focused), or None when not visible.
    pub drawn_cursor: Option<(usize, usize, CursorShape, bool)>,
    pub app_cursor: bool,
    pub bracketed_paste: bool,
    /// Mode 1004: report focus in/out to the application.
    pub focus_events: bool,
    /// Mode 2026: when the application began a synchronized update (the renderer holds the frame).
    pub sync_since: Option<std::time::Instant>,
    /// Bytes the terminal must answer back to the application (DSR, DA).
    pub reply: Vec<u8>,
    /// Pending window title from OSC 0/2, taken by the renderer.
    pub title: Option<String>,
    /// Last window title (OSC 0/2) and the shorter tab title (OSC 0/1, else the window title).
    pub win_title: String,
    pub tab_title: String,
    icon_title_seen: bool,
    /// Working directory reported by the shell (OSC 7), used for new tabs.
    pub cwd: Option<String>,
    /// Pending clipboard contents from OSC 52, taken by the app.
    pub clip: Option<Vec<u8>>,
    /// 0 = off, 1 = press/release (1000), 2 = drag (1002), 3 = any motion (1003).
    pub mouse: u8,
    pub mouse_sgr: bool,
    pub in_alt: bool,
    /// Tab stops by column (every 8 columns until a program sets its own with HTS / TBC).
    tabs: Vec<bool>,
    /// Kitty keyboard protocol flags, a stack per screen (main, alternate); the base entry stays.
    kbd: [Vec<u8>; 2],
    /// Lines scrolled back from the live screen (0 = live).
    pub scroll: usize,
    /// Total lines ever pushed to history; gives lines a stable absolute id.
    pub pushed: u64,
    /// Selection as (anchor, head), each (absolute line id, column).
    pub sel: Option<((u64, usize), (u64, usize))>,
    history: VecDeque<HLine>,
    pub marks: VecDeque<Mark>,
    /// Find results, sorted: (absolute line id, start column, length in cells).
    pub matches: Vec<(u64, usize, usize)>,
    pub cur_match: usize,
    /// Set when a long command finishes; taken by the app.
    pub finished: Option<Finished>,
    /// Images (Kitty graphics protocol) and where they are shown.
    pub graphics: crate::graphics::Graphics,
    /// Cell size in pixels, for placing images at their natural size (set by the window).
    pub cell_px: (usize, usize),
    /// A notification a program asked for (OSC 9 or OSC 777): (title, body); taken by the app.
    pub alert: Option<(String, String)>,
    /// Progress a program reports (OSC 9;4): (state 1 normal / 2 error / 3 busy / 4 paused, percent).
    pub progress: Option<(u8, u8)>,
    pen_fg: u32,
    pen_bg: u32,
    pen_rev: bool,
    pen_attrs: u8,
    pen_ul: [u8; 3],
    /// The last printed character, for REP (CSI b).
    last_char: Option<char>,
    top: usize,
    bot: usize,
    saved: (usize, usize),
    /// Pen and origin mode saved with the cursor (DECSC): fg, bg, reverse, attrs, underline colour.
    saved_pen: (u32, u32, bool, u8, [u8; 3], bool),
    /// DECAWM: printing past the last column wraps (on) or overwrites the last column (off).
    autowrap: bool,
    /// DECOM: cursor addressing is relative to the scroll region.
    origin: bool,
    /// IRM: printed characters push the rest of the line right.
    insert: bool,
    /// DECSCNM: the whole screen is drawn in reverse video.
    pub reverse_screen: bool,
    /// G0 and G1 are DEC Special Graphics (line drawing) instead of ASCII; `shift_out` selects G1.
    line_drawing: [bool; 2],
    shift_out: bool,
    saved_charset: ([bool; 2], bool),
    alt_cells: Vec<Cell>,
    /// Ring-buffer origin: logical row `y` lives at physical row `(off + y) % rows`, so
    /// scrolling the whole screen only moves this offset instead of the cells.
    off: usize,
    alt_off: usize,
}

impl Grid {
    /// Answer a colour query: `OSC <what>;rgb:RRRR/GGGG/BBBB`, ended like the request was.
    fn osc_color_reply(&mut self, what: &str, color: u32, bell: bool) {
        let (r, g, b) = ((color >> 16) & 255, (color >> 8) & 255, color & 255);
        let end = if bell { "\x07" } else { "\x1b\\" };
        self.reply.extend(format!("\x1b]{what};rgb:{:04x}/{:04x}/{:04x}{end}", r * 257, g * 257, b * 257).bytes());
    }

    pub fn new(cols: usize, rows: usize) -> Self {
        let blank = Cell::blank(def_fg(), def_bg());
        Grid {
            cols,
            rows,
            cells: vec![blank; cols * rows],
            cx: 0,
            cy: 0,
            dirty: vec![true; rows],
            cursor_visible: true,
            cursor_shape: default_cursor().0,
            cursor_blink: default_cursor().1,
            drawn_cursor_row: 0,
            drawn_scroll: 0,
            scroll_shift: 0,
            drawn_cursor: None,
            app_cursor: false,
            bracketed_paste: false,
            focus_events: false,
            sync_since: None,
            reply: Vec::new(),
            title: None,
            win_title: String::new(),
            tab_title: String::new(),
            icon_title_seen: false,
            cwd: None,
            clip: None,
            mouse: 0,
            mouse_sgr: false,
            in_alt: false,
            kbd: [vec![0], vec![0]],
            tabs: default_tabs(cols),
            scroll: 0,
            pushed: 0,
            sel: None,
            history: VecDeque::new(),
            marks: VecDeque::new(),
            matches: Vec::new(),
            cur_match: 0,
            finished: None,
            alert: None,
            progress: None,
            graphics: Default::default(),
            cell_px: (10, 20),
            pen_fg: def_fg(),
            pen_bg: def_bg(),
            pen_rev: false,
            pen_attrs: 0,
            pen_ul: [0; 3],
            last_char: None,
            top: 0,
            bot: rows,
            saved: (0, 0),
            saved_pen: (def_fg(), def_bg(), false, 0, [0; 3], false),
            autowrap: true,
            origin: false,
            insert: false,
            reverse_screen: false,
            line_drawing: [false; 2],
            shift_out: false,
            saved_charset: ([false; 2], false),
            alt_cells: vec![blank; cols * rows],
            off: 0,
            alt_off: 0,
        }
    }

    pub fn resize(&mut self, cols: usize, rows: usize) {
        // The window system often repeats Resized with an unchanged size; nothing to do then.
        self.scroll_shift = 0;
        self.drawn_cursor = None;
        if (cols, rows) == (self.cols, self.rows) {
            self.dirty.fill(true);
            return;
        }
        let old = self.tabs.len();
        self.tabs.resize(cols, false);
        for x in old..cols {
            self.tabs[x] = x % 8 == 0;
        }
        if !self.in_alt {
            self.reflow(cols, rows);
            return;
        }
        let blank = Cell::blank(def_fg(), def_bg());
        let (old_cols, old_rows) = (self.cols, self.rows);
        // Both screens are resized, so the main screen survives a resize while in the alternate one.
        let copy = |src: &[Cell], off: usize| {
            let mut out = vec![blank; cols * rows];
            for y in 0..rows.min(old_rows) {
                let r = (off + y) % old_rows;
                let n = cols.min(old_cols);
                out[y * cols..y * cols + n].copy_from_slice(&src[r * old_cols..r * old_cols + n]);
            }
            out
        };
        self.cells = copy(&self.cells, self.off);
        self.alt_cells = copy(&self.alt_cells, self.alt_off);
        (self.off, self.alt_off) = (0, 0);
        self.cols = cols;
        self.rows = rows;
        self.top = 0;
        self.bot = rows;
        self.cx = self.cx.min(cols - 1);
        self.cy = self.cy.min(rows - 1);
        self.dirty = vec![true; rows];
        self.scroll = self.scroll.min(self.history.len());
    }

    /// Resize the main screen, re-joining soft-wrapped lines and wrapping them to the new width
    /// while keeping the cursor on the same text. Rows that no longer fit at the top move into
    /// scrollback (scrollback itself is not re-wrapped). Marks are remapped to the new rows.
    fn reflow(&mut self, cols: usize, rows: usize) {
        let blank = Cell::blank(def_fg(), def_bg());
        let is_blank = |c: &Cell| c.ch == ' ' && c.bg == def_bg() && c.attrs & UNDERLINE == 0;
        let (old_cols, old_rows) = (self.cols, self.rows);
        let pushed_old = self.pushed;
        let pending = self.cx >= old_cols;
        let cx = self.cx.min(old_cols);

        // Rows in use: up to the last non-blank row or the cursor row.
        let used = (0..old_rows)
            .rev()
            .find(|&y| self.row(y).iter().any(|c| !is_blank(c)))
            .map_or(0, |y| y + 1)
            .max(self.cy + 1);

        let mut out: Vec<Vec<Cell>> = Vec::new();
        let mut row_map = vec![0usize; old_rows];
        let mut cursor = (0usize, 0usize);
        let mut y = 0;
        while y < used {
            let start_y = y;
            let mut cells: Vec<Cell> = Vec::new();
            loop {
                let row = self.row(y);
                cells.extend_from_slice(row);
                let wrapped = row[old_cols - 1].attrs & WRAPPED != 0;
                y += 1;
                if !wrapped || y >= used {
                    break;
                }
            }
            for c in &mut cells {
                c.attrs &= !WRAPPED;
            }
            let cursor_here = (start_y..y).contains(&self.cy);
            let cursor_offset = (self.cy.saturating_sub(start_y)) * old_cols + cx;
            let mut keep = cells.iter().rposition(|c| !is_blank(c)).map_or(0, |i| i + 1);
            if cursor_here {
                keep = keep.max(if pending { cursor_offset } else { cursor_offset + 1 });
            }
            let base = out.len();
            let mut cur: Vec<Cell> = Vec::with_capacity(cols);
            for i in 0..keep {
                let cell = cells[i];
                let wide_base = cell.ch != '\0' && cells.get(i + 1).is_some_and(|n| n.ch == '\0');
                let need = if wide_base { 2 } else { 1 };
                if cur.len() + need > cols && !cur.is_empty() {
                    cur.resize(cols, blank);
                    cur[cols - 1].attrs |= WRAPPED;
                    out.push(std::mem::replace(&mut cur, Vec::with_capacity(cols)));
                }
                if cursor_here && !pending && i == cursor_offset {
                    cursor = (out.len(), cur.len());
                }
                cur.push(cell);
                if cursor_here && pending && i + 1 == cursor_offset {
                    cursor = (out.len(), cur.len());
                }
            }
            cur.resize(cols, blank);
            out.push(cur);
            let line_rows = out.len() - base;
            for r in start_y..y {
                row_map[r] = base + ((r - start_y) * old_cols / cols).min(line_rows - 1);
            }
        }
        let total = out.len();
        // Where a new-row index falls for old rows past the used area.
        let remap = |id: u64| -> u64 {
            if id < pushed_old {
                return id;
            }
            let r = (id - pushed_old) as usize;
            pushed_old + if r < used { row_map[r] as u64 } else { (total + r - used) as u64 }
        };
        for m in self.marks.iter_mut().filter(|m| m.start >= pushed_old) {
            m.start = remap(m.start);
            m.out = m.out.map(remap);
            m.end = m.end.map(remap);
        }
        for p in self.graphics.placements.iter_mut().filter(|p| !p.alt) {
            p.line = remap(p.line);
        }

        // Keep the cursor on screen: rows above overflow into scrollback.
        let drop = total.saturating_sub(rows).min(cursor.0);
        for row in &out[..drop] {
            Self::push_line(&mut self.history, &mut self.pushed, &mut self.marks, &mut self.scroll, row);
        }
        self.forget_old_images();
        let mut cells = Vec::with_capacity(cols * rows);
        for r in drop..drop + rows {
            match out.get(r) {
                Some(row) => cells.extend_from_slice(row),
                None => cells.resize(cells.len() + cols, blank),
            }
        }
        self.cells = cells;
        self.alt_cells = vec![blank; cols * rows];
        (self.off, self.alt_off) = (0, 0);
        (self.cols, self.rows) = (cols, rows);
        (self.top, self.bot) = (0, rows);
        self.cy = (cursor.0 - drop).min(rows - 1);
        self.cx = cursor.1.min(cols);
        self.saved = (self.saved.0.min(cols - 1), self.saved.1.min(rows - 1));
        self.sel = None;
        self.matches.clear();
        self.dirty = vec![true; rows];
        self.scroll = self.scroll.min(self.history.len());
    }

    /// Index into `cells` of logical (row, col).
    fn at(&self, y: usize, x: usize) -> usize {
        let mut r = self.off + y;
        if r >= self.rows {
            r -= self.rows;
        }
        r * self.cols + x
    }

    pub fn row(&self, y: usize) -> &[Cell] {
        let i = self.at(y, 0);
        &self.cells[i..i + self.cols]
    }

    fn push_history(&mut self, r: usize) {
        let i = self.at(r, 0);
        let row = &self.cells[i..i + self.cols];
        Self::push_line(&mut self.history, &mut self.pushed, &mut self.marks, &mut self.scroll, row);
        self.forget_old_images();
    }

    /// Images on lines that have left scrollback go with them.
    fn forget_old_images(&mut self) {
        if !self.graphics.placements.is_empty() {
            self.graphics.forget_before(self.pushed - self.history.len() as u64);
        }
    }

    /// A Kitty graphics command (APC `G…`): store the image, show it at the cursor, reply.
    pub fn apc(&mut self, payload: &[u8]) {
        let Some(out) = self.graphics.command(payload) else { return };
        if let Some(reply) = out.reply {
            self.reply.extend(reply.as_bytes());
        }
        let Some((image, keys)) = out.place else { return };
        self.cx = self.cx.min(self.cols - 1);
        let line = self.pushed + self.cy as u64;
        let (cols, rows) = self.graphics.place(image, &keys, line, self.cx, self.cell_px, self.in_alt);
        let first = self.cy;
        if !keys.no_move {
            // Like kitty: the cursor ends after the image's last column, on its last row.
            for _ in 1..rows {
                self.newline();
            }
            self.cx = (self.cx + cols).min(self.cols);
        }
        for y in first.saturating_sub(rows)..self.rows {
            self.dirty[y] = true;
        }
    }

    /// Append `row` to scrollback (associated fn so callers can borrow `cells` at the same time).
    fn push_line(history: &mut VecDeque<HLine>, pushed: &mut u64, marks: &mut VecDeque<Mark>, scroll: &mut usize, row: &[Cell]) {
        // Drop trailing blanks so history stays small for typical short lines.
        let len = row.iter().rposition(|x| !(x.ch == ' ' && x.bg == def_bg() && x.attrs & UNDERLINE == 0)).map_or(0, |i| i + 1);
        // At capacity, recycle the evicted line's allocation.
        let cap = crate::config::get().scrollback;
        let mut line = if history.len() >= cap { history.pop_front().unwrap_or_default() } else { HLine::default() };
        line.encode(&row[..len]);
        history.push_back(line);
        while history.len() > cap {
            history.pop_front();
        }
        *pushed += 1;
        let base = *pushed - history.len() as u64;
        while marks.front().is_some_and(|m| m.start < base) {
            marks.pop_front();
        }
        if *scroll > 0 {
            *scroll = (*scroll + 1).min(history.len());
        }
    }

    pub fn history_len(&self) -> usize {
        self.history.len()
    }

    /// Scroll the view back into history (`delta > 0`) or toward the live screen.
    pub fn scroll_view(&mut self, delta: isize) {
        let max = if self.in_alt { 0 } else { self.history.len() };
        self.scroll = (self.scroll as isize + delta).clamp(0, max as isize) as usize;
    }

    /// Row `y` of the visible view, which mixes history and live rows while scrolled back.
    pub fn view_row<'a>(&'a self, y: usize, buf: &'a mut Vec<Cell>) -> &'a [Cell] {
        let h = self.history.len();
        let v = h - self.scroll + y;
        if v >= h {
            return self.row(v - h);
        }
        buf.clear();
        self.history[v].decode(buf);
        buf.truncate(self.cols);
        buf.resize(self.cols, Cell::blank(def_fg(), def_bg()));
        buf
    }

    /// Absolute id of visible row `y`.
    pub fn abs_row(&self, y: usize) -> u64 {
        self.pushed - self.scroll as u64 + y as u64
    }

    /// Selected column range `[start, end)` on visible row `y`.
    pub fn sel_cols(&self, y: usize) -> Option<(usize, usize)> {
        let (a, b) = self.sel?;
        let (a, b) = if a <= b { (a, b) } else { (b, a) };
        let id = self.abs_row(y);
        if id < a.0 || id > b.0 {
            return None;
        }
        Some((if id == a.0 { a.1 } else { 0 }, if id == b.0 { b.1 + 1 } else { self.cols }))
    }

    /// Cells of the line with absolute id `id`, if it is still in history or on screen.
    /// History lines are decoded into `buf` and may be shorter than `cols`.
    pub fn abs_line<'a>(&'a self, id: u64, buf: &'a mut Vec<Cell>) -> Option<&'a [Cell]> {
        let base = self.pushed - self.history.len() as u64;
        if id < base {
            None
        } else if id < self.pushed {
            buf.clear();
            self.history[(id - base) as usize].decode(buf);
            Some(buf)
        } else if ((id - self.pushed) as usize) < self.rows {
            Some(self.row((id - self.pushed) as usize))
        } else {
            None
        }
    }

    pub fn selection_text(&self) -> Option<String> {
        let (a, b) = self.sel?;
        let (a, b) = if a <= b { (a, b) } else { (b, a) };
        let mut out = String::new();
        let mut buf = Vec::new();
        let mut joined = false;
        for id in a.0..=b.0 {
            let Some(line) = self.abs_line(id, &mut buf) else { continue };
            let wraps = line.last().is_some_and(|c| c.attrs & WRAPPED != 0);
            let (start, end) = (if id == a.0 { a.1 } else { 0 }, if id == b.0 { b.1 + 1 } else { usize::MAX });
            let mut text = String::new();
            for c in line.iter().take(end).skip(start).filter(|c| c.ch != '\0') {
                text.push(c.ch);
                text.extend(c.comb.iter().filter(|&&m| m != '\0'));
            }
            if id > a.0 && !joined {
                out.push('\n');
            }
            // A soft-wrapped row continues on the next one: keep its spaces and join without a newline.
            out.push_str(if wraps { &text } else { text.trim_end_matches(' ') });
            joined = wraps;
        }
        Some(out)
    }

    /// When the command that is still running (OSC 133 C without D yet) started.
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    pub fn running_since(&self) -> Option<Instant> {
        self.marks.back().filter(|m| m.end.is_none()).and_then(|m| m.started)
    }

    /// Whether the most recently completed command exited non-zero.
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    pub fn last_command_failed(&self) -> bool {
        self.marks.iter().rev().find(|m| m.end.is_some()).is_some_and(|m| m.exit != Some(0))
    }

    /// The progress bar is drawn over the top row: repaint it when the bar changes.
    fn set_progress(&mut self, p: Option<(u8, u8)>) {
        if self.progress != p {
            self.progress = p;
            self.dirty[0] = true;
        }
    }

    /// Handle OSC 133 semantic prompt marks: A = prompt start, C = command start, D = finished.
    fn semantic_prompt(&mut self, kind: &[u8], rest: &[&[u8]]) {
        let line = self.pushed + self.cy as u64;
        match kind {
            b"A" => {
                // Back at the prompt: a progress bar the program left behind is over.
                self.set_progress(None);
                self.marks.push_back(Mark { start: line, out: None, end: None, exit: None, started: None, took: None, command: None });
            }
            b"C" => {
                if let Some(m) = self.marks.back_mut().filter(|m| m.out.is_none()) {
                    (m.out, m.started) = (Some(line), Some(Instant::now()));
                    m.command = rest.iter().find_map(|p| p.strip_prefix(b"cmdline_url=")).map(percent_decode).filter(|c| !c.is_empty());
                }
            }
            b"D" => match self.marks.back_mut() {
                // A prompt that never ran a command (empty Enter): drop it.
                Some(m) if m.out.is_none() => {
                    self.marks.pop_back();
                }
                Some(m) if m.end.is_none() => {
                    m.end = Some(line);
                    m.exit = Some(rest.first().and_then(|c| std::str::from_utf8(c).ok()?.parse().ok()).unwrap_or(0));
                    m.took = m.started.map(|t| t.elapsed());
                    if let Some(took) = m.took.filter(|&t| t >= LONG_COMMAND) {
                        self.finished = Some(Finished { command: m.command.clone(), exit: m.exit.unwrap_or(0), took });
                    }
                    self.dirty.fill(true);
                }
                _ => {}
            },
            _ => {}
        }
    }

    /// Search history and screen for `query` (case-insensitive unless it has an uppercase letter).
    pub fn find_all(&mut self, query: &str) {
        const MAX: usize = 10_000;
        self.matches.clear();
        self.cur_match = 0;
        if query.is_empty() {
            return;
        }
        let smart_case = query.chars().any(char::is_uppercase);
        let fold = |c: char| if smart_case { c } else { c.to_lowercase().next().unwrap_or(c) };
        let q: Vec<char> = query.chars().map(fold).collect();
        let mut found = Vec::new();
        let mut buf = Vec::new();
        for id in self.pushed - self.history.len() as u64..self.pushed + self.rows as u64 {
            let Some(line) = self.abs_line(id, &mut buf) else { continue };
            let text: Vec<(usize, char)> = line.iter().enumerate().filter(|(_, c)| c.ch != '\0').map(|(x, c)| (x, fold(c.ch))).collect();
            let mut i = 0;
            while i + q.len() <= text.len() && found.len() < MAX {
                if text[i..i + q.len()].iter().map(|t| t.1).eq(q.iter().copied()) {
                    let (start, end) = (text[i].0, text[i + q.len() - 1].0);
                    found.push((id, start, end - start + 1));
                    i += q.len();
                } else {
                    i += 1;
                }
            }
        }
        self.matches = found;
        // Start at the match nearest the bottom, like most find bars.
        self.cur_match = self.matches.len().saturating_sub(1);
    }

    /// Matches on absolute line `id`.
    pub fn row_matches(&self, id: u64) -> &[(u64, usize, usize)] {
        let a = self.matches.partition_point(|m| m.0 < id);
        let b = self.matches.partition_point(|m| m.0 <= id);
        &self.matches[a..b]
    }

    /// Scroll so absolute line `id` is the top row of the view (or as close as possible).
    pub fn scroll_top_to(&mut self, id: u64) {
        let want = self.pushed.saturating_sub(id) as usize;
        self.scroll = want.min(if self.in_alt { 0 } else { self.history.len() });
    }

    /// Scroll so absolute line `id` is near the middle of the view.
    pub fn scroll_to(&mut self, id: u64) {
        self.scroll_top_to(id.saturating_sub(self.rows as u64 / 2));
    }

    /// The http(s) URL under visible cell (`x`, `y`), if any.
    pub fn url_at(&self, y: usize, x: usize) -> Option<String> {
        let mut buf = Vec::new();
        let cells = self.view_row(y, &mut buf);
        let text: Vec<(usize, char)> = cells.iter().enumerate().filter(|(_, c)| c.ch != '\0').map(|(i, c)| (i, c.ch)).collect();
        let k = text.iter().rposition(|t| t.0 <= x)?;
        let delim = |c: char| c.is_whitespace() || "\"'<>()[]{}`|".contains(c);
        if delim(text[k].1) {
            return None;
        }
        let s = (0..k).rev().find(|&i| delim(text[i].1)).map_or(0, |i| i + 1);
        let e = (k..text.len()).find(|&i| delim(text[i].1)).unwrap_or(text.len());
        let url: String = text[s..e].iter().map(|t| t.1).collect();
        let url = url.trim_end_matches(['.', ',', ';', ':', '!', '?']);
        (url.starts_with("http://") || url.starts_with("https://")).then(|| url.to_string())
    }

    /// Cmd+K: wipe screen, scrollback and command blocks.
    /// The theme changed from `old` to `new`: default and ANSI colours are mapped over everywhere
    /// (screen, alternate screen, scrollback, pen). Other colours are kept.
    pub fn recolor(&mut self, old: &crate::theme::Theme, new: &crate::theme::Theme) {
        let map = |c: u32| {
            let rgb = c & 0xffffff;
            let to = if rgb == old.fg {
                new.fg
            } else if rgb == old.bg {
                new.bg
            } else {
                old.ansi.iter().position(|&a| a == rgb).map_or(rgb, |i| new.ansi[i])
            };
            c & 0xff00_0000 | to
        };
        for c in self.cells.iter_mut().chain(self.alt_cells.iter_mut()) {
            (c.fg, c.bg) = (map(c.fg), map(c.bg));
        }
        for r in self.history.iter_mut().flat_map(|l| l.runs.iter_mut()) {
            (r.fg, r.bg) = (map(r.fg), map(r.bg));
        }
        (self.pen_fg, self.pen_bg) = (map(self.pen_fg), map(self.pen_bg));
        (self.saved_pen.0, self.saved_pen.1) = (map(self.saved_pen.0), map(self.saved_pen.1));
        self.dirty.fill(true);
    }

    pub fn clear_all(&mut self) {
        let blank = Cell::blank(def_fg(), def_bg());
        self.cells.fill(blank);
        self.history.clear();
        self.marks.clear();
        self.matches.clear();
        (self.scroll, self.cx, self.cy, self.sel) = (0, 0, 0, None);
        self.dirty.fill(true);
    }

    /// Select the word (run of same-class characters) at `col` of absolute line `id`.
    pub fn select_word(&mut self, id: u64, col: usize) {
        let mut buf = Vec::new();
        let Some(line) = self.abs_line(id, &mut buf) else { return };
        // 0 = blank, 1 = word character, 2 = other punctuation (selected alone).
        let class = |c: &Cell| match c.ch {
            ' ' | '\0' => 0,
            c if c.is_alphanumeric() || "_-./~:@%+=?#&".contains(c) => 1,
            _ => 2,
        };
        let mut col = col.min(self.cols - 1);
        // A wide character's spacer belongs to the character before it.
        if line.get(col).is_some_and(|c| c.ch == '\0') && col > 0 {
            col -= 1;
        }
        let Some(here) = line.get(col) else {
            self.sel = Some(((id, col), (id, self.cols - 1)));
            return;
        };
        if crate::thai::is_thai(here.ch) {
            // Thai has no spaces: pick the dictionary word under the click within the Thai run.
            let thai = |c: &Cell| crate::thai::is_thai(c.ch);
            let (mut a, mut b) = (col, col);
            while a > 0 && thai(&line[a - 1]) {
                a -= 1;
            }
            while b + 1 < line.len() && thai(&line[b + 1]) {
                b += 1;
            }
            let cells: Vec<Vec<char>> = line[a..=b].iter().map(|c| std::iter::once(c.ch).chain(c.comb.iter().copied().filter(|&m| m != '\0')).collect()).collect();
            let (s, e) = crate::thai::words(&cells).into_iter().find(|&(s, e)| (s..e).contains(&(col - a))).unwrap_or((0, cells.len()));
            self.sel = Some(((id, a + s), (id, a + e - 1)));
            return;
        }
        let k = class(here);
        let (mut a, mut b) = (col, col);
        if k != 2 {
            while a > 0 && (class(&line[a - 1]) == k || line[a - 1].ch == '\0') {
                a -= 1;
            }
            while b + 1 < line.len() && (class(&line[b + 1]) == k || line[b + 1].ch == '\0') {
                b += 1;
            }
        }
        if k == 0 && b + 1 >= line.len() {
            b = self.cols - 1;
        }
        self.sel = Some(((id, a), (id, b)));
    }

    /// Select the whole logical line (all soft-wrapped rows) containing absolute line `id`.
    pub fn select_line(&mut self, id: u64) {
        let cols = self.cols;
        let mut buf = Vec::new();
        let base = self.pushed - self.history.len() as u64;
        let mut wrapped_into = |g: &Grid, id: u64| {
            g.abs_line(id, &mut buf).is_some_and(|l| l.len() == cols && l[cols - 1].attrs & WRAPPED != 0)
        };
        let (mut first, mut last) = (id, id);
        while first > base && wrapped_into(self, first - 1) {
            first -= 1;
        }
        while wrapped_into(self, last) {
            last += 1;
        }
        self.sel = Some(((first, 0), (last, cols - 1)));
    }

    /// After the visible screen is cleared, its lines get reused for new output, so command
    /// blocks that pointed at them must go (keeps `marks` sorted and unambiguous).
    fn forget_screen_marks(&mut self) {
        let live = self.pushed;
        self.graphics.clear_lines(self.in_alt, live, live + self.rows as u64);
        // Clearing the alternate screen does not reuse main-screen lines or invalidate its marks.
        if self.in_alt {
            return;
        }
        self.marks.retain(|m| m.start < live);
        for m in &mut self.marks {
            if m.end.is_some_and(|e| e > live) {
                m.end = Some(live);
            }
        }
    }

    /// The command block containing absolute line `id`, if any. Command blocks belong to the main
    /// screen and must not bleed into full-screen alternate-screen apps (opencode, vim, less, ...).
    pub fn mark_at(&self, id: u64) -> Option<&Mark> {
        if self.in_alt {
            return None;
        }
        let i = self.marks.partition_point(|m| m.start <= id).checked_sub(1)?;
        let m = &self.marks[i];
        (id < m.end.unwrap_or(self.pushed + self.cy as u64 + 1)).then_some(m)
    }

    /// Output lines `[out, end)` of a command block; a running command's output ends at the cursor.
    fn output_lines(&self, m: &Mark) -> Option<(u64, u64)> {
        let out = m.out?;
        let end = m.end.unwrap_or(self.pushed + self.cy as u64 + 1);
        (end > out).then_some((out, end))
    }

    /// Cmd-click on a prompt line (`id`): select that command's output. Returns false when `id`
    /// isn't a prompt line or the command printed nothing.
    pub fn select_output_from_prompt(&mut self, id: u64) -> bool {
        let lines = self.mark_at(id).filter(|m| m.out.is_some_and(|o| id < o)).and_then(|m| self.output_lines(m));
        let Some((out, end)) = lines else { return false };
        self.sel = Some(((out, 0), (end - 1, self.cols - 1)));
        self.dirty.fill(true);
        true
    }

    /// Select the output of the last command that produced any (Cmd+Shift+C copies it).
    pub fn select_last_output(&mut self) -> bool {
        let Some((out, end)) = self.marks.iter().rev().find_map(|m| self.output_lines(m)) else { return false };
        self.sel = Some(((out, 0), (end - 1, self.cols - 1)));
        self.dirty.fill(true);
        true
    }

    fn blank(&self) -> Cell {
        Cell::blank(self.pen_fg, self.pen_bg)
    }

    fn scroll_up(&mut self, n: usize) {
        let n = n.min(self.bot - self.top);
        if n == 0 {
            return;
        }
        let c = self.cols;
        if !self.in_alt && self.top == 0 {
            for r in 0..n {
                self.push_history(r);
            }
        }
        let blank = self.blank();
        let whole = self.top == 0 && self.bot == self.rows;
        if whole {
            self.off = (self.off + n) % self.rows;
        } else {
            for y in self.top..self.bot - n {
                let (s, d) = (self.at(y + n, 0), self.at(y, 0));
                self.cells.copy_within(s..s + c, d);
            }
        }
        for y in self.bot - n..self.bot {
            let i = self.at(y, 0);
            self.cells[i..i + c].fill(blank);
        }
        if whole {
            // Shift pending row changes with the screen; only the new bottom rows are dirty.
            if n < self.rows {
                self.dirty.copy_within(n..self.rows, 0);
                self.dirty[self.rows - n..].fill(true);
            } else {
                self.dirty.fill(true);
            }
            self.scroll_shift = (self.scroll_shift + n).min(self.rows);
        } else {
            self.dirty[self.top..self.bot].fill(true);
        }
    }

    fn scroll_down(&mut self, n: usize) {
        let n = n.min(self.bot - self.top);
        let c = self.cols;
        if self.top == 0 && self.bot == self.rows {
            self.off = (self.off + self.rows - n) % self.rows;
        } else {
            for y in (self.top + n..self.bot).rev() {
                let (s, d) = (self.at(y - n, 0), self.at(y, 0));
                self.cells.copy_within(s..s + c, d);
            }
        }
        let blank = self.blank();
        for y in self.top..self.top + n {
            let i = self.at(y, 0);
            self.cells[i..i + c].fill(blank);
        }
        self.dirty[self.top..self.bot].fill(true);
    }

    fn newline(&mut self) {
        if self.cy + 1 == self.bot {
            self.scroll_up(1);
        } else if self.cy + 1 < self.rows {
            self.cy += 1;
        }
    }

    fn reverse_index(&mut self) {
        if self.cy == self.top {
            self.scroll_down(1);
        } else {
            self.cy = self.cy.saturating_sub(1);
        }
    }

    /// Erase linear cell positions `[from, to)` (row * cols + col in logical coordinates).
    fn erase(&mut self, from: usize, to: usize) {
        if from >= to {
            return;
        }
        let c = self.cols;
        let blank = self.blank();
        let (y0, y1) = (from / c, (to - 1) / c);
        for y in y0..=y1 {
            let a = if y == y0 { from % c } else { 0 };
            let b = if y == y1 { (to - 1) % c + 1 } else { c };
            let i = self.at(y, 0);
            self.cells[i + a..i + b].fill(blank);
        }
        self.dirty[y0..=y1].fill(true);
    }

    fn set_alt(&mut self, on: bool) {
        if on == self.in_alt {
            return;
        }
        self.in_alt = on;
        self.scroll_shift = 0;
        self.drawn_cursor = None;
        self.scroll = 0;
        self.graphics.clear_lines(true, 0, u64::MAX);
        std::mem::swap(&mut self.cells, &mut self.alt_cells);
        std::mem::swap(&mut self.off, &mut self.alt_off);
        if on {
            self.save_cursor();
            let blank = Cell::blank(def_fg(), def_bg());
            self.cells.fill(blank);
        } else {
            self.restore_cursor();
        }
        self.dirty.fill(true);
    }

    fn sgr(&mut self, params: &Params) {
        if params.is_empty() {
            self.reset_pen();
            return;
        }
        let mut it = params.iter();
        while let Some(s) = it.next() {
            if s.len() > 1 {
                // Colon-separated sub-parameters: 38:2::r:g:b, 48:5:n, 4:3.
                match s[0] {
                    38 | 48 | 58 => {
                        if let Some(col) = colon_color(s) {
                            self.set_color(s[0], col);
                        }
                    }
                    4 => self.set_underline(s[1]),
                    _ => {}
                }
                continue;
            }
            let c = s[0];
            match c {
                0 => self.reset_pen(),
                1 => self.pen_attrs |= BOLD,
                3 => self.pen_attrs |= ITALIC,
                4 => self.set_underline(1),
                7 => self.pen_rev = true,
                21 => self.set_underline(2),
                22 => self.pen_attrs &= !BOLD,
                23 => self.pen_attrs &= !ITALIC,
                24 => self.set_underline(0),
                27 => self.pen_rev = false,
                30..=37 => self.pen_fg = ansi()[(c - 30) as usize],
                39 => self.pen_fg = def_fg(),
                40..=47 => self.pen_bg = ansi()[(c - 40) as usize],
                49 => self.pen_bg = def_bg(),
                90..=97 => self.pen_fg = ansi()[(c - 90) as usize + 8],
                100..=107 => self.pen_bg = ansi()[(c - 100) as usize + 8],
                38 | 48 | 58 => {
                    if let Some(col) = extended_color(&mut it.by_ref().map(|s| s[0])) {
                        self.set_color(c, col);
                    }
                }
                59 => self.pen_attrs &= !UL_COLOR,
                _ => {}
            }
        }
    }

    /// SGR 38 / 48 / 58: text, background or underline colour.
    fn set_color(&mut self, which: u16, col: u32) {
        match which {
            38 => self.pen_fg = col,
            48 => self.pen_bg = col,
            _ => {
                let [_, r, g, b] = col.to_be_bytes();
                self.pen_ul = [r, g, b];
                self.pen_attrs |= UL_COLOR;
            }
        }
    }

    /// SGR 4:n: 0 none, 1 single, 2 double, 3 curly, 4 dotted, 5 dashed (unknown styles: single).
    fn set_underline(&mut self, n: u16) {
        self.pen_attrs &= !(UNDERLINE | UL_STYLE);
        if n > 0 {
            let style = if n <= 5 { n as u8 - 1 } else { 0 };
            self.pen_attrs |= UNDERLINE | style << UL_SHIFT;
        }
    }

    /// The Kitty keyboard protocol flags in effect on the current screen.
    pub fn kbd_flags(&self) -> u8 {
        *self.kbd[self.in_alt as usize].last().expect("base entry")
    }

    /// Forward to the n-th next tab stop (every 8 columns), stopping at the last column.
    fn tab(&mut self, n: usize) {
        for _ in 0..n {
            self.cx = (self.cx + 1..self.cols).find(|&x| self.tabs[x]).unwrap_or(self.cols - 1);
        }
    }

    /// Back to the n-th previous tab stop (CBT).
    fn back_tab(&mut self, n: usize) {
        for _ in 0..n {
            self.cx = (0..self.cx).rev().find(|&x| self.tabs[x]).unwrap_or(0);
        }
    }

    fn reset_pen(&mut self) {
        (self.pen_fg, self.pen_bg, self.pen_rev, self.pen_attrs) = (def_fg(), def_bg(), false, 0);
    }

    /// RIS: back to the power-on state (screen, modes, pen, tab stops, character sets); scrollback
    /// and the window title are kept.
    fn full_reset(&mut self) {
        self.set_alt(false);
        self.graphics.placements.clear();
        self.reset_pen();
        self.erase(0, self.cols * self.rows);
        (self.top, self.bot) = (0, self.rows);
        (self.autowrap, self.origin, self.insert, self.reverse_screen) = (true, false, false, false);
        (self.line_drawing, self.shift_out) = ([false; 2], false);
        (self.app_cursor, self.cursor_visible, self.mouse, self.mouse_sgr) = (false, true, 0, false);
        (self.bracketed_paste, self.focus_events) = (false, false);
        (self.cursor_shape, self.cursor_blink) = default_cursor();
        self.kbd = [vec![0], vec![0]];
        self.tabs = default_tabs(self.cols);
        self.saved = (0, 0);
        self.home();
        self.drawn_cursor = None;
        self.dirty.fill(true);
    }

    /// DECSC: cursor position, pen, character sets and origin mode.
    fn save_cursor(&mut self) {
        self.saved = (self.cx, self.cy);
        self.saved_charset = (self.line_drawing, self.shift_out);
        self.saved_pen = (self.pen_fg, self.pen_bg, self.pen_rev, self.pen_attrs, self.pen_ul, self.origin);
    }

    /// DECRC.
    fn restore_cursor(&mut self) {
        (self.cx, self.cy) = (self.saved.0.min(self.cols - 1), self.saved.1.min(self.rows - 1));
        (self.line_drawing, self.shift_out) = self.saved_charset;
        (self.pen_fg, self.pen_bg, self.pen_rev, self.pen_attrs, self.pen_ul, self.origin) = self.saved_pen;
    }

    /// Top-left of the addressable area: the scroll region's top in origin mode.
    fn home(&mut self) {
        (self.cx, self.cy) = (0, if self.origin { self.top } else { 0 });
    }

    /// Screen row for 1-based row `n` of CUP / VPA (relative to the scroll region in origin mode).
    fn row_to(&self, n: usize) -> usize {
        if self.origin { (self.top + n - 1).min(self.bot - 1) } else { (n - 1).min(self.rows - 1) }
    }

    /// ANSI modes (no `?`): IRM.
    fn set_ansi_mode(&mut self, params: &Params, on: bool) {
        if params.iter().flatten().any(|&p| p == 4) {
            self.insert = on;
        }
    }

    fn set_mode(&mut self, params: &Params, on: bool) {
        for p in params.iter().flatten() {
            match p {
                1 => self.app_cursor = on,
                25 => self.cursor_visible = on,
                1000 => self.mouse = if on { 1 } else { 0 },
                1002 => self.mouse = if on { 2 } else { 0 },
                1003 => self.mouse = if on { 3 } else { 0 },
                1006 => self.mouse_sgr = on,
                47 | 1047 | 1049 => self.set_alt(on),
                2004 => self.bracketed_paste = on,
                1004 => self.focus_events = on,
                2026 => self.sync_since = on.then(std::time::Instant::now),
                // DECCOLM (80/132 columns): the window keeps its size, but like a VT100 the
                // screen is cleared and the margins and cursor reset.
                3 => {
                    self.erase(0, self.cols * self.rows);
                    (self.top, self.bot) = (0, self.rows);
                    self.home();
                }
                6 => {
                    self.origin = on;
                    self.home();
                }
                5 => {
                    self.reverse_screen = on;
                    self.dirty.fill(true);
                }
                7 => self.autowrap = on,
                _ => {}
            }
        }
    }
}

fn extended_color(it: &mut impl Iterator<Item = u16>) -> Option<u32> {
    match it.next()? {
        5 => Some(xterm256(it.next()? as u8)),
        2 => {
            let (r, g, b) = (it.next()? as u32, it.next()? as u32, it.next()? as u32);
            Some((r << 16) | (g << 8) | b)
        }
        _ => None,
    }
}

fn colon_color(s: &[u16]) -> Option<u32> {
    match s.get(1)? {
        5 => Some(xterm256(*s.get(2)? as u8)),
        2 if s.len() >= 5 => {
            let n = s.len();
            Some(((s[n - 3] as u32) << 16) | ((s[n - 2] as u32) << 8) | s[n - 1] as u32)
        }
        _ => None,
    }
}

/// Path part of a `file://host/path` URI (OSC 7), percent-decoded.
/// Decode `%XX` escapes (invalid UTF-8 is replaced), capped at 200 characters.
fn percent_decode(s: &[u8]) -> String {
    let mut out = Vec::with_capacity(s.len());
    let mut i = 0;
    while i < s.len() {
        let hex = |b: u8| (b as char).to_digit(16);
        match (s[i], s.get(i + 1).copied().and_then(hex), s.get(i + 2).copied().and_then(hex)) {
            (b'%', Some(h), Some(l)) => {
                out.push((h * 16 + l) as u8);
                i += 3;
            }
            (b, ..) => {
                out.push(b);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).chars().filter(|c| !c.is_control() && *c != '\u{fffd}').take(200).collect()
}

/// DEC Special Graphics: the characters 0x60..0x7e as line drawing and symbols.
fn dec_graphics(ch: char) -> char {
    const TABLE: &str = "◆▒␉␌␍␊°±␤␋┘┐┌└┼⎺⎻─⎼⎽├┤┴┬│≤≥π≠£·";
    match ch {
        '`'..='~' => TABLE.chars().nth(ch as usize - 0x60).unwrap_or(ch),
        '_' => ' ',
        _ => ch,
    }
}

fn default_tabs(cols: usize) -> Vec<bool> {
    (0..cols).map(|x| x % 8 == 0).collect()
}

/// Text a program put in a notification: control characters dropped, at most 200 characters.
fn notice_text(s: &[u8]) -> String {
    String::from_utf8_lossy(s).chars().filter(|c| !c.is_control()).take(200).collect()
}

fn file_uri_path(uri: &[u8]) -> Option<String> {
    let rest = uri.strip_prefix(b"file://")?;
    let path = &rest[rest.iter().position(|&b| b == b'/')?..];
    let mut out = Vec::with_capacity(path.len());
    let mut i = 0;
    while i < path.len() {
        let hex = |b: u8| (b as char).to_digit(16);
        match (path[i], path.get(i + 1).and_then(|&b| hex(b)), path.get(i + 2).and_then(|&b| hex(b))) {
            (b'%', Some(h), Some(l)) => {
                out.push((h * 16 + l) as u8);
                i += 3;
            }
            (b, ..) => {
                out.push(b);
                i += 1;
            }
        }
    }
    String::from_utf8(out).ok()
}

fn base64(input: &[u8]) -> Vec<u8> {
    let (mut out, mut acc, mut bits) = (Vec::new(), 0u32, 0);
    for &c in input {
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => continue,
        };
        acc = (acc << 6) | v as u32;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
            acc &= (1 << bits) - 1;
        }
    }
    out
}

fn raw(params: &Params, i: usize) -> usize {
    params.iter().nth(i).and_then(|p| p.first()).copied().unwrap_or(0) as usize
}

fn param(params: &Params, i: usize, default: usize) -> usize {
    match raw(params, i) {
        0 => default,
        v => v,
    }
}

impl Perform for Grid {
    fn print(&mut self, ch: char) {
        let ch = if self.line_drawing[self.shift_out as usize] { dec_graphics(ch) } else { ch };
        let w = ch.width().unwrap_or(1);
        if w == 0 {
            // Combining mark: attach to the previous cell (or its base if that is a spacer).
            if self.cx == 0 {
                return;
            }
            let mut x = self.cx - 1;
            if self.cells[self.at(self.cy, x)].ch == '\0' && x > 0 {
                x -= 1;
            }
            let i = self.at(self.cy, x);
            let cell = &mut self.cells[i];
            if let Some(slot) = cell.comb.iter_mut().find(|s| **s == '\0') {
                *slot = ch;
            }
            self.dirty[self.cy] = true;
            return;
        }
        if self.cx + w > self.cols {
            if self.autowrap {
                let last = self.at(self.cy, self.cols - 1);
                self.cells[last].attrs |= WRAPPED;
                self.cx = 0;
                self.newline();
            } else {
                self.cx = self.cols.saturating_sub(w);
            }
        }
        let (fg, bg) = if self.pen_rev { (self.pen_bg, self.pen_fg) } else { (self.pen_fg, self.pen_bg) };
        let i = self.at(self.cy, self.cx);
        if self.insert {
            let end = self.at(self.cy, 0) + self.cols;
            self.cells.copy_within(i..end - w, i + w);
        }
        let (attrs, ul) = (self.pen_attrs, self.pen_ul);
        self.cells[i] = Cell { ch, comb: ['\0'; 2], fg, bg, attrs, ul };
        if w == 2 {
            self.cells[i + 1] = Cell { ch: '\0', comb: ['\0'; 2], fg, bg, attrs, ul };
        }
        self.dirty[self.cy] = true;
        self.cx += w;
        self.last_char = Some(ch);
    }

    fn execute(&mut self, byte: u8) {
        match byte {
            b'\n' | 0x0b | 0x0c => self.newline(),
            b'\r' => self.cx = 0,
            0x08 => self.cx = self.cx.min(self.cols - 1).saturating_sub(1),
            b'\t' => self.tab(1),
            0x0e => self.shift_out = true,
            0x0f => self.shift_out = false,
            _ => {}
        }
    }

    fn osc_dispatch(&mut self, params: &[&[u8]], bell: bool) {
        match params {
            // Colour queries (neovim, bat, delta ask for the background to pick a theme).
            [code @ (b"10" | b"11" | b"12"), b"?", ..] => {
                let color = if *code == b"11" { def_bg() } else { def_fg() };
                self.osc_color_reply(&String::from_utf8_lossy(code), color, bell);
            }
            [b"4", rest @ ..] => {
                for pair in rest.chunks_exact(2) {
                    if let (Some(n), b"?") = (std::str::from_utf8(pair[0]).ok().and_then(|n| n.parse::<u8>().ok()), pair[1]) {
                        self.osc_color_reply(&format!("4;{n}"), xterm256(n), bell);
                    }
                }
            }
            // OSC 0 sets both the icon/tab and window titles; apps like opencode use it to
            // keep the tab in step with their session, even after the shell's OSC 1.
            [b"0", title, ..] => {
                let title = String::from_utf8_lossy(title).into_owned();
                self.tab_title = title.clone();
                self.win_title = title.clone();
                self.title = Some(title);
            }
            [b"2", title, ..] => {
                let title = String::from_utf8_lossy(title).into_owned();
                if !self.icon_title_seen {
                    self.tab_title = title.clone();
                }
                self.win_title = title.clone();
                self.title = Some(title);
            }
            [b"1", title, ..] => {
                self.icon_title_seen = true;
                self.tab_title = String::from_utf8_lossy(title).into_owned();
            }
            [b"7", uri, ..] => self.cwd = file_uri_path(uri).or(self.cwd.take()),
            [b"52", _, data, ..] if *data != b"?" => self.clip = Some(base64(data)),
            [b"133", kind, rest @ ..] => self.semantic_prompt(kind, rest),
            // OSC 777;notify;title;body (urxvt, foot, Ghostty).
            [b"777", b"notify", title, body @ ..] => self.alert = Some((notice_text(title), notice_text(&body.join(&b';')))),
            // OSC 9;4;state;percent (ConEmu, Windows Terminal): 0 clears, 1 normal, 2 error,
            // 3 indeterminate, 4 paused.
            [b"9", b"4", state, pct @ ..] => {
                let pct = pct.first().and_then(|p| std::str::from_utf8(p).ok()?.parse::<u8>().ok()).map_or(0, |p| p.min(100));
                let progress = match *state {
                    b"1" | b"2" | b"4" => Some((state[0] - b'0', pct)),
                    b"3" => Some((3, 0)),
                    _ => None,
                };
                self.set_progress(progress);
            }
            // OSC 9;message (iTerm2). ConEmu's OSC 9;<number>;... (progress and so on) is not a message.
            [b"9", msg @ ..] if !msg.is_empty() && !(msg.len() > 1 && msg[0].iter().all(u8::is_ascii_digit)) => {
                let title = if self.tab_title.is_empty() { "litty".into() } else { self.tab_title.clone() };
                self.alert = Some((title, notice_text(&msg.join(&b';'))));
            }
            _ => {}
        }
    }

    fn esc_dispatch(&mut self, intermediates: &[u8], _: bool, byte: u8) {
        // DECALN: fill the screen with E (alignment test), margins and cursor reset.
        if (intermediates, byte) == (b"#", b'8') {
            self.cells.fill(Cell { ch: 'E', ..Cell::blank(def_fg(), def_bg()) });
            (self.top, self.bot, self.origin) = (0, self.rows, false);
            self.home();
            self.dirty.fill(true);
            return;
        }
        // Designate G0 / G1: '0' is DEC Special Graphics, anything else (B, A, …) text.
        if let [g @ (b'(' | b')')] = intermediates {
            self.line_drawing[(*g == b')') as usize] = byte == b'0';
            return;
        }
        if !intermediates.is_empty() {
            return;
        }
        match byte {
            b'M' => self.reverse_index(),
            b'D' => self.newline(),
            b'E' => {
                self.cx = 0;
                self.newline();
            }
            b'c' => self.full_reset(),
            b'7' => self.save_cursor(),
            b'8' => self.restore_cursor(),
            // HTS: a tab stop at the cursor.
            b'H' => self.tabs[self.cx.min(self.cols - 1)] = true,
            _ => {}
        }
    }

    fn csi_dispatch(&mut self, params: &Params, inter: &[u8], _: bool, action: char) {
        let (cols, rows) = (self.cols, self.rows);
        // A cursor past the last column is a pending wrap; only sequences that act on the cursor
        // position cancel it (zsh sets colours between the last column and the space that wraps).
        if !matches!(action, 'm' | 'h' | 'l' | 'q') {
            self.cx = self.cx.min(cols - 1);
        }
        let n = param(params, 0, 1);
        match (inter, action) {
            ([b' '], 'q') => {
                // DECSCUSR: 0 the configured default, 1 blinking block, 2 steady block, 3/4 underline, 5/6 bar.
                let style = raw(params, 0);
                (self.cursor_shape, self.cursor_blink) = if style == 0 {
                    default_cursor()
                } else {
                    let shape = match style {
                        3 | 4 => CursorShape::Underline,
                        5 | 6 => CursorShape::Bar,
                        _ => CursorShape::Block,
                    };
                    (shape, matches!(style, 1 | 3 | 5))
                };
            }
            // DECRQM: applications ask whether a mode is supported before relying on it.
            ([b'?', b'$'], 'p') => {
                let mode = raw(params, 0);
                let state = match mode {
                    1 => Some(self.app_cursor),
                    25 => Some(self.cursor_visible),
                    1000 => Some(self.mouse == 1),
                    1002 => Some(self.mouse == 2),
                    1003 => Some(self.mouse == 3),
                    1004 => Some(self.focus_events),
                    1006 => Some(self.mouse_sgr),
                    47 | 1047 | 1049 => Some(self.in_alt),
                    2004 => Some(self.bracketed_paste),
                    2026 => Some(self.sync_since.is_some()),
                    _ => None,
                };
                let code = state.map_or(0, |on| if on { 1 } else { 2 });
                self.reply.extend(format!("\x1b[?{mode};{code}$y").bytes());
            }
            ([b'?'], 'h') => self.set_mode(params, true),
            ([b'?'], 'l') => self.set_mode(params, false),
            ([], 'h') => self.set_ansi_mode(params, true),
            ([], 'l') => self.set_ansi_mode(params, false),
            // CUU / CUD stop at the scroll region's edge when the cursor is inside it.
            ([], 'A') => self.cy = self.cy.saturating_sub(n).max(if self.cy >= self.top { self.top } else { 0 }),
            ([], 'B') => self.cy = (self.cy + n).min(if self.cy < self.bot { self.bot } else { rows } - 1),
            ([], 'C') => self.cx = (self.cx + n).min(cols - 1),
            ([], 'D') => self.cx = self.cx.saturating_sub(n),
            ([], 'E') => (self.cx, self.cy) = (0, (self.cy + n).min(rows - 1)),
            ([], 'F') => (self.cx, self.cy) = (0, self.cy.saturating_sub(n)),
            ([], 'G') => self.cx = (n - 1).min(cols - 1),
            ([], 'd') => self.cy = self.row_to(n),
            ([], 'H' | 'f') => {
                self.cy = self.row_to(n);
                self.cx = (param(params, 1, 1) - 1).min(cols - 1);
            }
            ([], 'J') => {
                let cur = self.cy * cols + self.cx;
                match raw(params, 0) {
                    0 => {
                        self.erase(cur, cols * rows);
                        if cur == 0 {
                            self.forget_screen_marks();
                        }
                    }
                    1 => self.erase(0, cur + 1),
                    mode => {
                        self.erase(0, cols * rows);
                        self.forget_screen_marks();
                        if mode == 3 {
                            // Erase saved lines as well.
                            self.history.clear();
                            self.graphics.clear_lines(false, 0, self.pushed);
                            self.marks.clear();
                            self.scroll = 0;
                        }
                    }
                }
            }
            ([], 'K') => {
                let (start, end) = (self.cy * cols, (self.cy + 1) * cols);
                let cur = start + self.cx;
                match raw(params, 0) {
                    0 => self.erase(cur, end),
                    1 => self.erase(start, cur + 1),
                    _ => self.erase(start, end),
                }
            }
            ([], 'L' | 'M') if (self.top..self.bot).contains(&self.cy) => {
                let top = std::mem::replace(&mut self.top, self.cy);
                if action == 'L' { self.scroll_down(n) } else { self.scroll_up(n) }
                self.top = top;
            }
            ([], 'P') => {
                let start = self.at(self.cy, self.cx);
                let end = start + cols - self.cx;
                let n = n.min(end - start);
                self.cells.copy_within(start + n..end, start);
                let blank = self.blank();
                self.cells[end - n..end].fill(blank);
                self.dirty[self.cy] = true;
            }
            ([], '@') => {
                let start = self.at(self.cy, self.cx);
                let end = start + cols - self.cx;
                let n = n.min(end - start);
                self.cells.copy_within(start..end - n, start + n);
                let blank = self.blank();
                self.cells[start..start + n].fill(blank);
                self.dirty[self.cy] = true;
            }
            ([], 'X') => {
                let cur = self.cy * cols + self.cx;
                self.erase(cur, cur + n.min(cols - self.cx));
            }
            ([], 'I') => self.tab(n),
            // CBT: back to the previous tab stop, n times.
            ([], 'Z') => self.back_tab(n),
            // TBC: clear the tab stop here (0) or all of them (3).
            ([], 'g') => match raw(params, 0) {
                0 => self.tabs[self.cx] = false,
                3 => self.tabs.fill(false),
                _ => {}
            },
            // DECST8C: back to a stop every 8 columns.
            ([b'?'], 'W') if raw(params, 0) == 5 => self.tabs = default_tabs(cols),
            // REP: repeat the last printed character (capped at one screenful).
            ([], 'b') => {
                if let Some(ch) = self.last_char {
                    for _ in 0..n.min(cols * rows) {
                        self.print(ch);
                    }
                }
            }
            ([], 'S') => self.scroll_up(n),
            ([], 'T') => self.scroll_down(n),
            ([], 'r') => {
                let (top, bot) = (n - 1, param(params, 1, rows).min(rows));
                if top + 1 < bot {
                    (self.top, self.bot) = (top, bot);
                } else {
                    (self.top, self.bot) = (0, rows);
                }
                self.home();
            }
            ([], 'm') => self.sgr(params),
            ([], 's') => self.save_cursor(),
            ([], 'u') => self.restore_cursor(),
            // Kitty keyboard protocol: push, pop, set and query the enhancement flags.
            ([b'>'], 'u') => {
                let stack = &mut self.kbd[self.in_alt as usize];
                if stack.len() > 16 {
                    stack.remove(1);
                }
                stack.push(raw(params, 0) as u8 & KBD_FLAGS);
            }
            ([b'<'], 'u') => {
                let stack = &mut self.kbd[self.in_alt as usize];
                stack.truncate(stack.len().saturating_sub(n).max(1));
                if stack.len() == 1 {
                    stack[0] = 0;
                }
            }
            ([b'='], 'u') => {
                let (flags, top) = (raw(params, 0) as u8 & KBD_FLAGS, self.kbd[self.in_alt as usize].last_mut().expect("base entry"));
                match raw(params, 1) {
                    2 => *top |= flags,
                    3 => *top &= !flags,
                    _ => *top = flags,
                }
            }
            ([b'?'], 'u') => {
                let flags = self.kbd_flags();
                self.reply.extend(format!("\x1b[?{flags}u").as_bytes());
            }
            // DSR 5: "are you there?" (used as a sentinel after other queries).
            ([], 'n') if raw(params, 0) == 5 => self.reply.extend(b"\x1b[0n"),
            ([], 'n') if raw(params, 0) == 6 => {
                let row = if self.origin { self.cy.saturating_sub(self.top) } else { self.cy };
                self.reply.extend(format!("\x1b[{};{}R", row + 1, self.cx.min(cols - 1) + 1).bytes());
            }
            ([], 'c') if raw(params, 0) == 0 => self.reply.extend(b"\x1b[?6c"),
            // XTWINOPS size reports: text area and cell in pixels, and in characters.
            ([], 't') => {
                let (cw, ch) = self.cell_px;
                let reply = match raw(params, 0) {
                    14 => format!("\x1b[4;{};{}t", rows * ch, cols * cw),
                    16 => format!("\x1b[6;{ch};{cw}t"),
                    18 => format!("\x1b[8;{rows};{cols}t"),
                    _ => String::new(),
                };
                self.reply.extend(reply.as_bytes());
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use vte::Parser;

    fn feed(g: &mut Grid, s: &str) {
        Parser::new().advance(g, s.as_bytes());
    }

    fn line(g: &Grid, y: usize) -> String {
        g.row(y).iter().map(|c| c.ch).collect::<String>().trim_end().to_string()
    }

    #[test]
    fn text_and_newline() {
        let mut g = Grid::new(10, 3);
        feed(&mut g, "hi\r\nyo");
        assert_eq!((line(&g, 0), line(&g, 1)), ("hi".into(), "yo".into()));
    }

    #[test]
    fn scrolls_at_bottom() {
        let mut g = Grid::new(5, 2);
        feed(&mut g, "a\r\nb\r\nc");
        assert_eq!((line(&g, 0), line(&g, 1)), ("b".into(), "c".into()));
    }

    #[test]
    fn cursor_move_and_erase() {
        let mut g = Grid::new(10, 3);
        feed(&mut g, "hello\x1b[1;3H\x1b[K");
        assert_eq!(line(&g, 0), "he");
        feed(&mut g, "\x1b[2J");
        assert_eq!(line(&g, 0), "");
    }

    #[test]
    fn wraps_at_edge() {
        let mut g = Grid::new(3, 2);
        feed(&mut g, "abcd");
        assert_eq!((line(&g, 0), line(&g, 1)), ("abc".into(), "d".into()));
    }

    #[test]
    fn thai_marks_attach_to_base() {
        let mut g = Grid::new(10, 1);
        feed(&mut g, "ก\u{0e48}า");
        assert_eq!(g.row(0)[0].ch, 'ก');
        assert_eq!(g.row(0)[0].comb[0], '\u{0e48}');
        assert_eq!(g.row(0)[1].ch, 'า');
        assert_eq!(g.cx, 2);
    }

    #[test]
    fn wide_char_takes_two_cells() {
        let mut g = Grid::new(4, 1);
        feed(&mut g, "日a");
        assert_eq!((g.row(0)[0].ch, g.row(0)[1].ch, g.row(0)[2].ch), ('日', '\0', 'a'));
    }

    #[test]
    fn sgr_colors_and_reset() {
        let mut g = Grid::new(4, 1);
        feed(&mut g, "\x1b[31ma\x1b[38;2;1;2;3mb\x1b[0mc");
        assert_eq!(g.row(0)[0].fg, ansi()[1]);
        assert_eq!(g.row(0)[1].fg, 0x010203);
        assert_eq!(g.row(0)[2].fg, def_fg());
    }

    #[test]
    fn scroll_region() {
        let mut g = Grid::new(3, 4);
        feed(&mut g, "a\r\nb\r\nc\r\nd\x1b[2;3r\x1b[3;1H\n");
        assert_eq!((line(&g, 0), line(&g, 1), line(&g, 2), line(&g, 3)), ("a".into(), "c".into(), "".into(), "d".into()));
    }

    #[test]
    fn alt_screen_restores() {
        let mut g = Grid::new(5, 2);
        feed(&mut g, "main\x1b[?1049hvim\x1b[?1049l");
        assert_eq!(line(&g, 0), "main");
    }

    #[test]
    fn cursor_report() {
        let mut g = Grid::new(5, 3);
        feed(&mut g, "ab\x1b[6n");
        assert_eq!(g.reply, b"\x1b[1;3R");
    }

    #[test]
    fn scrollback_and_view() {
        let mut g = Grid::new(5, 2);
        feed(&mut g, "a\r\nb\r\nc\r\nd");
        assert_eq!(g.history_len(), 2);
        g.scroll_view(2);
        let mut buf = Vec::new();
        assert_eq!(g.view_row(0, &mut buf)[0].ch, 'a');
        assert_eq!(g.view_row(1, &mut buf)[0].ch, 'b');
        g.scroll_view(-1);
        assert_eq!(g.view_row(1, &mut buf)[0].ch, 'c');
        g.scroll_view(-5);
        assert_eq!(g.scroll, 0);
    }

    #[test]
    fn selection_across_history() {
        let mut g = Grid::new(6, 2);
        feed(&mut g, "one\r\ntwo\r\nthree");
        // history: "one"; live: "two", "three"
        let base = g.pushed;
        g.sel = Some(((base - 1, 1), (base + 1, 2)));
        assert_eq!(g.selection_text().unwrap(), "ne\ntwo\nthr");
    }

    #[test]
    fn selection_joins_soft_wrapped_rows() {
        let mut g = Grid::new(6, 3);
        feed(&mut g, "ab cdefgh\r\nz");
        let base = g.pushed;
        g.sel = Some(((base, 0), (base + 2, 5)));
        assert_eq!(g.selection_text().unwrap(), "ab cdefgh\nz");
    }

    #[test]
    fn bold_italic_underline() {
        let mut g = Grid::new(6, 1);
        feed(&mut g, "\x1b[1ma\x1b[3;4mb\x1b[22;23;24mc\x1b[4:3md\x1b[4:0me");
        let a: Vec<u8> = g.row(0).iter().take(5).map(|c| c.attrs).collect();
        assert_eq!(a, vec![BOLD, BOLD | ITALIC | UNDERLINE, 0, UNDERLINE | 2 << UL_SHIFT, 0]);
    }

    #[test]
    fn underline_styles_and_colour_survive_scrollback() {
        assert_eq!((std::mem::size_of::<Cell>(), std::mem::size_of::<Run>()), (24, 12), "underline colour must fit in spare bytes");
        let mut g = Grid::new(8, 1);
        feed(&mut g, "\x1b[4:2ma\x1b[21mb\x1b[4:5;58:2::255:0:0mc\x1b[58;5;21md\x1b[59me\x1b[24mf\x1b[4;0mg");
        let row: Vec<Cell> = g.row(0).to_vec();
        let style = |c: &Cell| (c.attrs & UNDERLINE != 0).then_some((c.attrs & UL_STYLE) >> UL_SHIFT);
        assert_eq!(row[..7].iter().map(style).collect::<Vec<_>>(), [Some(1), Some(1), Some(4), Some(4), Some(4), None, None]);
        assert_eq!((row[2].underline_color(7), row[3].underline_color(7), row[4].underline_color(7)), (0xff0000, 0x0000ff, 7));
        feed(&mut g, "\r\n");
        let mut buf = Vec::new();
        let old = g.abs_line(g.pushed - 1, &mut buf).unwrap().to_vec();
        assert_eq!((old[2].attrs, old[2].underline_color(7)), (row[2].attrs, 0xff0000));
    }

    #[test]
    fn rep_and_tab_movement() {
        let mut g = Grid::new(30, 1);
        feed(&mut g, "ab\x1b[3b|\x1b[2I|\x1b[Z\x1b[Z#");
        let text: String = g.row(0).iter().map(|c| c.ch).collect();
        assert_eq!(text.trim_end(), "abbbb|  #       |");
    }

    #[test]
    fn kitty_keyboard_flags_stack_per_screen() {
        let mut g = Grid::new(10, 2);
        feed(&mut g, "\x1b[>1u\x1b[>11u\x1b[?u");
        assert_eq!((g.kbd_flags(), std::mem::take(&mut g.reply)), (11, b"\x1b[?11u".to_vec()));
        feed(&mut g, "\x1b[?1049h");
        assert_eq!(g.kbd_flags(), 0, "the alternate screen has its own stack");
        feed(&mut g, "\x1b[=5u\x1b[=2;2u\x1b[=4;3u");
        assert_eq!(g.kbd_flags(), 3);
        feed(&mut g, "\x1b[?1049l\x1b[<u");
        assert_eq!(g.kbd_flags(), 1);
        feed(&mut g, "\x1b[<9u\x1b[>255u");
        assert_eq!(g.kbd_flags(), 31, "unknown flags are dropped, popping stops at the base");
    }

    #[test]
    fn vt_modes_insert_autowrap_origin_and_alignment() {
        let mut g = Grid::new(6, 4);
        feed(&mut g, "abcd\r\x1b[4hXY\x1b[4l");
        assert_eq!(g.row(0).iter().map(|c| c.ch).collect::<String>(), "XYabcd");
        feed(&mut g, "\x1b[2;1H\x1b[?7l123456789\x1b[?7h");
        assert_eq!(g.row(1).iter().map(|c| c.ch).collect::<String>(), "123459");
        feed(&mut g, "\x1b[2;3r\x1b[?6h\x1b[1;1Ho\x1b[9;1Hp\x1b[6n\x1b[?6l\x1b[r");
        assert_eq!((g.row(1)[0].ch, g.row(2)[0].ch, std::mem::take(&mut g.reply)), ('o', 'p', b"\x1b[2;2R".to_vec()));
        feed(&mut g, "\x1b[31m\x1b7\x1b[0m\x1b8x");
        assert_eq!((g.row(0)[0].ch, g.row(0)[0].fg), ('x', ansi()[1]), "DECRC restores the pen");
        feed(&mut g, "\x1b[2;3r\x1b[3;1H\x1b[9Bq\x1b[9Ar\x1b[r");
        assert_eq!((g.row(2)[0].ch, g.row(1)[1].ch), ('q', 'r'), "CUD/CUU stop at the margins");
        feed(&mut g, "\x1b#8");
        assert!(g.row(3).iter().all(|c| c.ch == 'E') && (g.cx, g.cy) == (0, 0));
    }

    #[test]
    fn size_reports_in_pixels() {
        let mut g = Grid::new(80, 24);
        g.cell_px = (9, 18);
        feed(&mut g, "\x1b[14t\x1b[16t\x1b[18t");
        assert_eq!(g.reply, b"\x1b[4;432;720t\x1b[6;18;9t\x1b[8;24;80t");
    }

    #[test]
    fn full_reset() {
        let mut g = Grid::new(10, 3);
        feed(&mut g, "\x1b[?7l\x1b[4h\x1b(0\x1b[2;3r\x1b[31m\x1b[?2004h\x1b[>1uq\x1bcq");
        assert_eq!((g.row(0)[0].ch, g.row(0)[0].fg), ('q', def_fg()));
        assert!(g.autowrap && !g.insert && !g.bracketed_paste && g.kbd_flags() == 0 && (g.top, g.bot) == (0, 3));
    }

    #[test]
    fn dec_line_drawing() {
        let mut g = Grid::new(12, 2);
        feed(&mut g, "\x1b(0lqk\x1b(Bq\x1b)0\x0ex\x0fx\x1b(0\x1b7\x1b(B\x1b8q");
        assert_eq!(g.row(0).iter().map(|c| c.ch).collect::<String>().trim_end(), "┌─┐q│x─", "DECRC restores the character set");
    }

    #[test]
    fn programs_set_and_clear_tab_stops() {
        let mut g = Grid::new(30, 1);
        feed(&mut g, "\x1b[3g\x1b[5G\x1bH\x1b[12G\x1bH\r\ta\tb\tc");
        let text: String = g.row(0).iter().map(|c| c.ch).collect();
        assert_eq!(text.trim_end(), "    a      b                 c");
        feed(&mut g, "\x1b[Z\x1b[Z\x1b[Z#\x1b[?5W\r\t\x1b[g\r\t@");
        let text: String = g.row(0).iter().map(|c| c.ch).collect();
        assert_eq!(text.trim_end(), "#   a      b    @            c");
    }

    #[test]
    fn programs_can_ask_for_notifications() {
        let mut g = Grid::new(10, 1);
        feed(&mut g, "\x1b]777;notify;Build;done; all green\x07");
        assert_eq!(g.alert.take(), Some(("Build".into(), "done; all green".into())));
        feed(&mut g, "\x1b]2;vim\x07\x1b]9;tests passed\x07");
        assert_eq!(g.alert.take(), Some(("vim".into(), "tests passed".into())));
        // ConEmu progress reports are not messages; the prompt coming back ends them.
        feed(&mut g, "\x1b]9;4;1;50\x07");
        assert_eq!((g.alert.as_ref(), g.progress), (None, Some((1, 50))));
        feed(&mut g, "\x1b]9;4;3\x07");
        assert_eq!(g.progress, Some((3, 0)));
        feed(&mut g, "\x1b]9;4;2;250\x07");
        assert_eq!(g.progress, Some((2, 100)));
        feed(&mut g, "\x1b]133;A\x07");
        assert_eq!(g.progress, None);
    }

    #[test]
    fn a_new_theme_recolours_screen_and_scrollback() {
        use crate::theme::LIGHT;
        let mut g = Grid::new(4, 1);
        feed(&mut g, "\x1b[31ma\x1b[38;2;1;2;3mb\x1b[0m\r\nc");
        g.recolor(crate::theme::theme(), &LIGHT);
        let mut cells = Vec::new();
        g.history[0].decode(&mut cells);
        assert_eq!((cells[0].fg, cells[1].fg, cells[0].bg), (LIGHT.ansi[1], 0x010203, LIGHT.bg));
        assert_eq!((g.row(0)[0].fg, g.row(0)[0].bg), (LIGHT.fg, LIGHT.bg));
    }

    #[test]
    fn colon_truecolor() {
        let mut g = Grid::new(4, 1);
        feed(&mut g, "\x1b[38:2::10:20:30ma\x1b[48:2:1:2:3mb\x1b[38:5:196mc");
        assert_eq!((g.row(0)[0].fg, g.row(0)[1].bg, g.row(0)[2].fg), (0x0a141e, 0x010203, 0xff0000));
    }

    #[test]
    fn mouse_modes_and_osc() {
        let mut g = Grid::new(4, 1);
        feed(&mut g, "\x1b[?1002h\x1b[?1006h");
        assert_eq!((g.mouse, g.mouse_sgr), (2, true));
        feed(&mut g, "\x1b[?1002l");
        assert_eq!(g.mouse, 0);
        feed(&mut g, "\x1b]2;hi there\x07\x1b]52;c;aGVsbG8=\x07");
        assert_eq!(g.title.as_deref(), Some("hi there"));
        assert_eq!(g.clip.as_deref(), Some(&b"hello"[..]));
    }

    #[test]
    fn ring_buffer_keeps_row_order_across_erase() {
        let mut g = Grid::new(4, 3);
        for i in 0..10 {
            feed(&mut g, &format!("{i}\r\n"));
        }
        feed(&mut g, "x");
        assert_eq!((line(&g, 0), line(&g, 1), line(&g, 2)), ("8".into(), "9".into(), "x".into()));
        feed(&mut g, "\x1b[1;1H\x1b[J");
        assert_eq!((line(&g, 0), line(&g, 1), line(&g, 2)), ("".into(), "".into(), "".into()));
        feed(&mut g, "a\r\nb\r\nc\x1bM\x1bM\x1bMz");
        assert_eq!((line(&g, 0), line(&g, 1), line(&g, 2)), (" z".into(), "a".into(), "b".into()));
    }

    #[test]
    fn history_roundtrip_keeps_style_wide_and_marks() {
        let mut g = Grid::new(12, 2);
        feed(&mut g, "\x1b[1;31mก\u{0e48}า\x1b[0m 日x\r\n\r\n\r\n");
        g.scroll_view(2);
        let mut buf = Vec::new();
        let row = g.view_row(0, &mut buf).to_vec();
        assert_eq!((row[0].ch, row[0].comb[0], row[0].attrs, row[0].fg), ('ก', '\u{0e48}', BOLD, ansi()[1]));
        assert_eq!((row[1].ch, row[1].fg), ('า', ansi()[1]));
        assert_eq!((row[3].ch, row[4].ch, row[5].ch), ('日', '\0', 'x'));
        assert_eq!(row[3].fg, def_fg());
    }

    #[test]
    fn command_line_and_block_output() {
        let mut g = Grid::new(20, 8);
        feed(&mut g, "\x1b]133;A\x07$ ls x\r\n\x1b]133;C;cmdline_url=ls%20x%7C%E0%B8%81\x07one\r\ntwo  \r\n\x1b]133;D;1\x07\x1b]133;A\x07$ ");
        let m = &g.marks[0];
        assert_eq!(m.command.as_deref(), Some("ls x|ก"));
        assert_eq!(m.exit, Some(1));
        // A quick command is not reported as finished.
        assert!(g.finished.is_none());
        // Cmd+Shift+C: the last output, without prompt or trailing blanks.
        assert!(g.select_last_output());
        assert_eq!(g.selection_text().as_deref(), Some("one\ntwo"));
        // Cmd-click on the prompt line selects the same; on an output line it does nothing.
        g.sel = None;
        assert!(!g.select_output_from_prompt(1));
        assert!(g.select_output_from_prompt(0));
        assert_eq!(g.selection_text().as_deref(), Some("one\ntwo"));
        // The new prompt has no output yet: the last output is still the previous command's.
        assert!(g.select_last_output());
        assert_eq!(g.selection_text().as_deref(), Some("one\ntwo"));
    }

    #[test]
    fn double_click_selects_one_thai_word() {
        let mut g = Grid::new(30, 3);
        feed(&mut g, "echo สวัสดีครับ ok");
        // Columns: "echo " 0-4, then สวัสดี (5 cells: ส วั ส ดี... ) and ครับ.
        let text = |g: &Grid| g.selection_text().unwrap();
        g.select_word(g.abs_row(0), 6);
        assert_eq!(text(&g), "สวัสดี");
        g.select_word(g.abs_row(0), 10);
        assert_eq!(text(&g), "ครับ");
        g.select_word(g.abs_row(0), 0);
        assert_eq!(text(&g), "echo");
    }

    #[test]
    fn percent_decoding_is_forgiving() {
        assert_eq!(percent_decode(b"a%20b%zz%"), "a b%zz%");
        assert_eq!(percent_decode(b"%1b%5b2J"), "[2J"); // control characters are dropped
        assert_eq!(percent_decode(&b"x".repeat(500)).len(), 200);
    }

    #[test]
    fn command_blocks_from_osc133() {
        let mut g = Grid::new(20, 6);
        feed(&mut g, "\x1b]133;D;0\x07\x1b]133;A\x07$ ls\r\n\x1b]133;C\x07a b\r\n");
        assert_eq!(g.marks.len(), 1);
        assert_eq!((g.marks[0].start, g.marks[0].out), (0, Some(1)));
        feed(&mut g, "\x1b]133;D;2\x07\x1b]133;A\x07$ ");
        assert_eq!((g.marks[0].end, g.marks[0].exit), (Some(2), Some(2)));
        assert_eq!(g.marks.len(), 2);
        assert_eq!(g.mark_at(1).unwrap().start, 0);
        assert_eq!(g.mark_at(2).unwrap().start, 2);
        assert!(g.mark_at(4).is_none());
        // Empty Enter: prompt without a command is dropped by the next D.
        feed(&mut g, "\r\n\x1b]133;D;0\x07\x1b]133;A\x07$ ");
        assert_eq!(g.marks.len(), 2);
    }

    #[test]
    fn tab_status_tracks_last_command_result() {
        let mut g = Grid::new(30, 6);
        assert!(!g.last_command_failed());
        feed(&mut g, "\x1b]133;A\x07$ ls\r\n\x1b]133;C\x07out\r\n");
        assert!(g.running_since().is_some());
        assert!(!g.last_command_failed());
        feed(&mut g, "\x1b]133;D;2\x07\x1b]133;A\x07$ ");
        assert!(g.running_since().is_none());
        assert!(g.last_command_failed());
        feed(&mut g, "true\r\n\x1b]133;C\x07ok\r\n\x1b]133;D;0\x07\x1b]133;A\x07$ ");
        assert!(!g.last_command_failed());
    }

    #[test]
    fn marks_survive_scrolling_and_expire_with_history() {
        let mut g = Grid::new(10, 2);
        feed(&mut g, "\x1b]133;A\x07p\r\n\x1b]133;C\x07o1\r\no2\r\no3\x1b]133;D;0\x07");
        let m = g.marks[0].clone();
        assert_eq!((m.start, m.out), (0, Some(1)));
        assert_eq!((g.pushed, m.end), (2, Some(3)));
        let mut buf = Vec::new();
        assert_eq!(g.abs_line(m.start, &mut buf).unwrap()[0].ch, 'p');
    }

    #[test]
    fn find_across_history_and_screen() {
        let mut g = Grid::new(20, 2);
        feed(&mut g, "Hello world\r\nfoo\r\nbar hello\r\nbaz");
        g.find_all("hello");
        assert_eq!(g.matches, vec![(0, 0, 5), (2, 4, 5)]);
        assert_eq!(g.cur_match, 1);
        g.find_all("Hello");
        assert_eq!(g.matches.len(), 1);
        assert_eq!(g.row_matches(0), &[(0, 0, 5)]);
        assert!(g.row_matches(1).is_empty());
        g.scroll_to(0);
        assert_eq!(g.scroll, 2);
    }

    #[test]
    fn url_detection() {
        let mut g = Grid::new(60, 1);
        feed(&mut g, "see (https://a.io/x?y=1). and http://b.c, ok");
        assert_eq!(g.url_at(0, 10).as_deref(), Some("https://a.io/x?y=1"));
        assert_eq!(g.url_at(0, 33).as_deref(), Some("http://b.c"));
        assert_eq!(g.url_at(0, 1), None);
    }

    #[test]
    fn resize_in_alt_screen_keeps_main_screen() {
        let mut g = Grid::new(10, 3);
        feed(&mut g, "main\r\nscreen\x1b[?1049hvim");
        g.resize(12, 4);
        feed(&mut g, "\x1b[?1049l");
        assert_eq!((line(&g, 0), line(&g, 1)), ("main".into(), "screen".into()));
    }

    #[test]
    fn clear_screen_drops_marks_on_reused_lines() {
        let mut g = Grid::new(20, 6);
        feed(&mut g, "\x1b]133;A\x07$ a\r\n\x1b]133;C\x07out\r\n\x1b]133;D;0\x07\x1b]133;A\x07$ ");
        assert_eq!(g.marks.len(), 2);
        feed(&mut g, "\x1b[H\x1b[2J\x1b]133;D;0\x07\x1b]133;A\x07$ ");
        // The old blocks sat on live lines that were just cleared; only the new prompt remains.
        assert_eq!(g.marks.len(), 1);
        assert_eq!(g.marks[0].start, g.pushed);
        assert!(g.mark_at(g.pushed + 3).is_none());
    }

    #[test]
    fn marks_stay_out_of_alternate_screen_and_survive_its_clear() {
        let mut g = Grid::new(20, 6);
        feed(&mut g, "\x1b]133;A\x07$ false\r\n\x1b]133;C\x07boom\r\n\x1b]133;D;2\x07\x1b]133;A\x07$ ");
        let mark_start = g.marks[0].start;
        assert!(g.mark_at(mark_start).is_some());
        feed(&mut g, "\x1b[?1049h\x1b[HTUI content");
        assert!(g.in_alt);
        assert!(g.mark_at(mark_start).is_none(), "failed mark must not bleed into alternate-screen app");
        feed(&mut g, "\x1b[2J");
        assert_eq!(g.marks.len(), 2, "clearing the alternate screen keeps main-screen marks");
        feed(&mut g, "\x1b[?1049l");
        assert!(!g.in_alt);
        assert!(g.mark_at(mark_start).is_some(), "failed mark returns after leaving alternate screen");
    }

    #[test]
    fn tab_titles_and_cwd() {
        let mut g = Grid::new(20, 2);
        feed(&mut g, "\x1b]2;user@host:~/x\x07\x1b]1;~/x\x07\x1b]2;eza --icons\x07\x1b]1;ls\x07");
        assert_eq!((g.win_title.as_str(), g.tab_title.as_str()), ("eza --icons", "ls"));
        feed(&mut g, "\x1b]7;file://host.local/Users/a%20b/proj\x1b\\");
        assert_eq!(g.cwd.as_deref(), Some("/Users/a b/proj"));
    }

    #[test]
    fn osc0_sets_tab_title_after_osc1() {
        let mut g = Grid::new(30, 2);
        // oh-my-zsh sends OSC 2 then OSC 1 at each prompt.
        feed(&mut g, "\x1b]2;user@host:~/proj\x07\x1b]1;~/proj\x07");
        assert_eq!((g.win_title.as_str(), g.tab_title.as_str()), ("user@host:~/proj", "~/proj"));
        // opencode sets OSC 0 as its session title changes: the tab must follow it.
        feed(&mut g, "\x1b]0;OC | fix tabs\x07");
        assert_eq!((g.win_title.as_str(), g.tab_title.as_str()), ("OC | fix tabs", "OC | fix tabs"));
        // A plain window-title update (OSC 2) still leaves the OSC 1 short tab title alone.
        feed(&mut g, "\x1b]2;long window title\x07");
        assert_eq!((g.win_title.as_str(), g.tab_title.as_str()), ("long window title", "OC | fix tabs"));
    }

    fn text_rows(g: &Grid) -> Vec<String> {
        (0..g.rows).map(|y| line(g, y)).collect()
    }

    #[test]
    fn soft_wrap_is_flagged_and_hard_newline_is_not() {
        let mut g = Grid::new(4, 3);
        feed(&mut g, "abcdef\r\nxy");
        assert!(g.row(0)[3].attrs & WRAPPED != 0);
        assert!(g.row(1)[3].attrs & WRAPPED == 0);
    }

    #[test]
    fn reflow_narrower_then_wider_restores_lines() {
        let mut g = Grid::new(8, 6);
        feed(&mut g, "abcdefgh\r\nxyz\r\nlonger12");
        g.resize(4, 6);
        assert_eq!(text_rows(&g)[..5], ["abcd", "efgh", "xyz", "long", "er12"]);
        g.resize(8, 6);
        assert_eq!(text_rows(&g)[..3], ["abcdefgh", "xyz", "longer12"]);
    }

    #[test]
    fn reflow_keeps_cursor_on_its_text() {
        let mut g = Grid::new(10, 4);
        feed(&mut g, "$ hello wor");
        // Cursor is after "wor" (col 1 of the wrapped second row).
        assert_eq!((g.cy, g.cx), (1, 1));
        g.resize(6, 4);
        assert_eq!(text_rows(&g)[..2], ["$ hell", "o wor"]);
        assert_eq!((g.cy, g.cx), (1, 5));
        feed(&mut g, "ld");
        assert_eq!(text_rows(&g)[..3], ["$ hell", "o worl", "d"]);
        g.resize(20, 4);
        assert_eq!(line(&g, 0), "$ hello world");
        assert_eq!((g.cy, g.cx), (0, 13));
    }

    #[test]
    fn shrinking_rows_scrolls_top_into_history_and_keeps_cursor_row() {
        let mut g = Grid::new(10, 5);
        feed(&mut g, "one\r\ntwo\r\nthree\r\nfour\r\nfive");
        g.resize(10, 3);
        assert_eq!(text_rows(&g), ["three", "four", "five"]);
        assert_eq!((g.cy, g.cx), (2, 4));
        assert_eq!(g.history_len(), 2);
        let mut buf = Vec::new();
        assert_eq!(g.view_row(0, &mut buf)[0].ch, 't');
        g.scroll_view(2);
        assert_eq!(g.view_row(0, &mut buf)[0].ch, 'o');
    }

    #[test]
    fn growing_rows_keeps_text_at_top() {
        let mut g = Grid::new(10, 3);
        feed(&mut g, "a\r\nb");
        g.resize(10, 6);
        assert_eq!(text_rows(&g)[..3], ["a", "b", ""]);
        assert_eq!((g.cy, g.cx), (1, 1));
    }

    #[test]
    fn reflow_remaps_command_marks() {
        let mut g = Grid::new(8, 8);
        feed(&mut g, "\x1b]133;A\x07$ abcdefghij\r\n\x1b]133;C\x07out\r\n\x1b]133;D;0\x07\x1b]133;A\x07$ ");
        let before: Vec<(u64, Option<u64>)> = g.marks.iter().map(|m| (m.start, m.out)).collect();
        assert_eq!(before, vec![(0, Some(2)), (3, None)]);
        g.resize(5, 8);
        // "$ abcdefghij" now takes 3 rows, so the output line and second prompt move down by one.
        let after: Vec<(u64, Option<u64>)> = g.marks.iter().map(|m| (m.start, m.out)).collect();
        assert_eq!(after, vec![(0, Some(3)), (4, None)]);
        assert_eq!(g.abs_line(3, &mut Vec::new()).unwrap()[0].ch, 'o');
    }

    #[test]
    fn reflow_keeps_wide_chars_whole() {
        let mut g = Grid::new(6, 6);
        feed(&mut g, "ab日本cd");
        g.resize(3, 6);
        let rows = text_rows(&g);
        assert_eq!(rows[0], "ab");
        assert!(rows[1].starts_with('日'), "{rows:?}");
    }

    #[test]
    fn cursor_style_requests() {
        let mut g = Grid::new(10, 2);
        feed(&mut g, "\x1b[5 q");
        assert_eq!((g.cursor_shape, g.cursor_blink), (CursorShape::Bar, true));
        feed(&mut g, "\x1b[4 q");
        assert_eq!((g.cursor_shape, g.cursor_blink), (CursorShape::Underline, false));
        feed(&mut g, "\x1b[0 q");
        assert_eq!((g.cursor_shape, g.cursor_blink), (CursorShape::Block, false));
    }

    #[test]
    fn word_and_line_selection() {
        let mut g = Grid::new(10, 4);
        feed(&mut g, "foo bar-baz quux");
        // Row 0: "foo bar-ba", row 1: "z quux".
        g.select_word(0, 5);
        assert_eq!(g.selection_text().as_deref(), Some("bar-ba"));
        g.select_word(0, 3);
        assert_eq!(g.sel, Some(((0, 3), (0, 3))));
        g.select_line(1);
        assert_eq!(g.selection_text().as_deref(), Some("foo bar-baz quux"));
    }

    #[test]
    fn clear_all_wipes_everything() {
        let mut g = Grid::new(5, 2);
        feed(&mut g, "a\r\nb\r\nc\r\nd");
        g.clear_all();
        assert_eq!((g.history_len(), line(&g, 0), line(&g, 1), g.cy, g.cx), (0, "".into(), "".into(), 0, 0));
    }

    #[test]
    fn colour_change_keeps_the_pending_wrap() {
        // zsh writes the last column, resets colours, then a space and CR to force the wrap.
        let mut g = Grid::new(5, 3);
        feed(&mut g, "abcd\x1b[31me\x1b[0m\x1b[39m \r");
        assert_eq!((line(&g, 0), g.cx, g.cy), ("abcde".to_string(), 0, 1));
        // A cursor movement does cancel it.
        let mut g = Grid::new(5, 3);
        feed(&mut g, "abcde\x1b[Cf");
        assert_eq!((line(&g, 0), line(&g, 1)), ("abcdf".to_string(), String::new()));
    }

    #[test]
    fn mode_queries_and_focus_and_sync_modes() {
        let mut g = Grid::new(10, 3);
        feed(&mut g, "\x1b[?1004h\x1b[?2026h");
        assert!(g.focus_events && g.sync_since.is_some());
        feed(&mut g, "\x1b[?2026$p\x1b[?1004$p\x1b[?9999$p");
        assert_eq!(g.reply, b"\x1b[?2026;1$y\x1b[?1004;1$y\x1b[?9999;0$y");
        feed(&mut g, "\x1b[?2026l\x1b[?1004l");
        assert!(!g.focus_events && g.sync_since.is_none());
    }

    /// Developer tool: `CAP=file COLS=80 cargo test replay_capture -- --ignored --nocapture` feeds
    /// bytes recorded from a real program (or `LITTY_LOG`) through the grid and prints the screen.
    #[test]
    #[ignore]
    fn replay_capture() {
        let bytes = std::fs::read(std::env::var("CAP").unwrap()).unwrap();
        let cols = std::env::var("COLS").ok().and_then(|c| c.parse().ok()).unwrap_or(80);
        let mut g = Grid::new(cols, 24);
        Parser::new().advance(&mut g, &bytes);
        for y in 0..g.rows {
            eprintln!("{y:2}|{}", g.row(y).iter().map(|c| c.ch).collect::<String>().trim_end());
        }
        eprintln!("cursor {} {}", g.cx, g.cy);
    }

    #[test]
    fn colour_queries_are_answered() {
        let mut g = Grid::new(10, 3);
        feed(&mut g, "\x1b]11;?\x07\x1b]10;?\x1b\\\x1b]4;1;?\x07");
        let reply = String::from_utf8(g.reply.clone()).unwrap();
        let hex4 = |c: u32| format!("rgb:{:04x}/{:04x}/{:04x}", ((c >> 16) & 255) * 257, ((c >> 8) & 255) * 257, (c & 255) * 257);
        let expected = format!("\x1b]11;{}\x07\x1b]10;{}\x1b\\\x1b]4;1;{}\x07", hex4(def_bg()), hex4(def_fg()), hex4(ansi()[1]));
        assert_eq!(reply, expected);
    }

    #[test]
    fn status_report_and_keyboard_protocol_queries() {
        let mut g = Grid::new(10, 3);
        feed(&mut g, "\x1b[5n\x1b[?u");
        assert_eq!(g.reply, b"\x1b[0n\x1b[?0u");
    }
}
