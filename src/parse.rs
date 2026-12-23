//! Reader for `.qsch` and `.qsym` files.
//!
//! The file is *bytes*, not UTF-8 text: records are delimited by the single
//! bytes `0xAB` (`«`) and `0xBB` (`»`), and each text field is decoded on its
//! own (UTF-8 with byte-order mark, otherwise Windows-1252).
//!
//! Reading is deliberately forgiving. Problems with one record are collected
//! as warnings in [`Document::warnings`] and the record is skipped, so one bad
//! line never hides the rest of a drawing.

use std::fmt;

use crate::geom::IPt;
use crate::model::*;

const OPEN: u8 = 0xAB;
const CLOSE: u8 = 0xBB;
/// The four bytes QSpice writes at the start of every file it saves.
pub const HEADER: [u8; 4] = [0xFF, 0xD8, 0xFF, 0xDB];

/// A fatal reading problem (the file holds no records at all).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ParseError {
    Empty,
    NoRecords,
}

impl fmt::Display for ParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ParseError::Empty => write!(f, "the file is empty"),
            ParseError::NoRecords => {
                write!(
                    f,
                    "no QSpice records found (is this a .qsch or .qsym file?)"
                )
            }
        }
    }
}

impl std::error::Error for ParseError {}

// ---------------------------------------------------------------------------
// Text decoding
// ---------------------------------------------------------------------------

/// Windows-1252 differs from Latin-1 only in 0x80–0x9F.
const CP1252_HIGH: [char; 32] = [
    '\u{20AC}', '\u{0081}', '\u{201A}', '\u{0192}', '\u{201E}', '\u{2026}', '\u{2020}', '\u{2021}',
    '\u{02C6}', '\u{2030}', '\u{0160}', '\u{2039}', '\u{0152}', '\u{008D}', '\u{017D}', '\u{008F}',
    '\u{0090}', '\u{2018}', '\u{2019}', '\u{201C}', '\u{201D}', '\u{2022}', '\u{2013}', '\u{2014}',
    '\u{02DC}', '\u{2122}', '\u{0161}', '\u{203A}', '\u{0153}', '\u{009D}', '\u{017E}', '\u{0178}',
];

fn decode_cp1252(bytes: &[u8]) -> String {
    bytes
        .iter()
        .map(|&b| match b {
            0x80..=0x9F => CP1252_HIGH[(b - 0x80) as usize],
            _ => b as char,
        })
        .collect()
}

/// Decodes one text field: try UTF-8 (with or without byte-order mark); if the
/// bytes are not valid UTF-8, read them as Windows-1252.
pub fn decode_text(bytes: &[u8]) -> String {
    let body = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF][..]).unwrap_or(bytes);
    match std::str::from_utf8(body) {
        Ok(s) => s.to_owned(),
        Err(_) => decode_cp1252(body),
    }
}

// ---------------------------------------------------------------------------
// Phase 1: bytes -> tree of raw records
// ---------------------------------------------------------------------------

struct Node<'a> {
    kw: &'a [u8],
    rest: &'a [u8],
    line: usize,
    children: Vec<Node<'a>>,
}

/// Keywords, longest first so that the first match is the right one.
const KEYWORDS: &[&str] = &[
    "shorted pins:",
    "library file:",
    "description:",
    "schematic",
    "component",
    "triangle",
    "junction",
    "ellipse",
    "zigzag",
    "symbol",
    "type:",
    "arc3p",
    "wire",
    "text",
    "coil",
    "rect",
    "line",
    "net",
    "tap",
    "pin",
    "arc",
];

fn split_keyword(inner: &[u8]) -> (&[u8], &[u8]) {
    for kw in KEYWORDS {
        let k = kw.as_bytes();
        if inner.starts_with(k) && (inner.len() == k.len() || inner[k.len()] == b' ') {
            let rest = if inner.len() > k.len() {
                &inner[k.len() + 1..]
            } else {
                &[][..]
            };
            return (&inner[..k.len()], rest);
        }
    }
    match inner.iter().position(|&b| b == b' ') {
        Some(i) => (&inner[..i], &inner[i + 1..]),
        None => (inner, &[][..]),
    }
}

fn trim_line(mut l: &[u8]) -> &[u8] {
    while let [b' ' | b'\t', rest @ ..] = l {
        l = rest;
    }
    while let [rest @ .., b'\r' | b' ' | b'\t'] = l {
        l = rest;
    }
    l
}

