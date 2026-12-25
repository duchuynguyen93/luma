//! M0 spike content: the 3D scene of the mock monitors, a brightness slider per monitor, mouse
//! parallax, and switches for 3D and motion.
//!
//! Environment variables (to take screenshots without driving the UI):
//! `LUMA_SPIKE_BRIGHTNESS=90,25` initial brightness per monitor, `LUMA_SPIKE_MOUSE=1,-1` initial
//! parallax target (-1..1), `LUMA_SPIKE_3D=0`, `LUMA_SPIKE_MOTION=0`, `LUMA_SPIKE_STAY_OPEN=1`.

use std::time::Instant;

use gpui_kit::component::slider::{Slider, SliderEvent, SliderState};
use gpui_kit::prelude::*;
use gpui_kit::*;
use luma_core::mock::MockDisplays;
use luma_core::{Monitor, vcp};
use luma_scene3d::{
    MAX_PITCH_DEG, MAX_YAW_DEG, Placement, View, layout_monitors, panel_size_inches,
};
use luma_ui::theme::{self, Role, StyledExt};
use luma_ui::{Card, Switch, SwitchRow};

use crate::scene_view::scene_canvas;

pub const WIDTH: f32 = 440.0;
pub const HEIGHT: f32 = 540.0;
const SCENE_H: f32 = 260.0;
/// How fast the camera follows the mouse (1/s).
const FOLLOW_RATE: f32 = 12.0;
/// Below this angle (degrees) the camera counts as arrived.
const SETTLED: f32 = 0.02;

fn env_flag(name: &str, default: bool) -> bool {
    std::env::var(name).map_or(default, |v| v != "0")
}

fn env_numbers(name: &str) -> Vec<f32> {
    std::env::var(name)
        .ok()
        .map(|v| v.split(',').filter_map(|n| n.trim().parse().ok()).collect())
        .unwrap_or_default()
}

pub fn stay_open() -> bool {
    env_flag("LUMA_SPIKE_STAY_OPEN", false)
}

fn view_for(mouse_x: f32, mouse_y: f32) -> View {
    View {
        yaw: mouse_x.clamp(-1.0, 1.0) * MAX_YAW_DEG,
        pitch: mouse_y.clamp(-1.0, 1.0) * MAX_PITCH_DEG,
    }
}

pub struct SpikeView {
    displays: MockDisplays,
    monitors: Vec<Monitor>,
    placements: Vec<Placement>,
    sliders: Vec<Entity<SliderState>>,
    three_d: bool,
    motion: bool,
    target: View,
    current: View,
    last_step: Option<Instant>,
    frame: u64,
    _subscriptions: Vec<Subscription>,
}

impl SpikeView {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let mut displays = MockDisplays::two_monitors();
        let initial = env_numbers("LUMA_SPIKE_BRIGHTNESS");
        let keys: Vec<_> = displays.monitor_list().into_iter().map(|m| m.key).collect();
        for (key, value) in keys.iter().zip(initial) {
            if let Err(e) = displays.set_vcp(key, vcp::BRIGHTNESS, value.clamp(0.0, 100.0) as u16) {
                log::warn!("mock: {e}");
            }
        }
        let monitors = displays.monitor_list();
        let bounds: Vec<_> = monitors.iter().map(|m| m.bounds).collect();
        let sizes: Vec<_> = monitors
            .iter()
            .map(|m| panel_size_inches(m.bounds, m.size_mm, &m.name))
            .collect();
        let placements = layout_monitors(&bounds, &sizes);

        let mut sliders = Vec::new();
        let mut subscriptions = Vec::new();
        for (i, m) in monitors.iter().enumerate() {
            let percent = m.brightness.map_or(0, |v| v.percent());
            let state = cx.new(|_| {
                SliderState::new()
                    .min(0.0)
                    .max(100.0)
                    .step(1.0)
                    .default_value(f32::from(percent))
            });
            subscriptions.push(
                cx.subscribe(&state, move |this, _, event: &SliderEvent, cx| {
                    if let SliderEvent::Change(value) = event {
                        this.set_brightness(i, value.end(), cx);
                    }
                }),
            );
            sliders.push(state);
        }

