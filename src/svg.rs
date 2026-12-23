//! SVG export.
//!
//! The output is self-contained: text is written as glyph outlines (so no
//! fonts are needed to view it) and images are embedded as PNG data URLs.

use std::collections::BTreeSet;
use std::fmt::Write as _;

use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine as _;

use crate::font::{Font, GCmd};
use crate::geom::*;
use crate::scene::*;
use crate::theme::Rgba;

/// How to turn a [`Scene`] into a picture.
///
/// The format gives no physical size; the reference’s convention is
/// 1000 schematic units = 1 inch, which is what [`ExportOptions::dpi`] refers to.
#[derive(Clone, Debug, PartialEq)]
pub struct ExportOptions {
    /// Blank border around the drawing, in schematic units.
    pub margin: f64,
    /// Pixels per inch, at 1000 schematic units per inch.
    pub dpi: f64,
    /// Leave the background transparent instead of painting the scene’s colour.
    pub transparent: bool,
    /// Lines are never drawn thinner than this many output pixels, so that the
    /// default 2.5-unit line stays visible at low resolutions. `0` draws every
    /// line at its true width.
    pub min_stroke_px: f64,
}

impl Default for ExportOptions {
    fn default() -> Self {
        ExportOptions {
            margin: 100.0,
            dpi: 300.0,
            transparent: false,
            min_stroke_px: 1.0,
        }
    }
}

impl ExportOptions {
    /// By how much the export multiplies the pixel width of default-width
    /// lines, which QSpice draws 1.5 pixels thick on screen whatever the zoom.
    /// Up to 300 dpi the export keeps exactly that; above it the lines thicken
    /// in proportion, so they stay as thick on paper as at 300 dpi and do not
    /// shrink to hairlines in a high-resolution export.
    pub fn line_scale(&self) -> f64 {
        (self.dpi / 300.0).max(1.0)
    }

    /// Pixels per schematic unit.
    pub fn scale(&self) -> f64 {
        self.dpi / 1000.0
    }

    /// The scene bounds plus the margin.
    fn padded(&self, scene: &Scene) -> Bounds {
        scene.bounds.inflate(self.margin.max(0.0))
    }

    /// Size of the picture in pixels (at least 1×1).
    pub fn pixel_size(&self, scene: &Scene) -> (u32, u32) {
        let a = self.padded(scene);
        let s = self.scale();
        (
            ((a.width() * s).ceil() as u32).max(1),
            ((a.height() * s).ceil() as u32).max(1),
        )
    }

    /// The area drawn, in scene units: the padded bounds, widened by a fraction
    /// of a pixel so that it covers a whole number of pixels exactly. (A viewBox
    /// whose aspect ratio differs from the pixel grid would leave a sliver of
    /// transparent pixels along one edge.)
    pub fn area(&self, scene: &Scene) -> Bounds {
        let c = self.padded(scene).center();
        let (pw, ph) = self.pixel_size(scene);
        let s = self.scale();
        let (hw, hh) = (pw as f64 / s / 2.0, ph as f64 / s / 2.0);
        Bounds::new(c.x - hw, c.y - hh, c.x + hw, c.y + hh)
    }
}

/// Formats a number compactly: at most 3 decimals, no trailing zeros.
fn n(v: f64) -> String {
    let v = if v.abs() < 5e-4 { 0.0 } else { v };
    let mut s = format!("{v:.3}");
    if s.contains('.') {
        while s.ends_with('0') {
            s.pop();
        }
        if s.ends_with('.') {
            s.pop();
        }
    }
    s
}

fn color(c: Rgba) -> String {
    c.hex()
}

fn path_data(segs: &[Seg]) -> String {
    let mut d = String::with_capacity(segs.len() * 16);
    for s in segs {
        match *s {
            Seg::M(p) => write!(d, "M{} {}", n(p.x), n(p.y)),
            Seg::L(p) => write!(d, "L{} {}", n(p.x), n(p.y)),
            Seg::Q(c, p) => write!(d, "Q{} {} {} {}", n(c.x), n(c.y), n(p.x), n(p.y)),
            Seg::C(a, b, p) => {
                write!(
                    d,
                    "C{} {} {} {} {} {}",
                    n(a.x),
                    n(a.y),
                    n(b.x),
                    n(b.y),
                    n(p.x),
                    n(p.y)
                )
            }
            Seg::Z => write!(d, "Z"),
        }
        .expect("writing to a String cannot fail");
    }
    d
}

fn glyph_data(cmds: &[GCmd]) -> String {
    let mut d = String::new();
    for c in cmds {
        match *c {
            GCmd::M(x, y) => write!(d, "M{} {}", n(x as f64), n(y as f64)),
            GCmd::L(x, y) => write!(d, "L{} {}", n(x as f64), n(y as f64)),
            GCmd::Q(a, b, x, y) => write!(
                d,
                "Q{} {} {} {}",
                n(a as f64),
                n(b as f64),
                n(x as f64),
                n(y as f64)
            ),
            GCmd::C(a, b, c, e, x, y) => write!(
                d,
                "C{} {} {} {} {} {}",
                n(a as f64),
                n(b as f64),
                n(c as f64),
                n(e as f64),
                n(x as f64),
                n(y as f64)
            ),
            GCmd::Z => write!(d, "Z"),
        }
        .expect("writing to a String cannot fail");
    }
    d
}

