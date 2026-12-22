//! Windows: DDC/CI through dxva2, identity through DisplayConfig, modes through GDI.
//!
//! Physical-monitor handles are owned by [`Physical`] and destroyed exactly once, when it drops.

use std::collections::HashMap;

use luma_core::capabilities::parse;
use luma_core::{BackendError, DdcSupport, Monitor, MonitorKey, Rect, Vcp, edid, vcp};
use windows::Win32::Devices::Display::{
    CapabilitiesRequestAndCapabilitiesReply, DISPLAYCONFIG_DEVICE_INFO_GET_ADVANCED_COLOR_INFO,
    DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME, DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME,
    DISPLAYCONFIG_DEVICE_INFO_HEADER, DISPLAYCONFIG_DEVICE_INFO_SET_ADVANCED_COLOR_STATE,
    DISPLAYCONFIG_DEVICE_INFO_TYPE, DISPLAYCONFIG_GET_ADVANCED_COLOR_INFO, DISPLAYCONFIG_MODE_INFO,
    DISPLAYCONFIG_PATH_INFO, DISPLAYCONFIG_SET_ADVANCED_COLOR_STATE,
    DISPLAYCONFIG_SOURCE_DEVICE_NAME, DISPLAYCONFIG_TARGET_DEVICE_NAME, DestroyPhysicalMonitors,
    DisplayConfigGetDeviceInfo, DisplayConfigSetDeviceInfo, GetCapabilitiesStringLength,
    GetDisplayConfigBufferSizes, GetNumberOfPhysicalMonitorsFromHMONITOR,
    GetPhysicalMonitorsFromHMONITOR, GetVCPFeatureAndVCPFeatureReply, PHYSICAL_MONITOR,
    QDC_ONLY_ACTIVE_PATHS, QueryDisplayConfig, SetVCPFeature,
};
use windows::Win32::Foundation::{
    ERROR_INSUFFICIENT_BUFFER, ERROR_SUCCESS, GetLastError, HANDLE, LPARAM, LUID, RECT, WPARAM,
};
use windows::Win32::Graphics::Gdi::{
    CDS_TEST, CDS_TYPE, ChangeDisplaySettingsExW, DEVMODEW, DISP_CHANGE_SUCCESSFUL,
    DM_DISPLAYFREQUENCY, DM_PELSHEIGHT, DM_PELSWIDTH, ENUM_CURRENT_SETTINGS,
    ENUM_DISPLAY_SETTINGS_FLAGS, ENUM_DISPLAY_SETTINGS_MODE, EnumDisplayMonitors,
    EnumDisplaySettingsExW, GetMonitorInfoW, HDC, HMONITOR, MONITORINFO, MONITORINFOEXW,
};
use windows::Win32::System::Registry::{HKEY_LOCAL_MACHINE, RRF_RT_REG_BINARY, RegGetValueW};
use windows::Win32::UI::WindowsAndMessaging::{
    HWND_BROADCAST, PostMessageW, SC_MONITORPOWER, WM_SYSCOMMAND,
};
use windows::core::{BOOL, HSTRING, w};

use super::Displays;
use super::common::{CallStats, edid_registry_key, from_wide, join_displays, refresh_rates, retry};

/// Room for a base block and seven extensions; longer EDIDs are not read.
const MAX_EDID: usize = 8 * edid::BLOCK;

/// Longest capabilities string we accept (real ones are below 4 KiB).
const MAX_CAPS: u32 = 16 * 1024;

/// The physical monitors of one `HMONITOR`.
struct Physical(Vec<PHYSICAL_MONITOR>);

impl Drop for Physical {
    fn drop(&mut self) {
        // SAFETY: the array was filled by `GetPhysicalMonitorsFromHMONITOR`, is non-empty, and
        // this is the only place that destroys it.
        if let Err(e) = unsafe { DestroyPhysicalMonitors(&self.0) } {
            log::warn!("DestroyPhysicalMonitors failed: {e}");
        }
    }
}

