//! The OS-independent parts of the Windows backend.

use std::time::{Duration, Instant};

/// Retries after a failed DDC call.
pub const RETRIES: u32 = 2;
pub const RETRY_DELAY: Duration = Duration::from_millis(50);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CallStats {
    pub attempts: u32,
    /// Including retries and the pauses between them.
    pub elapsed: Duration,
}

/// Runs `op` up to `1 + RETRIES` times.
pub fn retry<T, E>(
    mut sleep: impl FnMut(Duration),
    mut op: impl FnMut() -> Result<T, E>,
) -> (Result<T, E>, CallStats) {
    let start = Instant::now();
    let mut attempts = 1;
    let mut result = op();
    while result.is_err() && attempts <= RETRIES {
        sleep(RETRY_DELAY);
        attempts += 1;
        result = op();
    }
    let stats = CallStats {
        attempts,
        elapsed: start.elapsed(),
    };
    (result, stats)
}

/// One physical monitor of one `HMONITOR`, matched to its DisplayConfig path.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Joined {
    pub monitor: usize,
    pub physical: usize,
    pub path: Option<usize>,
}

/// Matches by GDI device name (`\\.\DISPLAY1`). `monitors` is (device name, number of physical
/// monitors) per `HMONITOR`; `paths` is the source device name per active path. In clone mode one
/// device name has several paths: they are taken in order.
pub fn join_displays(monitors: &[(String, usize)], paths: &[String]) -> Vec<Joined> {
    let mut out = Vec::new();
    for (monitor, (name, count)) in monitors.iter().enumerate() {
        let mut matching = paths
            .iter()
            .enumerate()
            .filter(|(_, p)| p.eq_ignore_ascii_case(name))
            .map(|(i, _)| i);
        for physical in 0..*count {
            out.push(Joined {
                monitor,
                physical,
                path: matching.next(),
            });
        }
    }
    out
}

/// Refresh rates offered at `width` x `height`, ascending. `modes` are (width, height, hz); rates
/// 0 and 1 mean "hardware default" and are left out.
pub fn refresh_rates(modes: &[(u32, u32, u32)], width: u32, height: u32) -> Vec<u32> {
    let mut out: Vec<u32> = modes
        .iter()
        .filter(|&&(w, h, hz)| w == width && h == height && hz > 1)
        .map(|&(_, _, hz)| hz)
        .collect();
    out.sort_unstable();
    out.dedup();
    out
}

/// The registry key (under `HKLM`) that holds a monitor's EDID, from its DisplayConfig
/// `monitorDevicePath`: `\\?\DISPLAY#<hardware id>#<instance>#{guid}`.
pub fn edid_registry_key(device_path: &str) -> Option<String> {
    let mut parts = device_path.split('#');
    let (class, hardware, instance) = (parts.next()?, parts.next()?, parts.next()?);
    let part_ok = |s: &str| !s.is_empty() && !s.contains('\\');
    let is_display = class.eq_ignore_ascii_case(r"\\?\DISPLAY");
    (is_display && part_ok(hardware) && part_ok(instance)).then(|| {
        format!(r"SYSTEM\CurrentControlSet\Enum\DISPLAY\{hardware}\{instance}\Device Parameters")
    })
}

/// Text of a NUL-terminated UTF-16 buffer.
pub fn from_wide(buf: &[u16]) -> String {
    let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..len])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retries_twice_with_a_pause() {
        let mut calls = 0;
        let mut slept = Vec::new();
        let (r, stats) = retry(
            |d| slept.push(d),
            || {
                calls += 1;
                Err::<(), u32>(calls)
            },
        );
        assert_eq!(r, Err(3));
        assert_eq!(stats.attempts, 3);
        assert_eq!(slept, vec![RETRY_DELAY; 2]);

        let mut calls = 0;
        let (r, stats) = retry(
            |_| {},
            || {
                calls += 1;
                if calls < 2 { Err(()) } else { Ok(calls) }
            },
        );
        assert_eq!(r, Ok(2));
        assert_eq!(stats.attempts, 2);
    }

    #[test]
    fn joins_by_device_name_including_clone_mode_and_unknown() {
        let monitors = vec![
            (r"\\.\DISPLAY2".to_string(), 1),
            (r"\\.\DISPLAY1".to_string(), 2),
            (r"\\.\DISPLAY9".to_string(), 1),
        ];
        let paths: Vec<String> = [r"\\.\DISPLAY1", r"\\.\display2", r"\\.\DISPLAY1"]
            .map(String::from)
            .to_vec();
        let got: Vec<(usize, usize, Option<usize>)> = join_displays(&monitors, &paths)
            .into_iter()
            .map(|j| (j.monitor, j.physical, j.path))
            .collect();
        assert_eq!(
            got,
            vec![
                (0, 0, Some(1)),
                (1, 0, Some(0)),
                (1, 1, Some(2)),
                (2, 0, None)
            ]
        );
    }

    #[test]
    fn refresh_rates_are_for_the_current_resolution_only() {
        let modes = [
            (2560, 1440, 200),
            (1920, 1080, 240),
            (2560, 1440, 60),
            (2560, 1440, 200),
            (2560, 1440, 1),
        ];
        assert_eq!(refresh_rates(&modes, 2560, 1440), vec![60, 200]);
    }

    #[test]
    fn edid_key_comes_from_the_device_path() {
        let path =
            r"\\?\DISPLAY#AUS27A1#5&1234abcd&0&UID4353#{e6f07b5f-ee97-4a90-b076-33f57bf4eaa7}";
        assert_eq!(
            edid_registry_key(path).as_deref(),
            Some(
                r"SYSTEM\CurrentControlSet\Enum\DISPLAY\AUS27A1\5&1234abcd&0&UID4353\Device Parameters"
            )
        );
        for bad in [
            "",
            r"\\.\DISPLAY1#0",
            r"\\?\DISPLAY#AUS27A1",
            r"\\?\DISPLAY##x#{g}",
            r"\\?\DISPLAY#a\..#x#{g}",
            r"\\?\USB#a#b#{g}",
        ] {
            assert_eq!(edid_registry_key(bad), None, "{bad}");
        }
    }

    #[test]
    fn wide_strings_stop_at_nul() {
        assert_eq!(from_wide(&[65, 66, 0, 67]), "AB");
        assert_eq!(from_wide(&[65, 66]), "AB");
    }
}
