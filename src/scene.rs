//! Turns a [`Document`] into a flat list of drawing primitives.
//!
//! The scene is independent of any renderer: the iced canvas, the SVG writer
//! and (through the SVG) the PNG writer all consume the same primitives, so
//! they cannot drift apart. Scene space has the Y axis pointing *down*; the
//! flip from the file’s Y-up convention happens here, once.

use std::collections::{hash_map::DefaultHasher, HashMap};
use std::f64::consts::{FRAC_PI_2, FRAC_PI_4, PI, TAU};
use std::hash::{Hash, Hasher};
use std::io::Cursor;

use crate::font::{self, HAlign, TextBlock, VAlign};
use crate::geom::*;
use crate::model::*;
use crate::parse::{self, ParseError};
use crate::theme::*;

// ---------------------------------------------------------------------------
// Primitives
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq)]
pub struct Stroke {
    /// Line thickness: scene units, or pixels when `cosmetic`.
    pub width: f64,
    pub color: Rgba,
    /// Dash pattern in the same measure as `width` (empty = solid).
    pub dash: Vec<f64>,
    /// Round caps and joins (solid lines); dashed lines use butt caps.
    pub round: bool,
    /// The width and dashes are in screen pixels and do not grow when the view
    /// is zoomed in: QSpice draws lines of the default width this way (1.5 px).
    /// Exports count the pixels at their own resolution (see
    /// [`ExportOptions::line_scale`](crate::svg::ExportOptions::line_scale)).
    pub cosmetic: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Seg {
    M(Pt),
    L(Pt),
    Q(Pt, Pt),
    C(Pt, Pt, Pt),
    Z,
}

#[derive(Clone, Debug)]
pub struct PathPrim {
    pub segs: Vec<Seg>,
    pub fill: Option<Rgba>,
    pub stroke: Option<Stroke>,
    pub bbox: Bounds,
}

/// Laid-out text plus the transform from text space (origin at the anchor,
/// X along the text, Y down) to scene space.
#[derive(Clone, Debug)]
pub struct TextPrim {
    pub xf: Affine,
    pub block: TextBlock,
    pub color: Rgba,
    pub bbox: Bounds,
}

/// An image stretched over the unit square `(0,0)–(1,1)` (Y down, as pixel
/// rows run) that `xf` maps into the scene.
#[derive(Clone, Debug)]
pub struct ImagePrim {
    pub xf: Affine,
    /// Index into [`Scene::images`].
    pub image: usize,
    pub bbox: Bounds,
}

#[derive(Clone, Debug)]
pub enum Prim {
    Path(PathPrim),
    Text(TextPrim),
    Image(ImagePrim),
}

impl Prim {
    pub fn bbox(&self) -> &Bounds {
        match self {
            Prim::Path(p) => &p.bbox,
            Prim::Text(t) => &t.bbox,
            Prim::Image(i) => &i.bbox,
        }
    }
}

/// A decoded image, kept both as pixels (for the canvas) and as PNG bytes
/// (for the SVG export).
#[derive(Clone)]
pub struct SceneImage {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
    pub png: Vec<u8>,
}

impl std::fmt::Debug for SceneImage {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "SceneImage({}×{})", self.width, self.height)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SceneKind {
    Schematic,
    Symbol,
}

/// Everything needed to draw a document.
#[derive(Clone, Debug)]
pub struct Scene {
    pub kind: SceneKind,
    /// The symbol’s name for a `.qsym`, empty for a schematic.
    pub name: String,
    pub prims: Vec<Prim>,
    pub images: Vec<SceneImage>,
    /// Union of all primitive bounds (a default box when the drawing is empty).
    pub bounds: Bounds,
    pub background: Rgba,
    /// Reading warnings followed by drawing warnings.
    pub warnings: Vec<String>,
}

impl Scene {
    /// Builds the scene for a parsed document.
    pub fn build(doc: &Document, theme: &Theme) -> Scene {
        let mut b = Builder {
            theme,
            prims: Vec::new(),
            images: Vec::new(),
            image_keys: HashMap::new(),
            warnings: doc.warnings.clone(),
        };
        let (kind, name) = match &doc.root {
            Root::Schematic(s) => {
                b.schematic(s);
                (SceneKind::Schematic, String::new())
            }
            Root::Symbol(s) => {
                b.lone_symbol(s);
                (SceneKind::Symbol, s.name.clone())
            }
        };
        let mut bounds = Bounds::EMPTY;
        for p in &b.prims {
            bounds.union(p.bbox());
        }
        if bounds.is_empty() {
            bounds = Bounds::new(-500.0, -500.0, 500.0, 500.0);
        }
        Scene {
            kind,
            name,
            prims: b.prims,
            images: b.images,
            bounds,
            background: theme.background,
            warnings: b.warnings,
        }
    }

    /// Parses `bytes` and builds the scene.
    pub fn from_bytes(bytes: &[u8], theme: &Theme) -> Result<Scene, ParseError> {
        Ok(Scene::build(&parse::parse(bytes)?, theme))
    }
}

// ---------------------------------------------------------------------------
// Buses
// ---------------------------------------------------------------------------

/// A bus name of the form `Name[n1:n2]`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BusName {
    pub base: String,
    pub lo: i64,
    pub hi: i64,
}

impl BusName {
    /// Whether `name` is one of the bus’s members, `Name[k]` (case-insensitive).
    pub fn has_member(&self, name: &str) -> bool {
        match parse_member(name) {
            Some((base, k)) => {
                base.eq_ignore_ascii_case(&self.base) && (self.lo..=self.hi).contains(&k)
            }
            None => false,
        }
    }
}

/// Parses `Name[n1:n2]`; the numbers may come in either order.
pub fn parse_bus(name: &str) -> Option<BusName> {
    let inner_end = name.strip_suffix(']')?;
    let open = inner_end.rfind('[')?;
    let (base, range) = (&inner_end[..open], &inner_end[open + 1..]);
    let (a, b) = range.split_once(':')?;
    let (a, b): (i64, i64) = (a.trim().parse().ok()?, b.trim().parse().ok()?);
    if base.is_empty() {
        return None;
    }
    Some(BusName {
        base: base.to_owned(),
        lo: a.min(b),
        hi: a.max(b),
    })
}

/// Parses `Name[k]`.
pub fn parse_member(name: &str) -> Option<(&str, i64)> {
    let inner_end = name.strip_suffix(']')?;
    let open = inner_end.rfind('[')?;
    let k = inner_end[open + 1..].trim().parse().ok()?;
    let base = &inner_end[..open];
    (!base.is_empty()).then_some((base, k))
}

// ---------------------------------------------------------------------------
// Builder
// ---------------------------------------------------------------------------

// The reference gives no sizes for the following marks. The first is measured
// from a screenshot of QSpice; the others are our choices.
/// Half the side of the small box drawn on an unconnected component pin
/// (about 20 units across, measured from QSpice).
const UNCONNECTED_HALF: f64 = 10.0;
/// Half the arm length of the little cross in the middle of that box.
const UNCONNECTED_CROSS: f64 = 2.0;
/// Radius of a junction dot.
const JUNCTION_RADIUS: f64 = 22.5;
/// Control-point distance, as a fraction of the radius, for a quarter circle drawn as a cubic Bézier.
const KAPPA: f64 = 0.552_284_749_8;

struct Builder<'t> {
    theme: &'t Theme,
    prims: Vec<Prim>,
    images: Vec<SceneImage>,
    image_keys: HashMap<(u64, usize, bool), usize>,
    warnings: Vec<String>,
}

/// Placement context: how a symbol’s own coordinates reach the page.
#[derive(Clone, Copy)]
struct Ctx {
    /// Symbol coordinates → page coordinates, both Y up.
    xf: Affine,
    /// Replaces every colour when set (component not stuffed / jumpered).
    tint: Option<Rgba>,
}

impl Ctx {
    const PAGE: Ctx = Ctx {
        xf: Affine::IDENTITY,
        tint: None,
    };

    /// Symbol point → scene point (Y flipped).
    fn map(&self, p: Pt) -> Pt {
        let q = self.xf.apply(p);
        Pt::new(q.x, -q.y)
    }
}

/// Collects segments, mapping every point through a [`Ctx`].
struct Pb<'a> {
    ctx: &'a Ctx,
    segs: Vec<Seg>,
}

