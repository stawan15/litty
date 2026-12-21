use ab_glyph::{Font as _, FontRef, GlyphId, PxScale, ScaleFont};
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

/// Regular, bold, italic, bold-italic. An empty path means the face is missing; bold is then
/// synthesized and italic falls back to regular.
struct Family {
    files: [&'static str; 4],
    index: [u32; 4],
}

/// The directory holding `name`: `dir` itself or a folder up to `depth` levels below it (font
/// installers often unpack into a subfolder such as `fonts/MapleMono-NF/`).
fn find_font(dir: &std::path::Path, name: &str, depth: u32) -> Option<std::path::PathBuf> {
    if dir.join(name).exists() {
        return Some(dir.to_path_buf());
    }
    let entries = std::fs::read_dir(dir).ok().filter(|_| depth > 0)?;
    entries.flatten().filter(|e| e.file_type().is_ok_and(|t| t.is_dir())).find_map(|e| find_font(&e.path(), name, depth - 1))
}

/// Maple Mono NF (a rounded monospace font with Nerd Font icons) if installed in a user font
/// directory; it is preferred over the system fonts below.
fn user_family() -> Option<&'static Family> {
    static USER: OnceLock<Option<Family>> = OnceLock::new();
    USER.get_or_init(|| {
        let home = std::env::var("HOME").ok()?;
        let dir = ["Library/Fonts", ".local/share/fonts", ".fonts"]
            .iter()
            .find_map(|d| find_font(&std::path::Path::new(&home).join(d), "MapleMono-NF-Regular.ttf", 2))?;
        let dir = dir.display();
        // Leaked once: the paths live for the whole run.
        let path = |style: &str| -> &'static str { Box::leak(format!("{dir}/MapleMono-NF-{style}.ttf").into_boxed_str()) };
        Some(Family { files: [path("Regular"), path("Bold"), path("Italic"), path("BoldItalic")], index: [0; 4] })
    })
    .as_ref()
}

/// The font the config names (`font = ...`), preferred over everything else.
fn config_family() -> Option<&'static Family> {
    // The font named when last looked up; looked up again when the settings name another.
    static CONFIG: Mutex<Option<(String, Option<&'static Family>)>> = Mutex::new(None);
    let want = crate::config::get().font.clone()?;
    let mut cache = crate::lock(&CONFIG);
    if let Some((_, family)) = cache.as_ref().filter(|(name, _)| *name == want) {
        return *family;
    }
    let leak = |p: String| -> &'static str { Box::leak(p.into_boxed_str()) };
    let family = font_path(&want).map(|regular| {
        // Bold and italic are the files named like the regular one (…-Regular.ttf → …-Bold.ttf).
        let sibling = |style: &str| {
            let p = regular.replacen("Regular", style, 1);
            if p != regular && std::path::Path::new(&p).exists() { leak(p) } else { "" }
        };
        let files = [sibling("Bold"), sibling("Italic"), sibling("BoldItalic")];
        &*Box::leak(Box::new(Family { files: [leak(regular.clone()), files[0], files[1], files[2]], index: [0; 4] }))
    });
    *cache = Some((want, family));
    family
}