/// A DisplayConfig target.
struct Path {
    gdi_name: String,
    device_path: String,
    friendly_name: String,
    adapter: LUID,
    target_id: u32,
}

struct Entry {
    key: MonitorKey,
    name: String,
    hmonitor: u64,
    gdi_name: String,
    /// The error when Windows gave no physical monitor: listed anyway, without DDC.
    handle: Result<HANDLE, BackendError>,
    /// Adapter and target id, for HDR.
    target: Option<(LUID, u32)>,
    /// Raw EDID from the registry.
    edid: Option<Vec<u8>>,
}

#[derive(Default)]
pub struct WinDisplays {
    /// Declared before `physical`: entries borrow those handles.
    entries: Vec<Entry>,
    physical: Vec<Physical>,
    capabilities: HashMap<MonitorKey, Result<String, BackendError>>,
    last: Option<CallStats>,
}

fn last_error(what: &str) -> BackendError {
    // SAFETY: reads the calling thread's last-error value; no preconditions.
    let code = unsafe { GetLastError() };
    BackendError::failed(what, Some(code.0))
}

fn os_error(what: &str, e: &windows::core::Error) -> BackendError {
    BackendError::failed(what, Some(e.code().0 as u32))
}

fn status(what: &str, code: i32) -> Result<(), BackendError> {
    if code == 0 {
        Ok(())
    } else {
        Err(BackendError::failed(what, Some(code as u32)))
    }
}

/// Every DDC call goes through here: retried, timed and logged.
fn ddc<T>(
    what: &str,
    op: impl FnMut() -> Result<T, BackendError>,
) -> (Result<T, BackendError>, CallStats) {
    let (result, stats) = retry(std::thread::sleep, op);
    match &result {
        Ok(_) => log::debug!(
            "{what}: {:?} in {} attempt(s)",
            stats.elapsed,
            stats.attempts
        ),
        Err(e) => log::warn!(
            "{what}: {e} after {} attempts, {:?}",
            stats.attempts,
            stats.elapsed
        ),
    }
    (result, stats)
}

fn header(
    kind: DISPLAYCONFIG_DEVICE_INFO_TYPE,
    size: usize,
    adapter: LUID,
    id: u32,
) -> DISPLAYCONFIG_DEVICE_INFO_HEADER {
    DISPLAYCONFIG_DEVICE_INFO_HEADER {
        r#type: kind,
        size: size as u32,
        adapterId: adapter,
        id,
    }
}

fn active_paths() -> Result<Vec<DISPLAYCONFIG_PATH_INFO>, BackendError> {
    // The configuration can change between the two calls; try a few times.
    for _ in 0..5 {
        let (mut path_count, mut mode_count) = (0u32, 0u32);
        // SAFETY: both pointers are valid `u32`s.
        let code = unsafe {
            GetDisplayConfigBufferSizes(QDC_ONLY_ACTIVE_PATHS, &mut path_count, &mut mode_count)
        };
        status("GetDisplayConfigBufferSizes", code.0 as i32)?;
        let mut paths = vec![DISPLAYCONFIG_PATH_INFO::default(); path_count as usize];
        let mut modes = vec![DISPLAYCONFIG_MODE_INFO::default(); mode_count as usize];
        // SAFETY: the arrays hold exactly the counts passed alongside them.
        let code = unsafe {
            QueryDisplayConfig(
                QDC_ONLY_ACTIVE_PATHS,
                &mut path_count,
                paths.as_mut_ptr(),
                &mut mode_count,
                modes.as_mut_ptr(),
                None,
            )
        };
        if code == ERROR_INSUFFICIENT_BUFFER {
            continue;
        }
        if code != ERROR_SUCCESS {
            return Err(BackendError::failed("QueryDisplayConfig", Some(code.0)));
        }
        paths.truncate(path_count as usize);
        return Ok(paths);
    }
    Err(BackendError::failed(
        "QueryDisplayConfig",
        Some(ERROR_INSUFFICIENT_BUFFER.0),
    ))
}