impl<'a> Pb<'a> {
    fn new(ctx: &'a Ctx) -> Self {
        Pb {
            ctx,
            segs: Vec::new(),
        }
    }
    fn m(&mut self, p: Pt) {
        self.segs.push(Seg::M(self.ctx.map(p)));
    }
    fn l(&mut self, p: Pt) {
        self.segs.push(Seg::L(self.ctx.map(p)));
    }
    fn c(&mut self, a: Pt, b: Pt, p: Pt) {
        self.segs
            .push(Seg::C(self.ctx.map(a), self.ctx.map(b), self.ctx.map(p)));
    }
    fn z(&mut self) {
        self.segs.push(Seg::Z);
    }
}

fn segs_bounds(segs: &[Seg]) -> Bounds {
    let mut b = Bounds::EMPTY;
    for s in segs {
        match *s {
            Seg::M(p) | Seg::L(p) => b.include(p),
            Seg::Q(c, p) => {
                b.include(c);
                b.include(p)
            }
            Seg::C(c1, c2, p) => {
                b.include(c1);
                b.include(c2);
                b.include(p)
            }
            Seg::Z => {}
        }
    }
    b
}

fn circle_segs(c: Pt, r: f64) -> Vec<Seg> {
    let k = KAPPA * r;
    vec![
        Seg::M(Pt::new(c.x + r, c.y)),
        Seg::C(
            Pt::new(c.x + r, c.y + k),
            Pt::new(c.x + k, c.y + r),
            Pt::new(c.x, c.y + r),
        ),
        Seg::C(
            Pt::new(c.x - k, c.y + r),
            Pt::new(c.x - r, c.y + k),
            Pt::new(c.x - r, c.y),
        ),
        Seg::C(
            Pt::new(c.x - r, c.y - k),
            Pt::new(c.x - k, c.y - r),
            Pt::new(c.x, c.y - r),
        ),
        Seg::C(
            Pt::new(c.x + k, c.y - r),
            Pt::new(c.x + r, c.y - k),
            Pt::new(c.x + r, c.y),
        ),
        Seg::Z,
    ]
}

fn poly_segs(pts: &[Pt], closed: bool) -> Vec<Seg> {
    let mut v = Vec::with_capacity(pts.len() + 1);
    for (i, p) in pts.iter().enumerate() {
        v.push(if i == 0 { Seg::M(*p) } else { Seg::L(*p) });
    }
    if closed {
        v.push(Seg::Z);
    }
    v
}

/// Dash pattern for a Windows pen style, in multiples of the pen width `t`.
/// The dashed style is measured on QSpice (dash 3, gap 1); the others follow the
/// same proportions.
fn dash_pattern(kind: i32, t: f64) -> Vec<f64> {
    match kind {
        1 => vec![3.0 * t, t],
        2 => vec![t, t],
        3 => vec![3.0 * t, t, t, t],
        4 => vec![3.0 * t, t, t, t, t, t],
        _ => Vec::new(),
    }
}

/// The rectangle with opposite corners `a` and `b` whose sides run along a
/// frame turned by `code × 45°` about the box’s centre.
struct BoxFrame {
    c: Pt,
    u: Pt,
    v: Pt,
    /// Half the signed extent of `b − a` along `u` and `v`.
    hu: f64,
    hv: f64,
    mirror: bool,
}

impl BoxFrame {
    fn new(a: IPt, b: IPt, code: u8) -> Self {
        let (p1, p2) = (a.to_pt(), b.to_pt());
        let theta = (code & 7) as f64 * FRAC_PI_4;
        let u = Pt::from_angle(theta);
        let v = Pt::new(-u.y, u.x);
        let d = (p2 - p1) * 0.5;
        BoxFrame {
            c: (p1 + p2) * 0.5,
            u,
            v,
            hu: d.dot(u),
            hv: d.dot(v),
            mirror: code & 8 != 0,
        }
    }

    /// Frame coordinates → symbol coordinates (mirrored about the centre when
    /// the mirror bit is set).
    fn pt(&self, a: f64, b: f64) -> Pt {
        let mut w = self.u * a + self.v * b;
        if self.mirror {
            w.x = -w.x;
        }
        self.c + w
    }

    fn half_u(&self) -> f64 {
        self.hu.abs()
    }
    fn half_v(&self) -> f64 {
        self.hv.abs()
    }
}

/// Appends the cubic Bézier approximation of the elliptical arc
/// `(cx + rx·cos t, cy + ry·sin t)`, `t0 → t1`, with every point sent through `f`.
#[allow(clippy::too_many_arguments)]
fn arc_cubics(
    pb: &mut Pb,
    f: &dyn Fn(f64, f64) -> Pt,
    (cx, cy): (f64, f64),
    (rx, ry): (f64, f64),
    t0: f64,
    t1: f64,
    move_to_start: bool,
) {
    let total = t1 - t0;
    let n = ((total.abs() / FRAC_PI_2).ceil() as usize).max(1);
    let dt = total / n as f64;
    let k = 4.0 / 3.0 * (dt / 4.0).tan();
    let at = |t: f64| (cx + rx * t.cos(), cy + ry * t.sin());
    let der = |t: f64| (-rx * t.sin(), ry * t.cos());
    if move_to_start {
        let (x, y) = at(t0);
        pb.m(f(x, y));
    }
    let mut t = t0;
    for _ in 0..n {
        let t2 = t + dt;
        let (px, py) = at(t);
        let (dx, dy) = der(t);
        let (qx, qy) = at(t2);
        let (ex, ey) = der(t2);
        pb.c(
            f(px + k * dx, py + k * dy),
            f(qx - k * ex, qy - k * ey),
            f(qx, qy),
        );
        t = t2;
    }
}

/// Which ground symbol a net name asks for.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum GroundKind {
    /// `GND`: a hollow triangle.
    Signal,
    /// `EARTH`: three bars, each half as wide as the one before.
    Earth,
    /// `CHASSIS`: a bar with three slanted hatches.
    Chassis,
}

/// Appends the cubic Bézier (Hermite) approximation of a parametric curve
/// `t ↦ (at(t), der(t))`, `t0 → t1`, in `steps` equal pieces, with every
/// point sent through `f`.
fn hermite_cubics(
    pb: &mut Pb,
    f: &dyn Fn(f64, f64) -> Pt,
    curve: &dyn Fn(f64) -> ((f64, f64), (f64, f64)),
    (t0, t1): (f64, f64),
    steps: usize,
) {
    let steps = steps.max(1);
    let dt = (t1 - t0) / steps as f64;
    let k = dt / 3.0;
    let ((x, y), _) = curve(t0);
    pb.m(f(x, y));
    for i in 0..steps {
        let (ta, tb) = (t0 + i as f64 * dt, t0 + (i + 1) as f64 * dt);
        let ((px, py), (dx, dy)) = curve(ta);
        let ((qx, qy), (ex, ey)) = curve(tb);
        pb.c(
            f(px + k * dx, py + k * dy),
            f(qx - k * ex, qy - k * ey),
            f(qx, qy),
        );
    }
}

/// The path of a coil in strip coordinates: a spring seen in perspective.
///
/// `n` turns are drawn as a prolate trochoid. Across the strip the pen swings
/// a full `wid` from one side to the other; along it, it keeps advancing but
/// falls back a little on the far side, which draws the small loops there.
/// The path starts and ends in the middle of the strip’s short ends, so a
/// symbol’s leads join it without a jog. It has `n` loops on one side and
/// `n + 1` smooth bulges on the other (`side` picks which).
///
/// The shape is fitted to how QSpice draws an inductor, not taken from the
/// reference, which only gives the loop count (see the README).
fn coil_path(pb: &mut Pb, st: &Strip, n: usize) {
    let n = n.max(1);
    let amp = st.wid / 2.0;
    // How far the pen falls back along the strip on the loop side.
    let back = st.wid / 4.0;
    let half_turns = (2 * n + 1) as f64;
    let vmax = half_turns * FRAC_PI_2;
    let pitch = (st.len / 2.0 - back) / vmax;
    let sign = if n & 1 == 0 { 1.0 } else { -1.0 };
    let curve = |v: f64| {
        let s = pitch * v + back * sign * v.sin();
        let w = st.side * amp * sign * v.cos();
        let ds = pitch + back * sign * v.cos();
        let dw = -st.side * amp * sign * v.sin();
        ((s, w), (ds, dw))
    };
    let f = |s: f64, w: f64| st.pt(s, w);
    // Eighth-of-a-turn pieces: far finer than the eye can tell from the curve.
    hermite_cubics(pb, &f, &curve, (-vmax, vmax), 4 * (2 * n + 1));
}

