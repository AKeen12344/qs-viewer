//! Small 2-D geometry toolkit: points, affine transforms and bounding boxes.
//!
//! Two coordinate conventions are used in this crate:
//!
//! * **file space** – the QSpice convention, Y axis pointing *up*;
//! * **scene space** – Y axis pointing *down*, as used by SVG and by iced.
//!
//! The scene builder converts from the first to the second exactly once, when
//! it emits a primitive.

use std::ops::{Add, Mul, Neg, Sub};

/// A point or vector in the plane.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Pt {
    pub x: f64,
    pub y: f64,
}

impl Pt {
    pub const ZERO: Pt = Pt { x: 0.0, y: 0.0 };

    pub const fn new(x: f64, y: f64) -> Self {
        Pt { x, y }
    }

    pub fn dot(self, o: Pt) -> f64 {
        self.x * o.x + self.y * o.y
    }

    pub fn len(self) -> f64 {
        self.x.hypot(self.y)
    }

    /// Angle of the vector, counter-clockwise from +X when Y points up.
    pub fn angle(self) -> f64 {
        self.y.atan2(self.x)
    }

    /// Unit vector at `angle` radians.
    pub fn from_angle(angle: f64) -> Pt {
        Pt::new(angle.cos(), angle.sin())
    }

    pub fn lerp(self, o: Pt, t: f64) -> Pt {
        self + (o - self) * t
    }
}

impl Add for Pt {
    type Output = Pt;
    fn add(self, o: Pt) -> Pt {
        Pt::new(self.x + o.x, self.y + o.y)
    }
}
impl Sub for Pt {
    type Output = Pt;
    fn sub(self, o: Pt) -> Pt {
        Pt::new(self.x - o.x, self.y - o.y)
    }
}
impl Mul<f64> for Pt {
    type Output = Pt;
    fn mul(self, k: f64) -> Pt {
        Pt::new(self.x * k, self.y * k)
    }
}
impl Neg for Pt {
    type Output = Pt;
    fn neg(self) -> Pt {
        Pt::new(-self.x, -self.y)
    }
}

/// An integer point, as stored in the files.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct IPt {
    pub x: i32,
    pub y: i32,
}

impl IPt {
    pub const fn new(x: i32, y: i32) -> Self {
        IPt { x, y }
    }
    pub fn to_pt(self) -> Pt {
        Pt::new(self.x as f64, self.y as f64)
    }
}

/// A 2×3 affine transform in row form:
///
/// ```text
/// x' = m11·x + m12·y + tx
/// y' = m21·x + m22·y + ty
/// ```
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Affine {
    pub m11: f64,
    pub m12: f64,
    pub m21: f64,
    pub m22: f64,
    pub tx: f64,
    pub ty: f64,
}

impl Affine {
    pub const IDENTITY: Affine = Affine {
        m11: 1.0,
        m12: 0.0,
        m21: 0.0,
        m22: 1.0,
        tx: 0.0,
        ty: 0.0,
    };

    pub const fn new(m11: f64, m12: f64, m21: f64, m22: f64, tx: f64, ty: f64) -> Self {
        Affine {
            m11,
            m12,
            m21,
            m22,
            tx,
            ty,
        }
    }

    pub fn translate(x: f64, y: f64) -> Self {
        Affine::new(1.0, 0.0, 0.0, 1.0, x, y)
    }

    pub fn scale(sx: f64, sy: f64) -> Self {
        Affine::new(sx, 0.0, 0.0, sy, 0.0, 0.0)
    }

    /// Plain rotation matrix `[cos -sin; sin cos]`. With Y pointing up this is
    /// counter-clockwise; with Y pointing down it is clockwise.
    pub fn rotate(rad: f64) -> Self {
        let (s, c) = rad.sin_cos();
        Affine::new(c, -s, s, c, 0.0, 0.0)
    }

    pub fn apply(&self, p: Pt) -> Pt {
        Pt::new(
            self.m11 * p.x + self.m12 * p.y + self.tx,
            self.m21 * p.x + self.m22 * p.y + self.ty,
        )
    }

    /// Applies only the linear part (no translation).
    pub fn apply_vec(&self, v: Pt) -> Pt {
        Pt::new(
            self.m11 * v.x + self.m12 * v.y,
            self.m21 * v.x + self.m22 * v.y,
        )
    }

    /// `self` first, then `next`.
    pub fn then(&self, next: &Affine) -> Affine {
        Affine {
            m11: next.m11 * self.m11 + next.m12 * self.m21,
            m12: next.m11 * self.m12 + next.m12 * self.m22,
            m21: next.m21 * self.m11 + next.m22 * self.m21,
            m22: next.m21 * self.m12 + next.m22 * self.m22,
            tx: next.m11 * self.tx + next.m12 * self.ty + next.tx,
            ty: next.m21 * self.tx + next.m22 * self.ty + next.ty,
        }
    }

    pub fn det(&self) -> f64 {
        self.m11 * self.m22 - self.m12 * self.m21
    }

    /// Uniform scale factor of the linear part: √|det|.
    pub fn scale_factor(&self) -> f64 {
        self.det().abs().sqrt()
    }