/// A font file for `want`: a path (`~/` allowed), or a family name looked up with fontconfig and
/// then in the usual font folders (file named `<Family>-Regular.ttf` or `<Family>.ttf`, spaces ignored).
fn font_path(want: &str) -> Option<String> {
    let home = std::env::var("HOME").unwrap_or_default();
    if want.contains('/') {
        let path = want.strip_prefix("~/").map_or(want.to_string(), |rest| format!("{home}/{rest}"));
        return std::path::Path::new(&path).exists().then_some(path);
    }
    let norm = |s: &str| s.chars().filter(|c| c.is_alphanumeric()).collect::<String>().to_lowercase();
    let name = norm(want);
    // fc-match always answers, falling back to another family; only accept the one asked for.
    if let Ok(out) = std::process::Command::new("fc-match").args(["-f", "%{family}\n%{file}", &format!("{want}:style=Regular")]).output() {
        let out = String::from_utf8_lossy(&out.stdout);
        if let Some((families, file)) = out.split_once('\n') {
            if families.split(',').any(|f| norm(f) == name) {
                return Some(file.trim().to_string());
            }
        }
    }
    fn walk(dir: &std::path::Path, depth: u32, hit: &dyn Fn(&str) -> bool) -> Option<String> {
        for e in std::fs::read_dir(dir).ok()?.flatten() {
            let path = e.path();
            if e.file_type().is_ok_and(|t| t.is_dir()) {
                if let Some(found) = (depth > 0).then(|| walk(&path, depth - 1, hit)).flatten() {
                    return Some(found);
                }
            } else if let (Some(stem), Some("ttf" | "otf")) = (path.file_stem().and_then(|s| s.to_str()), path.extension().and_then(|s| s.to_str())) {
                if hit(stem) {
                    return path.to_str().map(String::from);
                }
            }
        }
        None
    }
    let hit = |stem: &str| norm(stem) == name || norm(stem) == format!("{name}regular");
    ["Library/Fonts", ".local/share/fonts", ".fonts"]
        .iter()
        .map(|d| format!("{home}/{d}"))
        .chain(["/Library/Fonts", "/System/Library/Fonts", "/usr/local/share/fonts", "/usr/share/fonts"].map(String::from))
        .find_map(|d| walk(std::path::Path::new(&d), 3, &hit))
}

const MENLO: &str = "/System/Library/Fonts/Menlo.ttc";

const FAMILIES: &[Family] = &[
    Family { files: [MENLO; 4], index: [0, 1, 2, 3] },
    Family { files: ["/System/Library/Fonts/Monaco.ttf", "", "", ""], index: [0; 4] },
    Family {
        files: [
            "/usr/share/fonts/truetype/dejavu/DejaVuSansMono.ttf",
            "/usr/share/fonts/truetype/dejavu/DejaVuSansMono-Bold.ttf",
            "/usr/share/fonts/truetype/dejavu/DejaVuSansMono-Oblique.ttf",
            "/usr/share/fonts/truetype/dejavu/DejaVuSansMono-BoldOblique.ttf",
        ],
        index: [0; 4],
    },
    Family {
        files: [
            "/usr/share/fonts/TTF/DejaVuSansMono.ttf",
            "/usr/share/fonts/TTF/DejaVuSansMono-Bold.ttf",
            "/usr/share/fonts/TTF/DejaVuSansMono-Oblique.ttf",
            "/usr/share/fonts/TTF/DejaVuSansMono-BoldOblique.ttf",
        ],
        index: [0; 4],
    },
    Family {
        // openSUSE keeps fonts flat in /usr/share/fonts/truetype.
        files: [
            "/usr/share/fonts/truetype/DejaVuSansMono.ttf",
            "/usr/share/fonts/truetype/DejaVuSansMono-Bold.ttf",
            "/usr/share/fonts/truetype/DejaVuSansMono-Oblique.ttf",
            "/usr/share/fonts/truetype/DejaVuSansMono-BoldOblique.ttf",
        ],
        index: [0; 4],
    },
    Family {
        files: [
            "/usr/share/fonts/liberation/LiberationMono-Regular.ttf",
            "/usr/share/fonts/liberation/LiberationMono-Bold.ttf",
            "/usr/share/fonts/liberation/LiberationMono-Italic.ttf",
            "/usr/share/fonts/liberation/LiberationMono-BoldItalic.ttf",
        ],
        index: [0; 4],
    },
    Family {
        files: [
            "/usr/share/fonts/truetype/liberation/LiberationMono-Regular.ttf",
            "/usr/share/fonts/truetype/liberation/LiberationMono-Bold.ttf",
            "/usr/share/fonts/truetype/liberation/LiberationMono-Italic.ttf",
            "/usr/share/fonts/truetype/liberation/LiberationMono-BoldItalic.ttf",
        ],
        index: [0; 4],
    },
];

