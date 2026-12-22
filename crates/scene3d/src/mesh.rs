//! Low-poly building blocks. Every face is wound counter-clockwise seen from outside.

use crate::math::Vec3;
use crate::{Rgba, Surface};

#[derive(Clone, Debug, PartialEq)]
pub struct Face {
    pub points: Vec<Vec3>,
    pub surface: Surface,
}

impl Face {
    /// Outward normal (not normalised).
    pub fn normal(&self) -> Vec3 {
        match self.points.as_slice() {
            [a, b, c, ..] => (*b - *a).cross(*c - *a),
            _ => Vec3::default(),
        }
    }
}

/// The six faces of an axis-aligned box.
pub fn cuboid(min: Vec3, max: Vec3, color: Rgba) -> Vec<Face> {
    let p = |x: f32, y: f32, z: f32| Vec3::new(x, y, z);
    let (a, b) = (min, max);
    let quads = [
        // front (+z)
        [
            p(a.x, a.y, b.z),
            p(b.x, a.y, b.z),
            p(b.x, b.y, b.z),
            p(a.x, b.y, b.z),
        ],
        // back (-z)
        [
            p(b.x, a.y, a.z),
            p(a.x, a.y, a.z),
            p(a.x, b.y, a.z),
            p(b.x, b.y, a.z),
        ],
        // right (+x)
        [
            p(b.x, a.y, b.z),
            p(b.x, a.y, a.z),
            p(b.x, b.y, a.z),
            p(b.x, b.y, b.z),
        ],
        // left (-x)
        [
            p(a.x, a.y, a.z),
            p(a.x, a.y, b.z),
            p(a.x, b.y, b.z),
            p(a.x, b.y, a.z),
        ],
        // top (+y)
        [
            p(a.x, b.y, b.z),
            p(b.x, b.y, b.z),
            p(b.x, b.y, a.z),
            p(a.x, b.y, a.z),
        ],
        // bottom (-y)
        [
            p(a.x, a.y, a.z),
            p(b.x, a.y, a.z),
            p(b.x, a.y, b.z),
            p(a.x, a.y, b.z),
        ],
    ];
    quads
        .into_iter()
        .map(|q| Face {
            points: q.to_vec(),
            surface: Surface::Lit(color),
        })
        .collect()
}

/// A rectangle in the plane `z`, facing +z.
pub fn front_quad(min: [f32; 2], max: [f32; 2], z: f32, surface: Surface) -> Face {
    Face {
        points: vec![
            Vec3::new(min[0], min[1], z),
            Vec3::new(max[0], min[1], z),
            Vec3::new(max[0], max[1], z),
            Vec3::new(min[0], max[1], z),
        ],
        surface,
    }
}

/// A rectangle with rounded corners in the plane `z`, facing +z.
pub fn rounded_front_quad(
    min: [f32; 2],
    max: [f32; 2],
    radius: f32,
    z: f32,
    surface: Surface,
) -> Face {
    const SEGMENTS: usize = 6;
    let r = radius
        .min((max[0] - min[0]) / 2.0)
        .min((max[1] - min[1]) / 2.0)
        .max(0.0);
    // Corner centres, counter-clockwise from the bottom right one.
    let corners = [
        (max[0] - r, min[1] + r),
        (max[0] - r, max[1] - r),
        (min[0] + r, max[1] - r),
        (min[0] + r, min[1] + r),
    ];
    let points = corners
        .iter()
        .enumerate()
        .flat_map(|(c, &(x, y))| {
            (0..=SEGMENTS).map(move |s| {
                let a = (c as f32 - 1.0 + s as f32 / SEGMENTS as f32) * std::f32::consts::FRAC_PI_2;
                Vec3::new(x + r * a.cos(), y + r * a.sin(), z)
            })
        })
        .collect();
    Face { points, surface }
}
