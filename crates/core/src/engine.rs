//! Priority engine (plan section 3): preset of a running app > manual change > schedule >
//! leave alone. Pure: monitors come in as known state, actions go out.

use std::collections::BTreeMap;

use crate::model::{
    AppKey, Config, DdcSupport, Levels, Look, Monitor, MonitorKey, Preset, Vcp, vcp,
};
use crate::schedule::{
    FADE_SECS, FADE_STEP_SECS, Field, Now, Scheduled, fade_level, levels_at, point_passed,
};

/// What the engine asks the platform to do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Action {
    /// `value` is the raw VCP value.
    SetVcp {
        monitor: MonitorKey,
        code: u8,
        value: u16,
    },
    SetRefresh {
        monitor: MonitorKey,
        hz: u32,
    },
    SetHdr {
        monitor: MonitorKey,
        on: bool,
    },
    /// Only ever asked for by the user, never by the engine.
    SetInput {
        monitor: MonitorKey,
        input: u8,
    },
    /// Only ever asked for by the user, never by the engine.
    Power {
        monitor: MonitorKey,
        on: bool,
    },
}

/// Changes made by hand. Held until the next schedule point, or until a preset turns on or off.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ManualOverride {
    pub look: Look,
    /// Unix seconds of the latest change.
    pub set_at: i64,
}

/// Running apps in the order they were first seen: a process snapshot has no order of its own, and
/// "the app opened last wins" needs one.
#[derive(Clone, Debug, Default)]
pub struct RunningApps(Vec<AppKey>);

impl RunningApps {
    /// Drops apps that are gone and appends new ones.
    pub fn update<'a>(&mut self, snapshot: impl IntoIterator<Item = &'a AppKey>) {
        let now: Vec<&AppKey> = snapshot.into_iter().collect();
        self.0.retain(|a| now.contains(&a));
        for app in now {
            if !self.0.contains(app) {
                self.0.push(app.clone());
            }
        }
    }

    /// Oldest first.
    pub fn as_slice(&self) -> &[AppKey] {
        &self.0
    }
}

/// The enabled preset whose app was opened last. `running` is oldest first.
pub fn active_preset<'a>(config: &'a Config, running: &[AppKey]) -> Option<&'a Preset> {
    running
        .iter()
        .rev()
        .find_map(|app| config.presets.iter().find(|p| p.enabled && p.app == *app))
}

fn live_override<'a>(
    config: &Config,
    now: Now,
    manual: Option<&'a ManualOverride>,
) -> Option<&'a ManualOverride> {
    manual.filter(|m| !point_passed(config, m.set_at, now))
}

fn overlay(target: &mut Look, over: &Look) {
    for (key, levels) in &over.levels {
        let slot = target.levels.entry(key.clone()).or_default();
        for field in Field::ALL {
            if let Some(v) = field.get(levels) {
                field.set(slot, Some(v));
            }
        }
    }
    target.refresh.extend(over.refresh.clone());
    target.hdr.extend(over.hdr.clone());
}

/// What the monitors should look like now. `running` is oldest first.
pub fn desired(
    config: &Config,
    now: Now,
    running: &[AppKey],
    manual: Option<&ManualOverride>,
) -> Look {
    let mut look = Look::default();
    for ((key, field), s) in levels_at(config, now) {
        field.set(look.levels.entry(key).or_default(), Some(s.level));
    }
    if let Some(m) = live_override(config, now, manual) {
        overlay(&mut look, &m.look);
    }
    if let Some(p) = active_preset(config, running) {
        overlay(&mut look, &p.look);
    }
    look
}

/// Where the fade of one slider started.
#[derive(Clone, Copy, Debug)]
struct Latch {
    /// Instant of the point being faded to.
    point: i64,
    /// When the start level was taken.
    at: i64,
    from: u8,
}

impl Latch {
    /// The level now, on the point's step grid; the fade ends [`FADE_SECS`] after the point.
    fn level(self, to: u8, now: Now) -> u8 {
        let step = (now.unix - self.point) / FADE_STEP_SECS;
        let start = (self.at - self.point) / FADE_STEP_SECS;
        fade_level(
            self.from,
            to,
            step - start,
            FADE_SECS / FADE_STEP_SECS - start,
        )
    }
}