// Loaded lazily, in order, only when a glyph is missing from the primary font.
const FALLBACK: &[&str] = &[
    "/System/Library/Fonts/Supplemental/Ayuthaya.ttf",
    "/usr/share/fonts/truetype/noto/NotoSansThai-Regular.ttf",
    "/usr/share/fonts/noto/NotoSansThai-Regular.ttf",
    "/usr/share/fonts/truetype/tlwg/Loma.ttf",
    "/System/Library/Fonts/Supplemental/Arial Unicode.ttf",
    "/System/Library/Fonts/Apple Symbols.ttf",
    "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
];

/// Nerd Font icons (Symbols Nerd Font Mono, MIT), so prompts and file listings that use them work
/// with any primary font. Built in: the pages are only read from the binary once an icon is drawn.
static SYMBOLS: &[u8] = include_bytes!("../assets/SymbolsNerdFontMono-Regular.ttf");

/// Nerd Font icons live in the Unicode private use areas.
fn is_private_use(ch: char) -> bool {
    matches!(ch, '\u{e000}'..='\u{f8ff}' | '\u{f0000}'..)
}

/// Placement of a rasterized glyph relative to the pen on the baseline.
pub struct Metrics {
    pub xmin: i32,
    /// Distance from the baseline up to the bottom of the bitmap (negative for descenders).
    pub ymin: i32,
    pub width: usize,
    pub height: usize,
    pub advance_width: f32,
}

pub struct Glyph {
    pub m: Metrics,
    pub bmp: Vec<u8>,
}

/// Font file contents, read once per path and kept for the process lifetime so faces can borrow
/// them ('static) and zooming (which rebuilds `Fonts`) never re-reads or duplicates a file.
pub(crate) fn font_data(path: &str) -> Option<&'static [u8]> {
    static CACHE: OnceLock<Mutex<HashMap<String, &'static [u8]>>> = OnceLock::new();
    let mut cache = crate::lock(CACHE.get_or_init(Default::default));
    if let Some(d) = cache.get(path) {
        return Some(d);
    }
    let data: &'static [u8] = Box::leak(std::fs::read(path).ok()?.into_boxed_slice());
    cache.insert(path.to_string(), data);
    Some(data)
}

/// One font face at a fixed pixel size. ab_glyph reads outlines lazily, so a large Nerd Font
/// costs only its file size (fontdue parsed every glyph up front: ~50 MB extra).
struct Face {
    font: FontRef<'static>,
    /// For OpenType shaping (ligatures).
    shaper: Option<rustybuzz::Face<'static>>,
    scale: PxScale,
}

impl Face {
    fn load(path: &str, index: u32, px: f32) -> Option<Face> {
        Face::from_data(font_data(path)?, index, px)
    }

    fn from_data(data: &'static [u8], index: u32, px: f32) -> Option<Face> {
        let font = FontRef::try_from_slice_and_index(data, index).ok()?;
        // `px` is the em size; PxScale is the ascent-to-descent height.
        let scale = PxScale::from(px * font.height_unscaled() / font.units_per_em()?);
        Some(Face { font, shaper: rustybuzz::Face::from_slice(data, index), scale })
    }

    fn has(&self, ch: char) -> bool {
        self.font.glyph_id(ch).0 != 0
    }

    fn advance(&self, id: GlyphId) -> f32 {
        self.font.as_scaled(self.scale).h_advance(id)
    }

    fn rasterize(&self, ch: char, embolden: bool) -> Glyph {
        self.rasterize_id(self.font.glyph_id(ch), embolden)
    }

    fn rasterize_id(&self, id: GlyphId, embolden: bool) -> Glyph {
        let advance_width = self.advance(id);
        let glyph = id.with_scale(self.scale);
        let Some(outline) = self.font.outline_glyph(glyph) else {
            return Glyph { m: Metrics { xmin: 0, ymin: 0, width: 0, height: 0, advance_width }, bmp: Vec::new() };
        };
        let b = outline.px_bounds();
        let (w, h) = (b.width() as usize, b.height() as usize);
        let mut bmp = vec![0u8; w * h];
        outline.draw(|x, y, c| {
            if (x as usize) < w && (y as usize) < h {
                bmp[y as usize * w + x as usize] = (c * 255.0).round() as u8;
            }
        });
        let mut m = Metrics { xmin: b.min.x as i32, ymin: -(b.max.y as i32), width: w, height: h, advance_width };
        if embolden && w > 0 {
            // Synthetic bold: smear one pixel to the right.
            let mut out = vec![0u8; (w + 1) * h];
            for r in 0..h {
                for c in 0..=w {
                    let cur = if c < w { bmp[r * w + c] } else { 0 };
                    let prev = if c > 0 { bmp[r * w + c - 1] } else { 0 };
                    out[r * (w + 1) + c] = cur.max(prev);
                }
            }
            (bmp, m.width) = (out, w + 1);
        }
        Glyph { m, bmp }
    }
}