fn read_path(p: &DISPLAYCONFIG_PATH_INFO) -> Result<Path, BackendError> {
    let mut source = DISPLAYCONFIG_SOURCE_DEVICE_NAME {
        header: header(
            DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME,
            size_of::<DISPLAYCONFIG_SOURCE_DEVICE_NAME>(),
            p.sourceInfo.adapterId,
            p.sourceInfo.id,
        ),
        ..Default::default()
    };
    // SAFETY: the header carries the type and size of the struct it is the first field of.
    let code = unsafe { DisplayConfigGetDeviceInfo(&mut source.header) };
    status("DisplayConfigGetDeviceInfo(source name)", code)?;
    let mut target = DISPLAYCONFIG_TARGET_DEVICE_NAME {
        header: header(
            DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME,
            size_of::<DISPLAYCONFIG_TARGET_DEVICE_NAME>(),
            p.targetInfo.adapterId,
            p.targetInfo.id,
        ),
        ..Default::default()
    };
    // SAFETY: as above.
    let code = unsafe { DisplayConfigGetDeviceInfo(&mut target.header) };
    status("DisplayConfigGetDeviceInfo(target name)", code)?;
    Ok(Path {
        gdi_name: from_wide(&source.viewGdiDeviceName),
        device_path: from_wide(&target.monitorDevicePath),
        friendly_name: from_wide(&target.monitorFriendlyDeviceName),
        adapter: p.targetInfo.adapterId,
        target_id: p.targetInfo.id,
    })
}

unsafe extern "system" fn collect(
    monitor: HMONITOR,
    _dc: HDC,
    _rect: *mut RECT,
    data: LPARAM,
) -> BOOL {
    // SAFETY: `data` is the `Vec` passed by `hmonitors`, alive for the whole enumeration.
    let list = unsafe { &mut *(data.0 as *mut Vec<HMONITOR>) };
    list.push(monitor);
    BOOL(1)
}

fn hmonitors() -> Result<Vec<HMONITOR>, BackendError> {
    let mut list: Vec<HMONITOR> = Vec::new();
    let data = LPARAM(std::ptr::addr_of_mut!(list) as isize);
    // SAFETY: `collect` has the MONITORENUMPROC signature and `list` outlives the call.
    let ok = unsafe { EnumDisplayMonitors(None, None, Some(collect), data) };
    if !ok.as_bool() {
        return Err(last_error("EnumDisplayMonitors"));
    }
    Ok(list)
}

fn gdi_name(monitor: HMONITOR) -> Result<String, BackendError> {
    let mut info = MONITORINFOEXW::default();
    info.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
    let ptr = std::ptr::addr_of_mut!(info).cast::<MONITORINFO>();
    // SAFETY: `ptr` points to a `MONITORINFOEXW` whose `cbSize` says so.
    let ok = unsafe { GetMonitorInfoW(monitor, ptr) };
    if !ok.as_bool() {
        return Err(last_error("GetMonitorInfoW"));
    }
    Ok(from_wide(&info.szDevice))
}

fn physical_monitors(monitor: HMONITOR) -> Result<Physical, BackendError> {
    let mut count = 0u32;
    // SAFETY: `count` is a valid out pointer.
    unsafe { GetNumberOfPhysicalMonitorsFromHMONITOR(monitor, &mut count) }
        .map_err(|e| os_error("GetNumberOfPhysicalMonitorsFromHMONITOR", &e))?;
    if count == 0 {
        return Err(BackendError::NotFound("physical monitor".into()));
    }
    let mut list = vec![PHYSICAL_MONITOR::default(); count as usize];
    // SAFETY: the slice has the length Windows just asked for.
    unsafe { GetPhysicalMonitorsFromHMONITOR(monitor, &mut list) }
        .map_err(|e| os_error("GetPhysicalMonitorsFromHMONITOR", &e))?;
    Ok(Physical(list))
}

