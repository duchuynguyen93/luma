//! Monitors: DDC/CI, identity, refresh rate, HDR and power. The real implementation is Windows
//! only; the logic that needs no OS call lives in [`common`] so it is tested everywhere.

use luma_core::mock::MockDisplays;
use luma_core::{BackendError, Monitor, MonitorKey, Vcp};

pub mod common;
pub use common::CallStats;

#[cfg(windows)]
mod native;
#[cfg(windows)]
pub use native::WinDisplays;

#[cfg(not(windows))]
mod unported;
#[cfg(not(windows))]
pub use unported::WinDisplays;

/// All calls are blocking; a DDC command takes tens of milliseconds, capabilities seconds. Never
/// call from a UI render.
pub trait Displays {
    /// Enumerates again and reads the current state of every monitor.
    fn monitors(&mut self) -> Result<Vec<Monitor>, BackendError>;
    fn get_vcp(&mut self, key: &MonitorKey, code: u8) -> Result<Vcp, BackendError>;
    fn set_vcp(&mut self, key: &MonitorKey, code: u8, value: u16) -> Result<(), BackendError>;
    /// The raw MCCS capabilities string.
    fn capabilities(&mut self, key: &MonitorKey) -> Result<String, BackendError>;
    fn set_refresh(&mut self, key: &MonitorKey, hz: u32) -> Result<(), BackendError>;
    fn set_hdr(&mut self, key: &MonitorKey, on: bool) -> Result<(), BackendError>;
    fn power_all_off(&mut self) -> Result<(), BackendError>;

    /// Diagnostics: the `HMONITOR` value and GDI device name behind a monitor.
    fn os_handle(&mut self, _key: &MonitorKey) -> Option<(u64, String)> {
        None
    }

    /// Diagnostics: the raw EDID of a monitor, as read by the last enumeration.
    fn edid(&mut self, _key: &MonitorKey) -> Option<Vec<u8>> {
        None
    }

    /// Diagnostics: attempts and time of the last DDC call, successful or not.
    fn last_call(&self) -> Option<CallStats> {
        None
    }
}

impl Displays for MockDisplays {
    fn monitors(&mut self) -> Result<Vec<Monitor>, BackendError> {
        Ok(self.monitor_list())
    }
    fn get_vcp(&mut self, key: &MonitorKey, code: u8) -> Result<Vcp, BackendError> {
        Self::get_vcp(self, key, code)
    }
    fn set_vcp(&mut self, key: &MonitorKey, code: u8, value: u16) -> Result<(), BackendError> {
        Self::set_vcp(self, key, code, value)
    }
    fn capabilities(&mut self, key: &MonitorKey) -> Result<String, BackendError> {
        Self::capabilities(self, key)
    }
    fn set_refresh(&mut self, key: &MonitorKey, hz: u32) -> Result<(), BackendError> {
        Self::set_refresh(self, key, hz)
    }
    fn set_hdr(&mut self, key: &MonitorKey, on: bool) -> Result<(), BackendError> {
        Self::set_hdr(self, key, on)
    }
    fn power_all_off(&mut self) -> Result<(), BackendError> {
        self.all_off = true;
        Ok(())
    }
}
