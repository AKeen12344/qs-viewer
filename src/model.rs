//! The parsed document: a typed tree of the records described in the format
//! reference. Field names follow the reference’s tables.

use crate::geom::IPt;

/// Line attributes shared by all graphics: width, Windows pen style, colour.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Pen {
    pub width: i32,
    /// 0 solid, 1 dashed, 2 dotted, 3 dash-dot, 4 dash-dot-dot.
    pub kind: i32,
    /// `0xMMBBGGRR`.
    pub color: u32,
}

/// Indexes carried by graphic and text records inside a symbol (−1 when unused).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Links {
    pub lookup: i32,
    pub pin: i32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Line {
    pub a: IPt,
    pub b: IPt,
    pub pen: Pen,
    pub links: Links,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Rect {
    pub a: IPt,
    pub b: IPt,
    pub rotation: u8,
    pub pen: Pen,
    pub fill: u32,
    pub links: Links,
    /// 1 on the body of a hierarchical block’s symbol.
    pub flag: i32,
    /// The bytes of an embedded image file, if the record carries one.
    pub image: Option<Vec<u8>>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Ellipse {
    pub a: IPt,
    pub b: IPt,
    pub rotation: u8,
    pub pen: Pen,
    pub fill: u32,
    pub links: Links,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Arc3p {
    pub a: IPt,
    pub b: IPt,
    pub center: IPt,
    pub pen: Pen,
    pub links: Links,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Arc {
    pub a: IPt,
    pub b: IPt,
    pub start: IPt,
    pub end: IPt,
    pub rotation: u8,
    pub pen: Pen,
    pub links: Links,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Triangle {
    pub p: [IPt; 3],
    pub pen: Pen,
    pub fill: u32,
    pub links: Links,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Coil {
    pub a: IPt,
    pub b: IPt,
    pub rotation: u8,
    pub pen: Pen,
    pub links: Links,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Zigzag {
    pub a: IPt,
    pub b: IPt,
    pub rotation: u8,
    pub pen: Pen,
    pub links: Links,
}

/// Any graphic record.
#[derive(Clone, Debug, PartialEq)]
pub enum Graphic {
    Line(Line),
    Rect(Rect),
    Ellipse(Ellipse),
    Arc3p(Arc3p),
    Arc(Arc),
    Triangle(Triangle),
    Coil(Coil),
    Zigzag(Zigzag),
}

impl Graphic {
    /// Position in QSpice’s fixed record order (line = 0 … zigzag = 7).
    pub fn rank(&self) -> u8 {
        match self {
            Graphic::Line(_) => 0,
            Graphic::Rect(_) => 1,
            Graphic::Ellipse(_) => 2,
            Graphic::Arc3p(_) => 3,
            Graphic::Arc(_) => 4,
            Graphic::Triangle(_) => 5,
            Graphic::Coil(_) => 6,
            Graphic::Zigzag(_) => 7,
        }
    }

    /// The pin index this graphic is associated with, or −1.
    pub fn pin_index(&self) -> i32 {
        match self {
            Graphic::Line(g) => g.links.pin,
            Graphic::Rect(g) => g.links.pin,
            Graphic::Ellipse(g) => g.links.pin,
            Graphic::Arc3p(g) => g.links.pin,
            Graphic::Arc(g) => g.links.pin,
            Graphic::Triangle(g) => g.links.pin,
            Graphic::Coil(g) => g.links.pin,
            Graphic::Zigzag(g) => g.links.pin,
        }
    }
}

/// A `text` record: a SPICE directive, a comment, or a symbol attribute.
#[derive(Clone, Debug, PartialEq)]
pub struct Text {
    pub pos: IPt,
    pub size: f64,
    /// Packed alignment and rotation (see the reference).
    pub align: i32,
    /// Bit 0: comment (not a directive). Bit 1: hidden.
    pub flags: i32,
    pub color: u32,
    pub links: Links,
    pub text: String,
}

impl Text {
    pub fn is_comment(&self) -> bool {
        self.flags & 1 != 0
    }
    pub fn is_hidden(&self) -> bool {
        self.flags & 2 != 0
    }
}

/// A symbol’s connection point.
#[derive(Clone, Debug, PartialEq)]
pub struct Pin {
    pub pos: IPt,
    /// Offset of the label from the connection point.
    pub label_offset: IPt,
    pub size: f64,
    pub align: i32,
    pub info: i32,
    pub color: u32,
    pub lookup: i32,
    pub label: String,
    pub net: Option<String>,
}

impl Pin {
    /// A pin QSpice has disabled: its net name is `¥`.
    pub fn is_disabled(&self) -> bool {
        self.net.as_deref() == Some("\u{a5}")
    }
}

/// A net label, port, or ground.
#[derive(Clone, Debug, PartialEq)]
pub struct Net {
    pub pos: IPt,
    pub size: f64,
    pub align: i32,
    /// 0 label, non-zero port.
    pub kind: i32,
    pub name: String,
    pub description: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Junction {
    pub pos: IPt,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Wire {
    pub a: IPt,
    pub b: IPt,
    pub net: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Tap {
    pub a: IPt,
    pub b: IPt,
}

/// A symbol: drawing, attribute text, pins and SPICE properties.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Symbol {
    pub name: String,
    /// The `type:` property. `None` (missing or empty) means a hierarchical block.
    pub kind: Option<String>,
    pub description: Option<String>,
    pub library_file: Option<String>,
    pub shorted_pins: bool,
    pub graphics: Vec<Graphic>,
    pub texts: Vec<Text>,
    pub pins: Vec<Pin>,
}

impl Symbol {
    pub fn is_hierarchical_block(&self) -> bool {
        self.kind.as_deref().is_none_or(str::is_empty)
    }

    /// Whether the pin at zero-based `index` is disabled (so graphics tied to
    /// it are hidden too).
    pub fn pin_disabled(&self, index: i32) -> bool {
        index >= 0 && self.pins.get(index as usize).is_some_and(Pin::is_disabled)
    }
}

/// A placed symbol.
#[derive(Clone, Debug, PartialEq)]
pub struct Component {
    pub pos: IPt,
    /// 0–15, see the reference, “Rotation code”.
    pub rotation: u8,
    /// 0 fitted, 1 not stuffed, 2 replaced by a jumper.
    pub stuffing: i32,
    pub symbol: Symbol,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Schematic {
    pub components: Vec<Component>,
    pub nets: Vec<Net>,
    pub junctions: Vec<Junction>,
    pub wires: Vec<Wire>,
    pub taps: Vec<Tap>,
    pub graphics: Vec<Graphic>,
    pub texts: Vec<Text>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Root {
    Schematic(Schematic),
    Symbol(Symbol),
}

/// A parsed `.qsch` or `.qsym` file.
#[derive(Clone, Debug, PartialEq)]
pub struct Document {
    pub root: Root,
    /// Whether the file began with the `FF D8 FF DB` header.
    pub had_header: bool,
    /// Non-fatal problems met while reading (unknown records, bad fields, …).
    pub warnings: Vec<String>,
}
