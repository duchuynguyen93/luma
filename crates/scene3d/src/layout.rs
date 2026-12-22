//! Places monitors in space the way they sit on the desktop, at their physical sizes.
//! World units are inches; y is up and the desk surface is at `y == 0`.

use luma_core::Rect;

/// Air between two neighbouring panels.
pub const GAP: f32 = 2.0;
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

/// Width and height in inches of a panel with this diagonal and the aspect ratio of `bounds`.
fn from_diagonal(bounds: Rect, diagonal: f32) -> (f32, f32) {
    let aspect = if bounds.width > 0 && bounds.height > 0 {
        bounds.width as f32 / bounds.height as f32
    } else {
        16.0 / 9.0
    };
    let height = diagonal / (aspect * aspect + 1.0).sqrt();
    (aspect * height, height)
}

/// A diagonal written in a monitor name: a number followed by `"` or `inch` (`ASUS TUF 27"`,
/// `24.5 inch`). Model numbers without a unit do not count.
pub fn diagonal_in_name(name: &str) -> Option<f32> {
    let lower = name.to_ascii_lowercase();
    let number = |c: char| c.is_ascii_digit() || c == '.';
    let ends = lower.match_indices('"').chain(lower.match_indices("inch"));
    ends.filter_map(|(at, _)| {
        let head = lower[..at].trim_end_matches([' ', '-']);
        let start = head.trim_end_matches(number).len();
        head[start..].parse::<f32>().ok()
    })
    .find(|d| (5.0..=120.0).contains(d))
}

/// Width and height in inches to draw a monitor at: its physical size (`size_mm`, turned like
/// `bounds`), else the diagonal in its name, else 24".
pub fn panel_size_inches(bounds: Rect, size_mm: Option<(u16, u16)>, name: &str) -> (f32, f32) {
    match size_mm {
        Some((w, h)) if w > 0 && h > 0 => {
            let (w, h) = (f32::from(w) / 25.4, f32::from(h) / 25.4);
            // The EDID gives the native orientation; a rotated desktop rotates the panel.
            if (bounds.height > bounds.width) == (w > h) {
                (h, w)
            } else {
                (w, h)
            }
        }
        _ => from_diagonal(bounds, diagonal_in_name(name).unwrap_or(DEFAULT_DIAGONAL)),
    }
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

/// One placement per entry of `bounds`, in the same order. `sizes` are (width, height) in inches
/// (see [`panel_size_inches`]); missing ones are 24". The group is centred on x = 0 and stands on the desk.
///
/// Desktop pixels do not map to inches the same way on two monitors, so each monitor is put next
/// to its nearest already-placed neighbour (beside or above/below, as on the desktop) and the
/// desktop offset across that edge is converted with the mean pixel density.
pub fn layout_monitors(bounds: &[Rect], sizes: &[(f32, f32)]) -> Vec<Placement> {
    let sizes: Vec<(f32, f32)> = bounds
        .iter()
        .enumerate()
        .map(|(i, &b)| {
            sizes
                .get(i)
                .copied()
                .filter(|&(w, h)| w > 0.0 && h > 0.0)
                .unwrap_or_else(|| from_diagonal(b, DEFAULT_DIAGONAL))
        })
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

#[cfg(test)]
mod tests {
    use super::*;

    const WIDE: Rect = Rect {
        x: 0,
        y: 0,
        width: 2560,
        height: 1440,
    };
    const TALL: Rect = Rect {
        x: 0,
        y: 0,
        width: 1440,
        height: 2560,
    };

    fn close(a: (f32, f32), b: (f32, f32)) -> bool {
        (a.0 - b.0).abs() < 0.05 && (a.1 - b.1).abs() < 0.05
    }

    #[test]
    fn diagonals_in_names() {
        assert_eq!(diagonal_in_name(r#"ASUS TUF 27" (mock)"#), Some(27.0));
        assert_eq!(diagonal_in_name("Portable 15.6-Inch"), Some(15.6));
        assert_eq!(diagonal_in_name("LG 34 inch"), Some(34.0));
        assert_eq!(diagonal_in_name("Hongxia U250U-Pro"), None);
        assert_eq!(diagonal_in_name(r#"the "best" 2 inch"#), None);
    }

    #[test]
    fn physical_size_wins_then_the_name_then_24() {
        let (w, h) = panel_size_inches(WIDE, Some((598, 336)), r#"x 32""#);
        assert!(close((w, h), (23.54, 13.23)));
        // A rotated desktop turns the panel, with or without an EDID.
        assert!(close(panel_size_inches(TALL, Some((598, 336)), ""), (h, w)));
        let (w, h) = panel_size_inches(TALL, None, r#"x 27""#);
        assert!(h > w && (w.hypot(h) - 27.0).abs() < 0.01);
        let (w, h) = panel_size_inches(WIDE, None, "U250U");
        assert!((w.hypot(h) - DEFAULT_DIAGONAL).abs() < 0.01);
    }
}