fn matrix(a: &Affine) -> String {
    format!(
        "matrix({} {} {} {} {} {})",
        n(a.m11),
        n(a.m21),
        n(a.m12),
        n(a.m22),
        n(a.tx),
        n(a.ty)
    )
}

fn escape_attr(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('"', "&quot;")
        .replace('<', "&lt;")
}

/// Renders the scene as an SVG document.
pub fn to_svg(scene: &Scene, opts: &ExportOptions) -> String {
    let area = opts.area(scene);
    let (pw, ph) = opts.pixel_size(scene);
    let font = Font::get();
    let mut out = String::with_capacity(64 * 1024);

    let _ = writeln!(out, r#"<?xml version="1.0" encoding="UTF-8"?>"#);
    let title = if scene.name.is_empty() {
        "QSpice schematic".to_owned()
    } else {
        format!("QSpice symbol {}", scene.name)
    };
    let _ = writeln!(
        out,
        r#"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" width="{pw}" height="{ph}" viewBox="{} {} {} {}">"#,
        n(area.x0),
        n(area.y0),
        n(area.width()),
        n(area.height())
    );
    let _ = writeln!(
        out,
        "<title>{}</title>",
        escape_attr(&title).replace('"', "")
    );

    // Glyph outlines, defined once and reused.
    let mut used: BTreeSet<u16> = BTreeSet::new();
    for p in &scene.prims {
        if let Prim::Text(t) = p {
            used.extend(t.block.glyphs.iter().map(|g| g.gid));
        }
    }
    if !used.is_empty() {
        out.push_str("<defs>\n");
        for gid in &used {
            let o = font.outline(*gid);
            let _ = writeln!(out, r#"<path id="g{gid}" d="{}"/>"#, glyph_data(&o.cmds));
        }
        out.push_str("</defs>\n");
    }

    if !opts.transparent {
        let _ = writeln!(
            out,
            r#"<rect x="{}" y="{}" width="{}" height="{}" fill="{}"/>"#,
            n(area.x0),
            n(area.y0),
            n(area.width()),
            n(area.height()),
            color(scene.background)
        );
    }

    for prim in &scene.prims {
        match prim {
            Prim::Path(p) => write_path(&mut out, p, opts),
            Prim::Text(t) => write_text(&mut out, t, font.units_per_em),
            Prim::Image(i) => {
                let img = &scene.images[i.image];
                let _ = writeln!(
                    out,
                    r#"<image width="1" height="1" preserveAspectRatio="none" transform="{}" xlink:href="data:image/png;base64,{}"/>"#,
                    matrix(&i.xf),
                    B64.encode(&img.png)
                );
            }
        }
    }
    out.push_str("</svg>\n");
    out
}

fn write_path(out: &mut String, p: &PathPrim, opts: &ExportOptions) {
    let _ = write!(out, r#"<path d="{}""#, path_data(&p.segs));
    match p.fill {
        Some(f) => {
            let _ = write!(out, r#" fill="{}""#, color(f));
            if f.a != 255 {
                let _ = write!(out, r#" fill-opacity="{}""#, n(f.opacity() as f64));
            }
        }
        None => out.push_str(r#" fill="none""#),
    }
    if let Some(s) = &p.stroke {
        // Pixel widths become units through the export's own resolution.
        let k = if s.cosmetic {
            opts.line_scale() / opts.scale()
        } else {
            1.0
        };
        let width = (s.width * k).max(opts.min_stroke_px / opts.scale());
        let _ = write!(
            out,
            r#" stroke="{}" stroke-width="{}""#,
            color(s.color),
            n(width)
        );
        if s.round {
            out.push_str(r#" stroke-linecap="round" stroke-linejoin="round""#);
        }
        if !s.dash.is_empty() {
            let d: Vec<String> = s.dash.iter().map(|v| n(*v * k)).collect();
            let _ = write!(out, r#" stroke-dasharray="{}""#, d.join(" "));
        }
    }
    out.push_str("/>\n");
}

fn write_text(out: &mut String, t: &TextPrim, upm: f64) {
    let _ = upm;
    let col = color(t.color);
    let _ = writeln!(out, r#"<g fill="{col}">"#);
    for g in &t.block.glyphs {
        // glyph units (Y up) → text space (Y down) → scene
        let local = Affine::new(t.block.scale, 0.0, 0.0, -t.block.scale, g.x, g.y);
        let m = local.then(&t.xf);
        let _ = writeln!(
            out,
            r##"<use xlink:href="#g{}" transform="{}"/>"##,
            g.gid,
            matrix(&m)
        );
    }
    out.push_str("</g>\n");
    if !t.block.bars.is_empty() {
        let w = t.block.bar_width * t.xf.scale_factor();
        let _ = write!(
            out,
            r#"<path stroke="{col}" stroke-width="{}" fill="none" d=""#,
            n(w)
        );
        for b in &t.block.bars {
            let a = t.xf.apply(Pt::new(b.x0, b.y));
            let c = t.xf.apply(Pt::new(b.x1, b.y));
            let _ = write!(out, "M{} {}L{} {}", n(a.x), n(a.y), n(c.x), n(c.y));
        }
        out.push_str("\"/>\n");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::Theme;

    fn scene(src: &str) -> Scene {
        let mut b = vec![0xFF, 0xD8, 0xFF, 0xDB];
        for ch in src.chars() {
            match ch {
                '«' => b.push(0xAB),
                '»' => b.push(0xBB),
                c if (c as u32) < 0x100 => b.push(c as u32 as u8),
                c => {
                    let mut buf = [0u8; 4];
                    b.extend_from_slice(c.encode_utf8(&mut buf).as_bytes());
                }
            }
        }
        Scene::from_bytes(&b, &Theme::default()).unwrap()
    }

    /// The `stroke-width` and `stroke-dasharray` of the first path in an export.
    fn stroke_of(svg: &str) -> (f64, Vec<f64>) {
        let tag = &svg[svg.find("<path d=").unwrap()..];
        let tag = &tag[..tag.find("/>").unwrap()];
        let attr = |name: &str| -> Option<String> {
            let i = tag.find(&format!("{name}=\""))? + name.len() + 2;
            Some(tag[i..i + tag[i..].find('"').unwrap()].to_string())
        };
        let w = attr("stroke-width").unwrap().parse().unwrap();
        let d = attr("stroke-dasharray")
            .map(|d| d.split(' ').map(|v| v.parse().unwrap()).collect())
            .unwrap_or_default();
        (w, d)
    }

    #[test]
    fn default_width_lines_keep_their_pixel_width_across_resolutions() {
        let sc = scene("«schematic\n  «line (0,0) (500,0) 0 1 0x1000000 -1 -1»\n»\n");
        let at = |dpi: f64| {
            let o = ExportOptions {
                dpi,
                ..ExportOptions::default()
            };
            let (w, d) = stroke_of(&to_svg(&sc, &o));
            // in output pixels
            (
                w * o.scale(),
                d.iter().map(|v| v * o.scale()).collect::<Vec<_>>(),
            )
        };
        let near = |a: f64, b: f64| (a - b).abs() < 0.01;
        // up to 300 dpi: 1.5 px thick, dashes 3 and 1 widths long, however the dpi
        for dpi in [100.0, 150.0, 300.0] {
            let (w, d) = at(dpi);
            assert!(
                near(w, 1.5) && near(d[0], 4.5) && near(d[1], 1.5),
                "{dpi}: {w} {d:?}"
            );
        }
        // above it the line thickens in proportion, so it keeps its width on paper
        let (w, d) = at(1200.0);
        assert!(near(w, 6.0) && near(d[0], 18.0), "{w} {d:?}");
    }

    #[test]
    fn explicit_widths_scale_with_the_drawing() {
        // width 2 -> 3 units, whatever the resolution (once that is at least one pixel)
        let sc = scene("«schematic\n  «line (0,0) (500,0) 2 0 0x1000000 -1 -1»\n»\n");
        for dpi in [600.0, 1200.0] {
            let (w, _) = stroke_of(&to_svg(
                &sc,
                &ExportOptions {
                    dpi,
                    ..ExportOptions::default()
                },
            ));
            assert!((w - 3.0).abs() < 1e-9, "{dpi}: {w}");
        }
    }

    #[test]
    fn number_format() {
        assert_eq!(n(1.0), "1");
        assert_eq!(n(1.2500), "1.25");
        assert_eq!(n(-0.0001), "0");
        assert_eq!(n(1234.5678), "1234.568");
    }

    #[test]
    fn svg_is_well_formed_and_sized() {
        let s = scene("«schematic\n  «wire (0,0) (1000,0) \"N01\"»\n  «text (0,100) 1 7 0 0x1000000 -1 -1 \"Hi\"»\n»\n");
        let svg = to_svg(&s, &ExportOptions::default());
        assert!(svg.starts_with("<?xml"));
        assert!(svg.trim_end().ends_with("</svg>"));
        assert!(svg.contains("<use "));
        assert!(svg.contains("<defs>"));
        // opaque background by default, none when transparent
        assert!(svg.contains("<rect "));
        let t = to_svg(
            &s,
            &ExportOptions {
                transparent: true,
                ..Default::default()
            },
        );
        assert!(!t.contains("<rect "));
        let (w, h) = ExportOptions::default().pixel_size(&s);
        assert!(w > 200 && h > 20, "{w}x{h}");
    }

    #[test]
    fn overbars_are_drawn() {
        let s = scene("«schematic\n  «text (0,0) 1 7 0 0x1000000 -1 -1 \"¬Q\"»\n»\n");
        let svg = to_svg(&s, &ExportOptions::default());
        assert!(svg.contains("stroke-width"), "{svg}");
    }
}
