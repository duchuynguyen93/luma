//! The probe commands, generic over [`Displays`] so they run against the mock too.

use std::time::{Duration, Instant};

use luma_core::capabilities::{input_name, parse};
use luma_core::{BackendError, DdcSupport, Monitor, Vcp, edid, vcp};
use luma_platform::Displays;

use crate::report::Sink;

pub const EXIT_OK: i32 = 0;
pub const EXIT_FAIL: i32 = 1;
pub const EXIT_USAGE: i32 = 2;

/// Pause between sweep steps, so the change can be seen.
const SWEEP_PAUSE: Duration = Duration::from_secs(1);

/// What the commands need besides the monitors.
pub struct Env<'a> {
    pub sleep: &'a mut dyn FnMut(Duration),
    /// Asks a yes/no question; `false` unless the user says yes.
    pub confirm: &'a mut dyn FnMut(&str) -> bool,
}

/// `None` = the arguments are not a command (print the usage).
pub fn run<D: Displays>(
    d: &mut D,
    args: &[&str],
    env: &mut Env<'_>,
    out: &mut dyn Sink,
) -> Option<i32> {
    let code = match *args {
        ["list"] => list(d, out),
        ["selfcheck"] => selfcheck(d, out),
        ["get", monitor, code] => {
            let code = parse_hex_u8(code)?;
            with(d, monitor, out, |d, m, out| get(d, m, code, out))
        }
        ["set", monitor, code, value] => {
            let (code, value) = (parse_hex_u8(code)?, parse_value(value)?);
            with(d, monitor, out, |d, m, out| {
                guarded_set(d, m, code, value, false, out)
            })
        }
        ["set", monitor, code, value, "--force"] => {
            let (code, value) = (parse_hex_u8(code)?, parse_value(value)?);
            with(d, monitor, out, |d, m, out| {
                guarded_set(d, m, code, value, true, out)
            })
        }
        ["sweep", monitor] => with(d, monitor, out, |d, m, out| sweep(d, m, env, out)),
        ["refresh", monitor, hz] => {
            let hz = hz.parse().ok()?;
            with(d, monitor, out, |d, m, out| refresh(d, m, hz, out))
        }
        ["hdr", monitor, state @ ("on" | "off")] => {
            with(d, monitor, out, |d, m, out| hdr(d, m, state == "on", out))
        }
        ["input", monitor, value] => {
            let value = parse_hex_u8(value)?;
            with(d, monitor, out, |d, m, out| input(d, m, value, env, out))
        }
        ["power", monitor, "off"] => with(d, monitor, out, |d, m, out| {
            set(d, m, vcp::POWER_MODE, vcp::POWER_OFF, out)
        }),
        _ => return None,
    };
    Some(code)
}

/// `10`, `0x10` and `D6` are all hex.
fn parse_hex_u8(s: &str) -> Option<u8> {
    let s = s
        .strip_prefix("0x")
        .or_else(|| s.strip_prefix("0X"))
        .unwrap_or(s);
    u8::from_str_radix(s, 16).ok()
}

/// Decimal, or hex with `0x`.
fn parse_value(s: &str) -> Option<u16> {
    match s.strip_prefix("0x").or_else(|| s.strip_prefix("0X")) {
        Some(hex) => u16::from_str_radix(hex, 16).ok(),
        None => s.parse().ok(),
    }
}

/// The monitor meant by `selector`: its number in `list` (from 1), or a part of its name. One or
/// two digits are always a number, so a mistyped one never picks a monitor by its model name.
fn select<'a>(monitors: &'a [Monitor], selector: &str) -> Result<&'a Monitor, String> {
    if selector.len() <= 2
        && let Ok(n) = selector.parse::<usize>()
    {
        return n
            .checked_sub(1)
            .and_then(|i| monitors.get(i))
            .ok_or_else(|| {
                format!(
                    "no monitor number {n} ({} found, see `list`)",
                    monitors.len()
                )
            });
    }
    let needle = selector.to_lowercase();
    let found: Vec<&Monitor> = monitors
        .iter()
        .filter(|m| m.name.to_lowercase().contains(&needle))
        .collect();
    match found.as_slice() {
        [one] => Ok(one),
        [] => Err(format!(
            "no monitor matches \"{selector}\" ({} found, see `list`)",
            monitors.len()
        )),
        _ => Err(format!(
            "\"{selector}\" matches {} monitors: use the number from `list`",
            found.len()
        )),
    }
}