/// The EDID Windows stored for a monitor, read-only. `None` when there is none to read.
fn read_edid(device_path: &str) -> Option<Vec<u8>> {
    let key = HSTRING::from(edid_registry_key(device_path)?);
    let mut buf = vec![0u8; MAX_EDID];
    let mut len = buf.len() as u32;
    // SAFETY: `key` lives through the call, the value name is a literal, and `len` is the size
    // of `buf`.
    let code = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            &key,
            w!("EDID"),
            RRF_RT_REG_BINARY,
            None,
            Some(buf.as_mut_ptr().cast()),
            Some(&mut len),
        )
    };
    if code != ERROR_SUCCESS {
        log::warn!("no EDID for {device_path} (error {})", code.0);
        return None;
    }
    buf.truncate(len as usize);
    Some(buf)
}

fn devmode(gdi_name: &str, mode: ENUM_DISPLAY_SETTINGS_MODE) -> Option<DEVMODEW> {
    let mut dm = DEVMODEW {
        dmSize: size_of::<DEVMODEW>() as u16,
        ..Default::default()
    };
    let name = HSTRING::from(gdi_name);
    // SAFETY: `name` lives through the call and `dm.dmSize` is set.
    let ok =
        unsafe { EnumDisplaySettingsExW(&name, mode, &mut dm, ENUM_DISPLAY_SETTINGS_FLAGS(0)) };
    ok.as_bool().then_some(dm)
}

fn all_modes(gdi_name: &str) -> Vec<(u32, u32, u32)> {
    (0u32..)
        .map_while(|i| devmode(gdi_name, ENUM_DISPLAY_SETTINGS_MODE(i)))
        .map(|d| (d.dmPelsWidth, d.dmPelsHeight, d.dmDisplayFrequency))
        .collect()
}

/// Desktop rectangle (physical pixels) and current refresh rate.
fn current_mode(gdi_name: &str) -> (Rect, u32) {
    let Some(dm) = devmode(gdi_name, ENUM_CURRENT_SETTINGS) else {
        return (Rect::default(), 0);
    };
    // SAFETY: display devices fill the display variant of this union.
    let display = unsafe { dm.Anonymous1.Anonymous2 };
    let bounds = Rect {
        x: display.dmPosition.x,
        y: display.dmPosition.y,
        width: dm.dmPelsWidth as i32,
        height: dm.dmPelsHeight as i32,
    };
    (bounds, dm.dmDisplayFrequency)
}

/// `Some(enabled)` when the target can do HDR (advanced color).
fn hdr_state(adapter: LUID, target_id: u32) -> Option<bool> {
    let mut info = DISPLAYCONFIG_GET_ADVANCED_COLOR_INFO {
        header: header(
            DISPLAYCONFIG_DEVICE_INFO_GET_ADVANCED_COLOR_INFO,
            size_of::<DISPLAYCONFIG_GET_ADVANCED_COLOR_INFO>(),
            adapter,
            target_id,
        ),
        ..Default::default()
    };
    // SAFETY: the header carries the type and size of the struct it is the first field of.
    let code = unsafe { DisplayConfigGetDeviceInfo(&mut info.header) };
    if code != 0 {
        log::warn!("advanced color info failed (error 0x{:08X})", code as u32);
        return None;
    }
    // SAFETY: every bit pattern of the union is a valid `u32`.
    let bits = unsafe { info.Anonymous.value };
    // Bits: 0 supported, 1 enabled, 2 wide color enforced, 3 force disabled.
    let usable = bits & 0b0001 != 0 && bits & 0b1000 == 0;
    usable.then_some(bits & 0b0010 != 0)
}

