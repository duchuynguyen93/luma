//! Places monitors in space the way they sit on the desktop, at their physical sizes.
//! World units are inches; y is up and the desk surface is at `y == 0`.

use luma_core::Rect;

/// Air between two neighbouring panels.
pub const GAP: f32 = 1.0;
/// Bottom of the lowest panel above the desk (the stand).
pub const LIFT: f32 = 4.5;
/// Used when a diagonal is unknown.
pub const DEFAULT_DIAGONAL: f32 = 24.0;

/// A panel, facing +z with its front at `z == 0`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Placement {
    pub center: [f32; 2],
    pub width: f32,
    pub height: f32,
}

impl Placement {
    pub fn left(&self) -> f32 {
        self.center[0] - self.width / 2.0
    }

    pub fn right(&self) -> f32 {
        self.center[0] + self.width / 2.0
    }

    pub fn bottom(&self) -> f32 {
        self.center[1] - self.height / 2.0
    }

    pub fn top(&self) -> f32 {
        self.center[1] + self.height / 2.0
    }
}

fn panel_size(bounds: Rect, diagonal: f32) -> (f32, f32) {
    let aspect = if bounds.width > 0 && bounds.height > 0 {
        bounds.width as f32 / bounds.height as f32
    } else {
        16.0 / 9.0
    };
    let d = if diagonal > 0.0 {
        diagonal
    } else {
        DEFAULT_DIAGONAL
    };
    let height = d / (aspect * aspect + 1.0).sqrt();
    (aspect * height, height)
}

/// Desktop distance between two rectangles along x and y (negative when they overlap).
fn gaps(a: Rect, b: Rect) -> (i64, i64) {
    let axis = |a0: i32, al: i32, b0: i32, bl: i32| {
        let (a0, al, b0, bl) = (i64::from(a0), i64::from(al), i64::from(b0), i64::from(bl));
        (b0 - (a0 + al)).max(a0 - (b0 + bl))
    };
    (
        axis(a.x, a.width, b.x, b.width),
        axis(a.y, a.height, b.y, b.height),
    )
}

fn center_of(r: Rect) -> (f32, f32) {
    (
        r.x as f32 + r.width as f32 / 2.0,
        r.y as f32 + r.height as f32 / 2.0,
    )
}

/// One placement per entry of `bounds`, in the same order. `sizes_inches` are diagonals; missing
/// ones count as 24". The group is centred on x = 0 and stands on the desk.
///
/// Desktop pixels do not map to inches the same way on two monitors, so each monitor is put next
/// to its nearest already-placed neighbour (beside or above/below, as on the desktop) and the
/// desktop offset across that edge is converted with the mean pixel density.
pub fn layout_monitors(bounds: &[Rect], sizes_inches: &[f32]) -> Vec<Placement> {
    let sizes: Vec<(f32, f32)> = bounds
        .iter()
        .enumerate()
        .map(|(i, &b)| panel_size(b, sizes_inches.get(i).copied().unwrap_or(0.0)))
        .collect();
    let ppi = bounds
        .iter()
        .zip(&sizes)
        .map(|(b, (w, _))| b.width.max(1) as f32 / w)
        .sum::<f32>()
        / bounds.len().max(1) as f32;
    let mut order: Vec<usize> = (0..bounds.len()).collect();
    order.sort_by_key(|&i| (bounds[i].x, bounds[i].y));

    let mut placed: Vec<Option<Placement>> = vec![None; bounds.len()];
    let mut done: Vec<usize> = Vec::new();
    for &i in &order {
        let (w, h) = sizes[i];
        let neighbour = done.iter().copied().min_by_key(|&j| {
            let (gx, gy) = gaps(bounds[j], bounds[i]);
            gx.max(0) + gy.max(0)
        });
        let center = match neighbour.and_then(|j| placed[j].map(|p| (j, p))) {
            None => [0.0, 0.0],
            Some((j, p)) => {
                let (gx, gy) = gaps(bounds[j], bounds[i]);
                let (jx, jy) = center_of(bounds[j]);
                let (ix, iy) = center_of(bounds[i]);
                if gx >= gy {
                    let side = if ix >= jx { 1.0 } else { -1.0 };
                    let limit = (p.height + h) / 2.0 * 0.8;
                    let dy = (-(iy - jy) / ppi).clamp(-limit, limit);
                    [
                        p.center[0] + side * ((p.width + w) / 2.0 + GAP),
                        p.center[1] + dy,
                    ]
                } else {
                    let side = if iy <= jy { 1.0 } else { -1.0 };
                    let limit = (p.width + w) / 2.0 * 0.8;
                    let dx = ((ix - jx) / ppi).clamp(-limit, limit);
                    [
                        p.center[0] + dx,
                        p.center[1] + side * ((p.height + h) / 2.0 + GAP),
                    ]
                }
            }
        };
        placed[i] = Some(Placement {
            center,
            width: w,
            height: h,
        });
        done.push(i);
    }

    let mut out: Vec<Placement> = placed.into_iter().flatten().collect();
    let min = |f: fn(&Placement) -> f32| out.iter().map(f).fold(f32::MAX, f32::min);
    let max = |f: fn(&Placement) -> f32| out.iter().map(f).fold(f32::MIN, f32::max);
    let shift_x = -(min(Placement::left) + max(Placement::right)) / 2.0;
    let shift_y = LIFT - min(Placement::bottom);
    for p in &mut out {
        p.center[0] += shift_x;
        p.center[1] += shift_y;
    }
    out
}
