//! Data model (plan section 3).

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::error::BackendError;

/// VCP codes Luma uses (MCCS).
pub mod vcp {
    pub const BRIGHTNESS: u8 = 0x10;
    pub const CONTRAST: u8 = 0x12;
    pub const INPUT_SOURCE: u8 = 0x60;
    pub const POWER_MODE: u8 = 0xD6;
    /// Values of [`POWER_MODE`].
    pub const POWER_ON: u16 = 0x01;
    pub const POWER_OFF: u16 = 0x04;
}

macro_rules! lower_key {
    ($(#[$doc:meta])* $name:ident) => {
        $(#[$doc])*
        #[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
        #[serde(from = "String", into = "String")]
        pub struct $name(String);

        impl $name {
            pub fn new(s: &str) -> Self {
                Self(s.trim().to_lowercase())
            }

            pub fn as_str(&self) -> &str {
                &self.0
            }
        }

        impl From<String> for $name {
            fn from(s: String) -> Self {
                Self::new(&s)
            }
        }

        impl From<$name> for String {
            fn from(k: $name) -> Self {
                k.0
            }
        }

        impl std::fmt::Display for $name {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str(&self.0)
            }
        }
    };
}

lower_key!(
    /// `monitorDevicePath`, lower-case. Stable across reboots; the key of every stored setting.
    MonitorKey
);
lower_key!(
    /// Lower-case exe file name, e.g. `genshinimpact.exe`.
    AppKey
);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProcInfo {
    pub pid: u32,
    pub app: AppKey,
}

/// Position and size on the Windows desktop, in pixels (y grows downwards).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

/// One VCP value as the monitor reports it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Vcp {
    pub current: u16,
    pub max: u16,
}

impl Vcp {
    /// `current * 100 / max`, rounded; 0 when the monitor reports no maximum.
    pub fn percent(self) -> u8 {
        if self.max == 0 {
            return 0;
        }
        let max = u32::from(self.max);
        ((u32::from(self.current).min(max) * 100 + max / 2) / max) as u8
    }

    /// The raw value for `percent` of this control, rounded. An error when the monitor reports a
    /// maximum of 0 (not supported, or a bad reply): any percent would become 0, a dark screen.
    pub fn raw_from_percent(self, percent: u8) -> Result<u16, BackendError> {
        if self.max == 0 {
            return Err(BackendError::failed(
                "monitor reports a maximum of 0 (not supported or bad data): converting a percent",
                None,
            ));
        }
        Ok(((u32::from(percent.min(100)) * u32::from(self.max) + 50) / 100) as u16)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DdcSupport {
    Yes,
    /// With the reason, for the UI and the probe.
    No(String),
    Unknown,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InputSource {
    pub value: u8,
    pub name: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Monitor {
    pub key: MonitorKey,
    pub name: String,
    pub nickname: Option<String>,
    pub ddc: DdcSupport,
    pub brightness: Option<Vcp>,
    pub contrast: Option<Vcp>,
    pub inputs: Vec<InputSource>,
    pub current_input: Option<u8>,
    pub refresh_modes: Vec<u32>,
    pub refresh: u32,
    /// `None` when the monitor has no HDR.
    pub hdr: Option<bool>,
    /// Desktop position, used to build the 3D scene.
    pub bounds: Rect,
    /// Physical image size (width, height) in the panel's native orientation, from the EDID.
    pub size_mm: Option<(u16, u16)>,
}

impl Monitor {
    pub fn display_name(&self) -> &str {
        self.nickname.as_deref().unwrap_or(&self.name)
    }
}

/// Percentages; `None` means "do not touch".
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Levels {
    pub brightness: Option<u8>,
    pub contrast: Option<u8>,
}

impl Levels {
    pub fn is_empty(&self) -> bool {
        self.brightness.is_none() && self.contrast.is_none()
    }
}

/// What the monitors should look like. Anything absent is left alone.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Look {
    pub levels: BTreeMap<MonitorKey, Levels>,
    pub refresh: BTreeMap<MonitorKey, u32>,
    pub hdr: BTreeMap<MonitorKey, bool>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Preset {
    pub id: String,
    pub name: String,
    pub app: AppKey,
    pub look: Look,
    pub enabled: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum TimeSpec {
    /// Local wall-clock time.
    Fixed(u8, u8),
    /// Minutes after (negative: before) sunrise.
    Sunrise(i16),
    /// Minutes after (negative: before) sunset.
    Sunset(i16),
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SchedulePoint {
    pub at: TimeSpec,
    pub levels: BTreeMap<MonitorKey, Levels>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Schedule {
    pub enabled: bool,
    pub points: Vec<SchedulePoint>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Location {
    pub lat: f64,
    pub lon: f64,
    pub label: String,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum MotionPref {
    #[default]
    FollowWindows,
    On,
    Off,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Effects {
    pub three_d: bool,
    pub motion: MotionPref,
    pub osd: bool,
}

impl Default for Effects {
    fn default() -> Self {
        Self {
            three_d: true,
            motion: MotionPref::FollowWindows,
            osd: true,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub schedule: Schedule,
    pub presets: Vec<Preset>,
    pub location: Option<Location>,
    /// One slider drives every monitor.
    pub linked: bool,
    /// Action id to chord text ("Ctrl+Alt+Up").
    pub hotkeys: BTreeMap<String, String>,
    pub effects: Effects,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_are_lower_case() {
        assert_eq!(
            MonitorKey::new(r" \\?\DISPLAY#AUS ").as_str(),
            r"\\?\display#aus"
        );
        assert_eq!(AppKey::new("VLC.exe").as_str(), "vlc.exe");
    }

    #[test]
    fn percent_and_raw() {
        let v = Vcp {
            current: 127,
            max: 255,
        };
        assert_eq!(v.percent(), 50);
        assert_eq!(v.raw_from_percent(100), Ok(255));
        assert_eq!(v.raw_from_percent(50), Ok(128));
        assert!(Vcp { current: 5, max: 0 }.raw_from_percent(50).is_err());
        assert_eq!(Vcp { current: 5, max: 0 }.percent(), 0);
        assert_eq!(
            Vcp {
                current: 300,
                max: 100
            }
            .percent(),
            100
        );
    }
}
