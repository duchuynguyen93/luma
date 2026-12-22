//! The monitor scene and its projection.

use crate::layout::Placement;
use crate::math::{Mat4, Vec3, project};
use crate::mesh::{Face, cuboid, front_quad, rounded_front_quad};
use crate::{Fill, Part, Polygon2, Rgba, Surface};

pub const MAX_YAW_DEG: f32 = 8.0;
pub const MAX_PITCH_DEG: f32 = 8.0;
/// The camera looks slightly down at rest, so desk, stands and panel tops can be seen.
const BASE_PITCH_DEG: f32 = 7.0;
/// The camera stands slightly to the left at rest (a camera yaw of -14 degrees): this is the
/// turn of the world that does it, and it shows the left side faces.
const BASE_YAW_DEG: f32 = 14.0;
/// A long lens: with a wide one, perspective would hide the side faces the yaw turns towards
/// the camera on the left monitor.
const FOV_Y_DEG: f32 = 13.0;

const BEZEL: f32 = 0.35;
/// Thickness of the panel slab (about 50 mm). Twice a real bezel on purpose: at the size of
/// the flyout, 25 mm seen at the resting angle is a hairline and the panel reads as flat.
const DEPTH: f32 = 2.0;
/// How far the back shell sticks out behind the slab.
const SHELL_DEPTH: f32 = 1.4;
const GLOW_STEPS: usize = 14;
/// How far the outermost glow layer reaches beyond the panel.
const GLOW_REACH: f32 = 2.2;
/// The most a glow takes of the gap to a neighbouring panel, so dark stays between two glows.
const GLOW_GAP_SHARE: f32 = 0.3;

const BODY: Rgba = Rgba::hex(0x3A4050);
/// The side, top and bottom faces of a panel: lighter than the front, so the depth reads.
const EDGE: Rgba = Rgba::hex(0x8B95AD);
const STAND: Rgba = Rgba::hex(0x6B7282);
const SCREEN_DARK: Rgba = Rgba::hex(0x0B0E16);
const SCREEN_LOW: Rgba = Rgba::hex(0x3F6FD8);
const SCREEN_HIGH: Rgba = Rgba::hex(0xCFEBFF);
const GLOW: Rgba = Rgba::hex(0x6FB4FF);

/// Camera angles around the scene, in degrees; values beyond the limits are clamped.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct View {
    pub yaw: f32,
    pub pitch: f32,
}

/// Faces that belong together and never overlap each other on screen.
struct Object {
    /// Paint order between kinds of object; depth orders within a layer.
    layer: u8,
    part: Part,
    monitor: usize,
    faces: Vec<Face>,
}

/// The mesh of the monitors at their placements.
pub struct Scene {
    objects: Vec<Object>,
    center: Vec3,
}

fn screen_surface(brightness: f32) -> Surface {
    let b = brightness.clamp(0.0, 1.0);
    let lit = SCREEN_LOW.mix(SCREEN_HIGH, b);
    // Never fully black: a dimmed screen still has to read as a screen.
    let level = 0.25 + 0.75 * b;
    Surface::Vertical {
        bottom: SCREEN_DARK.mix(lit, level * 0.55),
        top: SCREEN_DARK.mix(lit, level),
    }
}

/// How far the glow of `p` may reach: left, right, down, up.
fn glow_limits(p: &Placement, all: &[Placement]) -> [f32; 4] {
    let mut limits = [GLOW_REACH; 4];
    for o in all {
        let beside = o.bottom() < p.top() && o.top() > p.bottom();
        let above_or_below = o.left() < p.right() && o.right() > p.left();
        let gaps = [
            (beside, p.left() - o.right()),
            (beside, o.left() - p.right()),
            (above_or_below, p.bottom() - o.top()),
            (above_or_below, o.bottom() - p.top()),
        ];
        for (limit, (facing, gap)) in limits.iter_mut().zip(gaps) {
            if facing && gap >= 0.0 {
                *limit = limit.min(gap * GLOW_GAP_SHARE);
            }
        }
    }
    limits
}

/// A box of the panel: dark front and back, lighter edges.
fn panel_box(min: Vec3, max: Vec3, front: Rgba, edge: Rgba) -> Vec<Face> {
    let mut faces = cuboid(min, max, front);
    for f in &mut faces {
        if f.normal().z == 0.0 {
            f.surface = Surface::Lit(edge);
        }
    }
    faces
}

