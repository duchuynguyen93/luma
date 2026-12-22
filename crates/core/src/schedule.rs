//! Schedule points resolved to instants, and the level the schedule wants "now".
//!
//! Time is passed in as [`Now`] (instant plus UTC offset): nothing here reads the machine clock or
//! time zone.

use std::collections::BTreeMap;

use crate::model::{Config, Levels, MonitorKey, TimeSpec};
use crate::sun::sun_times;

/// A change between two points is spread over this long.
pub const FADE_SECS: i64 = 600;
/// The faded level only moves on these boundaries (at most one DDC command per step).
pub const FADE_STEP_SECS: i64 = 30;

const DAY: i64 = 86_400;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Now {
    /// Seconds since 1970-01-01 UTC.
    pub unix: i64,
    /// Local clock minus UTC, in minutes.
    pub utc_offset_min: i32,
}

impl Now {
    /// Days since 1970-01-01 of the local date.
    fn local_day(self) -> i64 {
        (self.unix + i64::from(self.utc_offset_min) * 60).div_euclid(DAY)
    }
}

/// Which of the two sliders.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Field {
    Brightness,
    Contrast,
}

impl Field {
    pub const ALL: [Self; 2] = [Self::Brightness, Self::Contrast];

    pub fn get(self, levels: &Levels) -> Option<u8> {
        match self {
            Self::Brightness => levels.brightness,
            Self::Contrast => levels.contrast,
        }
    }

    pub fn set(self, levels: &mut Levels, value: Option<u8>) {
        match self {
            Self::Brightness => levels.brightness = value,
            Self::Contrast => levels.contrast = value,
        }
    }

    pub fn code(self) -> u8 {
        match self {
            Self::Brightness => crate::model::vcp::BRIGHTNESS,
            Self::Contrast => crate::model::vcp::CONTRAST,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Scheduled {
    pub level: u8,
    /// Still between the previous level and the new one.
    pub fading: bool,
    /// Level of the previous point.
    pub from: u8,
    /// Level of the point in charge.
    pub to: u8,
    /// UTC instant of the point in charge.
    pub since: i64,
}

/// The level at `step` of `steps` on the way from `from` to `to`, to whole percents, rounding
/// half away from zero.
pub fn fade_level(from: u8, to: u8, step: i64, steps: i64) -> u8 {
    if step >= steps {
        return to;
    }
    let delta = (i64::from(to) - i64::from(from)) * step.max(0);
    let rounded = (delta.abs() * 2 + steps) / (steps * 2) * delta.signum();
    (i64::from(from) + rounded).clamp(0, 100) as u8
}

/// UTC instant of `at` on the local date `day`; `None` for sun times without a location or
/// during polar day/night.
fn instant(config: &Config, at: TimeSpec, day: i64, utc_offset_min: i32) -> Option<i64> {
    let local_min = match at {
        TimeSpec::Fixed(h, m) => f64::from(u16::from(h) * 60 + u16::from(m)),
        TimeSpec::Sunrise(off) | TimeSpec::Sunset(off) => {
            let loc = config.location.as_ref()?;
            let sun = sun_times(day, loc.lat, loc.lon, utc_offset_min);
            let base = if matches!(at, TimeSpec::Sunrise(_)) {
                sun.sunrise?
            } else {
                sun.sunset?
            };
            base.round() + f64::from(off)
        }
    };
    Some(day * DAY + local_min as i64 * 60 - i64::from(utc_offset_min) * 60)
}

/// Every point of the days `from..=to` (relative to today), sorted by instant.
fn occurrences(config: &Config, now: Now, from: i64, to: i64) -> Vec<(i64, usize)> {
    let today = now.local_day();
    let mut out: Vec<(i64, usize)> = (from..=to)
        .flat_map(|d| {
            config
                .schedule
                .points
                .iter()
                .enumerate()
                .filter_map(move |(i, p)| {
                    instant(config, p.at, today + d, now.utc_offset_min).map(|t| (t, i))
                })
        })
        .collect();
    out.sort_unstable();
    out
}

/// Whether a schedule point passed in `(since, now.unix]`.
pub fn point_passed(config: &Config, since: i64, now: Now) -> bool {
    config.schedule.enabled
        && occurrences(config, now, -2, 1)
            .iter()
            .any(|&(t, _)| t > since && t <= now.unix)
}

/// The next point after now.
pub fn next_point(config: &Config, now: Now) -> Option<(i64, usize)> {
    if !config.schedule.enabled {
        return None;
    }
    occurrences(config, now, -1, 2)
        .into_iter()
        .find(|&(t, _)| t > now.unix)
}

/// What the schedule wants right now for every monitor field some point mentions.
pub fn levels_at(config: &Config, now: Now) -> BTreeMap<(MonitorKey, Field), Scheduled> {
    let mut out = BTreeMap::new();
    if !config.schedule.enabled {
        return out;
    }
    // Points recur daily, so two days back always holds the current and the previous level.
    let past: Vec<(i64, usize)> = occurrences(config, now, -3, 1)
        .into_iter()
        .filter(|&(t, _)| t <= now.unix)
        .collect();
    let points = &config.schedule.points;
    let keys: std::collections::BTreeSet<&MonitorKey> =
        points.iter().flat_map(|p| p.levels.keys()).collect();
    for key in keys {
        for field in Field::ALL {
            let mut history = past.iter().rev().filter_map(|&(t, i)| {
                let level = field.get(points[i].levels.get(key)?)?;
                Some((t, level.min(100)))
            });
            let Some((since, to)) = history.next() else {
                continue;
            };
            let from = history.next().map_or(to, |(_, l)| l);
            let elapsed = now.unix - since;
            let fading = from != to && elapsed < FADE_SECS;
            let level = if fading {
                fade_level(
                    from,
                    to,
                    elapsed / FADE_STEP_SECS,
                    FADE_SECS / FADE_STEP_SECS,
                )
            } else {
                to
            };
            let scheduled = Scheduled {
                level,
                fading,
                from,
                to,
                since,
            };
            out.insert((key.clone(), field), scheduled);
        }
    }
    out
}