fn read_vcp(handle: HANDLE, code: u8) -> (Result<Vcp, BackendError>, CallStats) {
    ddc("GetVCPFeature", || {
        let (mut current, mut max) = (0u32, 0u32);
        // SAFETY: `handle` is a live physical-monitor handle; the out pointers are valid.
        let ok = unsafe {
            GetVCPFeatureAndVCPFeatureReply(handle, code, None, &mut current, Some(&mut max))
        };
        if ok == 0 {
            return Err(last_error("GetVCPFeatureAndVCPFeatureReply"));
        }
        let narrow = |v: u32| u16::try_from(v).unwrap_or(u16::MAX);
        Ok(Vcp {
            current: narrow(current),
            max: narrow(max),
        })
    })
}

fn read_capabilities(handle: HANDLE) -> (Result<String, BackendError>, CallStats) {
    ddc("capabilities", || {
        let mut len = 0u32;
        // SAFETY: `handle` is a live physical-monitor handle; `len` is a valid out pointer.
        if unsafe { GetCapabilitiesStringLength(handle, &mut len) } == 0 {
            return Err(last_error("GetCapabilitiesStringLength"));
        }
        if len == 0 || len > MAX_CAPS {
            return Err(BackendError::failed(
                format!("capabilities of length {len}"),
                None,
            ));
        }
        let mut buf = vec![0u8; len as usize];
        // SAFETY: the buffer has the length Windows just reported.
        if unsafe { CapabilitiesRequestAndCapabilitiesReply(handle, &mut buf) } == 0 {
            return Err(last_error("CapabilitiesRequestAndCapabilitiesReply"));
        }
        let end = buf.iter().position(|&b| b == 0).unwrap_or(buf.len());
        Ok(String::from_utf8_lossy(&buf[..end]).into_owned())
    })
}

impl WinDisplays {
    pub fn new() -> Self {
        Self::default()
    }

    /// Releases every handle and opens the monitors again.
    fn enumerate(&mut self) -> Result<(), BackendError> {
        self.entries.clear();
        self.physical.clear();
        // (HMONITOR, device name, index into `physical` or why there is none)
        let mut found = Vec::new();
        for monitor in hmonitors()? {
            let name = match gdi_name(monitor) {
                Ok(name) => name,
                Err(e) => {
                    log::warn!("HMONITOR 0x{:X} left out: {e}", monitor.0 as usize);
                    continue;
                }
            };
            let physical = match physical_monitors(monitor) {
                Ok(p) => {
                    self.physical.push(p);
                    Ok(self.physical.len() - 1)
                }
                Err(e) => {
                    log::warn!("{name}: {e}");
                    Err(e)
                }
            };
            found.push((monitor, name, physical));
        }
        // Without DisplayConfig the monitors are still listed, under fallback names and keys.
        let paths: Vec<Path> = active_paths()
            .unwrap_or_else(|e| {
                log::warn!("{e}");
                Vec::new()
            })
            .iter()
            .filter_map(|p| read_path(p).map_err(|e| log::warn!("{e}")).ok())
            .collect();
        let names: Vec<(String, usize)> = found
            .iter()
            .map(|(_, name, physical)| {
                let count = physical.as_ref().map_or(1, |&i| self.physical[i].0.len());
                (name.clone(), count)
            })
            .collect();
        let sources: Vec<String> = paths.iter().map(|p| p.gdi_name.clone()).collect();
        for (number, j) in join_displays(&names, &sources).into_iter().enumerate() {
            let (hmonitor, gdi, physical) = &found[j.monitor];
            let handle = physical.clone().map(|i| {
                let pm = self.physical[i].0[j.physical];
                // `PHYSICAL_MONITOR` is packed: copy the field out.
                pm.hPhysicalMonitor
            });
            let path = j.path.map(|i| &paths[i]);
            let key = match path {
                Some(p) if !p.device_path.is_empty() => MonitorKey::new(&p.device_path),
                _ => MonitorKey::new(&format!("{gdi}#{}", j.physical)),
            };
            let edid = path.and_then(|p| read_edid(&p.device_path));
            let name = match path {
                Some(p) if !p.friendly_name.is_empty() => p.friendly_name.clone(),
                _ => edid
                    .as_deref()
                    .and_then(edid::parse)
                    .and_then(|e| e.name)
                    .unwrap_or_else(|| format!("Display {}", number + 1)),
            };
            self.entries.push(Entry {
                key,
                name,
                hmonitor: hmonitor.0 as usize as u64,
                gdi_name: gdi.clone(),
                handle,
                target: path.map(|p| (p.adapter, p.target_id)),
                edid,
            });
        }
        Ok(())
    }