fn monitor_objects(
    i: usize,
    p: &Placement,
    brightness: f32,
    glow_limit: [f32; 4],
    out: &mut Vec<Object>,
) {
    let [cx, cy] = p.center;
    let (left, right, bottom, top) = (p.left(), p.right(), p.bottom(), p.top());
    let v = Vec3::new;
    let object = |layer, part, faces| Object {
        layer,
        part,
        monitor: i,
        faces,
    };

    // Halo on the wall behind: stacked translucent rounded rectangles, widest first.
    let b = brightness.clamp(0.0, 1.0);
    let glow = (0..GLOW_STEPS)
        .map(|s| {
            let t = (GLOW_STEPS - s) as f32 / GLOW_STEPS as f32 * (0.4 + 0.6 * b);
            let [l, r, d, u] = glow_limit.map(|limit| limit * t);
            rounded_front_quad(
                [left - l, bottom - d],
                [right + r, top + u],
                GLOW_REACH * t,
                -DEPTH - 0.5,
                Surface::Flat(GLOW.alpha(0.038 * b)),
            )
        })
        .collect();
    out.push(object(0, Part::Glow, glow));

    let (bw, bd) = (p.width * 0.19, 2.6);
    // The neck stands behind the back shell; the base plate reaches under it.
    let back = -DEPTH - SHELL_DEPTH;
    let base_back = back - 0.6;
    let shadow = Face {
        points: vec![
            v(cx - bw * 1.35, 0.0, bd),
            v(cx + bw * 1.35, 0.0, bd),
            v(cx + bw * 1.35, 0.0, base_back - 1.0),
            v(cx - bw * 1.35, 0.0, base_back - 1.0),
        ],
        surface: Surface::Flat(Rgba::new(0.0, 0.0, 0.0, 0.28)),
    };
    out.push(object(1, Part::Shadow, vec![shadow]));
    out.push(object(
        2,
        Part::Stand,
        cuboid(
            v(cx - bw, 0.0, base_back),
            v(cx + bw, 0.35, bd - 0.6),
            STAND,
        ),
    ));
    out.push(object(
        3,
        Part::Stand,
        cuboid(
            v(cx - 0.8, 0.35, back - 0.4),
            v(cx + 0.8, cy, back),
            STAND.shade(0.85),
        ),
    ));
    // Nearly as wide as the slab, so its side adds to the depth seen from the left.
    let (ix, iy) = (0.06, p.height * 0.08);
    out.push(object(
        4,
        Part::Body,
        panel_box(
            v(left + ix, bottom + iy, back),
            v(right - ix, top - iy, -DEPTH),
            BODY.shade(0.8),
            EDGE.shade(0.62),
        ),
    ));
    out.push(object(
        5,
        Part::Body,
        panel_box(v(left, bottom, -DEPTH), v(right, top, 0.0), BODY, EDGE),
    ));
    out.push(object(
        6,
        Part::Screen,
        vec![front_quad(
            [left + BEZEL, bottom + BEZEL],
            [right - BEZEL, top - BEZEL],
            0.02,
            screen_surface(brightness),
        )],
    ));
}

impl Scene {
    /// `brightness[i]` is 0..=1 for `placements[i]` (missing = 0).
    pub fn new(placements: &[Placement], brightness: &[f32]) -> Self {
        let mut objects = Vec::new();
        for (i, p) in placements.iter().enumerate() {
            monitor_objects(
                i,
                p,
                brightness.get(i).copied().unwrap_or(0.0),
                glow_limits(p, placements),
                &mut objects,
            );
        }
        let top = placements.iter().map(Placement::top).fold(0.0, f32::max);
        Self {
            objects,
            center: Vec3::new(0.0, top / 2.0, 0.0),
        }
    }

    /// Triangles of the whole mesh (before culling).
    pub fn triangle_count(&self) -> usize {
        self.objects
            .iter()
            .flat_map(|o| &o.faces)
            .map(|f| f.points.len().saturating_sub(2))
            .sum()
    }

    /// World to view space for a camera at `distance` from the scene centre.
    fn view_matrix(&self, view: View, distance: f32) -> Mat4 {
        let yaw = (view.yaw.clamp(-MAX_YAW_DEG, MAX_YAW_DEG) + BASE_YAW_DEG).to_radians();
        let pitch = view.pitch.clamp(-MAX_PITCH_DEG, MAX_PITCH_DEG) + BASE_PITCH_DEG;
        Mat4::translation(Vec3::new(0.0, 0.0, -distance))
            * Mat4::rotation_x(pitch.to_radians())
            * Mat4::rotation_y(yaw)
            * Mat4::translation(self.center * -1.0)
    }