/// A coil’s or zigzag’s working frame: a strip of length `len` along its long
/// axis and width `wid`, centred on the box.
struct Strip {
    bf: BoxFrame,
    along_u: bool,
    len: f64,
    wid: f64,
    /// ±1, from the order of the corners.
    side: f64,
}

impl Strip {
    fn new(a: IPt, b: IPt, code: u8) -> Self {
        let mut bf = BoxFrame::new(a, b, code);
        let (hu, hv) = (bf.half_u(), bf.half_v());
        // The loops run along the longer side; a square runs vertically.
        let along_u = hu > hv + 1e-9;
        let (len, wid) = if along_u {
            (2.0 * hu, 2.0 * hv)
        } else {
            (2.0 * hv, 2.0 * hu)
        };
        // The order of the corners decides the side; the mirror bit reverses it
        // again (reference, “Coil”). The mirror therefore acts on the side only,
        // not as a reflection of the whole strip.
        let mut side = if bf.hu * bf.hv < 0.0 { -1.0 } else { 1.0 };
        if bf.mirror {
            side = -side;
            bf.mirror = false;
        }
        Strip {
            bf,
            along_u,
            len,
            wid,
            side,
        }
    }

    /// Strip coordinates → symbol coordinates. Along the frame’s X axis the
    /// positive side is “up”; along Y it is “left” (the same shape turned 90°).
    fn pt(&self, s: f64, w: f64) -> Pt {
        if self.along_u {
            self.bf.pt(s, w)
        } else {
            self.bf.pt(-w, s)
        }
    }
}

#[derive(Clone, Copy)]
struct TextStyle {
    size: f64,
    align: i32,
    color: Rgba,
    /// Net labels are never rotated.
    ignore_rotation: bool,
    /// Keep text readable on mirrored components.
    keep_upright: bool,
}

impl<'t> Builder<'t> {
    // ----- emitting ------------------------------------------------------

    fn emit_path(&mut self, segs: Vec<Seg>, fill: Option<Rgba>, stroke: Option<Stroke>) {
        if segs.is_empty() {
            return;
        }
        let mut bbox = segs_bounds(&segs);
        if bbox.is_empty() {
            return;
        }
        if let Some(s) = &stroke {
            bbox = bbox.inflate(s.width * 0.5 + 0.5);
        }
        self.prims.push(Prim::Path(PathPrim {
            segs,
            fill,
            stroke,
            bbox,
        }));
    }

    fn solid(&self, width: f64, color: Rgba) -> Stroke {
        Stroke {
            width,
            color,
            dash: Vec::new(),
            round: true,
            cosmetic: false,
        }
    }

    /// A line of the default width: the same thin line at every zoom level.
    fn hairline(&self, color: Rgba) -> Stroke {
        Stroke {
            width: self.theme.cad_line_width,
            color,
            dash: Vec::new(),
            round: true,
            cosmetic: true,
        }
    }

    /// Width, and whether it is a pixel width, for a file line-width value.
    fn pen_width(&self, width: i32) -> (f64, bool) {
        if width <= 0 {
            (self.theme.cad_line_width, true)
        } else {
            (self.theme.thickness(width), false)
        }
    }

    fn pen_stroke(&self, ctx: &Ctx, pen: &Pen, default: Rgba) -> Stroke {
        let (t, cosmetic) = self.pen_width(pen.width);
        let dash = dash_pattern(pen.kind, t);
        Stroke {
            width: t,
            color: ctx
                .tint
                .unwrap_or_else(|| decode_line_color(pen.color, default)),
            round: dash.is_empty(),
            dash,
            cosmetic,
        }
    }

    fn fill_of(&self, ctx: &Ctx, value: u32) -> FillKind {
        match decode_fill(value, self.theme) {
            FillKind::Solid(c) => FillKind::Solid(if c == self.theme.background {
                c
            } else {
                ctx.tint.unwrap_or(c)
            }),
            other => other,
        }
    }

    fn warn(&mut self, msg: impl Into<String>) {
        let m = msg.into();
        if !self.warnings.contains(&m) {
            self.warnings.push(m);
        }
    }

    // ----- text ----------------------------------------------------------

    /// Places text anchored at `anchor` (symbol coordinates). Returns its
    /// scene-space bounds.
    fn text(&mut self, ctx: &Ctx, anchor: Pt, text: &str, st: TextStyle) -> Option<Bounds> {
        if text.is_empty() {
            return None;
        }
        let h = match (st.align >> 2) & 3 {
            1 => HAlign::Left,
            2 => HAlign::Right,
            _ => HAlign::Center,
        };
        let v = match st.align & 3 {
            1 => VAlign::Top,
            2 => VAlign::Bottom,
            _ => VAlign::Center,
        };
        let rot_steps = if st.ignore_rotation {
            0
        } else {
            (st.align >> 4) & 15
        };
        // The direction the text reads in, after the placement transform.
        let dir = ctx
            .xf
            .apply_vec(Pt::from_angle(rot_steps as f64 * FRAC_PI_4));
        let k = dir.len();
        if k < 1e-9 {
            return None;
        }
        let mut beta = dir.angle(); // counter-clockwise, Y up
        if st.keep_upright && ctx.xf.det() < 0.0 {
            // On a mirrored component text is never drawn backward: when it
            // would read right to left it is turned half a turn about its anchor.
            let eps = 1e-9;
            let b = beta.rem_euclid(TAU); // 0..2π
            let reads_leftward = b > FRAC_PI_2 + eps && b < 3.0 * FRAC_PI_2 + eps;
            if reads_leftward {
                beta += PI;
            }
        }
        let block = font::layout(text, st.size * k, h, v);
        let a = ctx.map(anchor);
        let (s, c) = beta.sin_cos();
        let xf = Affine::new(c, s, -s, c, a.x, a.y);

        let mut bbox = Bounds::EMPTY;
        let [x0, y0, x1, y1] = block.bbox;
        for p in [
            Pt::new(x0, y0),
            Pt::new(x1, y0),
            Pt::new(x1, y1),
            Pt::new(x0, y1),
        ] {
            bbox.include(xf.apply(p));
        }
        let color = ctx.tint.unwrap_or(st.color);
        let tight = bbox;
        let bbox = bbox.inflate(block.bar_width + 0.1 * block.em);
        self.prims.push(Prim::Text(TextPrim {
            xf,
            block,
            color,
            bbox,
        }));
        Some(tight)
    }

    // ----- schematic -----------------------------------------------------

    fn schematic(&mut self, s: &Schematic) {
        let mut conn: HashMap<(i64, i64), u32> = HashMap::new();
        let key = |p: Pt| (p.x.round() as i64, p.y.round() as i64);
        for w in &s.wires {
            *conn.entry(key(w.a.to_pt())).or_default() += 1;
            *conn.entry(key(w.b.to_pt())).or_default() += 1;
        }
        for n in &s.nets {
            *conn.entry(key(n.pos.to_pt())).or_default() += 1;
        }
        for c in &s.components {
            let xf = component_affine(c.pos, c.rotation);
            for p in c
                .symbol
                .pins
                .iter()
                .filter(|p| p.net.is_none() && !p.is_disabled())
            {
                *conn.entry(key(xf.apply(p.pos.to_pt()))).or_default() += 1;
            }
        }

        for c in &s.components {
            self.component(c, &conn);
        }
        for n in &s.nets {
            self.net(n);
        }
        for j in &s.junctions {
            let c = Pt::new(j.pos.x as f64, -(j.pos.y as f64));
            self.emit_path(
                circle_segs(c, JUNCTION_RADIUS),
                Some(self.theme.junction),
                None,
            );
        }
        for w in &s.wires {
            self.wire(w);
        }
        self.taps(s);
        for g in &s.graphics {
            self.graphic(g, &Ctx::PAGE);
        }
        for t in &s.texts {
            let default = if t.is_comment() {
                self.theme.comment_text
            } else {
                self.theme.directive_text
            };
            let st = TextStyle {
                size: t.size,
                align: t.align,
                color: decode_line_color(t.color, default),
                ignore_rotation: false,
                keep_upright: false,
            };
            self.text(&Ctx::PAGE, t.pos.to_pt(), &t.text, st);
        }
    }

    /// A `.qsym` file shown on its own. The “unconnected pin” box is defined
    /// for pins in a schematic, so it is not drawn here.
    fn lone_symbol(&mut self, sym: &Symbol) {
        self.symbol(sym, &Ctx::PAGE, None);
    }

