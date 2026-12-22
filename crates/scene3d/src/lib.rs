//! luma-scene3d: flat-shaded low-poly 3D without a GPU pipeline. Meshes are built, transformed,
//! culled, depth-sorted and projected here; the result is a list of 2D polygons in paint order
//! (painter's algorithm). No GPUI.

pub mod layout;
pub mod math;
pub mod mesh;
mod scene;

pub use layout::{Placement, diagonal_in_name, layout_monitors, panel_size_inches};
pub use scene::{MAX_PITCH_DEG, MAX_YAW_DEG, Scene, View};

/// Straight-alpha sRGB colour, channels 0..=1.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rgba {
    pub r: f32,
    pub g: f32,
    pub b: f32,
    pub a: f32,
}

impl Rgba {
    pub const fn new(r: f32, g: f32, b: f32, a: f32) -> Self {
        Self { r, g, b, a }
    }

    pub const fn hex(rgb: u32) -> Self {
        Self::new(
            ((rgb >> 16) & 0xFF) as f32 / 255.0,
            ((rgb >> 8) & 0xFF) as f32 / 255.0,
            (rgb & 0xFF) as f32 / 255.0,
            1.0,
        )
    }

    pub fn mix(self, o: Self, t: f32) -> Self {
        let t = t.clamp(0.0, 1.0);
        let l = |a: f32, b: f32| a + (b - a) * t;
        Self::new(
            l(self.r, o.r),
            l(self.g, o.g),
            l(self.b, o.b),
            l(self.a, o.a),
        )
    }

    /// Brightness of the light falling on it; alpha unchanged.
    pub fn shade(self, k: f32) -> Self {
        let s = |c: f32| (c * k).clamp(0.0, 1.0);
        Self::new(s(self.r), s(self.g), s(self.b), self.a)
    }

    pub fn alpha(self, a: f32) -> Self {
        Self { a, ..self }
    }
}

/// How a face is coloured before projection.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Surface {
    /// Flat shaded by the scene light.
    Lit(Rgba),
    /// Emits its own light: colour as given.
    Flat(Rgba),
    /// Emits its own light, shaded from the bottom edge to the top edge.
    Vertical { bottom: Rgba, top: Rgba },
}

/// How a projected polygon is filled. The gradient is the two-stop linear one GPUI can paint:
/// `angle` in degrees (0 = from bottom to top), stops in 0..=1 of the polygon's bounding box.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Fill {
    Solid(Rgba),
    Gradient {
        angle: f32,
        from: (Rgba, f32),
        to: (Rgba, f32),
    },
}

/// What a polygon belongs to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    Glow,
    Shadow,
    Stand,
    Body,
    Screen,
}

/// One polygon to fill, in viewport coordinates (origin top left, y down).
#[derive(Clone, Debug, PartialEq)]
pub struct Polygon2 {
    pub points: Vec<[f32; 2]>,
    pub fill: Fill,
    pub part: Part,
    /// Index into the monitors the scene was built from.
    pub monitor: usize,
}