    pub fn inverse(&self) -> Option<Affine> {
        let d = self.det();
        if d.abs() < 1e-12 {
            return None;
        }
        let m11 = self.m22 / d;
        let m12 = -self.m12 / d;
        let m21 = -self.m21 / d;
        let m22 = self.m11 / d;
        Some(Affine {
            m11,
            m12,
            m21,
            m22,
            tx: -(m11 * self.tx + m12 * self.ty),
            ty: -(m21 * self.tx + m22 * self.ty),
        })
    }
}

impl Default for Affine {
    fn default() -> Self {
        Affine::IDENTITY
    }
}

/// An axis-aligned bounding box. An *empty* box has `x0 > x1`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Bounds {
    pub x0: f64,
    pub y0: f64,
    pub x1: f64,
    pub y1: f64,
}

impl Bounds {
    pub const EMPTY: Bounds = Bounds {
        x0: f64::INFINITY,
        y0: f64::INFINITY,
        x1: f64::NEG_INFINITY,
        y1: f64::NEG_INFINITY,
    };

    pub fn new(x0: f64, y0: f64, x1: f64, y1: f64) -> Self {
        Bounds { x0, y0, x1, y1 }
    }

    pub fn is_empty(&self) -> bool {
        self.x0 > self.x1 || self.y0 > self.y1
    }

    pub fn include(&mut self, p: Pt) {
        self.x0 = self.x0.min(p.x);
        self.y0 = self.y0.min(p.y);
        self.x1 = self.x1.max(p.x);
        self.y1 = self.y1.max(p.y);
    }

    pub fn union(&mut self, o: &Bounds) {
        if o.is_empty() {
            return;
        }
        self.x0 = self.x0.min(o.x0);
        self.y0 = self.y0.min(o.y0);
        self.x1 = self.x1.max(o.x1);
        self.y1 = self.y1.max(o.y1);
    }

    pub fn inflate(&self, d: f64) -> Bounds {
        if self.is_empty() {
            return *self;
        }
        Bounds::new(self.x0 - d, self.y0 - d, self.x1 + d, self.y1 + d)
    }

    pub fn width(&self) -> f64 {
        (self.x1 - self.x0).max(0.0)
    }

    pub fn height(&self) -> f64 {
        (self.y1 - self.y0).max(0.0)
    }

    pub fn center(&self) -> Pt {
        Pt::new((self.x0 + self.x1) * 0.5, (self.y0 + self.y1) * 0.5)
    }

    pub fn intersects(&self, o: &Bounds) -> bool {
        !(self.is_empty()
            || o.is_empty()
            || self.x1 < o.x0
            || o.x1 < self.x0
            || self.y1 < o.y0
            || o.y1 < self.y0)
    }
}

impl Default for Bounds {
    fn default() -> Self {
        Bounds::EMPTY
    }
}

/// The 2×2 matrix for a component rotation code (0–7), as `(m11, m12, m21, m22)`.
///
/// Odd codes are 45° turns that also enlarge the drawing by √2, so that
/// the matrices stay integral (see the format reference, “Rotation code”).
pub fn rotation_matrix(code: u8) -> (f64, f64, f64, f64) {
    match code & 7 {
        0 => (1.0, 0.0, 0.0, 1.0),
        1 => (1.0, -1.0, 1.0, 1.0),
        2 => (0.0, -1.0, 1.0, 0.0),
        3 => (-1.0, -1.0, 1.0, -1.0),
        4 => (-1.0, 0.0, 0.0, -1.0),
        5 => (-1.0, 1.0, -1.0, -1.0),
        6 => (0.0, 1.0, -1.0, 0.0),
        _ => (1.0, 1.0, -1.0, 1.0),
    }
}

/// The file-space (Y up) transform of a symbol placed at `pos` with rotation `code`.
///
/// Bit 3 of the code mirrors: the first row (x′) is negated after rotating.
pub fn component_affine(pos: IPt, code: u8) -> Affine {
    let (mut m11, mut m12, m21, m22) = rotation_matrix(code);
    if code & 8 != 0 {
        m11 = -m11;
        m12 = -m12;
    }
    Affine::new(m11, m12, m21, m22, pos.x as f64, pos.y as f64)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rotation_codes_match_the_reference_table() {
        // 90° (code 2): (x, y) -> (-y, x)
        let a = component_affine(IPt::new(0, 0), 2);
        let p = a.apply(Pt::new(0.0, 200.0));
        assert_eq!((p.x, p.y), (-200.0, 0.0));
        // mirror (code 8) negates x only
        let a = component_affine(IPt::new(10, 20), 8);
        let p = a.apply(Pt::new(100.0, 50.0));
        assert_eq!((p.x, p.y), (-90.0, 70.0));
        // odd codes enlarge by sqrt(2)
        let a = component_affine(IPt::new(0, 0), 1);
        assert!((a.scale_factor() - 2f64.sqrt()).abs() < 1e-12);
    }

    #[test]
    fn affine_composition_and_inverse() {
        let a = Affine::rotate(0.7).then(&Affine::translate(3.0, 4.0));
        let inv = a.inverse().unwrap();
        let p = Pt::new(5.0, -2.0);
        let q = inv.apply(a.apply(p));
        assert!((q.x - p.x).abs() < 1e-9 && (q.y - p.y).abs() < 1e-9);
    }
}