fn with<D: Displays>(
    d: &mut D,
    selector: &str,
    out: &mut dyn Sink,
    f: impl FnOnce(&mut D, &Monitor, &mut dyn Sink) -> i32,
) -> i32 {
    let monitors = match d.monitors() {
        Ok(m) => m,
        Err(e) => return fail(out, "cannot list monitors", &e),
    };
    match select(&monitors, selector) {
        Ok(m) => {
            out.line(&format!("monitor: {} [{}]", m.name, m.key));
            f(d, m, out)
        }
        Err(e) => {
            out.line(&e);
            EXIT_FAIL
        }
    }
}

fn fail(out: &mut dyn Sink, what: &str, e: &BackendError) -> i32 {
    out.line(&format!("FAILED {what}: {e}"));
    EXIT_FAIL
}

fn vcp_text(v: Option<Vcp>) -> String {
    v.map_or_else(
        || "n/a".to_string(),
        |v| format!("{} / {} ({} %)", v.current, v.max, v.percent()),
    )
}

fn timing<D: Displays>(d: &D) -> String {
    d.last_call()
        .map_or_else(String::new, |c| format!(", {} attempt(s)", c.attempts))
}

/// Size, name and the base block in hex.
fn edid_lines(raw: Option<&[u8]>) -> Vec<String> {
    let Some(raw) = raw else {
        return vec!["  EDID: n/a".to_string()];
    };
    let parsed = edid::parse(raw);
    let size = parsed.as_ref().and_then(|e| e.size_mm).map_or_else(
        || "unknown".to_string(),
        |(w, h)| {
            let inches = f64::from(w).hypot(f64::from(h)) / 25.4;
            format!("{} x {} cm, {inches:.1}\" diagonal", w / 10, h / 10)
        },
    );
    let name = parsed.as_ref().and_then(|e| e.name.as_deref());
    let mut lines = Vec::new();
    if parsed.is_none() {
        lines.push("  EDID: not a valid base block".to_string());
    }
    lines.push(format!("  EDID size: {size}"));
    lines.push(format!("  EDID name: {}", name.unwrap_or("n/a")));
    lines.push(format!("  EDID raw ({} bytes read):", raw.len()));
    for row in raw[..raw.len().min(edid::BLOCK)].chunks(16) {
        let hex: Vec<String> = row.iter().map(|b| format!("{b:02X}")).collect();
        lines.push(format!("    {}", hex.join(" ")));
    }
    lines
}

fn print_monitor<D: Displays>(d: &mut D, number: usize, m: &Monitor, out: &mut dyn Sink) {
    out.line(&format!("#{number} {}", m.name));
    out.line(&format!("  devicePath: {}", m.key));
    match d.os_handle(&m.key) {
        Some((h, gdi)) => out.line(&format!("  HMONITOR: 0x{h:X} ({gdi})")),
        None => out.line("  HMONITOR: n/a"),
    }
    let b = m.bounds;
    out.line(&format!(
        "  bounds: x={} y={} {}x{}",
        b.x, b.y, b.width, b.height
    ));
    for line in edid_lines(d.edid(&m.key).as_deref()) {
        out.line(&line);
    }
    out.line(&match &m.ddc {
        DdcSupport::Yes => "  DDC/CI: yes".to_string(),
        DdcSupport::No(why) => format!("  DDC/CI: NO ({why})"),
        DdcSupport::Unknown => "  DDC/CI: unknown".to_string(),
    });
    match d.capabilities(&m.key) {
        Ok(raw) => {
            let caps = parse(&raw);
            out.line(&format!("  capabilities (raw): {raw}"));
            out.line(&format!(
                "  parsed: model={} mccs={} type={}",
                caps.model.as_deref().unwrap_or("?"),
                caps.mccs_version.as_deref().unwrap_or("?"),
                caps.display_type.as_deref().unwrap_or("?")
            ));
            let codes: Vec<String> = caps
                .vcp
                .iter()
                .map(|(code, values)| {
                    if values.is_empty() {
                        format!("{code:02X}")
                    } else {
                        let v: Vec<String> = values.iter().map(|v| format!("{v:02X}")).collect();
                        format!("{code:02X}({})", v.join(" "))
                    }
                })
                .collect();
            out.line(&format!("  VCP codes: {}", codes.join(" ")));
            let inputs: Vec<String> = caps
                .inputs()
                .iter()
                .map(|i| format!("0x{:02X} {}", i.value, i.name))
                .collect();
            out.line(&format!("  inputs: {}", inputs.join(", ")));
        }
        Err(e) => out.line(&format!("  capabilities: FAILED {e}")),
    }
    out.line(&format!("  brightness: {}", vcp_text(m.brightness)));
    out.line(&format!("  contrast: {}", vcp_text(m.contrast)));
    out.line(&format!(
        "  current input: {}",
        m.current_input.map_or_else(
            || "n/a".to_string(),
            |i| format!("0x{i:02X} {}", input_name(i))
        )
    ));
    out.line(&format!(
        "  refresh: {} Hz, modes at this resolution: {:?}",
        m.refresh, m.refresh_modes
    ));
    out.line(&format!(
        "  HDR: {}",
        match m.hdr {
            Some(true) => "on",
            Some(false) => "off",
            None => "not supported",
        }
    ));
}