fn build_tree<'a>(data: &'a [u8], warnings: &mut Vec<String>) -> Vec<Node<'a>> {
    let mut roots: Vec<Node<'a>> = Vec::new();
    let mut stack: Vec<Node<'a>> = Vec::new();

    fn attach<'b>(roots: &mut Vec<Node<'b>>, stack: &mut Vec<Node<'b>>, n: Node<'b>) {
        match stack.last_mut() {
            Some(parent) => parent.children.push(n),
            None => roots.push(n),
        }
    }

    for (idx, raw) in data.split(|&b| b == b'\n').enumerate() {
        let line_no = idx + 1;
        let line = trim_line(raw);
        if line.is_empty() {
            continue;
        }
        if line == [CLOSE] {
            match stack.pop() {
                Some(done) => attach(&mut roots, &mut stack, done),
                None => warnings.push(format!("line {line_no}: unmatched closing »")),
            }
            continue;
        }
        if line[0] != OPEN {
            warnings.push(format!(
                "line {line_no}: expected a record starting with «, skipped"
            ));
            continue;
        }
        let leaf = line.len() >= 2 && line[line.len() - 1] == CLOSE;
        let inner = if leaf {
            &line[1..line.len() - 1]
        } else {
            &line[1..]
        };
        let (kw, rest) = split_keyword(inner);
        let node = Node {
            kw,
            rest,
            line: line_no,
            children: Vec::new(),
        };
        if leaf {
            attach(&mut roots, &mut stack, node);
        } else {
            stack.push(node);
        }
    }
    if !stack.is_empty() {
        warnings.push(format!(
            "{} container(s) were not closed at the end of the file",
            stack.len()
        ));
        while let Some(done) = stack.pop() {
            attach(&mut roots, &mut stack, done);
        }
    }
    roots
}

// ---------------------------------------------------------------------------
// Field reading
// ---------------------------------------------------------------------------

struct Fields<'a> {
    s: &'a [u8],
    i: usize,
}

impl<'a> Fields<'a> {
    fn new(s: &'a [u8]) -> Self {
        Fields { s, i: 0 }
    }

    fn skip_spaces(&mut self) {
        while self.i < self.s.len() && self.s[self.i] == b' ' {
            self.i += 1;
        }
    }

    fn token(&mut self) -> Option<&'a [u8]> {
        self.skip_spaces();
        if self.i >= self.s.len() {
            return None;
        }
        let start = self.i;
        while self.i < self.s.len() && self.s[self.i] != b' ' {
            self.i += 1;
        }
        Some(&self.s[start..self.i])
    }

    fn rest(&mut self) -> &'a [u8] {
        self.skip_spaces();
        let r = &self.s[self.i..];
        self.i = self.s.len();
        r
    }

    fn int(&mut self) -> Option<i32> {
        parse_int(self.token()?)
    }

    fn dec(&mut self) -> Option<f64> {
        std::str::from_utf8(self.token()?).ok()?.parse().ok()
    }

    fn color(&mut self) -> Option<u32> {
        parse_color(self.token()?)
    }

    fn point(&mut self) -> Option<IPt> {
        parse_point(self.token()?)
    }

    /// One quoted string taking the rest of the line (from the first quote to
    /// the last), already decoded.
    fn string(&mut self) -> Option<String> {
        let r = self.rest();
        if r.is_empty() {
            return None;
        }
        let (body, _) = unquote(r);
        Some(decode_text(body))
    }

    /// A quoted name followed by an optional second quoted string.
    fn two_strings(&mut self) -> Option<(String, Option<String>)> {
        let r = self.rest();
        if r.is_empty() {
            return None;
        }
        let start = r.iter().position(|&b| b == b'"').map_or(0, |p| p + 1);
        let body = &r[start..];
        // Names take no spaces: the split is the first `" "`.
        let split = body.windows(3).position(|w| w == b"\" \"");
        match split {
            Some(i) => {
                let name = &body[..i];
                let (second, _) = unquote(&body[i + 2..]);
                Some((decode_text(name), Some(decode_text(second))))
            }
            None => {
                let end = body.iter().rposition(|&b| b == b'"').unwrap_or(body.len());
                Some((decode_text(&body[..end]), None))
            }
        }
    }
}

