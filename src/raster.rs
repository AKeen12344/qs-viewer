//! PNG export: the SVG is rasterised with `resvg`, so the PNG is guaranteed
//! to match the SVG file.

use std::fmt;

use image::{codecs::png::PngEncoder, ExtendedColorType, ImageEncoder};
use resvg::{tiny_skia, usvg};

use crate::scene::Scene;
use crate::svg::{to_svg, ExportOptions};

/// The largest side, in pixels, that [`to_png`] will produce.
pub const MAX_SIDE: u32 = 16_384;

#[derive(Debug)]
pub enum RasterError {
    TooLarge { width: u32, height: u32 },
    Svg(String),
    Alloc(u32, u32),
    Encode(String),
}

impl fmt::Display for RasterError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            RasterError::TooLarge { width, height } => write!(
                f,
                "the picture would be {width}×{height} pixels; the limit is {MAX_SIDE} per side (choose a lower resolution)"
            ),
            RasterError::Svg(e) => write!(f, "could not read the generated SVG: {e}"),
            RasterError::Alloc(w, h) => write!(f, "could not allocate a {w}×{h} pixel image"),
            RasterError::Encode(e) => write!(f, "could not encode the PNG: {e}"),
        }
    }
}

impl std::error::Error for RasterError {}

/// A rendered picture: straight (non-premultiplied) RGBA, row by row.
pub struct Raster {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

/// Renders the scene to pixels.
pub fn render(scene: &Scene, opts: &ExportOptions) -> Result<Raster, RasterError> {
    let (w, h) = opts.pixel_size(scene);
    if w > MAX_SIDE || h > MAX_SIDE {
        return Err(RasterError::TooLarge {
            width: w,
            height: h,
        });
    }
    let svg = to_svg(scene, opts);
    // Text is exported as glyph outlines, so rasterizing needs no font resolver.
    let resolvers = usvg::Resolvers::default();
    let tree = usvg::Tree::from_str(&svg, &usvg::Options::default(), &resolvers)
        .map_err(|e| RasterError::Svg(e.to_string()))?;
    let mut pixmap = tiny_skia::Pixmap::new(w, h).ok_or(RasterError::Alloc(w, h))?;
    // The SVG’s own size is `w × h` already, so the identity transform fits.
    let sx = w as f32 / tree.size().width();
    let sy = h as f32 / tree.size().height();
    resvg::render(
        &tree,
        tiny_skia::Transform::from_scale(sx, sy),
        &mut pixmap.as_mut(),
    );

    // tiny-skia stores premultiplied pixels; PNG wants straight alpha.
    let mut rgba = Vec::with_capacity(pixmap.data().len());
    for px in pixmap.pixels() {
        let c = px.demultiply();
        rgba.extend_from_slice(&[c.red(), c.green(), c.blue(), c.alpha()]);
    }
    Ok(Raster {
        width: w,
        height: h,
        rgba,
    })
}

/// Renders the scene and encodes it as a PNG file.
pub fn to_png(scene: &Scene, opts: &ExportOptions) -> Result<Vec<u8>, RasterError> {
    let r = render(scene, opts)?;
    let mut out = Vec::new();
    PngEncoder::new(&mut out)
        .write_image(&r.rgba, r.width, r.height, ExtendedColorType::Rgba8)
        .map_err(|e| RasterError::Encode(e.to_string()))?;
    Ok(out)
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
                c => b.push(c as u32 as u8),
            }
        }
        Scene::from_bytes(&b, &Theme::default()).unwrap()
    }

    #[test]
    fn png_has_signature_and_expected_pixels() {
        let s = scene("«schematic\n  «wire (0,0) (1000,0) \"N01\"»\n»\n");
        let opts = ExportOptions::default();
        let r = render(&s, &opts).unwrap();
        assert_eq!((r.width, r.height), opts.pixel_size(&s));
        // background pixel is opaque white; the wire’s centre is green
        assert_eq!(&r.rgba[0..4], &[255, 255, 255, 255]);
        let mid = ((r.height / 2) * r.width + r.width / 2) as usize * 4;
        let px = &r.rgba[mid..mid + 4];
        assert!(px[1] > px[0] && px[1] > px[2], "{px:?}");
        let png = to_png(&s, &opts).unwrap();
        assert_eq!(&png[..8], &[0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a]);
    }

    #[test]
    fn opaque_export_has_no_transparent_edge_at_any_resolution() {
        let s = scene(
            "«schematic\n  «wire (0,0) (1234,0) \"N01\"»\n  «wire (0,0) (0,777) \"N01\"»\n»\n",
        );
        for dpi in [72.0, 96.0, 150.0, 211.0, 300.0, 333.3, 600.0] {
            let r = render(
                &s,
                &ExportOptions {
                    dpi,
                    ..Default::default()
                },
            )
            .unwrap();
            let bad = r.rgba.chunks_exact(4).filter(|p| p[3] != 255).count();
            assert_eq!(
                bad, 0,
                "{bad} non-opaque pixels at {dpi} dpi ({}x{})",
                r.width, r.height
            );
        }
    }

    #[test]
    fn transparent_background_and_size_limit() {
        let s = scene("«schematic\n  «wire (0,0) (1000,0) \"N01\"»\n»\n");
        let r = render(
            &s,
            &ExportOptions {
                transparent: true,
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(r.rgba[3], 0);
        let big = ExportOptions {
            dpi: 1e7,
            ..Default::default()
        };
        assert!(matches!(
            render(&s, &big),
            Err(RasterError::TooLarge { .. })
        ));
    }
}