fn list<D: Displays>(d: &mut D, out: &mut dyn Sink) -> i32 {
    let monitors = match d.monitors() {
        Ok(m) => m,
        Err(e) => return fail(out, "cannot list monitors", &e),
    };
    out.line(&format!("{} monitor(s)", monitors.len()));
    for (i, m) in monitors.iter().enumerate() {
        print_monitor(d, i + 1, m, out);
    }
    EXIT_OK
}

/// Walks every read-only path. Only a failing enumeration fails it: a CI runner has no DDC.
fn selfcheck<D: Displays>(d: &mut D, out: &mut dyn Sink) -> i32 {
    let code = list(d, out);
    out.line(if code == EXIT_OK {
        "selfcheck: OK"
    } else {
        "selfcheck: FAILED"
    });
    code
}

fn get<D: Displays>(d: &mut D, m: &Monitor, code: u8, out: &mut dyn Sink) -> i32 {
    let start = Instant::now();
    let r = d.get_vcp(&m.key, code);
    let ms = start.elapsed().as_millis();
    let t = timing(d);
    match r {
        Ok(v) => {
            out.line(&format!(
                "get 0x{code:02X}: current={} (0x{:02X}) max={} in {ms} ms{t}",
                v.current, v.current, v.max
            ));
            EXIT_OK
        }
        Err(e) => fail(out, &format!("get 0x{code:02X} after {ms} ms{t}"), &e),
    }
}

/// What a write of this code can do that is hard to undo; `None` for the harmless ones.
fn danger(code: u8) -> Option<&'static str> {
    match code {
        0x04 => Some("factory reset"),
        0x05 => Some("factory brightness and contrast reset"),
        0x06 => Some("factory geometry reset"),
        0x08 => Some("factory colour reset"),
        0x0A => Some("factory TV reset"),
        vcp::INPUT_SOURCE => Some("input switch, the PC may lose the screen"),
        vcp::POWER_MODE => Some("power mode, the screen may not come back"),
        _ => None,
    }
}

/// The free-form `set`: dangerous codes need `--force`.
fn guarded_set<D: Displays>(
    d: &mut D,
    m: &Monitor,
    code: u8,
    value: u16,
    force: bool,
    out: &mut dyn Sink,
) -> i32 {
    if let Some(what) = danger(code) {
        out.line(&format!("WARNING: VCP 0x{code:02X} is {what}"));
        if !force {
            out.line("not written: add --force if you really mean it");
            return EXIT_FAIL;
        }
    }
    set(d, m, code, value, out)
}

fn set<D: Displays>(d: &mut D, m: &Monitor, code: u8, value: u16, out: &mut dyn Sink) -> i32 {
    let start = Instant::now();
    let r = d.set_vcp(&m.key, code, value);
    let ms = start.elapsed().as_millis();
    let t = timing(d);
    match r {
        Ok(()) => {
            out.line(&format!("set 0x{code:02X} = {value}: OK in {ms} ms{t}"));
            EXIT_OK
        }
        Err(e) => fail(
            out,
            &format!("set 0x{code:02X} = {value} after {ms} ms{t}"),
            &e,
        ),
    }
}