pub struct Fonts {
    family: &'static Family,
    faces: [Option<Face>; 4],
    tried: [bool; 4],
    fallbacks: Vec<Face>,
    /// The built-in Nerd Font icons, parsed on first use.
    symbols: Option<Option<Face>>,
    next_fallback: usize,
    /// How many of fontconfig's finds (`FC_FOUND`) are in `fallbacks`.
    fc_loaded: usize,
    px: f32,
    ascii: [Vec<Option<Glyph>>; 4],
    other: HashMap<(char, u8), Glyph>,
    by_id: HashMap<(u16, u8), Glyph>,
    /// Whether runs of symbols are shaped so the font's ligatures apply (Maple Mono).
    pub ligatures: bool,
    pub emoji: crate::emoji::Emoji,
    pub cell_w: usize,
    pub cell_h: usize,
    pub ascent: i32,
}

impl Fonts {
    pub fn new(px: f32) -> Self {
        let (family, regular) = config_family()
            .into_iter()
            .chain(user_family())
            .chain(FAMILIES.iter())
            .find_map(|f| Face::load(f.files[0], f.index[0], px).map(|face| (f, face)))
            .expect("no monospace font found");
        let scaled = regular.font.as_scaled(regular.scale);
        let raw_h = (scaled.ascent() - scaled.descent()).ceil();
        let lh = crate::config::get().line_height.clamp(1.0, 1.8);
        let cell_h = (raw_h * lh).round().max(raw_h) as usize;
        let extra = cell_h as f32 - raw_h;
        Fonts {
            cell_w: regular.advance(regular.font.glyph_id('M')).round() as usize,
            cell_h,
            ascent: (scaled.ascent() + extra * 0.5).round() as i32,
            family,
            faces: [Some(regular), None, None, None],
            tried: [true, false, false, false],
            fallbacks: Vec::new(),
            symbols: None,
            next_fallback: 0,
            fc_loaded: 0,
            px,
            ascii: std::array::from_fn(|_| (0..128).map(|_| None).collect()),
            other: HashMap::new(),
            by_id: HashMap::new(),
            ligatures: config_family().into_iter().chain(user_family()).any(|u| std::ptr::eq(u, family)),
            emoji: Default::default(),
        }
    }

    /// `style` is the cell's BOLD | ITALIC bits.
    pub fn glyph(&mut self, ch: char, style: u8) -> &Glyph {
        let s = style as usize & 3;
        if (ch as usize) < 128 {
            if self.ascii[s][ch as usize].is_none() {
                self.ascii[s][ch as usize] = Some(self.raster(ch, style & 3));
            }
            return self.ascii[s][ch as usize].as_ref().unwrap();
        }
        if !self.other.contains_key(&(ch, style & 3)) {
            let g = self.raster(ch, style & 3);
            self.other.insert((ch, style & 3), g);
        }
        &self.other[&(ch, style & 3)]
    }

    fn ensure_face(&mut self, s: usize) {
        if !self.tried[s] {
            self.tried[s] = true;
            let f = self.family;
            if !f.files[s].is_empty() {
                self.faces[s] = Face::load(f.files[s], f.index[s], self.px);
            }
        }
    }

