//! luma-core: model, priority engine, schedule and sun times, MCCS parser, throttle, JSON store
//! and the mock backend.
//!
//! No OS calls, no GPUI. Everything that touches Windows lives in `luma-platform`.

pub mod capabilities;
pub mod edid;
pub mod engine;
pub mod error;
pub mod mock;
pub mod model;
pub mod restore;
pub mod schedule;
pub mod store;
pub mod sun;
pub mod throttle;

pub use capabilities::Capabilities;
pub use edid::Edid;
pub use engine::{Action, Engine, ManualOverride, RunningApps, desired};
pub use error::BackendError;
pub use model::{
    AppKey, Config, DdcSupport, Effects, InputSource, Levels, Location, Look, Monitor, MonitorKey,
    MotionPref, Preset, ProcInfo, Rect, Schedule, SchedulePoint, TimeSpec, Vcp, vcp,
};
pub use restore::{HdrPoints, HdrStateFile};
pub use store::{Store, StoreError};
pub use throttle::Throttle;