        let motion = env_flag("LUMA_SPIKE_MOTION", true);
        let target = match env_numbers("LUMA_SPIKE_MOUSE").as_slice() {
            [x, y] if motion => view_for(*x, *y),
            _ => View::default(),
        };
        Self {
            displays,
            monitors,
            placements,
            sliders,
            three_d: env_flag("LUMA_SPIKE_3D", true),
            motion,
            target,
            current: View::default(),
            last_step: None,
            frame: 0,
            _subscriptions: subscriptions,
        }
    }

    fn set_brightness(&mut self, index: usize, percent: f32, cx: &mut Context<Self>) {
        let Some(m) = self.monitors.get(index) else {
            return;
        };
        let Some(current) = m.brightness else {
            return;
        };
        let key = m.key.clone();
        let written = current
            .raw_from_percent(percent.round().clamp(0.0, 100.0) as u8)
            .and_then(|raw| self.displays.set_vcp(&key, vcp::BRIGHTNESS, raw));
        if let Err(e) = written {
            log::warn!("mock: {e}");
        }
        self.monitors = self.displays.monitor_list();
        cx.notify();
    }

    /// Moves the camera towards its target; `true` while it is still moving.
    fn step_camera(&mut self) -> bool {
        if !self.motion {
            self.current = View::default();
            self.last_step = None;
            return false;
        }
        let (dy, dp) = (
            self.target.yaw - self.current.yaw,
            self.target.pitch - self.current.pitch,
        );
        if dy.abs() < SETTLED && dp.abs() < SETTLED {
            self.current = self.target;
            self.last_step = None;
            return false;
        }
        let now = Instant::now();
        // The first frame of a movement has no previous one: assume 60 Hz.
        let dt = self
            .last_step
            .map_or(1.0 / 60.0, |t| now.duration_since(t).as_secs_f32().min(0.1));
        self.last_step = Some(now);
        let k = 1.0 - (-dt * FOLLOW_RATE).exp();
        self.current.yaw += dy * k;
        self.current.pitch += dp * k;
        true
    }

    fn on_mouse_move(&mut self, e: &MouseMoveEvent, window: &mut Window, cx: &mut Context<Self>) {
        if !(self.motion && self.three_d) {
            return;
        }
        let size = window.viewport_size();
        let x = f32::from(e.position.x) / f32::from(size.width).max(1.0) * 2.0 - 1.0;
        let y = f32::from(e.position.y) / f32::from(size.height).max(1.0) * 2.0 - 1.0;
        let target = view_for(x, y);
        if target != self.target {
            self.target = target;
            cx.notify();
        }
    }

    fn monitor_row(&self, i: usize, m: &Monitor) -> Div {
        let percent = m.brightness.map_or(0, |v| v.percent());
        div()
            .flex()
            .flex_col()
            .gap(theme::S4)
            .child(
                div()
                    .flex()
                    .justify_between()
                    .child(
                        div()
                            .text_role(Role::Body)
                            .child(m.display_name().to_string()),
                    )
                    .child(div().text_role(Role::Mono).child(format!("{percent} %"))),
            )
            .children(self.sliders.get(i).map(Slider::new))
    }
}

impl Render for SpikeView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // Frames are requested only while something moves.
        if self.three_d && self.step_camera() {
            window.request_animation_frame();
        }
        self.frame += 1;
        let brightness = self
            .monitors
            .iter()
            .map(|m| m.brightness.map_or(0.0, |v| f32::from(v.percent()) / 100.0))
            .collect();

        div()
            .id("spike")
            .size_full()
            .p(theme::S16)
            .flex()
            .flex_col()
            .gap(theme::S12)
            .on_mouse_move(cx.listener(Self::on_mouse_move))
            .child(
                div()
                    .text_role(Role::DialogTitle)
                    .child("Luma \u{2014} scene spike"),
            )
            .when(self.three_d, |d| {
                d.child(
                    div()
                        .w_full()
                        .rounded(theme::R8)
                        .bg(theme::stage())
                        .overflow_hidden()
                        .child(
                            scene_canvas(
                                self.placements.clone(),
                                brightness,
                                self.current,
                                self.frame,
                            )
                            .w_full()
                            .h(px(SCENE_H)),
                        ),
                )
            })
            .children(self.monitors.iter().enumerate().map(|(i, m)| {
                let row = self.monitor_row(i, m);
                // With 3D off the monitors are a plain list of cards.
                if self.three_d {
                    row.into_any_element()
                } else {
                    Card::untitled().child(row).into_any_element()
                }
            }))
            .child(SwitchRow::new(
                "3D scene",
                Switch::new("three-d", self.three_d).on_change(cx.listener_bool(|this, on| {
                    this.three_d = on;
                })),
            ))
            .child(SwitchRow::new(
                "Motion",
                Switch::new("motion", self.motion).on_change(cx.listener_bool(|this, on| {
                    this.motion = on;
                    this.target = View::default();
                })),
            ))
    }
}

/// A switch handler that changes the view and repaints it.
trait BoolListener {
    fn listener_bool(
        &self,
        f: impl Fn(&mut SpikeView, bool) + 'static,
    ) -> impl Fn(bool, &mut Window, &mut App) + 'static;
}

impl BoolListener for Context<'_, SpikeView> {
    fn listener_bool(
        &self,
        f: impl Fn(&mut SpikeView, bool) + 'static,
    ) -> impl Fn(bool, &mut Window, &mut App) + 'static {
        let view = self.weak_entity();
        move |on, _, cx| {
            // The view is gone once the app quits; nothing to update then.
            let _ = view.update(cx, |this, cx| {
                f(this, on);
                cx.notify();
            });
        }
    }
}
