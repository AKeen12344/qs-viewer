//! Text as outlines.
//!
//! QSpice draws schematic text in Tahoma, which is not freely redistributable.
//! This crate embeds DejaVu Sans Condensed instead (a free face of similar
//! design; at 90 % width it is also close to Tahoma’s proportions) and converts
//! text to glyph outlines, scaled so that capital letters have the height the
//! reference gives for Tahoma. The on-screen viewer, the SVG export and the PNG
//! export all draw the very same shapes, and an exported SVG needs no fonts to
//! display. Individual glyph widths still differ a little from Tahoma’s.
//!
//! Text is placed the way a text-drawing API places it: the anchor refers to
//! the font’s *line box* (ascent above the baseline, descent below), not to the
//! ink of the capitals. The box follows Tahoma’s metrics. This was fitted to a
//! centred attribute in QSpice’s own inductor symbol; see the README.
//!
//! Text space, used throughout, has its origin at the anchor, X along the
//! reading direction and Y pointing **down**.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};

use ttf_parser::{Face, GlyphId, OutlineBuilder};

static FONT_BYTES: &[u8] = include_bytes!("../assets/DejaVuSansCondensed.ttf");

/// Distance from the baseline to the top of the line box, in ems (Tahoma).
pub const LINE_ASCENT_EM: f64 = 1.0005;
/// Distance from the baseline to the bottom of the line box, in ems (Tahoma).
pub const LINE_DESCENT_EM: f64 = 0.2065;

/// Height of a capital letter, in schematic units, per 1.0 of font size
/// (“about 116 units per 1.0 of font size” in the format reference).
pub const CAP_HEIGHT_PER_SIZE: f64 = 116.0;

/// One drawing command of a glyph outline, in font units with Y up.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum GCmd {
    M(f32, f32),
    L(f32, f32),
    Q(f32, f32, f32, f32),
    C(f32, f32, f32, f32, f32, f32),
    Z,
}

#[derive(Debug, Default)]
pub struct Outline {
    pub cmds: Vec<GCmd>,
}

struct Collector(Vec<GCmd>);

impl OutlineBuilder for Collector {
    fn move_to(&mut self, x: f32, y: f32) {
        self.0.push(GCmd::M(x, y));
    }
    fn line_to(&mut self, x: f32, y: f32) {
        self.0.push(GCmd::L(x, y));
    }
    fn quad_to(&mut self, x1: f32, y1: f32, x: f32, y: f32) {
        self.0.push(GCmd::Q(x1, y1, x, y));
    }
    fn curve_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32) {
        self.0.push(GCmd::C(x1, y1, x2, y2, x, y));
    }
    fn close(&mut self) {
        self.0.push(GCmd::Z);
    }
}

/// The embedded font.
pub struct Font {
    face: Face<'static>,
    pub units_per_em: f64,
    /// Capital height as a fraction of the em.
    pub cap_ratio: f64,
    /// Distance between baselines as a fraction of the em.
    cache: Mutex<HashMap<u16, Arc<Outline>>>,
}

impl Font {
    /// The process-wide font instance.
    pub fn get() -> &'static Font {
        static FONT: OnceLock<Font> = OnceLock::new();
        FONT.get_or_init(|| {
            let face = Face::parse(FONT_BYTES, 0).expect("embedded font is valid");
            let upm = face.units_per_em() as f64;
            let cap = face
                .capital_height()
                .map(|c| c as f64 / upm)
                .unwrap_or(0.729);
            Font {
                face,
                units_per_em: upm,
                cap_ratio: cap,
                cache: Mutex::new(HashMap::new()),
            }
        })
    }

    pub fn glyph_id(&self, c: char) -> u16 {
        self.face.glyph_index(c).map_or(0, |g| g.0)
    }

    /// Advance width in font units.
    pub fn advance(&self, gid: u16) -> f64 {
        self.face.glyph_hor_advance(GlyphId(gid)).unwrap_or(0) as f64
    }

    /// The outline of a glyph (cached). Empty for blank glyphs.
    pub fn outline(&self, gid: u16) -> Arc<Outline> {
        let mut cache = self.cache.lock().expect("font cache poisoned");
        cache
            .entry(gid)
            .or_insert_with(|| {
                let mut c = Collector(Vec::new());
                let _ = self.face.outline_glyph(GlyphId(gid), &mut c);
                Arc::new(Outline { cmds: c.0 })
            })
            .clone()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HAlign {
    Left,
    Center,
    Right,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VAlign {
    Top,
    Center,
    Bottom,
}

/// A glyph positioned in text space; `(x, y)` is the baseline origin.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PlacedGlyph {
    pub gid: u16,
    pub x: f64,
    pub y: f64,
}

/// An overbar, in text space.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Bar {
    pub x0: f64,
    pub x1: f64,
    pub y: f64,
}