/// The known value of a slider. A maximum of 0 counts as unknown: nothing can be computed from it,
/// and it must not be remembered as 0 %.
fn usable(m: &Monitor, field: Field) -> Option<Vcp> {
    let value = match field {
        Field::Brightness => m.brightness,
        Field::Contrast => m.contrast,
    };
    value.filter(|v| v.max > 0)
}

/// The stateful part: restore points of presets and the start and pacing of schedule fades.
#[derive(Clone, Debug, Default)]
pub struct Engine {
    preset: Option<String>,
    /// Restore points: the values, from before any preset, of everything a preset holds.
    restore: Look,
    /// Start of every fade the schedule is running right now.
    fades: BTreeMap<(MonitorKey, Field), Latch>,
    /// Per monitor: when a fade step was last sent, and for which slider.
    fade_sent: BTreeMap<MonitorKey, (i64, Field)>,
}

impl Engine {
    pub fn new() -> Self {
        Self::default()
    }

    /// An engine that still owes these HDR states from before a crash, see [`crate::restore`].
    pub fn with_hdr_restore(hdr: BTreeMap<MonitorKey, bool>) -> Self {
        let mut engine = Self::new();
        engine.restore.hdr = hdr;
        engine
    }

    /// The restore points currently held.
    pub fn restore_points(&self) -> &Look {
        &self.restore
    }

    /// Actions that bring `monitors` (the last known state) to what is wanted now. Nothing is
    /// emitted for values that already match, and a value is wanted until `monitors` shows it, so
    /// a command that failed comes again. `manual` is cleared when it expires.
    ///
    /// A schedule fade starts from the level the monitor has when the schedule takes it over (the
    /// previous point's level when that is unknown).
    pub fn tick(
        &mut self,
        config: &Config,
        now: Now,
        running: &[AppKey],
        manual: &mut Option<ManualOverride>,
        monitors: &[Monitor],
    ) -> Vec<Action> {
        let preset = active_preset(config, running);
        let id = preset.map(|p| p.id.clone());
        if id != self.preset {
            *manual = None;
            self.preset = id;
        }
        if live_override(config, now, manual.as_ref()).is_none() {
            *manual = None;
        }
        let empty = Look::default();
        let held = preset.map_or(&empty, |p| &p.look);
        let mut target = desired(config, now, running, manual.as_ref());
        self.capture(held, monitors);
        self.release(held, manual.as_ref(), monitors, &mut target);

        let mut window = levels_at(config, now);
        window.retain(|_, s| now.unix - s.since < FADE_SECS);
        let overridden = |key: &MonitorKey, field: Field| {
            let in_look = |l: &Look| l.levels.get(key).and_then(|lv| field.get(lv)).is_some();
            in_look(held) || manual.as_ref().is_some_and(|m| in_look(&m.look))
        };
        window.retain(|(key, field), _| !overridden(key, *field));
        self.latch(now, &window, monitors);

        let mut actions = Vec::new();
        for m in monitors {
            if !matches!(m.ddc, DdcSupport::No(_))
                && let Some(levels) = target.levels.get(&m.key)
            {
                let mut steps = Vec::new();
                for field in Field::ALL {
                    let known = usable(m, field);
                    let (Some(mut percent), Some(known)) = (field.get(levels), known) else {
                        continue;
                    };
                    let slot = (m.key.clone(), field);
                    let mut fading = false;
                    if let (Some(s), Some(latch)) = (window.get(&slot), self.fades.get(&slot)) {
                        percent = latch.level(s.to, now);
                        fading = latch.from != s.to;
                        // No command just to round the raw value of the same percent.
                        if percent == known.percent() {
                            continue;
                        }
                    }
                    let Ok(value) = known.raw_from_percent(percent) else {
                        continue;
                    };
                    if value == known.current {
                        continue;
                    }
                    let action = Action::SetVcp {
                        monitor: m.key.clone(),
                        code: field.code(),
                        value,
                    };
                    if fading {
                        steps.push((field, action));
                    } else {
                        actions.push(action);
                    }
                }
                actions.extend(self.pace(&m.key, now, steps));
            }
            if let Some(&hz) = target.refresh.get(&m.key)
                && hz != m.refresh
                && m.refresh_modes.contains(&hz)
            {
                actions.push(Action::SetRefresh {
                    monitor: m.key.clone(),
                    hz,
                });
            }
            if let (Some(&on), Some(current)) = (target.hdr.get(&m.key), m.hdr)
                && on != current
            {
                actions.push(Action::SetHdr {
                    monitor: m.key.clone(),
                    on,
                });
            }
        }
        actions
    }