    /// Shape a run of characters with the styled face and return one glyph id per character,
    /// or None if the run can't be shaped 1:1 (missing glyphs, or the font merged clusters).
    pub fn shape(&mut self, text: &str, style: u8) -> Option<Vec<u16>> {
        let s = style as usize & 3;
        self.ensure_face(s);
        let face = self.faces[s].as_ref().or(self.faces[0].as_ref())?;
        if !text.chars().all(|c| face.has(c)) {
            return None;
        }
        let mut buf = rustybuzz::UnicodeBuffer::new();
        buf.push_str(text);
        buf.set_direction(rustybuzz::Direction::LeftToRight);
        let out = rustybuzz::shape(face.shaper.as_ref()?, &[], buf);
        let infos = out.glyph_infos();
        (infos.len() == text.chars().count()).then(|| infos.iter().map(|i| i.glyph_id as u16).collect())
    }

    /// A glyph by id (from `shape`), in the same face `shape` used.
    pub fn glyph_by_id(&mut self, id: u16, style: u8) -> &Glyph {
        let s = style as usize & 3;
        if !self.by_id.contains_key(&(id, s as u8)) {
            self.ensure_face(s);
            let (face, genuine) = match &self.faces[s] {
                Some(f) => (f, true),
                None => (self.faces[0].as_ref().unwrap(), s == 0),
            };
            let g = face.rasterize_id(GlyphId(id), s & 1 != 0 && !genuine);
            self.by_id.insert((id, s as u8), g);
        }
        &self.by_id[&(id, s as u8)]
    }

    fn raster(&mut self, ch: char, style: u8) -> Glyph {
        let (px, s) = (self.px, style as usize);
        self.ensure_face(s);
        let bold = style & 1 != 0;
        // Use the styled face if it exists; otherwise regular (bold gets synthesized).
        let (face, genuine) = match &self.faces[s] {
            Some(f) => (f, true),
            None => (self.faces[0].as_ref().unwrap(), s == 0),
        };
        if face.has(ch) {
            return face.rasterize(ch, bold && !genuine);
        }
        if is_private_use(ch)
            && let Some(f) = self.symbols.get_or_insert_with(|| Face::from_data(SYMBOLS, 0, px)).as_ref().filter(|f| f.has(ch))
        {
            return f.rasterize(ch, bold);
        }
        if let Some(f) = self.fallbacks.iter().find(|f| f.has(ch)) {
            return f.rasterize(ch, bold);
        }
        while self.next_fallback < FALLBACK.len() {
            let path = FALLBACK[self.next_fallback];
            self.next_fallback += 1;
            if let Some(f) = Face::load(path, 0, px) {
                let hit = f.has(ch);
                self.fallbacks.push(f);
                if hit {
                    return self.fallbacks.last().unwrap().rasterize(ch, bold);
                }
            }
        }
        // Fonts fontconfig found earlier (maybe at another zoom level), then ask it about `ch`.
        let found = crate::lock(fc_found()).clone();
        for path in found[self.fc_loaded..].iter().copied().chain(std::iter::from_fn(|| fc_lookup(ch)).take(1)) {
            self.fc_loaded += 1;
            if let Some(f) = Face::load(path, 0, px) {
                let hit = f.has(ch);
                self.fallbacks.push(f);
                if hit {
                    return self.fallbacks.last().unwrap().rasterize(ch, bold);
                }
            }
        }
        self.faces[0].as_ref().unwrap().rasterize(ch, false)
    }
}

/// Font files fontconfig suggested this run, in the order found.
fn fc_found() -> &'static Mutex<Vec<&'static str>> {
    static FOUND: OnceLock<Mutex<Vec<&'static str>>> = OnceLock::new();
    FOUND.get_or_init(Default::default)
}