/// Laid-out text, in text space.
#[derive(Clone, Debug, Default)]
pub struct TextBlock {
    pub glyphs: Vec<PlacedGlyph>,
    pub bars: Vec<Bar>,
    pub bar_width: f64,
    /// Font units → text-space units.
    pub scale: f64,
    /// The em size in text-space units.
    pub em: f64,
    /// `[x0, y0, x1, y1]`; empty text has a zero-size box at the origin.
    pub bbox: [f64; 4],
}

/// The marker that precedes each overbarred character.
pub const OVERBAR_MARK: char = '\u{ac}';

/// Lays out `text` (lines separated by `\n`) at font size `size`, so that the
/// point of the text selected by `h` and `v` lies on the origin.
///
/// Each line is aligned on its own by the horizontal alignment: flush left for
/// `Left`, flush right for `Right`, centred otherwise.
pub fn layout(text: &str, size: f64, h: HAlign, v: VAlign) -> TextBlock {
    let font = Font::get();
    let em = CAP_HEIGHT_PER_SIZE * size / font.cap_ratio;
    let scale = em / font.units_per_em;
    let cap = CAP_HEIGHT_PER_SIZE * size;
    let asc = LINE_ASCENT_EM * em;
    let desc = LINE_DESCENT_EM * em;
    let pitch = asc + desc;

    let lines: Vec<&str> = text.split('\n').collect();
    let n = lines.len();
    // the line box of the whole block: top of the first line to bottom of the last
    let height = asc + (n - 1) as f64 * pitch + desc;
    let first_baseline = match v {
        VAlign::Top => asc,
        VAlign::Center => -height / 2.0 + asc,
        VAlign::Bottom => -(desc + (n - 1) as f64 * pitch),
    };

    let mut block = TextBlock {
        scale,
        em,
        bar_width: 0.055 * em,
        ..TextBlock::default()
    };
    let (mut bx0, mut bx1) = (f64::INFINITY, f64::NEG_INFINITY);

    for (i, line) in lines.iter().enumerate() {
        let baseline = first_baseline + i as f64 * pitch;

        // Characters, with the overbar markers folded into a flag.
        let mut chars: Vec<(char, bool)> = Vec::new();
        let mut it = line.chars().peekable();
        while let Some(c) = it.next() {
            if c == OVERBAR_MARK && it.peek().is_some() {
                chars.push((it.next().unwrap(), true));
            } else {
                chars.push((c, false));
            }
        }

        let advances: Vec<f64> = chars
            .iter()
            .map(|&(c, _)| {
                let c = if c == '\t' { ' ' } else { c };
                font.advance(font.glyph_id(c)) * scale
            })
            .collect();
        let width: f64 = advances.iter().sum();
        let x_start = match h {
            HAlign::Left => 0.0,
            HAlign::Center => -width / 2.0,
            HAlign::Right => -width,
        };

        let mut x = x_start;
        let mut bar_from: Option<f64> = None;
        for (k, &(c, barred)) in chars.iter().enumerate() {
            if barred && bar_from.is_none() {
                bar_from = Some(x);
            }
            if !barred {
                if let Some(x0) = bar_from.take() {
                    block.bars.push(Bar {
                        x0,
                        x1: x,
                        y: baseline - cap - 0.09 * em,
                    });
                }
            }
            if !c.is_whitespace() && !c.is_control() {
                block.glyphs.push(PlacedGlyph {
                    gid: font.glyph_id(c),
                    x,
                    y: baseline,
                });
            }
            x += advances[k];
        }
        if let Some(x0) = bar_from {
            block.bars.push(Bar {
                x0,
                x1: x,
                y: baseline - cap - 0.09 * em,
            });
        }

        bx0 = bx0.min(x_start);
        bx1 = bx1.max(x_start + width);
    }

    block.bbox = [
        bx0,
        first_baseline - cap,
        bx1,
        first_baseline + (n - 1) as f64 * pitch + desc,
    ];
    block
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn capital_height_matches_the_reference() {
        let f = Font::get();
        assert!((f.cap_ratio - 0.729).abs() < 0.01, "{}", f.cap_ratio);
        // The cap line is 116 units above the baseline, whatever the alignment.
        let b = layout("H", 1.0, HAlign::Left, VAlign::Top);
        assert!((b.bbox[3] - b.glyphs[0].y - LINE_DESCENT_EM * b.em).abs() < 1e-9);
        assert!((b.glyphs[0].y - b.bbox[1] - 116.0).abs() < 1e-9);
    }

    #[test]
    fn anchor_refers_to_the_line_box() {
        // Top: the line box hangs from the anchor, so the baseline is one ascent below it.
        let t = layout("H", 1.0, HAlign::Left, VAlign::Top);
        assert!((t.glyphs[0].y - LINE_ASCENT_EM * t.em).abs() < 1e-9);
        // Bottom: the baseline is one descent above the anchor.
        let b = layout("H", 1.0, HAlign::Left, VAlign::Bottom);
        assert!((b.glyphs[0].y + LINE_DESCENT_EM * b.em).abs() < 1e-9);
        // Centre: the middle of that box. For size 1 the baseline is about 63 units
        // below the anchor, which puts the middle of the capitals about 5 above it
        // (measured on QSpice's own inductor symbol).
        let c = layout("H", 1.0, HAlign::Left, VAlign::Center);
        assert!((c.glyphs[0].y - 63.4).abs() < 0.5, "{}", c.glyphs[0].y);
        // Two lines are one block, with a full line box between the baselines.
        let two = layout("H\nH", 1.0, HAlign::Left, VAlign::Center);
        let pitch = (LINE_ASCENT_EM + LINE_DESCENT_EM) * two.em;
        assert!((two.glyphs[1].y - two.glyphs[0].y - pitch).abs() < 1e-9);
        assert!(
            (two.glyphs[0].y + two.glyphs[1].y
                - 2.0 * (LINE_ASCENT_EM - LINE_DESCENT_EM) * two.em / 2.0 * 1.0)
                .abs()
                < 1e-6
        );
    }

    #[test]
    fn alignment_places_the_anchor() {
        let l = layout("Hello", 1.0, HAlign::Left, VAlign::Bottom);
        let r = layout("Hello", 1.0, HAlign::Right, VAlign::Bottom);
        let c = layout("Hello", 1.0, HAlign::Center, VAlign::Bottom);
        assert_eq!(l.bbox[0], 0.0);
        assert!((r.bbox[2]).abs() < 1e-9);
        assert!((c.bbox[0] + c.bbox[2]).abs() < 1e-9);
        assert!(
            l.bbox[3] <= 1e-9 && l.bbox[3] > -1e-9,
            "bottom edge on the anchor"
        );
    }

    #[test]
    fn overbars_and_multiline() {
        let b = layout("\u{ac}Q\u{ac}\u{ac}", 1.0, HAlign::Left, VAlign::Top);
        // "¬Q" barred, then a lone-trailing "¬¬" -> second ¬ is barred ¬ ... one bar run for Q, one for the last glyph
        assert!(!b.bars.is_empty());
        let m = layout("one\ntwo", 1.0, HAlign::Center, VAlign::Top);
        assert!(m.glyphs.iter().any(|g| g.y > 200.0), "second line is lower");
        assert_eq!(layout("", 1.0, HAlign::Left, VAlign::Top).glyphs.len(), 0);
    }

    #[test]
    fn outlines_exist() {
        let f = Font::get();
        let gid = f.glyph_id('A');
        assert!(gid != 0);
        assert!(!f.outline(gid).cmds.is_empty());
        assert!(f.outline(f.glyph_id(' ')).cmds.is_empty());
        // µ, Ω and ¬ are all present
        for c in ['µ', 'Ω', '¬'] {
            assert_ne!(f.glyph_id(c), 0, "{c}");
        }
    }
}