    fn entry(&mut self, key: &MonitorKey) -> Result<&Entry, BackendError> {
        if !self.entries.iter().any(|e| e.key == *key) {
            self.enumerate()?;
        }
        self.entries
            .iter()
            .find(|e| e.key == *key)
            .ok_or_else(|| BackendError::NotFound(key.to_string()))
    }

    /// Capabilities are slow to ask for: kept, errors included, until asked for explicitly.
    fn cached_capabilities(
        &mut self,
        key: &MonitorKey,
        handle: HANDLE,
    ) -> Result<String, BackendError> {
        if let Some(r) = self.capabilities.get(key) {
            return r.clone();
        }
        let (result, stats) = read_capabilities(handle);
        self.last = Some(stats);
        self.capabilities.insert(key.clone(), result.clone());
        result
    }
}

impl Displays for WinDisplays {
    fn monitors(&mut self) -> Result<Vec<Monitor>, BackendError> {
        self.enumerate()?;
        let found: Vec<_> = self
            .entries
            .iter()
            .map(|e| {
                (
                    e.key.clone(),
                    e.name.clone(),
                    e.handle.clone(),
                    e.gdi_name.clone(),
                    e.target,
                    e.edid
                        .as_deref()
                        .and_then(edid::parse)
                        .and_then(|e| e.size_mm),
                )
            })
            .collect();
        let mut out = Vec::new();
        for (key, name, handle, gdi, target, size_mm) in found {
            let mut inputs = Vec::new();
            let (mut brightness, mut contrast, mut input) = (None, None, None);
            let support = match handle {
                Err(e) => DdcSupport::No(e.to_string()),
                Ok(handle) => {
                    let first = read_vcp(handle, vcp::BRIGHTNESS).0;
                    let caps = self.cached_capabilities(&key, handle);
                    let parsed = caps.as_ref().map(|c| parse(c)).unwrap_or_default();
                    let support = match &first {
                        Err(e) if parsed.vcp.is_empty() => DdcSupport::No(e.to_string()),
                        _ => DdcSupport::Yes,
                    };
                    brightness = first.ok();
                    if support == DdcSupport::Yes {
                        contrast = read_vcp(handle, vcp::CONTRAST).0.ok();
                        input = read_vcp(handle, vcp::INPUT_SOURCE).0.ok();
                    }
                    inputs = parsed.inputs();
                    support
                }
            };
            let (bounds, refresh) = current_mode(&gdi);
            let refresh_modes =
                refresh_rates(&all_modes(&gdi), bounds.width as u32, bounds.height as u32);
            out.push(Monitor {
                key,
                name,
                nickname: None,
                ddc: support,
                brightness,
                contrast,
                inputs,
                // Some monitors put junk in the high byte.
                current_input: input.map(|v| (v.current & 0xFF) as u8),
                refresh_modes,
                refresh,
                hdr: target.and_then(|(a, id)| hdr_state(a, id)),
                bounds,
                size_mm,
            });
        }
        out.sort_by_key(|m| (m.bounds.x, m.bounds.y));
        Ok(out)
    }

    fn get_vcp(&mut self, key: &MonitorKey, code: u8) -> Result<Vcp, BackendError> {
        let handle = self.entry(key)?.handle.clone()?;
        let (result, stats) = read_vcp(handle, code);
        self.last = Some(stats);
        result
    }