/// Strips the opening quote and everything from the last quote on.
fn unquote(r: &[u8]) -> (&[u8], bool) {
    let start = if r.first() == Some(&b'"') { 1 } else { 0 };
    let body = &r[start..];
    match body.iter().rposition(|&b| b == b'"') {
        Some(end) => (&body[..end], true),
        None => (body, false),
    }
}

fn parse_int(tok: &[u8]) -> Option<i32> {
    let s = std::str::from_utf8(tok).ok()?;
    if let Some(h) = s.strip_prefix("0x") {
        return u32::from_str_radix(h, 16).ok().map(|v| v as i32);
    }
    if let Ok(v) = s.parse::<i32>() {
        return Some(v);
    }
    s.parse::<f64>().ok().map(|v| v.round() as i32)
}

fn parse_color(tok: &[u8]) -> Option<u32> {
    let s = std::str::from_utf8(tok).ok()?;
    if let Some(h) = s.strip_prefix("0x") {
        return u64::from_str_radix(h, 16).ok().map(|v| v as u32);
    }
    s.parse::<i64>().ok().map(|v| v as u32)
}

fn parse_point(tok: &[u8]) -> Option<IPt> {
    let s = std::str::from_utf8(tok).ok()?;
    let inner = s.strip_prefix('(')?.strip_suffix(')')?;
    let (x, y) = inner.split_once(',')?;
    Some(IPt::new(
        parse_int(x.trim().as_bytes())?,
        parse_int(y.trim().as_bytes())?,
    ))
}

fn hex_to_bytes(hex: &[u8]) -> Option<Vec<u8>> {
    if hex.len() & 1 != 0 {
        return None;
    }
    fn nib(b: u8) -> Option<u8> {
        match b {
            b'0'..=b'9' => Some(b - b'0'),
            b'a'..=b'f' => Some(b - b'a' + 10),
            b'A'..=b'F' => Some(b - b'A' + 10),
            _ => None,
        }
    }
    hex.chunks_exact(2)
        .map(|p| Some(nib(p[0])? << 4 | nib(p[1])?))
        .collect()
}

// ---------------------------------------------------------------------------
// Phase 2: tree -> typed records
// ---------------------------------------------------------------------------

struct Conv {
    warnings: Vec<String>,
}

macro_rules! need {
    ($self:ident, $node:expr, $e:expr, $what:literal) => {
        match $e {
            Some(v) => v,
            None => {
                $self.warn($node, concat!("missing or invalid ", $what));
                return None;
            }
        }
    };
}

impl Conv {
    fn warn(&mut self, n: &Node, msg: &str) {
        self.warnings.push(format!(
            "line {}: «{}»: {}, record skipped",
            n.line,
            String::from_utf8_lossy(n.kw),
            msg
        ));
    }

    fn pen(&mut self, n: &Node, f: &mut Fields) -> Option<Pen> {
        Some(Pen {
            width: need!(self, n, f.int(), "line width"),
            kind: need!(self, n, f.int(), "line type"),
            color: need!(self, n, f.color(), "line color"),
        })
    }

    fn links(&mut self, n: &Node, f: &mut Fields) -> Option<Links> {
        Some(Links {
            lookup: need!(self, n, f.int(), "lookup index"),
            pin: need!(self, n, f.int(), "pin index"),
        })
    }

    fn line(&mut self, n: &Node) -> Option<Graphic> {
        let mut f = Fields::new(n.rest);
        let a = need!(self, n, f.point(), "first point");
        let b = need!(self, n, f.point(), "second point");
        let pen = self.pen(n, &mut f)?;
        let links = self.links(n, &mut f)?;
        Some(Graphic::Line(Line { a, b, pen, links }))
    }

    fn rect(&mut self, n: &Node) -> Option<Graphic> {
        let mut f = Fields::new(n.rest);
        let a = need!(self, n, f.point(), "first corner");
        let b = need!(self, n, f.point(), "second corner");
        let rotation = need!(self, n, f.int(), "rotation") as u8 & 15;
        let pen = self.pen(n, &mut f)?;
        let fill = need!(self, n, f.color(), "fill color");
        let lookup = need!(self, n, f.int(), "lookup index");
        let flag = need!(self, n, f.int(), "flag");
        let pin = need!(self, n, f.int(), "pin index");
        let image = match f.token() {
            None => None,
            Some(hex) => match hex_to_bytes(hex) {
                Some(b) if !b.is_empty() => Some(b),
                _ => {
                    self.warnings.push(format!(
                        "line {}: rect image data is not valid hex, ignored",
                        n.line
                    ));
                    None
                }
            },
        };
        Some(Graphic::Rect(Rect {
            a,
            b,
            rotation,
            pen,
            fill,
            links: Links { lookup, pin },
            flag,
            image,
        }))
    }