    /// Keeps one start level per slider in `window` (fields the schedule is fading right now),
    /// taken when it first shows up there; forgets the others.
    fn latch(
        &mut self,
        now: Now,
        window: &BTreeMap<(MonitorKey, Field), Scheduled>,
        monitors: &[Monitor],
    ) {
        self.fades
            .retain(|slot, l| window.get(slot).is_some_and(|s| s.since == l.point));
        for (slot, s) in window {
            let Some(m) = monitors.iter().find(|m| m.key == slot.0) else {
                continue;
            };
            let known = usable(m, slot.1);
            self.fades.entry(slot.clone()).or_insert_with(|| {
                let (at, from) = known.map_or((s.since, s.from), |v| (now.unix, v.percent()));
                Latch {
                    point: s.since,
                    at,
                    from,
                }
            });
        }
    }

    /// At most one fade command per monitor per [`FADE_STEP_SECS`]; with both sliders fading they
    /// take turns.
    fn pace(&mut self, key: &MonitorKey, now: Now, steps: Vec<(Field, Action)>) -> Option<Action> {
        let last = self.fade_sent.get(key).copied();
        if last.is_some_and(|(t, _)| now.unix - t < FADE_STEP_SECS) {
            return None;
        }
        let turn = steps
            .iter()
            .position(|(f, _)| last.is_none_or(|(_, l)| *f != l))
            .unwrap_or(0);
        let (field, action) = steps.into_iter().nth(turn)?;
        self.fade_sent.insert(key.clone(), (now.unix, field));
        Some(action)
    }

    /// Records the current value of everything `held` will change that has no restore point yet.
    fn capture(&mut self, held: &Look, monitors: &[Monitor]) {
        for m in monitors {
            if let Some(levels) = held.levels.get(&m.key) {
                for field in Field::ALL {
                    let Some(known) = usable(m, field) else {
                        continue;
                    };
                    if field.get(levels).is_none() {
                        continue;
                    }
                    let slot: &mut Levels = self.restore.levels.entry(m.key.clone()).or_default();
                    if field.get(slot).is_none() {
                        field.set(slot, Some(known.percent()));
                    }
                }
            }
            if held.refresh.contains_key(&m.key) {
                self.restore
                    .refresh
                    .entry(m.key.clone())
                    .or_insert(m.refresh);
            }
            if held.hdr.contains_key(&m.key)
                && let Some(on) = m.hdr
            {
                self.restore.hdr.entry(m.key.clone()).or_insert(on);
            }
        }
    }

    /// Hands back what no preset holds any more. Levels go to what manual/schedule want now, or
    /// to the restore point when they say nothing; refresh rate and HDR go to the restore point
    /// unless changed by hand since. A restore point is kept until the monitor shows it, so a
    /// failed command comes again. Monitors that are away keep their restore points.
    fn release(
        &mut self,
        held: &Look,
        manual: Option<&ManualOverride>,
        monitors: &[Monitor],
        target: &mut Look,
    ) {
        for m in monitors {
            let key = &m.key;
            if let Some(saved) = self.restore.levels.get_mut(key) {
                for field in Field::ALL {
                    if held.levels.get(key).and_then(|l| field.get(l)).is_some() {
                        continue;
                    }
                    let Some(old) = field.get(saved) else {
                        continue;
                    };
                    let known = usable(m, field);
                    let slot = target.levels.entry(key.clone()).or_default();
                    if field.get(slot).is_none() {
                        field.set(slot, Some(old));
                        if known.is_some_and(|v| v.raw_from_percent(old) != Ok(v.current)) {
                            continue;
                        }
                    }
                    field.set(saved, None);
                }
                if saved.is_empty() {
                    self.restore.levels.remove(key);
                }
            }
            if !held.refresh.contains_key(key)
                && let Some(&hz) = self.restore.refresh.get(key)
            {
                let by_hand = manual.is_some_and(|o| o.look.refresh.contains_key(key));
                if !by_hand {
                    target.refresh.insert(key.clone(), hz);
                }
                if by_hand || m.refresh == hz {
                    self.restore.refresh.remove(key);
                }
            }
            if !held.hdr.contains_key(key)
                && let Some(&on) = self.restore.hdr.get(key)
            {
                let by_hand = manual.is_some_and(|o| o.look.hdr.contains_key(key));
                if !by_hand {
                    target.hdr.insert(key.clone(), on);
                }
                if by_hand || m.hdr == Some(on) {
                    self.restore.hdr.remove(key);
                }
            }
        }
    }
}