fn sweep<D: Displays>(d: &mut D, m: &Monitor, env: &mut Env<'_>, out: &mut dyn Sink) -> i32 {
    let old = match d.get_vcp(&m.key, vcp::BRIGHTNESS) {
        Ok(v) => v,
        Err(e) => return fail(out, "cannot read brightness", &e),
    };
    out.line(&format!("brightness before: {}", vcp_text(Some(old))));
    let (low, high) = match (old.raw_from_percent(30), old.raw_from_percent(70)) {
        (Ok(low), Ok(high)) => (low, high),
        (Err(e), _) | (_, Err(e)) => return fail(out, "cannot sweep brightness", &e),
    };
    let mut code = EXIT_OK;
    // The old value is written last, whatever happened before.
    for value in [low, high, old.current] {
        if set(d, m, vcp::BRIGHTNESS, value, out) != EXIT_OK {
            code = EXIT_FAIL;
        }
        (env.sleep)(SWEEP_PAUSE);
    }
    code
}

fn refresh<D: Displays>(d: &mut D, m: &Monitor, hz: u32, out: &mut dyn Sink) -> i32 {
    if !m.refresh_modes.contains(&hz) {
        out.line(&format!(
            "{hz} Hz is not offered at this resolution: {:?}",
            m.refresh_modes
        ));
        return EXIT_FAIL;
    }
    match d.set_refresh(&m.key, hz) {
        Ok(()) => {
            out.line(&format!("refresh {} -> {hz} Hz: OK", m.refresh));
            EXIT_OK
        }
        Err(e) => fail(out, "set refresh rate", &e),
    }
}

fn hdr<D: Displays>(d: &mut D, m: &Monitor, on: bool, out: &mut dyn Sink) -> i32 {
    if m.hdr.is_none() {
        out.line("this monitor reports no HDR support");
        return EXIT_FAIL;
    }
    match d.set_hdr(&m.key, on) {
        Ok(()) => {
            out.line(&format!("HDR {}: OK", if on { "on" } else { "off" }));
            EXIT_OK
        }
        Err(e) => fail(out, "set HDR", &e),
    }
}

