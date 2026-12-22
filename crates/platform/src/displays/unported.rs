//! Stand-in for systems other than Windows: every call is `Unsupported`.

use luma_core::{BackendError, Monitor, MonitorKey, Vcp};

use super::Displays;

#[derive(Debug, Default)]
pub struct WinDisplays;

impl WinDisplays {
    pub fn new() -> Self {
        Self
    }
}

impl Displays for WinDisplays {
    fn monitors(&mut self) -> Result<Vec<Monitor>, BackendError> {
        Err(BackendError::Unsupported)
    }
    fn get_vcp(&mut self, _key: &MonitorKey, _code: u8) -> Result<Vcp, BackendError> {
        Err(BackendError::Unsupported)
    }
    fn set_vcp(&mut self, _key: &MonitorKey, _code: u8, _value: u16) -> Result<(), BackendError> {
        Err(BackendError::Unsupported)
    }
    fn capabilities(&mut self, _key: &MonitorKey) -> Result<String, BackendError> {
        Err(BackendError::Unsupported)
    }
    fn set_refresh(&mut self, _key: &MonitorKey, _hz: u32) -> Result<(), BackendError> {
        Err(BackendError::Unsupported)
    }
    fn set_hdr(&mut self, _key: &MonitorKey, _on: bool) -> Result<(), BackendError> {
        Err(BackendError::Unsupported)
    }
    fn power_all_off(&mut self) -> Result<(), BackendError> {
        Err(BackendError::Unsupported)
    }
}