/// Applies an action to a copy of the known state (what a successful command leaves behind).
pub fn apply(monitors: &mut [Monitor], action: &Action) {
    let key = match action {
        Action::SetVcp { monitor, .. }
        | Action::SetRefresh { monitor, .. }
        | Action::SetHdr { monitor, .. }
        | Action::SetInput { monitor, .. }
        | Action::Power { monitor, .. } => monitor,
    };
    let Some(m) = monitors.iter_mut().find(|m| m.key == *key) else {
        return;
    };
    match action {
        Action::SetVcp { code, value, .. } => match *code {
            vcp::BRIGHTNESS => {
                if let Some(v) = &mut m.brightness {
                    v.current = *value;
                }
            }
            vcp::CONTRAST => {
                if let Some(v) = &mut m.contrast {
                    v.current = *value;
                }
            }
            _ => {}
        },
        Action::SetRefresh { hz, .. } => m.refresh = *hz,
        Action::SetHdr { on, .. } => m.hdr = Some(*on),
        Action::SetInput { input, .. } => m.current_input = Some(*input),
        Action::Power { .. } => {}
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;
    use crate::mock::{HONGXIA, MockDisplays, TUF};
    use crate::model::{Location, Schedule, SchedulePoint, TimeSpec};
    use crate::throttle::Throttle;

    const OFFSET: i32 = 7 * 60;
    /// 2026-06-21 00:00 in Vietnam.
    const MIDNIGHT: i64 = 20_625 * 86_400 - 7 * 3600;

    fn at(h: i64, m: i64, s: i64) -> Now {
        Now {
            unix: MIDNIGHT + h * 3600 + m * 60 + s,
            utc_offset_min: OFFSET,
        }
    }

    fn tuf() -> MonitorKey {
        MonitorKey::new(TUF)
    }

    fn hongxia() -> MonitorKey {
        MonitorKey::new(HONGXIA)
    }

    fn brightness(key: MonitorKey, v: u8) -> BTreeMap<MonitorKey, Levels> {
        BTreeMap::from([(
            key,
            Levels {
                brightness: Some(v),
                contrast: None,
            },
        )])
    }

    fn point(at: TimeSpec, v: u8) -> SchedulePoint {
        SchedulePoint {
            at,
            levels: brightness(tuf(), v),
        }
    }

    /// 80 % from 07:00, 40 % from 18:00.
    fn config() -> Config {
        Config {
            schedule: Schedule {
                enabled: true,
                points: vec![
                    point(TimeSpec::Fixed(7, 0), 80),
                    point(TimeSpec::Fixed(18, 0), 40),
                ],
            },
            ..Config::default()
        }
    }

    fn preset(id: &str, app: &str, v: u8) -> Preset {
        Preset {
            id: id.into(),
            name: id.into(),
            app: AppKey::new(app),
            look: Look {
                levels: brightness(tuf(), v),
                ..Look::default()
            },
            enabled: true,
        }
    }

    fn manual(v: u8, set_at: Now) -> ManualOverride {
        ManualOverride {
            look: Look {
                levels: brightness(tuf(), v),
                ..Look::default()
            },
            set_at: set_at.unix,
        }
    }

    fn level(look: &Look, key: &MonitorKey) -> Option<u8> {
        look.levels.get(key).and_then(|l| l.brightness)
    }

    fn apply_all(monitors: &mut [Monitor], actions: &[Action]) {
        for a in actions {
            apply(monitors, a);
        }
    }

    #[test]
    fn preset_beats_manual_beats_schedule() {
        let mut c = config();
        let now = at(12, 0, 0);
        assert_eq!(level(&desired(&c, now, &[], None), &tuf()), Some(80));
        let m = manual(55, at(11, 0, 0));
        assert_eq!(level(&desired(&c, now, &[], Some(&m)), &tuf()), Some(55));
        c.presets.push(preset("g", "game.exe", 100));
        let running = [AppKey::new("game.exe")];
        assert_eq!(
            level(&desired(&c, now, &running, Some(&m)), &tuf()),
            Some(100)
        );
        c.presets[0].enabled = false;
        assert_eq!(
            level(&desired(&c, now, &running, Some(&m)), &tuf()),
            Some(55)
        );
    }

    #[test]
    fn nothing_configured_means_nothing_touched() {
        let c = Config::default();
        let monitors = MockDisplays::two_monitors().monitor_list();
        let actions = Engine::new().tick(&c, at(12, 0, 0), &[], &mut None, &monitors);
        assert_eq!(actions, Vec::new());
    }

    #[test]
    fn overlapping_presets_latest_opened_wins() {
        let mut c = config();
        c.presets = vec![preset("a", "a.exe", 10), preset("b", "b.exe", 20)];
        let (a, b) = (AppKey::new("a.exe"), AppKey::new("b.exe"));
        let mut running = RunningApps::default();
        running.update([&b]);
        // The snapshot lists `a` first, but it was opened later.
        running.update([&a, &b]);
        let now = at(12, 0, 0);
        assert_eq!(
            level(&desired(&c, now, running.as_slice(), None), &tuf()),
            Some(10)
        );
        running.update([&b]);
        assert_eq!(
            level(&desired(&c, now, running.as_slice(), None), &tuf()),
            Some(20)
        );
    }

    #[test]
    fn leaving_a_game_returns_the_current_schedule_level_not_the_snapshot() {
        let mut c = config();
        c.presets.push(preset("g", "game.exe", 100));
        let mut monitors = MockDisplays::two_monitors().monitor_list();
        let mut engine = Engine::new();
        let running = [AppKey::new("game.exe")];
        let a = engine.tick(&c, at(17, 0, 0), &running, &mut None, &monitors);
        apply_all(&mut monitors, &a);
        assert_eq!(monitors[0].brightness.unwrap().current, 100);
        // The schedule moved on to 40 % while the game ran.
        let a = engine.tick(&c, at(19, 0, 0), &[], &mut None, &monitors);
        apply_all(&mut monitors, &a);
        assert_eq!(monitors[0].brightness.unwrap().current, 40);
        assert_eq!(engine.restore_points(), &Look::default());
    }

    #[test]
    fn leaving_a_game_without_schedule_returns_the_snapshot_and_refresh_and_hdr() {
        let mut c = Config::default();
        let mut p = preset("g", "game.exe", 100);
        p.look.refresh.insert(tuf(), 144);
        p.look.hdr.insert(tuf(), true);
        p.look.refresh.insert(hongxia(), 240);
        c.presets.push(p);
        let mut monitors = MockDisplays::two_monitors().monitor_list();
        let before = monitors.clone();
        let mut engine = Engine::new();
        let running = [AppKey::new("game.exe")];
        let a = engine.tick(&c, at(12, 0, 0), &running, &mut None, &monitors);
        assert_eq!(a.len(), 4, "{a:?}");
        apply_all(&mut monitors, &a);
        let a = engine.tick(&c, at(13, 0, 0), &[], &mut None, &monitors);
        apply_all(&mut monitors, &a);
        assert_eq!(monitors, before);
    }

    #[test]
    fn switching_presets_keeps_the_original_restore_point() {
        let c = Config {
            presets: vec![preset("a", "a.exe", 10), preset("b", "b.exe", 20)],
            ..Config::default()
        };
        let mut monitors = MockDisplays::two_monitors().monitor_list();
        let original = monitors[0].brightness;
        let mut engine = Engine::new();
        let (a, b) = (AppKey::new("a.exe"), AppKey::new("b.exe"));
        for running in [vec![a.clone()], vec![a, b.clone()], vec![b]] {
            let acts = engine.tick(&c, at(12, 0, 0), &running, &mut None, &monitors);
            apply_all(&mut monitors, &acts);
        }
        let acts = engine.tick(&c, at(12, 0, 0), &[], &mut None, &monitors);
        apply_all(&mut monitors, &acts);
        assert_eq!(monitors[0].brightness, original);
    }

    #[test]
    fn manual_change_holds_until_the_next_point() {
        let c = config();
        let m = manual(55, at(12, 0, 0));
        assert_eq!(
            level(&desired(&c, at(17, 59, 59), &[], Some(&m)), &tuf()),
            Some(55)
        );
        // Past 18:00 the schedule is back in charge (fading from 80 towards 40).
        assert_eq!(
            level(&desired(&c, at(18, 10, 0), &[], Some(&m)), &tuf()),
            Some(40)
        );
        let mut slot = Some(m);
        let monitors = MockDisplays::two_monitors().monitor_list();
        Engine::new().tick(&c, at(18, 0, 0), &[], &mut slot, &monitors);
        assert_eq!(slot, None);
    }

    #[test]
    fn manual_change_is_dropped_when_a_preset_turns_on_or_off() {
        let mut c = Config::default();
        c.presets.push(preset("g", "game.exe", 100));
        let monitors = MockDisplays::two_monitors().monitor_list();
        let mut engine = Engine::new();
        let running = [AppKey::new("game.exe")];
        let mut slot = Some(manual(55, at(12, 0, 0)));
        engine.tick(&c, at(12, 1, 0), &running, &mut slot, &monitors);
        assert_eq!(slot, None);
        slot = Some(manual(55, at(12, 2, 0)));
        engine.tick(&c, at(12, 3, 0), &[], &mut slot, &monitors);
        assert_eq!(slot, None);
    }

    #[test]
    fn a_point_fades_over_ten_minutes_in_thirty_second_steps() {
        let c = config();
        let get = |now| level(&desired(&c, now, &[], None), &tuf()).unwrap();
        assert_eq!(get(at(17, 59, 59)), 80);
        assert_eq!(get(at(18, 0, 0)), 80);
        assert_eq!(get(at(18, 0, 29)), 80);
        assert_eq!(get(at(18, 0, 30)), 78);
        assert_eq!(get(at(18, 5, 0)), 60);
        assert_eq!(get(at(18, 9, 59)), 42);
        assert_eq!(get(at(18, 10, 0)), 40);
        // Yesterday's evening level still holds before the first point of the day.
        assert_eq!(get(at(3, 0, 0)), 40);
    }

    #[test]
    fn fade_commands_are_rate_limited_per_monitor() {
        let mut c = config();
        for (p, contrast) in c.schedule.points.iter_mut().zip([75, 45]) {
            p.levels.get_mut(&tuf()).unwrap().contrast = Some(contrast);
        }
        let mut monitors = MockDisplays::two_monitors().monitor_list();
        let mut engine = Engine::new();
        let start = engine.tick(&c, at(17, 0, 0), &[], &mut None, &monitors);
        apply_all(&mut monitors, &start);
        let mut sent = Vec::new();
        // One tick every 5 s from just before 18:00 until after the fade.
        for step in 0..140 {
            let now = at(17, 59, 55 + step * 5);
            let acts = engine.tick(&c, now, &[], &mut None, &monitors);
            apply_all(&mut monitors, &acts);
            sent.extend(acts.into_iter().map(|a| (now.unix, a)));
        }
        let fade: Vec<i64> = sent
            .iter()
            .filter(|(t, _)| *t < at(18, 10, 0).unix)
            .map(|(t, _)| *t)
            .collect();
        assert!(fade.len() > 10, "{fade:?}");
        assert!(fade.windows(2).all(|w| w[1] - w[0] >= 30), "{fade:?}");
        assert_eq!(monitors[0].brightness.unwrap().current, 40);
        assert_eq!(monitors[0].contrast.unwrap().current, 45);
    }

    #[test]
    fn idempotent_once_the_state_matches() {
        let c = config();
        let mut monitors = MockDisplays::two_monitors().monitor_list();
        let mut engine = Engine::new();
        let first = engine.tick(&c, at(20, 0, 0), &[], &mut None, &monitors);
        assert!(!first.is_empty());
        apply_all(&mut monitors, &first);
        assert_eq!(
            engine.tick(&c, at(20, 0, 0), &[], &mut None, &monitors),
            Vec::new()
        );
    }

    #[test]
    fn a_monitor_without_ddc_keeps_its_brightness_but_takes_refresh() {
        let mut c = config();
        let mut p = preset("g", "game.exe", 100);
        p.look.refresh.insert(tuf(), 144);
        c.presets.push(p);
        let mut monitors = MockDisplays::two_monitors().monitor_list();
        monitors[0].ddc = DdcSupport::No("off in the monitor menu".into());
        let a = Engine::new().tick(
            &c,
            at(12, 0, 0),
            &[AppKey::new("game.exe")],
            &mut None,
            &monitors,
        );
        assert_eq!(
            a,
            vec![Action::SetRefresh {
                monitor: tuf(),
                hz: 144
            }]
        );
    }

    #[test]
    fn sun_points_need_a_location() {
        let mut c = config();
        c.schedule.points = vec![
            point(TimeSpec::Sunrise(0), 80),
            point(TimeSpec::Sunset(-30), 30),
        ];
        assert_eq!(desired(&c, at(12, 0, 0), &[], None), Look::default());
        c.location = Some(Location {
            lat: 21.03,
            lon: 105.85,
            label: "Hanoi".into(),
        });
        // Sunrise 05:16, sunset 18:41 on that day.
        let get = |now| level(&desired(&c, now, &[], None), &tuf());
        assert_eq!(get(at(12, 0, 0)), Some(80));
        assert_eq!(get(at(18, 30, 0)), Some(30));
    }

    /// Ticks every 30 s over `[18:00, 18:10]`, applying everything; returns the TUF brightness
    /// after each tick.
    fn run_fade(
        engine: &mut Engine,
        c: &Config,
        slot: &mut Option<ManualOverride>,
        monitors: &mut [Monitor],
    ) -> Vec<u16> {
        (0..=20)
            .map(|step| {
                let acts = engine.tick(c, at(18, 0, step * 30), &[], slot, monitors);
                apply_all(monitors, &acts);
                monitors[0].brightness.unwrap().current
            })
            .collect()
    }

    fn set_tuf(monitors: &mut [Monitor], v: u16) {
        monitors[0].brightness = Some(Vcp {
            current: v,
            max: 100,
        });
    }

    #[test]
    fn a_fade_starts_from_the_manual_level_without_jumping_back() {
        let c = config();
        let mut monitors = MockDisplays::two_monitors().monitor_list();
        set_tuf(&mut monitors, 55);
        let mut slot = Some(manual(55, at(12, 0, 0)));
        let mut engine = Engine::new();
        assert!(
            engine
                .tick(&c, at(17, 59, 0), &[], &mut slot, &monitors)
                .is_empty()
        );
        let seen = run_fade(&mut engine, &c, &mut slot, &mut monitors);
        assert_eq!(seen[0], 55);
        assert!(seen.windows(2).all(|w| w[1] <= w[0]), "{seen:?}");
        assert!(seen[10] < 55 && seen[10] > 40, "{seen:?}");
        assert_eq!(seen[20], 40);
    }

    #[test]
    fn a_fade_also_starts_from_a_hand_set_level_when_the_points_agree() {
        let mut c = config();
        c.schedule.points[0].levels = brightness(tuf(), 40);
        let mut monitors = MockDisplays::two_monitors().monitor_list();
        set_tuf(&mut monitors, 55);
        let seen = run_fade(&mut Engine::new(), &c, &mut None, &mut monitors);
        assert_eq!((seen[0], seen[20]), (55, 40));
        assert!(seen.windows(2).all(|w| w[1] <= w[0]), "{seen:?}");
    }

    #[test]
    fn a_monitor_already_at_the_new_level_stays_there() {
        let c = config();
        let mut monitors = MockDisplays::two_monitors().monitor_list();
        set_tuf(&mut monitors, 40);
        let mut slot = Some(manual(40, at(12, 0, 0)));
        let mut engine = Engine::new();
        engine.tick(&c, at(17, 59, 0), &[], &mut slot, &monitors);
        let seen = run_fade(&mut engine, &c, &mut slot, &mut monitors);
        assert_eq!(seen, vec![40; 21]);
    }

    #[test]
    fn a_fade_with_an_unknown_start_uses_the_previous_point() {
        let c = config();
        let mut monitors = MockDisplays::two_monitors().monitor_list();
        let mut engine = Engine::new();
        monitors[0].brightness = None;
        assert!(
            engine
                .tick(&c, at(18, 0, 0), &[], &mut None, &monitors)
                .iter()
                .all(|a| !matches!(a, Action::SetVcp { monitor, .. } if *monitor == tuf()))
        );
        set_tuf(&mut monitors, 20);
        let acts = engine.tick(&c, at(18, 5, 0), &[], &mut None, &monitors);
        apply_all(&mut monitors, &acts);
        // Halfway from 80 to 40.
        assert_eq!(monitors[0].brightness.unwrap().current, 60);
    }

    #[test]
    fn a_preset_ending_mid_fade_fades_on_from_its_own_level() {
        let mut c = config();
        c.presets.push(preset("g", "game.exe", 100));
        let mut monitors = MockDisplays::two_monitors().monitor_list();
        let mut engine = Engine::new();
        let running = [AppKey::new("game.exe")];
        let a = engine.tick(&c, at(17, 59, 0), &running, &mut None, &monitors);
        apply_all(&mut monitors, &a);
        let a = engine.tick(&c, at(18, 5, 0), &[], &mut None, &monitors);
        assert_eq!(a, Vec::new(), "no jump to the point's curve");
        let a = engine.tick(&c, at(18, 7, 30), &[], &mut None, &monitors);
        apply_all(&mut monitors, &a);
        assert_eq!(monitors[0].brightness.unwrap().current, 70);
        let a = engine.tick(&c, at(18, 10, 0), &[], &mut None, &monitors);
        apply_all(&mut monitors, &a);
        assert_eq!(monitors[0].brightness.unwrap().current, 40);
    }

    #[test]
    fn a_failed_send_comes_again_from_the_engine_on_the_next_tick() {
        let c = config();
        let mut displays = MockDisplays::two_monitors();
        displays.failing_values = vec![40];
        let monitors = displays.monitor_list();
        let mut engine = Engine::new();
        let mut throttle = Throttle::default();
        let first = engine.tick(&c, at(20, 0, 0), &[], &mut None, &monitors);
        for a in &first {
            let Action::SetVcp {
                monitor,
                code,
                value,
            } = a
            else {
                panic!("{a:?}");
            };
            throttle.push(monitor, *code, *value);
        }
        for command in throttle.due(Duration::ZERO) {
            assert!(
                displays
                    .set_vcp(&command.monitor, command.code, command.value)
                    .is_err()
            );
        }
        // The throttle forgets it; the known state did not change, so the engine asks again.
        assert!(throttle.is_empty());
        assert!(throttle.due(Duration::from_secs(1)).is_empty());
        let again = engine.tick(&c, at(20, 0, 1), &[], &mut None, &displays.monitor_list());
        assert_eq!(again, first);
    }

    #[test]
    fn a_failed_restore_comes_again() {
        let mut p = preset("g", "game.exe", 100);
        p.look.refresh.insert(tuf(), 144);
        p.look.hdr.insert(tuf(), true);
        let c = Config {
            presets: vec![p],
            ..Config::default()
        };
        let mut monitors = MockDisplays::two_monitors().monitor_list();
        let mut engine = Engine::new();
        let running = [AppKey::new("game.exe")];
        let a = engine.tick(&c, at(12, 0, 0), &running, &mut None, &monitors);
        apply_all(&mut monitors, &a);
        let first = engine.tick(&c, at(13, 0, 0), &[], &mut None, &monitors);
        assert_eq!(first.len(), 3, "{first:?}");
        // Nothing was applied: all three are still wanted.
        let again = engine.tick(&c, at(13, 0, 1), &[], &mut None, &monitors);
        assert_eq!(again, first);
        apply_all(&mut monitors, &again);
        let after = engine.tick(&c, at(13, 0, 2), &[], &mut None, &monitors);
        assert_eq!(after, Vec::new());
        assert_eq!(engine.restore_points(), &Look::default());
    }

    #[test]
    fn a_maximum_of_zero_is_never_written_or_remembered() {
        let mut c = config();
        c.presets.push(preset("g", "game.exe", 100));
        let mut monitors = MockDisplays::two_monitors().monitor_list();
        monitors[0].brightness = Some(Vcp { current: 0, max: 0 });
        let mut engine = Engine::new();
        let running = [AppKey::new("game.exe")];
        for (now, apps) in [
            (at(17, 0, 0), &running[..]),
            (at(18, 5, 0), &[][..]),
            (at(20, 0, 0), &[][..]),
        ] {
            let acts = engine.tick(&c, now, apps, &mut None, &monitors);
            assert_eq!(acts, Vec::new());
        }
        assert_eq!(engine.restore_points(), &Look::default());
    }
}
