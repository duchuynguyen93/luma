// Copied from duchuynguyen93/soundlane @e91902a (MIT) `crates/app/src/flyout.rs`, renamed for Luma.
//! Tray flyout: a borderless, always-on-top GPUI window anchored to the bottom-right
//! of the work area of the display under the cursor. It closes when it loses focus or on Esc; a
//! tray click opens a fresh one (so it always lands on the display the cursor is on).
//!
//! GPUI on Windows has no "hide window", so closing and re-creating is the dependable way.
//! `WindowKind::PopUp` gives `WS_EX_TOOLWINDOW | WS_EX_TOPMOST` with no frame, which is exactly
//! the popup we want (no taskbar button, above other windows).

use std::rc::Rc;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Instant;

use gpui_kit::prelude::*;
use gpui_kit::*;
use luma_platform::cursor;
use luma_ui::theme;

/// Gap between the flyout and the edges of the work area.
const MARGIN: f32 = 12.0;
/// A tray click this soon after a blur-close is the click that caused the blur: swallow it so
/// the flyout toggles instead of flickering shut-then-open.
const REOPEN_GUARD_MS: u64 = 350;

static EPOCH: OnceLock<Instant> = OnceLock::new();
/// Milliseconds since `EPOCH` of the last blur/Esc close, plus one (0 = never).
static LAST_CLOSED_MS: AtomicU64 = AtomicU64::new(0);

fn now_ms() -> u64 {
    EPOCH.get_or_init(Instant::now).elapsed().as_millis() as u64
}

fn mark_closed() {
    LAST_CLOSED_MS.store(now_ms() + 1, Ordering::Relaxed);
}

fn closed_just_now() -> bool {
    let last = LAST_CLOSED_MS.load(Ordering::Relaxed);
    last != 0 && now_ms() + 1 - last < REOPEN_GUARD_MS
}

/// Where to put a flyout of `size`: the display under the cursor (primary when unknown), bottom
/// right corner of its work area.
fn placement(cx: &App, size: Size<Pixels>) -> (Option<DisplayId>, Bounds<Pixels>) {
    let wanted = cursor::monitor_under_cursor();
    let display = wanted
        .and_then(|id| cx.displays().into_iter().find(|d| u64::from(d.id()) == id))
        .or_else(|| cx.primary_display());
    let Some(display) = display else {
        return (None, Bounds::new(point(px(100.), px(100.)), size));
    };
    let area = display.visible_bounds();
    let origin = point(
        area.origin.x + area.size.width - size.width - px(MARGIN),
        area.origin.y + area.size.height - size.height - px(MARGIN),
    );
    (Some(display.id()), Bounds::new(origin, size))
}

/// Builds what the flyout shows. Called on every open; return the same entity to keep state.
pub type Content = Rc<dyn Fn(&mut Window, &mut App) -> AnyView>;

pub struct Flyout {
    handle: Option<AnyWindowHandle>,
    size: Size<Pixels>,
    /// Keep it open when it loses focus (for screenshots).
    stay_open: bool,
    content: Content,
}

impl Flyout {
    pub fn new(size: Size<Pixels>, stay_open: bool, content: Content) -> Self {
        Self {
            handle: None,
            size,
            stay_open,
            content,
        }
    }

    fn is_open(&self, cx: &App) -> bool {
        self.handle
            .is_some_and(|h| cx.windows().iter().any(|w| w.window_id() == h.window_id()))
    }

    /// Tray click: show the flyout, or close it when it is already up.
    pub fn toggle(&mut self, cx: &mut App) {
        if self.is_open(cx) {
            if let Some(h) = self.handle.take() {
                let _ = h.update(cx, |_, window, _| window.remove_window());
            }
            return;
        }
        if closed_just_now() {
            return;
        }
        self.open(cx);
    }

    fn open(&mut self, cx: &mut App) {
        let (display_id, bounds) = placement(cx, self.size);
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            titlebar: None,
            kind: WindowKind::PopUp,
            focus: true,
            show: true,
            is_movable: false,
            is_resizable: false,
            is_minimizable: false,
            display_id,
            ..Default::default()
        };
        log::info!(
            "flyout: display {:?} origin ({:.0}, {:.0}) size ({:.0}, {:.0})",
            display_id.map(u64::from),
            f32::from(bounds.origin.x),
            f32::from(bounds.origin.y),
            f32::from(bounds.size.width),
            f32::from(bounds.size.height),
        );
        let (content, stay_open) = (Rc::clone(&self.content), self.stay_open);
        match gpui_kit::open_window(options, cx, |window, cx| {
            let view = content(window, cx);
            cx.new(|cx| FlyoutView::new(view, stay_open, window, cx))
        }) {
            Ok((handle, _)) => self.handle = Some(handle),
            Err(e) => log::error!("cannot open flyout: {e}"),
        }
    }
}

struct FlyoutView {
    focus: FocusHandle,
    content: AnyView,
    _blur: Subscription,
}

impl FlyoutView {
    fn new(content: AnyView, stay_open: bool, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        // Lost focus (clicked elsewhere, Alt+Tab...) => close.
        let blur = cx.observe_window_activation(window, move |_, window, _| {
            if !stay_open && !window.is_window_active() {
                mark_closed();
                window.remove_window();
            }
        });
        Self {
            focus,
            content,
            _blur: blur,
        }
    }
}

impl Render for FlyoutView {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("flyout")
            .size_full()
            .bg(theme::overlay())
            .border_1()
            .border_color(theme::line_strong())
            .rounded(theme::R12)
            .overflow_hidden()
            .track_focus(&self.focus)
            .on_key_down(|ev, window, _| {
                if ev.keystroke.key == "escape" {
                    mark_closed();
                    window.remove_window();
                }
            })
            .child(self.content.clone())
    }
}