    /// Scale and offset that fit the resting view into the viewport. Taken from the resting view
    /// only, so moving the camera never zooms.
    fn fit(&self, distance: f32, width: f32, height: f32) -> (f32, [f32; 2]) {
        let m = self.view_matrix(View::default(), distance);
        let (mut min, mut max) = ([f32::MAX; 2], [f32::MIN; 2]);
        for o in &self.objects {
            // The halo may run off the edges.
            if o.part == Part::Glow {
                continue;
            }
            for p in o.faces.iter().flat_map(|f| &f.points) {
                if let Some(q) = project(m.point(*p)) {
                    for k in 0..2 {
                        min[k] = min[k].min(q[k]);
                        max[k] = max[k].max(q[k]);
                    }
                }
            }
        }
        if min[0] > max[0] {
            return (1.0, [width / 2.0, height / 2.0]);
        }
        let size = [(max[0] - min[0]).max(1e-6), (max[1] - min[1]).max(1e-6)];
        let scale = (width * 0.88 / size[0]).min(height * 0.88 / size[1]);
        let offset = [
            width / 2.0 - (min[0] + max[0]) / 2.0 * scale,
            height / 2.0 - (min[1] + max[1]) / 2.0 * scale,
        ];
        (scale, offset)
    }

    /// The visible polygons in paint order, in a `width` x `height` viewport.
    pub fn render(&self, view: View, width: f32, height: f32) -> Vec<Polygon2> {
        let radius = self
            .objects
            .iter()
            .flat_map(|o| &o.faces)
            .flat_map(|f| &f.points)
            .map(|p| (*p - self.center).length())
            .fold(1.0, f32::max);
        let distance = radius / (FOV_Y_DEG.to_radians() / 2.0).tan();
        let (scale, offset) = self.fit(distance, width, height);
        let m = self.view_matrix(view, distance);
        // In view space: from the upper left, in front of the screens.
        let light = Vec3::new(-0.35, 0.75, 0.55).normalize();

        // (layer, depth of the object, depth of the face, polygon)
        let mut out: Vec<(u8, f32, f32, Polygon2)> = Vec::new();
        for o in &self.objects {
            let mut faces = Vec::new();
            for f in &o.faces {
                let pts: Vec<Vec3> = f.points.iter().map(|p| m.point(*p)).collect();
                let view_face = Face {
                    points: pts,
                    surface: f.surface,
                };
                let normal = view_face.normal();
                // Backface: the camera (origin) is not on the outer side of the plane.
                let Some(&first) = view_face.points.first() else {
                    continue;
                };
                if normal.dot(first) >= 0.0 {
                    continue;
                }
                let projected: Option<Vec<[f32; 2]>> = view_face
                    .points
                    .iter()
                    .map(|p| {
                        project(*p).map(|q| [q[0] * scale + offset[0], q[1] * scale + offset[1]])
                    })
                    .collect();
                let Some(points) = projected else { continue };
                let fill = match view_face.surface {
                    Surface::Lit(c) => {
                        let k = 0.45 + 0.75 * normal.normalize().dot(light).max(0.0);
                        Fill::Solid(c.shade(k))
                    }
                    Surface::Flat(c) => Fill::Solid(c),
                    Surface::Vertical { bottom, top } => Fill::Gradient {
                        angle: 0.0,
                        from: (bottom, 0.0),
                        to: (top, 1.0),
                    },
                };
                let depth = view_face.points.iter().map(|p| -p.z).sum::<f32>()
                    / view_face.points.len() as f32;
                faces.push((
                    depth,
                    Polygon2 {
                        points,
                        fill,
                        part: o.part,
                        monitor: o.monitor,
                    },
                ));
            }
            let object_depth =
                faces.iter().map(|(d, _)| *d).sum::<f32>() / faces.len().max(1) as f32;
            out.extend(
                faces
                    .into_iter()
                    .map(|(d, p)| (o.layer, object_depth, d, p)),
            );
        }
        // Lower layers first; within a layer farthest object first, then farthest face first.
        // The sort is stable, so coplanar glow rectangles keep widest-first order.
        out.sort_by(|a, b| {
            a.0.cmp(&b.0)
                .then(b.1.total_cmp(&a.1))
                .then(b.2.total_cmp(&a.2))
        });
        out.into_iter().map(|(_, _, _, p)| p).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::{GAP, LIFT, layout_monitors, panel_size_inches};
    use luma_core::Rect;

    fn rect(x: i32, y: i32, width: i32, height: i32) -> Rect {
        Rect {
            x,
            y,
            width,
            height,
        }
    }

    fn layout(bounds: &[Rect], diagonals: &[f32]) -> Vec<Placement> {
        let sizes: Vec<(f32, f32)> = bounds
            .iter()
            .zip(diagonals)
            .map(|(&b, d)| panel_size_inches(b, None, &format!("{d}\"")))
            .collect();
        layout_monitors(bounds, &sizes)
    }

    fn two() -> Vec<Placement> {
        layout(
            &[rect(0, 0, 2560, 1440), rect(2560, 360, 1920, 1080)],
            &[27.0, 24.0],
        )
    }

    fn close(a: f32, b: f32) -> bool {
        (a - b).abs() < 0.01
    }

    #[test]
    fn two_monitors_keep_the_desktop_arrangement_and_physical_sizes() {
        let p = two();
        assert!(close(p[0].width.hypot(p[0].height), 27.0));
        assert!(close(p[1].width.hypot(p[1].height), 24.0));
        assert!(close(p[1].left() - p[0].right(), GAP));
        // Lower on the desktop = lower in space.
        assert!(p[1].center[1] < p[0].center[1]);
        assert!(close(p[0].left(), -p[1].right()));
        assert!(close(p[1].bottom().min(p[0].bottom()), LIFT));
    }

    #[test]
    fn left_of_primary_and_stacked_layouts() {
        let p = layout(
            &[rect(0, 0, 2560, 1440), rect(-1920, 0, 1920, 1080)],
            &[27.0, 24.0],
        );
        assert!(p[1].right() < p[0].left());
        let p = layout(
            &[rect(0, 0, 2560, 1440), rect(320, -1080, 1920, 1080)],
            &[27.0, 24.0],
        );
        assert!(close(p[1].bottom() - p[0].top(), GAP));
        assert!(close(p[1].center[0], p[0].center[0]));
        assert!(layout_monitors(&[], &[]).is_empty());
        assert!(close(
            layout_monitors(&[rect(0, 0, 0, 0)], &[])[0]
                .width
                .hypot(layout_monitors(&[rect(0, 0, 0, 0)], &[])[0].height),
            24.0
        ));
    }

    #[test]
    fn projection_maps_the_axis_to_the_centre_and_shrinks_with_distance() {
        assert_eq!(project(Vec3::new(0.0, 0.0, -5.0)), Some([0.0, 0.0]));
        let near = project(Vec3::new(1.0, 1.0, -2.0)).unwrap();
        let far = project(Vec3::new(1.0, 1.0, -4.0)).unwrap();
        assert!(near[0] > far[0] && far[0] > 0.0);
        assert!(near[1] < 0.0, "up in space is up (negative) on screen");
        assert_eq!(project(Vec3::new(0.0, 0.0, 1.0)), None);
    }

    #[test]
    fn a_box_shows_only_the_faces_turned_to_the_camera() {
        let faces = cuboid(Vec3::new(-1.0, -1.0, -6.0), Vec3::new(1.0, 1.0, -4.0), BODY);
        let visible = |faces: &[Face]| {
            faces
                .iter()
                .filter(|f| f.normal().dot(f.points[0]) < 0.0)
                .count()
        };
        assert_eq!(visible(&faces), 1, "head on: the front face only");
        let aside = cuboid(Vec3::new(2.0, 2.0, -6.0), Vec3::new(4.0, 4.0, -4.0), BODY);
        assert_eq!(visible(&aside), 3, "front, left and bottom");
        // Every face normal points away from the box centre.
        let centre = Vec3::new(0.0, 0.0, -5.0);
        for f in &faces {
            assert!(f.normal().dot(f.points[0] - centre) > 0.0);
        }
    }

    #[test]
    fn paint_order_goes_from_the_back_to_the_front() {
        let scene = Scene::new(&two(), &[1.0, 1.0]);
        let polys = scene.render(View::default(), 600.0, 300.0);
        for monitor in 0..2 {
            let first = |part| {
                polys
                    .iter()
                    .position(|p| p.part == part && p.monitor == monitor)
                    .unwrap()
            };
            assert!(first(Part::Glow) < first(Part::Shadow));
            assert!(first(Part::Shadow) < first(Part::Stand));
            assert!(first(Part::Stand) < first(Part::Body));
            assert!(first(Part::Body) < first(Part::Screen));
        }
        // Within one layer the farther object comes first: the camera is on the left, so the
        // left monitor is nearer.
        let bodies: Vec<usize> = polys
            .iter()
            .filter(|p| p.part == Part::Body)
            .map(|p| p.monitor)
            .collect();
        // Back shells first (right, left), then the slabs (right, left).
        assert_eq!(bodies.first(), Some(&1), "{bodies:?}");
        assert_eq!(bodies.last(), Some(&0), "{bodies:?}");
    }

    fn signed_area(p: &[[f32; 2]]) -> f32 {
        (0..p.len())
            .map(|i| {
                let (a, b) = (p[i], p[(i + 1) % p.len()]);
                a[0] * b[1] - b[0] * a[1]
            })
            .sum()
    }

    #[test]
    fn no_face_is_inverted_at_rest_or_at_the_parallax_extremes() {
        let scene = Scene::new(&two(), &[1.0, 1.0]);
        let mut views = vec![View::default()];
        for yaw in [-MAX_YAW_DEG, MAX_YAW_DEG] {
            for pitch in [-MAX_PITCH_DEG, MAX_PITCH_DEG] {
                views.push(View { yaw, pitch });
            }
        }
        for view in views {
            for p in scene.render(view, 600.0, 300.0) {
                // Outward faces wind the same way on screen (y down): negative area.
                assert!(signed_area(&p.points) < 0.0, "{view:?} {p:?}");
            }
        }
    }

    #[test]
    fn side_faces_show_at_rest() {
        let polys = Scene::new(&two(), &[1.0, 1.0]).render(View::default(), 600.0, 300.0);
        for monitor in 0..2 {
            // Front, left side and top of the slab at least.
            let bodies = polys
                .iter()
                .filter(|p| p.part == Part::Body && p.monitor == monitor)
                .count();
            assert!(bodies >= 3, "monitor {monitor}: {bodies}");
        }
    }

    #[test]
    fn dark_stays_between_the_glows() {
        let polys = Scene::new(&two(), &[1.0, 1.0]).render(View::default(), 600.0, 300.0);
        let edge = |monitor, pick: fn(f32, f32) -> f32, start| {
            polys
                .iter()
                .filter(|p| p.part == Part::Glow && p.monitor == monitor)
                .flat_map(|p| &p.points)
                .map(|q| q[0])
                .fold(start, pick)
        };
        let (left_end, right_start) = (edge(0, f32::max, f32::MIN), edge(1, f32::min, f32::MAX));
        assert!(right_start - left_end > 3.0, "{left_end} {right_start}");
    }

    #[test]
    fn every_extreme_view_shows_both_screens_inside_the_viewport() {
        let scene = Scene::new(&two(), &[1.0, 0.2]);
        assert!(scene.triangle_count() < 2000, "{}", scene.triangle_count());
        for yaw in [-MAX_YAW_DEG, 0.0, MAX_YAW_DEG] {
            for pitch in [-MAX_PITCH_DEG, 0.0, MAX_PITCH_DEG] {
                let polys = scene.render(View { yaw, pitch }, 600.0, 300.0);
                let screens: Vec<&Polygon2> =
                    polys.iter().filter(|p| p.part == Part::Screen).collect();
                assert_eq!(screens.len(), 2);
                for p in polys.iter().filter(|p| p.part != Part::Glow) {
                    for q in &p.points {
                        assert!(
                            (0.0..=600.0).contains(&q[0]) && (0.0..=300.0).contains(&q[1]),
                            "{yaw} {pitch}: {q:?}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn rounded_quads_face_forward_and_stay_in_their_rectangle() {
        let f = rounded_front_quad([-2.0, -1.0], [2.0, 1.0], 9.0, -3.0, Surface::Flat(GLOW));
        assert!(f.normal().z > 0.0);
        assert!(
            f.points
                .iter()
                .all(|p| p.x.abs() <= 2.001 && p.y.abs() <= 1.001 && p.z == -3.0)
        );
    }

    #[test]
    fn brightness_lights_the_screen_and_the_glow() {
        let lum = |b: f32| {
            let polys = Scene::new(&two(), &[b, b]).render(View::default(), 600.0, 300.0);
            let screen = polys.iter().find(|p| p.part == Part::Screen).unwrap();
            let Fill::Gradient { to, .. } = screen.fill else {
                panic!("screen is a gradient");
            };
            let glow = polys.iter().find(|p| p.part == Part::Glow).unwrap();
            let Fill::Solid(g) = glow.fill else {
                panic!("glow is solid");
            };
            (to.0.g, g.a)
        };
        let (dim, bright) = (lum(0.1), lum(0.9));
        assert!(bright.0 > dim.0 && bright.1 > dim.1);
    }
}