    fn ellipse(&mut self, n: &Node) -> Option<Graphic> {
        let mut f = Fields::new(n.rest);
        let a = need!(self, n, f.point(), "first corner");
        let b = need!(self, n, f.point(), "second corner");
        let rotation = need!(self, n, f.int(), "rotation") as u8 & 15;
        let pen = self.pen(n, &mut f)?;
        let fill = need!(self, n, f.color(), "fill color");
        let links = self.links(n, &mut f)?;
        Some(Graphic::Ellipse(Ellipse {
            a,
            b,
            rotation,
            pen,
            fill,
            links,
        }))
    }

    fn arc3p(&mut self, n: &Node) -> Option<Graphic> {
        let mut f = Fields::new(n.rest);
        let a = need!(self, n, f.point(), "first point");
        let b = need!(self, n, f.point(), "second point");
        let center = need!(self, n, f.point(), "center");
        let pen = self.pen(n, &mut f)?;
        let links = self.links(n, &mut f)?;
        Some(Graphic::Arc3p(Arc3p {
            a,
            b,
            center,
            pen,
            links,
        }))
    }

    fn arc(&mut self, n: &Node) -> Option<Graphic> {
        let mut f = Fields::new(n.rest);
        let a = need!(self, n, f.point(), "first corner");
        let b = need!(self, n, f.point(), "second corner");
        let start = need!(self, n, f.point(), "start point");
        let end = need!(self, n, f.point(), "end point");
        let rotation = need!(self, n, f.int(), "rotation") as u8 & 15;
        let pen = self.pen(n, &mut f)?;
        let links = self.links(n, &mut f)?;
        Some(Graphic::Arc(Arc {
            a,
            b,
            start,
            end,
            rotation,
            pen,
            links,
        }))
    }

    fn triangle(&mut self, n: &Node) -> Option<Graphic> {
        let mut f = Fields::new(n.rest);
        let p0 = need!(self, n, f.point(), "first point");
        let p1 = need!(self, n, f.point(), "second point");
        let p2 = need!(self, n, f.point(), "third point");
        let pen = self.pen(n, &mut f)?;
        let fill = need!(self, n, f.color(), "fill color");
        let links = self.links(n, &mut f)?;
        Some(Graphic::Triangle(Triangle {
            p: [p0, p1, p2],
            pen,
            fill,
            links,
        }))
    }

    fn coil_or_zigzag(&mut self, n: &Node, zig: bool) -> Option<Graphic> {
        let mut f = Fields::new(n.rest);
        let a = need!(self, n, f.point(), "first corner");
        let b = need!(self, n, f.point(), "second corner");
        let rotation = need!(self, n, f.int(), "rotation") as u8 & 15;
        let pen = self.pen(n, &mut f)?;
        let links = self.links(n, &mut f)?;
        Some(if zig {
            Graphic::Zigzag(Zigzag {
                a,
                b,
                rotation,
                pen,
                links,
            })
        } else {
            Graphic::Coil(Coil {
                a,
                b,
                rotation,
                pen,
                links,
            })
        })
    }

    fn text(&mut self, n: &Node) -> Option<Text> {
        let mut f = Fields::new(n.rest);
        let pos = need!(self, n, f.point(), "anchor");
        let size = need!(self, n, f.dec(), "font size");
        let align = need!(self, n, f.int(), "alignment");
        let flags = need!(self, n, f.int(), "flags");
        let color = need!(self, n, f.color(), "color");
        let links = self.links(n, &mut f)?;
        let raw = need!(self, n, f.string(), "text");
        // A record is one line, so line breaks are stored as backslash + n.
        let text = raw.replace("\\n", "\n");
        Some(Text {
            pos,
            size,
            align,
            flags,
            color,
            links,
            text,
        })
    }

