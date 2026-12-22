//! Paints the polygons of `luma-scene3d` with GPUI paths.

use std::time::Instant;

use gpui_kit::*;
use luma_scene3d::{Fill, Placement, Polygon2, Rgba as SceneRgba, Scene, View};

fn color(c: SceneRgba) -> Hsla {
    gpui_kit::Rgba {
        r: c.r,
        g: c.g,
        b: c.b,
        a: c.a,
    }
    .into()
}

fn background(fill: Fill) -> Background {
    match fill {
        Fill::Solid(c) => solid_background(color(c)),
        Fill::Gradient { angle, from, to } => linear_gradient(
            angle,
            linear_color_stop(color(from.0), from.1),
            linear_color_stop(color(to.0), to.1),
        ),
    }
}

fn paint_polygon(window: &mut Window, origin: Point<Pixels>, polygon: &Polygon2) {
    let mut points = polygon
        .points
        .iter()
        .map(|p| point(origin.x + px(p[0]), origin.y + px(p[1])));
    let Some(first) = points.next() else {
        return;
    };
    let mut path = PathBuilder::fill();
    path.move_to(first);
    for p in points {
        path.line_to(p);
    }
    path.close();
    match path.build() {
        Ok(path) => window.paint_path(path, background(polygon.fill)),
        Err(e) => log::warn!("cannot build a scene polygon: {e}"),
    }
}

/// The scene as a canvas element. `frame` only numbers the log lines.
pub fn scene_canvas(
    placements: Vec<Placement>,
    brightness: Vec<f32>,
    view: View,
    frame: u64,
) -> impl IntoElement + Styled {
    canvas(
        |_, _, _| (),
        move |bounds, (), window, _| {
            let start = Instant::now();
            let polygons = Scene::new(&placements, &brightness).render(
                view,
                f32::from(bounds.size.width),
                f32::from(bounds.size.height),
            );
            for polygon in &polygons {
                paint_polygon(window, bounds.origin, polygon);
            }
            log::info!(
                "frame {frame}: {:.3} ms, {} polygons, yaw {:.2} pitch {:.2}",
                start.elapsed().as_secs_f64() * 1000.0,
                polygons.len(),
                view.yaw,
                view.pitch
            );
        },
    )
}