    fn component(&mut self, c: &Component, conn: &HashMap<(i64, i64), u32>) {
        let ctx = Ctx {
            xf: component_affine(c.pos, c.rotation),
            tint: (c.stuffing != 0).then_some(self.theme.disabled),
        };
        self.symbol(&c.symbol, &ctx, Some(conn));
        if c.stuffing == 2 {
            // Replaced by a jumper: a wire between the first two pins.
            let mut pins = c
                .symbol
                .pins
                .iter()
                .filter(|p| p.net.is_none() && !p.is_disabled());
            if let (Some(a), Some(b)) = (pins.next(), pins.next()) {
                let plain = Ctx { tint: None, ..ctx };
                let mut pb = Pb::new(&plain);
                pb.m(a.pos.to_pt());
                pb.l(b.pos.to_pt());
                let stroke = self.hairline(self.theme.wire);
                self.emit_path(pb.segs, None, Some(stroke));
            }
        }
    }

    fn symbol(&mut self, sym: &Symbol, ctx: &Ctx, conn: Option<&HashMap<(i64, i64), u32>>) {
        for g in &sym.graphics {
            if sym.pin_disabled(g.pin_index()) {
                continue;
            }
            self.graphic(g, ctx);
        }
        for t in &sym.texts {
            if t.is_hidden() {
                continue;
            }
            let st = TextStyle {
                size: t.size,
                align: t.align,
                color: decode_line_color(t.color, self.theme.attribute_text),
                ignore_rotation: false,
                keep_upright: true,
            };
            self.text(ctx, t.pos.to_pt(), &t.text, st);
        }
        for p in &sym.pins {
            if p.is_disabled() || p.net.is_some() {
                continue;
            }
            let low = p.align & 15;
            if low != 0 && low != 15 && !p.label.is_empty() {
                let st = TextStyle {
                    size: p.size,
                    align: p.align,
                    color: decode_line_color(p.color, self.theme.pin_text),
                    ignore_rotation: false,
                    keep_upright: true,
                };
                self.text(ctx, p.pos.to_pt() + p.label_offset.to_pt(), &p.label, st);
            }
            if let Some(conn) = conn {
                let w = ctx.xf.apply(p.pos.to_pt());
                let key = (w.x.round() as i64, w.y.round() as i64);
                if conn.get(&key).copied().unwrap_or(0) <= 1 {
                    let c = ctx.map(p.pos.to_pt());
                    let r = UNCONNECTED_HALF;
                    let pts = [
                        Pt::new(c.x - r, c.y - r),
                        Pt::new(c.x + r, c.y - r),
                        Pt::new(c.x + r, c.y + r),
                        Pt::new(c.x - r, c.y + r),
                    ];
                    // QSpice draws a small box, filled so that it hides the end of
                    // the pin’s lead, with a tiny cross at the pin’s end.
                    let k = UNCONNECTED_CROSS;
                    let mut segs = poly_segs(&pts, true);
                    segs.extend(poly_segs(
                        &[Pt::new(c.x - k, c.y - k), Pt::new(c.x + k, c.y + k)],
                        false,
                    ));
                    segs.extend(poly_segs(
                        &[Pt::new(c.x - k, c.y + k), Pt::new(c.x + k, c.y - k)],
                        false,
                    ));
                    let stroke = self.hairline(self.theme.unconnected);
                    self.emit_path(segs, Some(self.theme.unconnected_fill), Some(stroke));
                }
            }
        }
    }

    // ----- electrical ----------------------------------------------------

    fn wire(&mut self, w: &Wire) {
        let is_bus = parse_bus(&w.net).is_some();
        let stroke = if is_bus {
            self.solid(self.theme.bus_thickness, self.theme.bus)
        } else {
            self.hairline(self.theme.wire)
        };
        let a = Pt::new(w.a.x as f64, -(w.a.y as f64));
        let b = Pt::new(w.b.x as f64, -(w.b.y as f64));
        self.emit_path(poly_segs(&[a, b], false), None, Some(stroke));
    }

    fn net(&mut self, n: &Net) {
        let upper = n.name.to_ascii_uppercase();
        let at = Pt::new(n.pos.x as f64, n.pos.y as f64);
        let ground = match upper.as_str() {
            "GND" => Some(GroundKind::Signal),
            "EARTH" => Some(GroundKind::Earth),
            "CHASSIS" => Some(GroundKind::Chassis),
            _ => None,
        };
        if let Some(kind) = ground {
            self.ground(at, n.align, kind);
            return;
        }
        let text = match n.description.as_deref() {
            Some(d) if !d.is_empty() => format!("{}\n{}", n.name, d),
            _ => n.name.clone(),
        };
        let st = TextStyle {
            size: n.size,
            align: n.align,
            color: self.theme.net_label,
            ignore_rotation: true,
            keep_upright: false,
        };
        let bounds = self.text(&Ctx::PAGE, at, &text, st);
        if n.kind != 0 {
            // A port is its name in a box.
            if let Some(b) = bounds {
                let pad = 30.0;
                let pts = [
                    Pt::new(b.x0 - pad, b.y0 - pad),
                    Pt::new(b.x1 + pad, b.y0 - pad),
                    Pt::new(b.x1 + pad, b.y1 + pad),
                    Pt::new(b.x0 - pad, b.y1 + pad),
                ];
                let stroke = self.hairline(self.theme.port);
                self.emit_path(poly_segs(&pts, true), None, Some(stroke));
            }
        }
    }

    /// A ground symbol hanging from `at` (file coordinates), pointing the way
    /// the label would have extended. Each one starts right at `at`, with no stem
    /// of its own; the shapes (measured from QSpice, in schematic units) are:
    ///
    /// * `GND`: a hollow triangle, 160 wide, its top edge on `at` and its point
    ///   80 further on, so that its sides are at 45°;
    /// * `EARTH`: three bars 160, 80 and 40 wide, 30 apart;
    /// * `CHASSIS`: a bar 160 wide, with three hatches leaning back from it, at
    ///   50 intervals, each 50 long and 30 to the side.
    fn ground(&mut self, at: Pt, align: i32, kind: GroundKind) {
        let dir = match align & 3 {
            1 => Pt::new(0.0, -1.0),
            2 => Pt::new(0.0, 1.0),
            _ => match (align >> 2) & 3 {
                1 => Pt::new(1.0, 0.0),
                2 => Pt::new(-1.0, 0.0),
                _ => Pt::new(0.0, -1.0),
            },
        };
        // Hanging down, `perp` points right.
        let perp = Pt::new(-dir.y, dir.x);
        let stroke = self.hairline(self.theme.ground);
        let flip = |p: Pt| Pt::new(p.x, -p.y);
        let bar = |d: f64, half: f64| {
            let c = at + dir * d;
            poly_segs(&[flip(c - perp * half), flip(c + perp * half)], false)
        };
        let mut pb: Vec<Seg> = Vec::new();
        match kind {
            GroundKind::Signal => {
                let tri = [
                    flip(at - perp * 80.0),
                    flip(at + perp * 80.0),
                    flip(at + dir * 80.0),
                ];
                pb.extend(poly_segs(&tri, true));
            }
            GroundKind::Earth => {
                for (d, half) in [(0.0, 80.0), (30.0, 40.0), (60.0, 20.0)] {
                    pb.extend(bar(d, half));
                }
            }
            GroundKind::Chassis => {
                pb.extend(bar(0.0, 80.0));
                for x in [-50.0, 0.0, 50.0] {
                    let top = at + perp * x;
                    let tip = top + dir * 50.0 - perp * 30.0;
                    pb.extend(poly_segs(&[flip(top), flip(tip)], false));
                }
            }
        }
        self.emit_path(pb, None, Some(stroke));
    }