    fn pin(&mut self, n: &Node) -> Option<Pin> {
        let mut f = Fields::new(n.rest);
        let pos = need!(self, n, f.point(), "connection point");
        let label_offset = need!(self, n, f.point(), "label offset");
        let size = need!(self, n, f.dec(), "font size");
        let align = need!(self, n, f.int(), "alignment");
        let info = need!(self, n, f.int(), "pin info");
        let color = need!(self, n, f.color(), "color");
        let lookup = need!(self, n, f.int(), "lookup index");
        let (label, net) = f.two_strings().unwrap_or_default();
        Some(Pin {
            pos,
            label_offset,
            size,
            align,
            info,
            color,
            lookup,
            label,
            net,
        })
    }

    fn net(&mut self, n: &Node) -> Option<Net> {
        let mut f = Fields::new(n.rest);
        let pos = need!(self, n, f.point(), "anchor");
        let size = need!(self, n, f.dec(), "font size");
        let align = need!(self, n, f.int(), "alignment");
        let kind = need!(self, n, f.int(), "kind");
        let (name, description) = need!(self, n, f.two_strings(), "name");
        Some(Net {
            pos,
            size,
            align,
            kind,
            name,
            description,
        })
    }

    fn wire(&mut self, n: &Node) -> Option<Wire> {
        let mut f = Fields::new(n.rest);
        let a = need!(self, n, f.point(), "first point");
        let b = need!(self, n, f.point(), "second point");
        let net = f.string().unwrap_or_default();
        Some(Wire { a, b, net })
    }

    fn tap(&mut self, n: &Node) -> Option<Tap> {
        let mut f = Fields::new(n.rest);
        let a = need!(self, n, f.point(), "first point");
        let b = need!(self, n, f.point(), "second point");
        Some(Tap { a, b })
    }

    fn junction(&mut self, n: &Node) -> Option<Junction> {
        let mut f = Fields::new(n.rest);
        Some(Junction {
            pos: need!(self, n, f.point(), "position"),
        })
    }

    fn symbol(&mut self, n: &Node) -> Symbol {
        let mut sym = Symbol {
            name: decode_text(n.rest).trim().to_owned(),
            ..Symbol::default()
        };
        for ch in &n.children {
            match ch.kw {
                b"type:" => {
                    let t = decode_text(ch.rest).trim().to_owned();
                    sym.kind = if t.is_empty() { None } else { Some(t) };
                }
                b"description:" => sym.description = Some(decode_text(ch.rest)),
                b"library file:" => sym.library_file = Some(decode_text(ch.rest)),
                b"shorted pins:" => sym.shorted_pins = ch.rest.trim_ascii() == b"true",
                b"line" => sym.graphics.extend(self.line(ch)),
                b"rect" => sym.graphics.extend(self.rect(ch)),
                b"ellipse" => sym.graphics.extend(self.ellipse(ch)),
                b"arc3p" => sym.graphics.extend(self.arc3p(ch)),
                b"arc" => sym.graphics.extend(self.arc(ch)),
                b"triangle" => sym.graphics.extend(self.triangle(ch)),
                b"coil" => sym.graphics.extend(self.coil_or_zigzag(ch, false)),
                b"zigzag" => sym.graphics.extend(self.coil_or_zigzag(ch, true)),
                b"text" => sym.texts.extend(self.text(ch)),
                b"pin" => sym.pins.extend(self.pin(ch)),
                _ => self.misplaced(ch, "a symbol"),
            }
        }
        // QSpice’s fixed record order decides what is drawn on top.
        sym.graphics.sort_by_key(Graphic::rank);
        sym
    }

    fn component(&mut self, n: &Node) -> Option<Component> {
        let mut f = Fields::new(n.rest);
        let pos = need!(self, n, f.point(), "position");
        let rotation = need!(self, n, f.int(), "rotation") as u8 & 15;
        let stuffing = f.int().unwrap_or(0);
        let mut symbol = None;
        for ch in &n.children {
            if ch.kw == b"symbol" {
                if symbol.is_none() {
                    symbol = Some(self.symbol(ch));
                } else {
                    self.misplaced(ch, "a component (it holds exactly one symbol)");
                }
            } else {
                self.misplaced(ch, "a component");
            }
        }
        let symbol = match symbol {
            Some(s) => s,
            None => {
                self.warn(n, "component holds no symbol");
                return None;
            }
        };
        Some(Component {
            pos,
            rotation,
            stuffing,
            symbol,
        })
    }

