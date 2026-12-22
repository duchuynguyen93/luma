//! Mock backend: two monitors like the author's desk (ASUS TUF 27" 1440p 200 Hz HDR and Hongxia
//! U250U-Pro 24" 480 Hz). The capabilities strings here are made up, not dumps.

use std::collections::BTreeMap;

use crate::capabilities::parse;
use crate::error::BackendError;
use crate::model::{DdcSupport, Monitor, MonitorKey, ProcInfo, Rect, Vcp, vcp};

pub const TUF: &str = r"\\?\display#aus27a1#mock&uid1";
pub const HONGXIA: &str = r"\\?\display#hxu250#mock&uid2";

const TUF_CAPS: &str =
    "(prot(monitor)type(LCD)model(TUF27-MOCK)vcp(10 12 60(0F 11 12) D6(01 04 05))mccs_ver(2.2))";
const HONGXIA_CAPS: &str =
    "(prot(monitor)type(LCD)model(U250U-MOCK)vcp(10 12 60(0F 10 11) D6(01 04))mccs_ver(2.1))";

/// Physical sizes of the mock monitors (27" and 24.5", 16:9), in
/// [`MockDisplays::monitor_list`] order.
pub const MOCK_SIZES: [(u16, u16); 2] = [(598, 336), (543, 302)];

#[derive(Clone, Debug, Default)]
pub struct MockDisplays {
    monitors: Vec<Monitor>,
    capabilities: BTreeMap<MonitorKey, String>,
    pub processes: Vec<ProcInfo>,
    /// Successful writes, in order.
    pub writes: Vec<(MonitorKey, u8, u16)>,
    /// Writes of these values fail (to test error paths).
    pub failing_values: Vec<u16>,
    pub all_off: bool,
}

fn monitor(
    key: &str,
    name: &str,
    caps: &str,
    bounds: Rect,
    size_mm: (u16, u16),
    modes: &[u32],
    hdr: Option<bool>,
) -> Monitor {
    Monitor {
        key: MonitorKey::new(key),
        name: name.to_string(),
        nickname: None,
        ddc: DdcSupport::Yes,
        brightness: Some(Vcp {
            current: 70,
            max: 100,
        }),
        contrast: Some(Vcp {
            current: 75,
            max: 100,
        }),
        inputs: parse(caps).inputs(),
        current_input: Some(0x0F),
        refresh_modes: modes.to_vec(),
        refresh: modes.last().copied().unwrap_or(60),
        hdr,
        bounds,
        size_mm: Some(size_mm),
    }
}

impl MockDisplays {
    pub fn two_monitors() -> Self {
        let monitors = vec![
            monitor(
                TUF,
                "ASUS TUF 27\" (mock)",
                TUF_CAPS,
                Rect {
                    x: 0,
                    y: 0,
                    width: 2560,
                    height: 1440,
                },
                MOCK_SIZES[0],
                &[60, 120, 144, 165, 200],
                Some(false),
            ),
            monitor(
                HONGXIA,
                "Hongxia U250U-Pro (mock)",
                HONGXIA_CAPS,
                Rect {
                    x: 2560,
                    y: 360,
                    width: 1920,
                    height: 1080,
                },
                MOCK_SIZES[1],
                &[60, 144, 240, 360, 480],
                None,
            ),
        ];
        let capabilities = BTreeMap::from([
            (MonitorKey::new(TUF), TUF_CAPS.to_string()),
            (MonitorKey::new(HONGXIA), HONGXIA_CAPS.to_string()),
        ]);
        Self {
            monitors,
            capabilities,
            ..Self::default()
        }
    }

    pub fn monitor_list(&self) -> Vec<Monitor> {
        self.monitors.clone()
    }

    pub fn monitor_mut(&mut self, key: &MonitorKey) -> Result<&mut Monitor, BackendError> {
        self.monitors
            .iter_mut()
            .find(|m| m.key == *key)
            .ok_or_else(|| BackendError::NotFound(key.to_string()))
    }

    pub fn get_vcp(&mut self, key: &MonitorKey, code: u8) -> Result<Vcp, BackendError> {
        let m = self.monitor_mut(key)?;
        let value = match code {
            vcp::BRIGHTNESS => m.brightness,
            vcp::CONTRAST => m.contrast,
            vcp::INPUT_SOURCE => m.current_input.map(|i| Vcp {
                current: u16::from(i),
                max: 0x12,
            }),
            _ => None,
        };
        value.ok_or_else(|| BackendError::failed("mock get_vcp", Some(0xC026_2582)))
    }

    pub fn set_vcp(&mut self, key: &MonitorKey, code: u8, value: u16) -> Result<(), BackendError> {
        if self.failing_values.contains(&value) {
            return Err(BackendError::failed("mock set_vcp", Some(0xC026_2582)));
        }
        let m = self.monitor_mut(key)?;
        match code {
            vcp::BRIGHTNESS => {
                m.brightness = m.brightness.map(|v| Vcp {
                    current: value,
                    ..v
                })
            }
            vcp::CONTRAST => {
                m.contrast = m.contrast.map(|v| Vcp {
                    current: value,
                    ..v
                })
            }
            vcp::INPUT_SOURCE => m.current_input = u8::try_from(value).ok(),
            _ => {}
        }
        self.writes.push((key.clone(), code, value));
        Ok(())
    }

    pub fn capabilities(&mut self, key: &MonitorKey) -> Result<String, BackendError> {
        self.capabilities
            .get(key)
            .cloned()
            .ok_or_else(|| BackendError::NotFound(key.to_string()))
    }

    pub fn set_refresh(&mut self, key: &MonitorKey, hz: u32) -> Result<(), BackendError> {
        let m = self.monitor_mut(key)?;
        if !m.refresh_modes.contains(&hz) {
            return Err(BackendError::NotFound(format!("{hz} Hz mode")));
        }
        m.refresh = hz;
        Ok(())
    }

    pub fn set_hdr(&mut self, key: &MonitorKey, on: bool) -> Result<(), BackendError> {
        let m = self.monitor_mut(key)?;
        if m.hdr.is_none() {
            return Err(BackendError::NotFound("HDR on this monitor".into()));
        }
        m.hdr = Some(on);
        Ok(())
    }
}