    fn taps(&mut self, s: &Schematic) {
        let buses: Vec<(IPt, IPt, BusName)> = s
            .wires
            .iter()
            .filter_map(|w| parse_bus(&w.net).map(|b| (w.a, w.b, b)))
            .collect();
        let on_segment = |p: IPt, a: IPt, b: IPt| -> bool {
            let (px, py, ax, ay, bx, by) = (
                p.x as i64, p.y as i64, a.x as i64, a.y as i64, b.x as i64, b.y as i64,
            );
            let cross = (bx - ax) * (py - ay) - (by - ay) * (px - ax);
            cross == 0
                && px >= ax.min(bx)
                && px <= ax.max(bx)
                && py >= ay.min(by)
                && py <= ay.max(by)
        };
        for t in &s.taps {
            let ends = [t.a, t.b];
            let bus_at: Vec<Option<&BusName>> = ends
                .iter()
                .map(|&p| {
                    buses
                        .iter()
                        .find(|(a, b, _)| on_segment(p, *a, *b))
                        .map(|(_, _, n)| n)
                })
                .collect();
            let names_at = |p: IPt| -> Vec<&str> {
                let mut v: Vec<&str> = s
                    .wires
                    .iter()
                    .filter(|w| parse_bus(&w.net).is_none() && on_segment(p, w.a, w.b))
                    .map(|w| w.net.as_str())
                    .collect();
                v.extend(
                    s.nets
                        .iter()
                        .filter(|n| n.pos == p)
                        .map(|n| n.name.as_str()),
                );
                v
            };

            enum Look {
                Ok,
                Error,
                Spindle,
            }
            let (bus_end, look) = match (bus_at[0], bus_at[1]) {
                (Some(bus), None) | (None, Some(bus)) => {
                    let bus_idx = if bus_at[0].is_some() { 0 } else { 1 };
                    let names = names_at(ends[1 - bus_idx]);
                    let look = if names.iter().any(|n| bus.has_member(n)) {
                        Look::Ok
                    } else if names.is_empty() {
                        Look::Spindle
                    } else {
                        Look::Error
                    };
                    (bus_idx, look)
                }
                _ => (0, Look::Spindle),
            };

            let flip = |p: IPt| Pt::new(p.x as f64, -(p.y as f64));
            let (b, m) = (flip(ends[bus_end]), flip(ends[1 - bus_end]));
            let len = (m - b).len().max(1.0);
            let dir = (m - b) * (1.0 / len);
            let normal = Pt::new(-dir.y, dir.x);
            match look {
                Look::Ok | Look::Error => {
                    let color = if matches!(look, Look::Ok) {
                        self.theme.wire
                    } else {
                        self.theme.tap_error
                    };
                    let hw = 0.3 * len;
                    let pts = [m, b + normal * hw, b - normal * hw];
                    let stroke = self.solid(1.0, color);
                    self.emit_path(poly_segs(&pts, true), Some(color), Some(stroke));
                }
                Look::Spindle => {
                    let c = (b + m) * 0.5;
                    let pts = [b, c + normal * (0.15 * len), m, c - normal * (0.15 * len)];
                    let color = self.theme.tap_error;
                    let stroke = self.solid(1.0, color);
                    self.emit_path(poly_segs(&pts, true), Some(color), Some(stroke));
                }
            }
        }
    }

    // ----- graphics ------------------------------------------------------

    fn graphic(&mut self, g: &Graphic, ctx: &Ctx) {
        let dflt = self.theme.symbol;
        match g {
            Graphic::Line(l) => {
                let mut pb = Pb::new(ctx);
                pb.m(l.a.to_pt());
                pb.l(l.b.to_pt());
                let s = self.pen_stroke(ctx, &l.pen, dflt);
                self.emit_path(pb.segs, None, Some(s));
            }
            Graphic::Rect(r) => self.rect(r, ctx),
            Graphic::Ellipse(e) => {
                let bf = BoxFrame::new(e.a, e.b, e.rotation);
                let (a, b) = (bf.half_u(), bf.half_v());
                if a < 1e-9 && b < 1e-9 {
                    return;
                }
                let mut pb = Pb::new(ctx);
                arc_cubics(
                    &mut pb,
                    &|x, y| bf.pt(x, y),
                    (0.0, 0.0),
                    (a, b),
                    0.0,
                    TAU,
                    true,
                );
                pb.z();
                let fill = match self.fill_of(ctx, e.fill) {
                    FillKind::Solid(c) => Some(c),
                    _ => None,
                };
                let s = self.pen_stroke(ctx, &e.pen, dflt);
                self.emit_path(pb.segs, fill, Some(s));
            }
            Graphic::Arc3p(a) => self.arc3p(a, ctx),
            Graphic::Arc(a) => self.arc4p(a, ctx),
            Graphic::Triangle(t) => {
                let mut pb = Pb::new(ctx);
                pb.m(t.p[0].to_pt());
                pb.l(t.p[1].to_pt());
                pb.l(t.p[2].to_pt());
                pb.z();
                let fill = match self.fill_of(ctx, t.fill) {
                    FillKind::Solid(c) => Some(c),
                    _ => None,
                };
                let s = self.pen_stroke(ctx, &t.pen, dflt);
                self.emit_path(pb.segs, fill, Some(s));
            }
            Graphic::Coil(c) => {
                let st = Strip::new(c.a, c.b, c.rotation);
                let r = if st.wid > 1e-9 {
                    st.len / st.wid
                } else {
                    f64::INFINITY
                };
                let n = if r.is_finite() {
                    ((1.5 * r - 0.875).floor() as i64).max(1) as usize
                } else {
                    1
                };
                let mut pb = Pb::new(ctx);
                if st.wid > 1e-9 {
                    coil_path(&mut pb, &st, n);
                } else {
                    // a box with no width is just its centre line
                    pb.m(st.pt(-st.len / 2.0, 0.0));
                    pb.l(st.pt(st.len / 2.0, 0.0));
                }
                let s = self.pen_stroke(ctx, &c.pen, dflt);
                self.emit_path(pb.segs, None, Some(s));
            }
            Graphic::Zigzag(z) => {
                let st = Strip::new(z.a, z.b, z.rotation);
                let r = if st.wid > 1e-9 { st.len / st.wid } else { 0.0 };
                let pairs = if st.wid > 1e-9 {
                    ((0.75 * r + 1.0625).floor() as i64).max(2) as usize
                } else {
                    0
                };
                let mut pb = Pb::new(ctx);
                pb.m(st.pt(-st.len / 2.0, 0.0));
                if pairs > 0 {
                    let peaks = 2 * pairs;
                    for k in 0..peaks {
                        let s = -st.len / 2.0 + (k as f64 + 0.5) * st.len / peaks as f64;
                        let w = if k % 2 == 0 { st.side } else { -st.side } * st.wid / 2.0;
                        pb.l(st.pt(s, w));
                    }
                }
                pb.l(st.pt(st.len / 2.0, 0.0));
                let s = self.pen_stroke(ctx, &z.pen, dflt);
                self.emit_path(pb.segs, None, Some(s));
            }
        }
    }

    fn rect(&mut self, r: &Rect, ctx: &Ctx) {
        let is_block = r.flag == 1;
        let image = !is_block && matches!(decode_fill(r.fill, self.theme), FillKind::Image);
        // Images always sit in a frame turned a full 45° for odd codes.
        let code = if image {
            if r.rotation & 1 == 1 {
                1
            } else {
                0
            }
        } else {
            r.rotation
        };
        let bf = BoxFrame::new(r.a, r.b, code);
        let (a, b) = (bf.half_u(), bf.half_v());

        let mut pb = Pb::new(ctx);
        pb.m(bf.pt(-a, -b));
        pb.l(bf.pt(a, -b));
        pb.l(bf.pt(a, b));
        pb.l(bf.pt(-a, b));
        pb.z();

        if image {
            if let Some(bytes) = &r.image {
                if self.image_rect(bytes, &bf, ctx) {
                    let s = self.pen_stroke(ctx, &r.pen, self.theme.symbol);
                    self.emit_path(pb.segs, None, Some(s));
                    return;
                }
            } else {
                self.warn("a rectangle asks for an image but carries none");
            }
            let s = self.pen_stroke(ctx, &r.pen, self.theme.symbol);
            self.emit_path(pb.segs, None, Some(s));
            return;
        }

        if is_block {
            // A hierarchical block’s body ignores the record’s colours.
            let tint = ctx.tint;
            let fill = tint.unwrap_or(self.theme.block_fill);
            let (width, cosmetic) = self.pen_width(r.pen.width);
            let stroke = Stroke {
                width,
                color: tint.unwrap_or(self.theme.block_border),
                dash: Vec::new(),
                round: true,
                cosmetic,
            };
            self.emit_path(pb.segs, Some(fill), Some(stroke));
            return;
        }

        let fill = match self.fill_of(ctx, r.fill) {
            FillKind::Solid(c) => Some(c),
            _ => None,
        };
        let s = self.pen_stroke(ctx, &r.pen, self.theme.symbol);
        self.emit_path(pb.segs, fill, Some(s));
    }

