//! Colours and the drawing theme.
//!
//! The format stores colours as `0xMMBBGGRR`, where the top byte is a *mode*
//! (see the reference, “Colors”). Modes 1–4 mean “use the default colour for
//! this kind of element, from QSpice’s settings”; the file does not say what
//! those settings are, so they live here in [`Theme`] and can be replaced by
//! the embedding application.

/// An 8-bit RGBA colour.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Rgba {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: u8,
}

impl Rgba {
    pub const fn rgb(r: u8, g: u8, b: u8) -> Self {
        Rgba { r, g, b, a: 255 }
    }

    #[allow(clippy::self_named_constructors)]
    pub const fn rgba(r: u8, g: u8, b: u8, a: u8) -> Self {
        Rgba { r, g, b, a }
    }

    /// Decodes the RGB bytes of a `0xMMBBGGRR` value (ignoring the mode byte).
    pub const fn from_bgr(v: u32) -> Self {
        Rgba::rgb(
            (v & 0xff) as u8,
            ((v >> 8) & 0xff) as u8,
            ((v >> 16) & 0xff) as u8,
        )
    }

    /// `#rrggbb`
    pub fn hex(&self) -> String {
        format!("#{:02x}{:02x}{:02x}", self.r, self.g, self.b)
    }

    pub fn opacity(&self) -> f32 {
        self.a as f32 / 255.0
    }

    pub fn with_alpha(self, a: u8) -> Self {
        Rgba { a, ..self }
    }
}

/// Colours and line widths used where the file defers to QSpice’s settings.
///
/// Everything here is a guess at QSpice’s factory defaults except where the
/// reference states a value (CAD line width 1.5, “solid annotation” yellow,
/// hierarchical blocks gray with a blue border, bus-tap errors red).
#[derive(Clone, Debug, PartialEq)]
pub struct Theme {
    pub background: Rgba,
    /// Default colour of symbol and schematic graphics (lines, rects, …).
    pub symbol: Rgba,
    pub wire: Rgba,
    pub bus: Rgba,
    pub junction: Rgba,
    pub ground: Rgba,
    pub net_label: Rgba,
    pub port: Rgba,
    /// Default colour of a symbol’s attribute text (designator, value, …).
    pub attribute_text: Rgba,
    pub pin_text: Rgba,
    pub directive_text: Rgba,
    pub comment_text: Rgba,
    pub tap_error: Rgba,
    /// Outline and cross of the small box on an unconnected pin.
    pub unconnected: Rgba,
    /// Fill of that box (it hides the end of the pin’s lead).
    pub unconnected_fill: Rgba,
    pub block_fill: Rgba,
    pub block_border: Rgba,
    /// Fill mode 4, “solid annotation”.
    pub solid_annotation: Rgba,
    /// Used for components that are not stuffed or are replaced by a jumper.
    pub disabled: Rgba,
    /// “CAD line width” from QSpice’s settings; a width of 0 in a file means this.
    pub cad_line_width: f64,
    /// Drawn thickness of a bus, in schematic units.
    pub bus_thickness: f64,
}

impl Default for Theme {
    fn default() -> Self {
        Theme::light()
    }
}

impl Theme {
    pub fn light() -> Self {
        Theme {
            background: Rgba::rgb(255, 255, 255),
            symbol: Rgba::rgb(0, 0, 170),
            wire: Rgba::rgb(0, 128, 0),
            bus: Rgba::rgb(0, 96, 64),
            junction: Rgba::rgb(0, 128, 0),
            ground: Rgba::rgb(0, 128, 0),
            net_label: Rgba::rgb(0, 0, 0),
            port: Rgba::rgb(0, 0, 170),
            attribute_text: Rgba::rgb(0, 0, 0),
            pin_text: Rgba::rgb(0, 0, 0),
            directive_text: Rgba::rgb(0, 0, 170),
            comment_text: Rgba::rgb(64, 128, 64),
            tap_error: Rgba::rgb(220, 0, 0),
            unconnected: Rgba::rgb(220, 0, 0),
            unconnected_fill: Rgba::rgb(255, 255, 255),
            block_fill: Rgba::rgb(208, 208, 208),
            block_border: Rgba::rgb(0, 0, 255),
            solid_annotation: Rgba::rgb(255, 255, 0),
            disabled: Rgba::rgb(160, 160, 160),
            cad_line_width: 1.5,
            bus_thickness: 7.0,
        }
    }

    /// Drawn thickness for a file line-width value: 0 means the default CAD
    /// width; any width `w` draws `w + 1` units thick.
    pub fn thickness(&self, width: i32) -> f64 {
        let w = if width <= 0 {
            self.cad_line_width
        } else {
            width as f64
        };
        w + 1.0
    }

    /// Thickness of a plain wire.
    pub fn wire_thickness(&self) -> f64 {
        self.thickness(0)
    }
}

/// The colour mode (top byte) of a stored colour.
pub fn color_mode(v: u32) -> u8 {
    (v >> 24) as u8
}

/// Decodes a stored *line or text* colour. Mode 0 is an explicit RGB colour;
/// every other mode asks for the default colour of the element.
pub fn decode_line_color(v: u32, default: Rgba) -> Rgba {
    if color_mode(v) == 0 {
        Rgba::from_bgr(v)
    } else {
        default
    }
}

/// What a stored fill value asks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FillKind {
    /// Mode 1 (hollow), or a mode this crate does not know.
    None,
    Solid(Rgba),
    /// Modes 5–0xB: the rectangle shows an image.
    Image,
}

/// Decodes a stored fill colour.
pub fn decode_fill(v: u32, theme: &Theme) -> FillKind {
    match color_mode(v) {
        0 => FillKind::Solid(Rgba::from_bgr(v)),
        1 => FillKind::None,
        2 => FillKind::Solid(theme.background),
        3 => FillKind::Solid(theme.symbol),
        4 => FillKind::Solid(theme.solid_annotation),
        5..=0x0b => FillKind::Image,
        _ => FillKind::None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colors_are_bgr() {
        assert_eq!(Rgba::from_bgr(0xff0000), Rgba::rgb(0, 0, 255));
        assert_eq!(Rgba::from_bgr(0x0000ff), Rgba::rgb(255, 0, 0));
    }

    #[test]
    fn modes() {
        let t = Theme::default();
        assert_eq!(decode_line_color(0x1000000, t.symbol), t.symbol);
        assert_eq!(decode_line_color(0x0, t.symbol), Rgba::rgb(0, 0, 0));
        assert_eq!(decode_fill(0x1000000, &t), FillKind::None);
        assert_eq!(decode_fill(0x3000000, &t), FillKind::Solid(t.symbol));
        assert_eq!(decode_fill(0x5000000, &t), FillKind::Image);
    }

    #[test]
    fn line_width_rule() {
        let t = Theme::default();
        assert_eq!(t.thickness(0), 2.5);
        assert_eq!(t.thickness(1), 2.0);
        assert_eq!(t.thickness(7), 8.0);
    }
}