/// Ask fontconfig (`fc-match`) for a font that has `ch`, for scripts the built-in list misses
/// (CJK, Indic, …). Each ask is a process, so there are at most 32 per run, and a font that was
/// already suggested (and so lacks `ch`) is not returned again.
fn fc_lookup(ch: char) -> Option<&'static str> {
    static LEFT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(32);
    if ch.is_control() || is_private_use(ch) || LEFT.try_update(std::sync::atomic::Ordering::Relaxed, std::sync::atomic::Ordering::Relaxed, |n| n.checked_sub(1)).is_err() {
        return None;
    }
    let out = std::process::Command::new("fc-match").args(["-f", "%{file}", &format!(":charset={:x}", ch as u32)]).output().ok()?;
    let path = String::from_utf8(out.stdout).ok().filter(|p| p.ends_with(".ttf") || p.ends_with(".otf") || p.ends_with(".ttc"))?;
    let mut found = crate::lock(fc_found());
    if found.contains(&path.as_str()) {
        return None;
    }
    let path: &'static str = Box::leak(path.into_boxed_str());
    found.push(path);
    Some(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn menlo_faces_are_in_style_order() {
        if !std::path::Path::new(MENLO).exists() {
            return;
        }
        // Compare ink coverage of a glyph: bold faces must be heavier than their regular pair,
        // and italic must differ in shape from upright.
        let ink = |i: u32| {
            let g = Face::load(MENLO, i, 40.0).unwrap().rasterize('l', false);
            (g.bmp.iter().map(|&v| v as u32).sum::<u32>(), g.m.xmin, g.m.width)
        };
        let [r, b, i, bi] = [ink(0), ink(1), ink(2), ink(3)];
        assert!(b.0 > r.0 && bi.0 > i.0, "bold heavier: {r:?} {b:?} {i:?} {bi:?}");
        assert!(i != r && bi != b, "italic differs: {r:?} {b:?} {i:?} {bi:?}");
    }

    #[test]
    fn latin1_symbols_use_unicode_cmap() {
        // Menlo's Mac Roman cmap subtable once made U+00B7 render as a summation sign.
        let mut f = Fonts::new(28.0);
        let dot = f.glyph('\u{b7}', 0).bmp.clone();
        let sum = f.glyph('\u{2211}', 0).bmp.clone();
        assert_ne!(dot, sum);
    }

    #[test]
    fn bold_glyph_differs_from_regular() {
        let mut f = Fonts::new(28.0);
        let reg = f.glyph('a', 0).bmp.clone();
        let bold = f.glyph('a', 1).bmp.clone();
        assert_ne!(reg, bold);
    }

    #[test]
    fn cell_is_sane_and_thai_marks_have_zero_advance() {
        let mut f = Fonts::new(28.0);
        assert!((10..30).contains(&f.cell_w) && (20..50).contains(&f.cell_h));
        // Depends on a Thai font (Ayuthaya on macOS) being installed; CI's Linux image has none.
        if cfg!(target_os = "macos") {
            assert_eq!(f.glyph('\u{0e48}', 0).m.advance_width, 0.0);
        }
    }

    #[test]
    fn fonts_are_found_by_path_or_family_name() {
        let Some(maple) = user_family() else { return }; // needs Maple Mono NF installed
        assert_eq!(font_path(maple.files[0]).as_deref(), Some(maple.files[0]));
        let found = font_path("Maple Mono NF").expect("found by family name");
        assert!(found.ends_with("MapleMono-NF-Regular.ttf"), "{found}");
        assert_eq!(font_path("No Such Font Family"), None);
    }

    #[test]
    fn nerd_font_icons_are_built_in() {
        let mut f = Fonts::new(28.0);
        let tofu = f.glyph('\u{10fffd}', 0).bmp.clone();
        for icon in ['\u{f015}', '\u{e0b0}', '\u{f0219}'] {
            let g = f.glyph(icon, 0);
            assert!(g.m.width > 0 && g.bmp != tofu, "{:x} has no glyph", icon as u32);
        }
    }

    #[test]
    fn maple_ligatures_change_glyphs() {
        let mut f = Fonts::new(28.0);
        if !f.ligatures {
            return; // Maple Mono not installed
        }
        let text = "a => b";
        let ids = f.shape(text, 0).expect("shape");
        let face = f.faces[0].as_ref().unwrap();
        let plain: Vec<u16> = text.chars().map(|c| face.font.glyph_id(c).0).collect();
        assert_eq!(ids.len(), plain.len());
        // '=' and '>' are replaced by ligature parts; letters and spaces are untouched.
        assert_ne!(ids[2..4], plain[2..4]);
        assert_eq!((ids[0], ids[5]), (plain[0], plain[5]));
    }
}