    /// Decodes and places an image over `bf`. Returns false if it cannot be decoded.
    fn image_rect(&mut self, bytes: &[u8], bf: &BoxFrame, ctx: &Ctx) -> bool {
        let (a, b) = (bf.half_u(), bf.half_v());
        // Image space (u right, v down, both 0–1) → scene.
        let at = |iu: f64, iv: f64| ctx.map(bf.pt(a * (2.0 * iu - 1.0), b * (1.0 - 2.0 * iv)));
        let (p00, p10, p01) = (at(0.0, 0.0), at(1.0, 0.0), at(0.0, 1.0));
        let mut xf = Affine::new(
            p10.x - p00.x,
            p01.x - p00.x,
            p10.y - p00.y,
            p01.y - p00.y,
            p00.x,
            p00.y,
        );

        let mut hasher = DefaultHasher::new();
        bytes.hash(&mut hasher);
        let mut flipped = false;
        if xf.det() < 0.0 {
            // The canvas can rotate an image but not mirror it: mirror the pixels.
            flipped = true;
            xf = Affine::new(-1.0, 0.0, 0.0, 1.0, 1.0, 0.0).then(&xf);
        }
        let key = (hasher.finish(), bytes.len(), flipped);
        let index = match self.image_keys.get(&key) {
            Some(&i) => i,
            None => {
                let decoded = match image::load_from_memory(bytes) {
                    Ok(img) => img.to_rgba8(),
                    Err(e) => {
                        self.warn(format!("could not decode an embedded image: {e}"));
                        return false;
                    }
                };
                let decoded = if flipped {
                    image::imageops::flip_horizontal(&decoded)
                } else {
                    decoded
                };
                let (width, height) = decoded.dimensions();
                let mut png = Vec::new();
                if image::DynamicImage::ImageRgba8(decoded.clone())
                    .write_to(&mut Cursor::new(&mut png), image::ImageFormat::Png)
                    .is_err()
                {
                    self.warn("could not re-encode an embedded image");
                    return false;
                }
                self.images.push(SceneImage {
                    width,
                    height,
                    rgba: decoded.into_raw(),
                    png,
                });
                let i = self.images.len() - 1;
                self.image_keys.insert(key, i);
                i
            }
        };
        let mut bbox = Bounds::EMPTY;
        for (u, v) in [(0.0, 0.0), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0)] {
            bbox.include(xf.apply(Pt::new(u, v)));
        }
        self.prims.push(Prim::Image(ImagePrim {
            xf,
            image: index,
            bbox,
        }));
        true
    }

    /// `arc3p`: counter-clockwise from the direction of the first point to the
    /// direction of the second, seen from the centre; the distance from the
    /// centre changes steadily with the angle.
    fn arc3p(&mut self, a: &Arc3p, ctx: &Ctx) {
        let c = a.center.to_pt();
        let (v1, v2) = (a.a.to_pt() - c, a.b.to_pt() - c);
        let (r1, r2) = (v1.len(), v2.len());
        if r1 < 1e-9 && r2 < 1e-9 {
            return;
        }
        let (p1, p2) = (v1.angle(), v2.angle());
        let sweep = (p2 - p1).rem_euclid(TAU);
        if sweep < 1e-9 {
            return;
        }
        let mut pb = Pb::new(ctx);
        if (r1 - r2).abs() < 0.5 {
            let f = |x: f64, y: f64| Pt::new(x, y);
            arc_cubics(&mut pb, &f, (c.x, c.y), (r1, r1), p1, p1 + sweep, true);
        } else {
            let n = ((sweep * r1.max(r2) / 5.0).ceil() as usize).clamp(12, 720);
            for i in 0..=n {
                let t = i as f64 / n as f64;
                let (r, ang) = (r1 + (r2 - r1) * t, p1 + sweep * t);
                let p = c + Pt::from_angle(ang) * r;
                if i == 0 {
                    pb.m(p);
                } else {
                    pb.l(p);
                }
            }
        }
        let s = self.pen_stroke(ctx, &a.pen, self.theme.symbol);
        self.emit_path(pb.segs, None, Some(s));
    }

    /// `arc`: part of the ellipse filling a box, counter-clockwise from the
    /// start direction to the end direction (nothing if they coincide).
    fn arc4p(&mut self, a: &Arc, ctx: &Ctx) {
        let bf = BoxFrame::new(a.a, a.b, a.rotation);
        let (ra, rb) = (bf.half_u(), bf.half_v());
        if ra < 1e-9 || rb < 1e-9 {
            return;
        }
        let c = (a.a.to_pt() + a.b.to_pt()) * 0.5;
        let (ds, de) = (a.start.to_pt() - c, a.end.to_pt() - c);
        if ds.len() < 1e-9 || de.len() < 1e-9 {
            self.warn("an arc has a start or end point at its centre; not drawn");
            return;
        }
        // Directions are measured in the box’s frame.
        let ang = |d: Pt| d.dot(bf.v).atan2(d.dot(bf.u));
        let (phi_s, phi_e) = (ang(ds), ang(de));
        if (phi_e - phi_s).rem_euclid(TAU) < 1e-9 {
            return;
        }
        // Direction angle → parameter on the ellipse.
        let param = |phi: f64| (phi.sin() / rb).atan2(phi.cos() / ra);
        let (ts, te) = (param(phi_s), param(phi_e));
        let dt = (te - ts).rem_euclid(TAU);
        let mut pb = Pb::new(ctx);
        arc_cubics(
            &mut pb,
            &|x, y| bf.pt(x, y),
            (0.0, 0.0),
            (ra, rb),
            ts,
            ts + dt,
            true,
        );
        let s = self.pen_stroke(ctx, &a.pen, self.theme.symbol);
        self.emit_path(pb.segs, None, Some(s));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn q(s: &str) -> Vec<u8> {
        let mut out = vec![0xFF, 0xD8, 0xFF, 0xDB];
        for ch in s.chars() {
            match ch {
                '«' => out.push(0xAB),
                '»' => out.push(0xBB),
                c if (c as u32) < 0x100 => out.push(c as u32 as u8),
                c => {
                    let mut b = [0u8; 4];
                    out.extend_from_slice(c.encode_utf8(&mut b).as_bytes());
                }
            }
        }
        out
    }

    fn build(src: &str) -> Scene {
        Scene::from_bytes(&q(src), &Theme::default()).unwrap()
    }

    #[test]
    fn bus_names() {
        let b = parse_bus("Bus[3:0]").unwrap();
        assert_eq!((b.base.as_str(), b.lo, b.hi), ("Bus", 0, 3));
        assert!(b.has_member("bus[2]"));
        assert!(!b.has_member("Bus[4]"));
        assert!(!b.has_member("Other[1]"));
        assert!(parse_bus("N01").is_none());
        assert!(parse_bus("a[1]").is_none());
    }

    #[test]
    fn empty_schematic_has_default_bounds() {
        let s = build("«schematic\n»\n");
        assert!(s.prims.is_empty());
        assert!(s.bounds.width() > 0.0);
    }

    #[test]
    fn wires_and_junctions_flip_y() {
        let s = build("«schematic\n  «junction (100,200)»\n  «wire (0,0) (0,100) \"N01\"»\n»\n");
        assert_eq!(s.prims.len(), 2);
        // the wire from y=0 to y=100 (up) must end at scene y=-100
        let Prim::Path(w) = &s.prims[1] else { panic!() };
        assert_eq!(w.segs[1], Seg::L(Pt::new(0.0, -100.0)));
    }

    #[test]
    fn rotated_component_maps_pins_and_text() {
        // resistor rotated 90° (code 2) at (1200,1000): pin (0,200) -> (1000,1000)
        let src = "«schematic
  «component (1200,1000) 2 0
    «symbol R
      «type: R»
      «line (0,200) (0,180) 0 0 0x1000000 -1 -1»
      «text (80,0) 1 110 0 0x1000000 -1 -1 \"R3\"»
      «pin (0,200) (0,0) 1 0 0 0x0 -1 \"+\"»
      «pin (0,-200) (0,0) 1 0 0 0x0 -1 \"-\"»
    »
  »
»
";
        let s = build(src);
        let Prim::Path(line) = &s.prims[0] else {
            panic!()
        };
        let Seg::M(p) = line.segs[0] else { panic!() };
        assert!(
            (p.x - 1000.0).abs() < 1e-9 && (p.y + 1000.0).abs() < 1e-9,
            "{p:?}"
        );
        // the text, stored rotated 270° and turned 90° by the component, reads horizontally
        let t = s
            .prims
            .iter()
            .find_map(|p| if let Prim::Text(t) = p { Some(t) } else { None })
            .unwrap();
        assert!(
            (t.xf.m11 - 1.0).abs() < 1e-9 && t.xf.m21.abs() < 1e-9,
            "{:?}",
            t.xf
        );
        // two unconnected pins -> two boxes
        assert_eq!(unconnected_marks(&s), 2);
    }

    #[test]
    fn wire_end_suppresses_unconnected_mark() {
        let src = "«schematic
  «component (0,0) 0 0
    «symbol R
      «type: R»
      «pin (0,200) (0,0) 1 0 0 0x0 -1 \"+\"»
      «pin (0,-200) (0,0) 1 0 0 0x0 -1 \"-\"»
    »
  »
  «wire (0,200) (0,400) \"N01\"»
»
";
        let s = build(src);
        assert_eq!(unconnected_marks(&s), 1);
    }

    /// Number of unconnected-pin markers: the filled boxes in the marker colour.
    fn unconnected_marks(s: &Scene) -> usize {
        let theme = Theme::default();
        s.prims
            .iter()
            .filter(|p| {
                matches!(p, Prim::Path(pp)
                    if pp.fill == Some(theme.unconnected_fill)
                        && pp.stroke.as_ref().is_some_and(|k| k.color == theme.unconnected))
            })
            .count()
    }

    #[test]
    fn unconnected_marker_is_a_small_box_with_a_cross() {
        let s = build(
            "«schematic
  «component (0,0) 0 0
    «symbol R
      «type: R»
      «pin (0,200) (0,0) 1 0 0 0x0 -1 \"+\"»
    »
  »
»
",
        );
        let Prim::Path(m) = s.prims.iter().find(|p| matches!(p, Prim::Path(_))).unwrap() else {
            panic!()
        };
        // about 20 units across, centred on the pin (scene y points down), as in QSpice
        let b = m.bbox;
        assert!(
            (b.x1 - b.x0 - 20.0).abs() < 4.0 && (b.y1 - b.y0 - 20.0).abs() < 4.0,
            "{b:?}"
        );
        assert!(
            ((b.x0 + b.x1) / 2.0).abs() < 1e-6 && ((b.y0 + b.y1) / 2.0 + 200.0).abs() < 1e-6,
            "{b:?}"
        );
        // the box (closed) and the two strokes of the cross
        assert_eq!(m.segs.iter().filter(|g| matches!(g, Seg::M(_))).count(), 3);
        assert!(m.segs.iter().any(|g| matches!(g, Seg::Z)));
    }

    #[test]
    fn mirrored_component_keeps_text_readable() {
        let src = "«schematic
  «component (0,0) 8 0
    «symbol R
      «type: R»
      «text (100,150) 1 7 0 0x1000000 -1 -1 \"R1\"»
    »
  »
»
";
        let s = build(src);
        let t = s
            .prims
            .iter()
            .find_map(|p| if let Prim::Text(t) = p { Some(t) } else { None })
            .unwrap();
        // anchor mirrored to x = -100, text still reads left to right
        assert!((t.xf.tx + 100.0).abs() < 1e-9);
        assert!(t.xf.m11 > 0.99);
    }

    #[test]
    fn zigzag_and_coil_counts() {
        // Written zigzag first, but graphics are drawn in the format's fixed
        // record order (coil before zigzag), so look the shapes up by kind.
        let s = build("«schematic\n  «zigzag (-80,180) (80,-180) 0 0 0 0x1000000 -1 -1»\n  «coil (0,0) (700,-100) 0 0 0 0x1000000 -1 -1»\n»\n");
        let paths: Vec<&PathPrim> = s
            .prims
            .iter()
            .filter_map(|p| {
                if let Prim::Path(pp) = p {
                    Some(pp)
                } else {
                    None
                }
            })
            .collect();
        assert_eq!(paths.len(), 2);
        let coil = paths
            .iter()
            .find(|p| p.segs.iter().any(|g| matches!(g, Seg::C(..))))
            .unwrap();
        let zig = paths
            .iter()
            .find(|p| p.segs.iter().all(|g| !matches!(g, Seg::C(..))))
            .unwrap();
        // zigzag: r = 2.25 -> p = 2 pairs -> 2p + 1 = 5 segments (M + 5 L)
        assert_eq!(zig.segs.len(), 6);
        // coil: r = 7 -> floor(1.5*7 - 0.875) = 9 loops, i.e. 9 loops and 10
        // bulges = 19 half-turns, drawn in eighths of a turn
        let cubics = coil.segs.iter().filter(|g| matches!(g, Seg::C(..))).count();
        assert_eq!(cubics, 4 * 19);
    }

    /// Vertices (segment end points) of the first path in `s`.
    fn vertices(s: &Scene) -> Vec<Pt> {
        let Some(Prim::Path(p)) = s.prims.iter().find(|p| matches!(p, Prim::Path(_))) else {
            panic!()
        };
        p.segs
            .iter()
            .filter_map(|g| match g {
                Seg::M(a) | Seg::L(a) | Seg::C(_, _, a) => Some(*a),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn coil_is_a_spring_with_loops_on_one_side() {
        // The box of a typical inductor symbol: 160 x 360, so two loops.
        let s = build("«schematic\n  «coil (-80,180) (80,-180) 0 0 0 0x1000000 -1 -1»\n»\n");
        let v = vertices(&s);
        let (first, last) = (v[0], *v.last().unwrap());
        // it leaves and arrives in the middle of the short ends ...
        assert!(
            first.x.abs() < 1e-9 && last.x.abs() < 1e-9,
            "{first:?} {last:?}"
        );
        assert!((first.y.abs() - 180.0).abs() < 1e-9 && (last.y.abs() - 180.0).abs() < 1e-9);
        assert!(first.y * last.y < 0.0);
        // ... fills the whole width, with three bulges on the right (the
        // natural corner order puts them there) and two loops on the left
        let near = |a: f64, b: f64| (a - b).abs() < 1e-6;
        assert!(v.iter().all(|p| p.x.abs() <= 80.0 + 1e-6));
        assert_eq!(v.iter().filter(|p| near(p.x, 80.0)).count(), 3);
        assert_eq!(v.iter().filter(|p| near(p.x, -80.0)).count(), 2);
        // the loops are where the pen runs back against the overall direction
        let dir = (last.y - first.y).signum();
        let reversals = v
            .windows(2)
            .filter(|w| (w[1].y - w[0].y) * dir < 0.0)
            .count();
        assert!(reversals > 0, "no loops");
        // the loops sit on the left, at 1/5 and 4/5 of the way along: ±56
        let mut loop_ys: Vec<f64> = v
            .iter()
            .filter(|p| near(p.x, -80.0))
            .map(|p| p.y.abs())
            .collect();
        loop_ys.sort_by(f64::total_cmp);
        assert!(
            loop_ys.iter().all(|y| (y - 56.0).abs() < 1.0),
            "{loop_ys:?}"
        );
        // symmetric under turning it upside down
        let (min_y, max_y) = v.iter().fold((f64::MAX, f64::MIN), |(lo, hi), p| {
            (lo.min(p.y), hi.max(p.y))
        });
        assert!(near(min_y, -max_y));
    }

    #[test]
    fn coil_side_follows_corner_order_and_mirror_bit() {
        // true when the three smooth bulges (not the two loops) are on the right
        let right = |src: &str| {
            let v = vertices(&build(src));
            v.iter().filter(|p| (p.x - 80.0).abs() < 1e-6).count() == 3
        };
        // swapping the corners and setting the mirror bit each flip the side
        let natural = right("«schematic\n  «coil (-80,180) (80,-180) 0 0 0 0x1000000 -1 -1»\n»\n");
        let swapped = right("«schematic\n  «coil (-80,-180) (80,180) 0 0 0 0x1000000 -1 -1»\n»\n");
        let mirrored = right("«schematic\n  «coil (-80,180) (80,-180) 8 0 0 0x1000000 -1 -1»\n»\n");
        assert!(natural && !swapped && !mirrored);
    }

    #[test]
    fn horizontal_coil_runs_left_to_right() {
        let s = build("«schematic\n  «coil (-180,80) (180,-80) 0 0 0 0x1000000 -1 -1»\n»\n");
        let v = vertices(&s);
        assert!((v[0].x.abs() - 180.0).abs() < 1e-9 && v[0].y.abs() < 1e-9);
        assert!(v
            .iter()
            .all(|p| p.y.abs() <= 80.0 + 1e-6 && p.x.abs() <= 180.0 + 1e-6));
    }

    #[test]
    fn arc_directions_follow_the_reference_example() {
        // the example in the reference draws the lower half of an ellipse
        let s = build("«schematic\n  «arc (100,-100) (-100,-50) (-100,-75) (100,-75) 0 0 0 0x1000000 -1 -1»\n»\n");
        let Prim::Path(a) = &s.prims[0] else { panic!() };
        // file y in [-100,-75]  ->  scene y in [75,100]
        assert!(a.bbox.y0 > 70.0 && a.bbox.y1 < 105.0, "{:?}", a.bbox);
    }

    #[test]
    fn taps_classify() {
        let src = "«schematic
  «wire (0,0) (1000,0) \"Bus[0:3]\"»
  «wire (100,-100) (100,-300) \"Bus[1]\"»
  «tap (100,-100) (100,0)»
  «wire (400,-100) (400,-300) \"Other\"»
  «tap (400,-100) (400,0)»
  «tap (700,-100) (700,0)»
»
";
        let s = build(src);
        // the three taps: valid triangle (wire colour), error triangle, spindle (4 pts)
        let theme = Theme::default();
        let fills: Vec<_> = s
            .prims
            .iter()
            .filter_map(|p| {
                if let Prim::Path(pp) = p {
                    pp.fill.map(|f| (f, pp.segs.len()))
                } else {
                    None
                }
            })
            .collect();
        assert_eq!(fills.len(), 3, "{fills:?}");
        assert_eq!(fills[0], (theme.wire, 4));
        assert_eq!(fills[1], (theme.tap_error, 4));
        assert_eq!(fills[2], (theme.tap_error, 5));
    }

    /// The path of the ground symbol a net of this name draws, hanging down.
    fn ground_path(name: &str) -> PathPrim {
        let s = build(&format!("«schematic\n  «net (0,0) 1 13 0 \"{name}\"»\n»\n"));
        assert_eq!(s.prims.len(), 1, "{name}");
        let Prim::Path(p) = &s.prims[0] else {
            panic!("{name} is not a path")
        };
        p.clone()
    }

    fn moves(p: &PathPrim) -> usize {
        p.segs.iter().filter(|g| matches!(g, Seg::M(_))).count()
    }

    /// All the points of a path, with scene y pointing down.
    fn points(p: &PathPrim) -> Vec<Pt> {
        p.segs
            .iter()
            .filter_map(|g| match g {
                Seg::M(a) | Seg::L(a) | Seg::C(_, _, a) => Some(*a),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn gnd_is_a_hollow_triangle_on_the_anchor() {
        // in any case; no label text beside it
        for name in ["GND", "gnd", "Gnd"] {
            let g = ground_path(name);
            assert_eq!(moves(&g), 1, "{name}");
            assert!(g.segs.iter().any(|s| matches!(s, Seg::Z)), "{name}");
            assert!(g.fill.is_none(), "{name}");
        }
        // 160 wide with its top edge at the anchor; the point 80 below it,
        // so the sides are at 45 degrees
        let v = points(&ground_path("GND"));
        assert_eq!(v.len(), 3);
        let apex = v.iter().max_by(|a, b| a.y.total_cmp(&b.y)).unwrap();
        assert!(
            apex.x.abs() < 1e-9 && (apex.y - 80.0).abs() < 1e-9,
            "{apex:?}"
        );
        let mut top: Vec<&Pt> = v.iter().filter(|p| p.y.abs() < 1e-9).collect();
        top.sort_by(|a, b| a.x.total_cmp(&b.x));
        assert_eq!((top[0].x, top[1].x), (-80.0, 80.0));
    }

    #[test]
    fn earth_is_three_bars_each_half_as_wide() {
        let e = ground_path("EARTH");
        assert_eq!(moves(&e), 3);
        assert!(!e.segs.iter().any(|s| matches!(s, Seg::Z)));
        let v = points(&e);
        // (y, half width) of the bars: at the anchor, then every 30
        let bars: Vec<(f64, f64)> = v.chunks(2).map(|c| (c[0].y, c[1].x - c[0].x)).collect();
        assert_eq!(bars, vec![(0.0, 160.0), (30.0, 80.0), (60.0, 40.0)]);
    }

    #[test]
    fn chassis_is_a_bar_with_three_hatches() {
        let c = ground_path("Chassis");
        assert_eq!(moves(&c), 4);
        let v = points(&c);
        // the bar, 160 wide, at the anchor
        assert_eq!((v[0].x, v[0].y, v[1].x, v[1].y), (-80.0, 0.0, 80.0, 0.0));
        // hatches start on the bar at -50, 0, 50 and lean back 30, down 50
        for (i, x) in [-50.0, 0.0, 50.0].iter().enumerate() {
            let (a, b) = (v[2 + 2 * i], v[3 + 2 * i]);
            assert!((a.x - x).abs() < 1e-9 && a.y.abs() < 1e-9, "{a:?}");
            assert!(
                (b.x - (x - 30.0)).abs() < 1e-9 && (b.y - 50.0).abs() < 1e-9,
                "{b:?}"
            );
        }
    }

    #[test]
    fn ground_symbols_turn_with_the_label_direction() {
        // alignment 7 puts the label to the right of its anchor: the symbol points right
        let s = build("«schematic\n  «net (0,0) 1 7 0 \"EARTH\"»\n»\n");
        let Prim::Path(p) = &s.prims[0] else { panic!() };
        let v = points(p);
        assert!(
            v.iter().all(|q| q.x >= -1e-9) && v.iter().any(|q| q.x > 59.0),
            "{v:?}"
        );
    }

    #[test]
    fn default_width_lines_are_cosmetic_and_explicit_widths_scale() {
        let s = build(
            "«schematic
  «line (0,0) (100,0) 0 0 0x1000000 -1 -1»
  «line (0,50) (100,50) 2 0 0x1000000 -1 -1»
  «wire (0,100) (100,100) \"N\"»
»
",
        );
        let strokes: Vec<&Stroke> = s
            .prims
            .iter()
            .filter_map(|p| {
                if let Prim::Path(pp) = p {
                    pp.stroke.as_ref()
                } else {
                    None
                }
            })
            .collect();
        assert_eq!(strokes.len(), 3);
        let by_width = |w: f64| {
            strokes
                .iter()
                .filter(move |s| (s.width - w).abs() < 1e-9)
                .collect::<Vec<_>>()
        };
        // width 0 and plain wires: 1.5 pixels, whatever the zoom
        let hair = by_width(1.5);
        assert_eq!(hair.len(), 2);
        assert!(hair.iter().all(|s| s.cosmetic));
        // an explicit width 2 draws 3 units, growing with the view
        let thick = by_width(3.0);
        assert_eq!(thick.len(), 1);
        assert!(!thick[0].cosmetic);
    }

    #[test]
    fn dashes_are_multiples_of_the_pen_width() {
        // QSpice's dashed line: dash 3, gap 1 pen widths
        assert_eq!(dash_pattern(1, 1.5), vec![4.5, 1.5]);
        assert_eq!(dash_pattern(0, 1.5), Vec::<f64>::new());
        let s = build("«schematic\n  «line (0,0) (100,0) 0 1 0x1000000 -1 -1»\n»\n");
        let Prim::Path(p) = &s.prims[0] else { panic!() };
        let k = p.stroke.as_ref().unwrap();
        assert!(k.cosmetic && k.dash == vec![4.5, 1.5], "{k:?}");
    }

    #[test]
    fn grounds_ports_and_overbars() {
        let s = build("«schematic\n  «net (0,0) 1 13 0 \"gnd\"»\n  «net (0,0) 1 7 1 \"¬Q\"»\n»\n");
        assert!(matches!(&s.prims[0], Prim::Path(_)));
        let has_text = s
            .prims
            .iter()
            .any(|p| matches!(p, Prim::Text(t) if !t.block.bars.is_empty()));
        assert!(has_text);
        // port: text + box
        assert_eq!(s.prims.len(), 3);
    }

    #[test]
    fn disabled_pin_hides_associated_graphics() {
        let src = "«symbol X
  «type: X»
  «line (0,0) (10,0) 0 0 0x1000000 -1 0»
  «line (0,0) (0,10) 0 0 0x1000000 -1 -1»
  «pin (0,0) (0,0) 1 0 0 0x0 -1 \"A\" \"¥\"»
»
";
        let s = build(src);
        let lines = s
            .prims
            .iter()
            .filter(|p| matches!(p, Prim::Path(pp) if pp.segs.len() == 2))
            .count();
        assert_eq!(lines, 1);
    }
}