    fn set_vcp(&mut self, key: &MonitorKey, code: u8, value: u16) -> Result<(), BackendError> {
        let handle = self.entry(key)?.handle.clone()?;
        let (result, stats) = ddc("SetVCPFeature", || {
            // SAFETY: `handle` is a live physical-monitor handle.
            if unsafe { SetVCPFeature(handle, code, u32::from(value)) } == 0 {
                return Err(last_error("SetVCPFeature"));
            }
            Ok(())
        });
        self.last = Some(stats);
        result
    }

    fn capabilities(&mut self, key: &MonitorKey) -> Result<String, BackendError> {
        let handle = self.entry(key)?.handle.clone()?;
        if matches!(self.capabilities.get(key), Some(Err(_))) {
            self.capabilities.remove(key);
        }
        self.cached_capabilities(key, handle)
    }

    fn set_refresh(&mut self, key: &MonitorKey, hz: u32) -> Result<(), BackendError> {
        let gdi = self.entry(key)?.gdi_name.clone();
        let mut dm = devmode(&gdi, ENUM_CURRENT_SETTINGS)
            .ok_or_else(|| last_error("EnumDisplaySettingsExW"))?;
        dm.dmDisplayFrequency = hz;
        // Resolution stays: it is passed along unchanged.
        dm.dmFields = DM_DISPLAYFREQUENCY | DM_PELSWIDTH | DM_PELSHEIGHT;
        let name = HSTRING::from(gdi.as_str());
        // Test first, then apply for this session only (not written to the registry), so a crash
        // never leaves a game's rate behind after a reboot.
        for flags in [CDS_TEST, CDS_TYPE(0)] {
            // SAFETY: `name` and `dm` live through the call.
            let r = unsafe { ChangeDisplaySettingsExW(&name, Some(&dm), None, flags, None) };
            if r != DISP_CHANGE_SUCCESSFUL {
                return Err(BackendError::failed(
                    format!("ChangeDisplaySettingsExW({hz} Hz)"),
                    Some(r.0 as u32),
                ));
            }
        }
        Ok(())
    }

    fn set_hdr(&mut self, key: &MonitorKey, on: bool) -> Result<(), BackendError> {
        let (adapter, id) = self
            .entry(key)?
            .target
            .ok_or_else(|| BackendError::NotFound("DisplayConfig target".into()))?;
        let mut packet = DISPLAYCONFIG_SET_ADVANCED_COLOR_STATE {
            header: header(
                DISPLAYCONFIG_DEVICE_INFO_SET_ADVANCED_COLOR_STATE,
                size_of::<DISPLAYCONFIG_SET_ADVANCED_COLOR_STATE>(),
                adapter,
                id,
            ),
            ..Default::default()
        };
        // Bit 0 = enableAdvancedColor.
        packet.Anonymous.value = u32::from(on);
        // SAFETY: the header carries the type and size of the struct it is the first field of.
        let code = unsafe { DisplayConfigSetDeviceInfo(&packet.header) };
        status("DisplayConfigSetDeviceInfo(advanced color)", code)
    }

    fn power_all_off(&mut self) -> Result<(), BackendError> {
        // Posted, not sent: a broadcast `SendMessage` blocks on any hung window.
        // SAFETY: broadcast of a system command with value parameters only; 2 = power off.
        unsafe {
            PostMessageW(
                Some(HWND_BROADCAST),
                WM_SYSCOMMAND,
                WPARAM(SC_MONITORPOWER as usize),
                LPARAM(2),
            )
        }
        .map_err(|e| os_error("PostMessageW(monitor power)", &e))
    }

    fn os_handle(&mut self, key: &MonitorKey) -> Option<(u64, String)> {
        let e = self.entry(key).ok()?;
        Some((e.hmonitor, e.gdi_name.clone()))
    }

    fn edid(&mut self, key: &MonitorKey) -> Option<Vec<u8>> {
        self.entry(key).ok()?.edid.clone()
    }

    fn last_call(&self) -> Option<CallStats> {
        self.last
    }
}