fn input<D: Displays>(
    d: &mut D,
    m: &Monitor,
    value: u8,
    env: &mut Env<'_>,
    out: &mut dyn Sink,
) -> i32 {
    if !m.inputs.iter().any(|i| i.value == value) {
        out.line(&format!(
            "warning: 0x{value:02X} is not in the monitor's input list"
        ));
    }
    let question = format!(
        "Switch \"{}\" to 0x{value:02X} ({})? The PC may lose this screen.",
        m.name,
        input_name(value)
    );
    if !(env.confirm)(&question) {
        out.line("not switched");
        return EXIT_OK;
    }
    set(d, m, vcp::INPUT_SOURCE, u16::from(value), out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::report::VecSink;
    use luma_core::mock::{MockDisplays, TUF};

    fn go(d: &mut MockDisplays, args: &[&str], yes: bool) -> (Option<i32>, String) {
        let mut sleep = |_| {};
        let mut confirm = |_: &str| yes;
        let mut env = Env {
            sleep: &mut sleep,
            confirm: &mut confirm,
        };
        let mut out = VecSink::default();
        let code = run(d, args, &mut env, &mut out);
        (code, out.0.join("\n"))
    }

    fn mock() -> MockDisplays {
        MockDisplays::two_monitors()
    }

    #[test]
    fn list_and_selfcheck_show_every_monitor() {
        for command in ["list", "selfcheck"] {
            let (code, text) = go(&mut mock(), &[command], false);
            assert_eq!(code, Some(EXIT_OK));
            assert!(text.contains("2 monitor(s)"), "{text}");
            assert!(text.contains("#2 Hongxia") && text.contains("capabilities (raw): (prot"));
            assert!(
                text.contains("inputs: 0x0F DisplayPort 1, 0x11 HDMI 1"),
                "{text}"
            );
        }
        let (code, text) = go(&mut MockDisplays::default(), &["selfcheck"], false);
        assert_eq!(code, Some(EXIT_OK));
        assert!(text.contains("0 monitor(s)"));
    }

    #[test]
    fn edid_is_shown_as_size_name_and_hex() {
        // Synthetic base block: 60 x 34 cm, name "MOCK" in the descriptor at 54.
        let mut raw = vec![0u8; 256];
        raw[..8].copy_from_slice(&[0, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0]);
        (raw[21], raw[22], raw[57]) = (60, 34, 0xFC);
        raw[59..64].copy_from_slice(b"MOCK\n");
        let lines = edid_lines(Some(&raw));
        assert_eq!(lines[0], "  EDID size: 60 x 34 cm, 27.2\" diagonal");
        assert_eq!(lines[1], "  EDID name: MOCK");
        assert_eq!(lines[2], "  EDID raw (256 bytes read):");
        assert_eq!(lines.len(), 3 + 8, "the first 128 bytes, 16 per line");
        assert!(lines[3].starts_with("    00 FF FF"), "{}", lines[3]);
        assert_eq!(edid_lines(None), ["  EDID: n/a"]);
        assert!(edid_lines(Some(&[1, 2]))[0].contains("not a valid"));
    }

    #[test]
    fn monitor_selector_takes_number_or_name() {
        let monitors = mock().monitor_list();
        assert_eq!(select(&monitors, "2").unwrap().key, monitors[1].key);
        assert_eq!(select(&monitors, "tuf").unwrap().key, monitors[0].key);
        // Part of the model name, not a list number.
        assert_eq!(select(&monitors, "250").unwrap().key, monitors[1].key);
        assert!(select(&monitors, "mock").is_err(), "ambiguous");
        assert!(select(&monitors, "0").is_err(), "no fall back to \"U250U\"");
        assert!(select(&monitors, "27").is_err());
        assert!(select(&monitors, "dell").is_err());
    }

    #[test]
    fn get_and_set_use_hex_codes() {
        let mut d = mock();
        let (code, _) = go(&mut d, &["set", "1", "10", "0x21"], false);
        assert_eq!(code, Some(EXIT_OK));
        let (_, text) = go(&mut d, &["get", "1", "10"], false);
        assert!(text.contains("current=33 (0x21) max=100"), "{text}");
        assert_eq!(go(&mut d, &["set", "1", "zz", "1"], false).0, None);
        assert_eq!(go(&mut d, &["bogus"], false).0, None);
    }

    #[test]
    fn sweep_goes_30_70_and_back() {
        let mut d = mock();
        assert_eq!(go(&mut d, &["sweep", "1"], false).0, Some(EXIT_OK));
        let values: Vec<u16> = d.writes.iter().map(|w| w.2).collect();
        assert_eq!(values, [30, 70, 70]);
    }

    #[test]
    fn sweep_restores_the_old_value_after_a_failed_step() {
        let mut d = mock();
        d.set_vcp(&luma_core::MonitorKey::new(TUF), vcp::BRIGHTNESS, 55)
            .unwrap();
        d.writes.clear();
        d.failing_values = vec![30];
        let (code, text) = go(&mut d, &["sweep", "1"], false);
        assert_eq!(code, Some(EXIT_FAIL));
        assert!(text.contains("0xC0262582"), "{text}");
        let values: Vec<u16> = d.writes.iter().map(|w| w.2).collect();
        assert_eq!(values, [70, 55]);
    }

    #[test]
    fn dangerous_codes_need_force() {
        let mut d = mock();
        for code in ["04", "05", "06", "08", "0A", "D6", "60"] {
            let (exit, text) = go(&mut d, &["set", "1", code, "1"], true);
            assert_eq!(exit, Some(EXIT_FAIL), "{code}");
            assert!(text.contains("--force"), "{text}");
        }
        assert!(d.writes.is_empty());
        let (exit, text) = go(&mut d, &["set", "1", "D6", "1", "--force"], false);
        assert_eq!(exit, Some(EXIT_OK));
        assert!(text.contains("WARNING"), "{text}");
        assert_eq!(d.writes.len(), 1);
    }

    #[test]
    fn input_needs_a_yes() {
        let mut d = mock();
        assert_eq!(go(&mut d, &["input", "1", "11"], false).0, Some(EXIT_OK));
        assert!(d.writes.is_empty());
        assert_eq!(go(&mut d, &["input", "1", "11"], true).0, Some(EXIT_OK));
        assert_eq!(d.writes[0].1, vcp::INPUT_SOURCE);
        assert_eq!(d.writes[0].2, 0x11);
    }

    #[test]
    fn refresh_hdr_and_power() {
        let mut d = mock();
        assert_eq!(go(&mut d, &["refresh", "2", "240"], false).0, Some(EXIT_OK));
        assert_eq!(
            go(&mut d, &["refresh", "2", "75"], false).0,
            Some(EXIT_FAIL)
        );
        assert_eq!(go(&mut d, &["hdr", "1", "on"], false).0, Some(EXIT_OK));
        assert_eq!(go(&mut d, &["hdr", "2", "on"], false).0, Some(EXIT_FAIL));
        assert_eq!(go(&mut d, &["power", "1", "off"], false).0, Some(EXIT_OK));
        assert_eq!(d.writes.last().map(|w| (w.1, w.2)), Some((0xD6, 4)));
    }
}