    fn schematic(&mut self, children: &[Node]) -> Schematic {
        let mut sch = Schematic::default();
        for ch in children {
            match ch.kw {
                b"component" => sch.components.extend(self.component(ch)),
                b"net" => sch.nets.extend(self.net(ch)),
                b"junction" => sch.junctions.extend(self.junction(ch)),
                b"wire" => sch.wires.extend(self.wire(ch)),
                b"tap" => sch.taps.extend(self.tap(ch)),
                b"line" => sch.graphics.extend(self.line(ch)),
                b"rect" => sch.graphics.extend(self.rect(ch)),
                b"ellipse" => sch.graphics.extend(self.ellipse(ch)),
                b"arc3p" => sch.graphics.extend(self.arc3p(ch)),
                b"arc" => sch.graphics.extend(self.arc(ch)),
                b"triangle" => sch.graphics.extend(self.triangle(ch)),
                b"coil" => sch.graphics.extend(self.coil_or_zigzag(ch, false)),
                b"zigzag" => sch.graphics.extend(self.coil_or_zigzag(ch, true)),
                b"text" => sch.texts.extend(self.text(ch)),
                _ => self.misplaced(ch, "a schematic"),
            }
        }
        sch.graphics.sort_by_key(Graphic::rank);
        sch
    }

    /// A record where QSpice’s editors never create it (or one we don’t know).
    fn misplaced(&mut self, n: &Node, whither: &str) {
        let kw = String::from_utf8_lossy(n.kw);
        if KEYWORDS.iter().any(|k| k.as_bytes() == n.kw) {
            self.warnings.push(format!(
                "line {}: «{kw}» is not expected inside {whither}, left out",
                n.line
            ));
        } else {
            self.warnings
                .push(format!("line {}: unknown record «{kw}», left out", n.line));
        }
    }
}

/// Parses the bytes of a `.qsch` or `.qsym` file.
///
/// The header is optional (the symbol files installed with QSpice have none).
/// A file that has neither a `schematic` nor a `symbol` root is treated as a
/// bare list of schematic records, like QSpice’s clipboard.
pub fn parse(bytes: &[u8]) -> Result<Document, ParseError> {
    if bytes.is_empty() {
        return Err(ParseError::Empty);
    }
    let had_header = bytes.starts_with(&HEADER);
    let data = if had_header {
        &bytes[HEADER.len()..]
    } else {
        bytes
    };

    let mut warnings = Vec::new();
    let roots = build_tree(data, &mut warnings);
    if roots.is_empty() {
        return Err(ParseError::NoRecords);
    }
    let mut conv = Conv {
        warnings: Vec::new(),
    };

    let root = if roots.len() == 1 && roots[0].kw == b"schematic" {
        Root::Schematic(conv.schematic(&roots[0].children))
    } else if roots.len() == 1 && roots[0].kw == b"symbol" {
        Root::Symbol(conv.symbol(&roots[0]))
    } else {
        warnings.push("no «schematic» or «symbol» root; reading the records as a schematic".into());
        Root::Schematic(conv.schematic(&roots))
    };
    warnings.extend(conv.warnings);
    Ok(Document {
        root,
        had_header,
        warnings,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Builds file bytes from text in which « and » stand for the delimiter bytes.
    pub(crate) fn qbytes(s: &str, header: bool) -> Vec<u8> {
        let mut out = Vec::new();
        if header {
            out.extend_from_slice(&HEADER);
        }
        for ch in s.chars() {
            match ch {
                '«' => out.push(OPEN),
                '»' => out.push(CLOSE),
                c if (c as u32) < 0x100 => out.push(c as u32 as u8),
                c => {
                    let mut buf = [0u8; 4];
                    out.extend_from_slice(c.encode_utf8(&mut buf).as_bytes());
                }
            }
        }
        out
    }

    const RES: &str = "«component (-1000,1000) 0 0
  «symbol R
    «type: R»
    «description: Resistor(USA Style Symbol)»
    «shorted pins: false»
    «line (0,200) (0,180) 0 0 0x1000000 -1 -1»
    «zigzag (-80,180) (80,-180) 0 0 0 0x1000000 -1 -1»
    «text (100,150) 1 7 0 0x1000000 -1 -1 \"R1\"»
    «text (100,-150) 1 7 0 0x1000000 -1 -1 \"<val>\"»
    «pin (0,200) (0,0) 1 0 0 0x0 -1 \"+\"»
  »
»
";

    #[test]
    fn parses_the_reference_resistor() {
        let src = format!("«schematic\n{RES}»\n");
        let doc = parse(&qbytes(&src, true)).unwrap();
        assert!(doc.had_header);
        assert!(doc.warnings.is_empty(), "{:?}", doc.warnings);
        let Root::Schematic(s) = doc.root else {
            panic!()
        };
        assert_eq!(s.components.len(), 1);
        let c = &s.components[0];
        assert_eq!(c.pos, IPt::new(-1000, 1000));
        assert_eq!(c.symbol.name, "R");
        assert_eq!(c.symbol.kind.as_deref(), Some("R"));
        assert_eq!(c.symbol.graphics.len(), 2);
        assert_eq!(c.symbol.texts[0].text, "R1");
        assert_eq!(c.symbol.texts[1].text, "<val>");
        assert_eq!(c.symbol.pins[0].label, "+");
        assert!(c.symbol.pins[0].net.is_none());
    }

    #[test]
    fn symbol_without_header_and_empty_type_is_a_block() {
        let doc = parse(&qbytes("«symbol Blk\n  «type: »\n»\n", false)).unwrap();
        assert!(!doc.had_header);
        let Root::Symbol(s) = doc.root else { panic!() };
        assert!(s.is_hierarchical_block());
        assert_eq!(s.name, "Blk");
    }

    #[test]
    fn text_encodings() {
        // Windows-1252 µ (0xB5) and UTF-8 with BOM.
        let mut b = qbytes("«schematic\n  «text (0,0) 1 7 0 0x1000000 -1 -1 \"1", true);
        b.push(0xB5);
        b.extend_from_slice(b"F\"\xBB\n");
        b.extend_from_slice(&qbytes("  «text (0,0) 1 7 0 0x1000000 -1 -1 \"", false));
        b.extend_from_slice("\u{feff}Ω ¬Q\\nline2".as_bytes());
        b.extend_from_slice(&qbytes("\"»\n»\n", false));
        let doc = parse(&b).unwrap();
        let Root::Schematic(s) = doc.root else {
            panic!()
        };
        assert_eq!(s.texts[0].text, "1µF");
        assert_eq!(s.texts[1].text, "Ω ¬Q\nline2");
    }

    #[test]
    fn net_and_pin_two_strings() {
        let src = "«schematic
  «net (0,0) 1 14 0 \"Vout\" \"output node\"»
  «net (0,0) 1 14 0 \"Q\"»
»
";
        let doc = parse(&qbytes(src, true)).unwrap();
        let Root::Schematic(s) = doc.root else {
            panic!()
        };
        assert_eq!(s.nets[0].name, "Vout");
        assert_eq!(s.nets[0].description.as_deref(), Some("output node"));
        assert_eq!(s.nets[1].description, None);

        let sym = "«symbol X\n  «type: X»\n  «pin (0,0) (0,0) 1 0 0 0x0 -1 \"Q\" \"\u{a5}\"»\n»\n";
        // qbytes writes U+00A5 as the single byte 0xA5, as QSpice does.
        let doc = parse(&qbytes(sym, false)).unwrap();
        let Root::Symbol(s) = doc.root else { panic!() };
        assert!(s.pins[0].is_disabled(), "{:?}", s.pins[0]);
    }

    #[test]
    fn bad_records_become_warnings() {
        let src = "«schematic\n  «wire (0,0)»\n  «bogus 1 2»\n  «pin (0,0) (0,0) 1 0 0 0x0 -1 \"A\"»\n  «junction (5,5)»\n»\n";
        let doc = parse(&qbytes(src, true)).unwrap();
        let Root::Schematic(s) = doc.root else {
            panic!()
        };
        assert_eq!(s.junctions.len(), 1);
        assert_eq!(doc.warnings.len(), 3, "{:#?}", doc.warnings);
    }

    #[test]
    fn empty_and_garbage() {
        assert_eq!(parse(&[]).unwrap_err(), ParseError::Empty);
        assert_eq!(parse(b"hello\nworld\n").unwrap_err(), ParseError::NoRecords);
    }

    #[test]
    fn crlf_and_blank_lines() {
        let src = "«schematic\r\n\r\n  «junction (1,2)»\r\n»\r\n\r\n";
        let doc = parse(&qbytes(src, true)).unwrap();
        let Root::Schematic(s) = doc.root else {
            panic!()
        };
        assert_eq!(s.junctions[0].pos, IPt::new(1, 2));
    }
}
