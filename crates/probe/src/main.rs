// Copied from duchuynguyen93/soundlane @e91902a (MIT) `crates/probe/src/main.rs`, adapted for Luma.
//! luma-probe: verifies DDC/CI, refresh rate and HDR on a real Windows 11 PC (gate G0).
//! On other systems it only says it is unsupported.

mod commands;
mod report;
mod warnings;

use std::io::{BufRead as _, Write as _};
use std::process::ExitCode;

use report::{Report, Sink};

const USAGE: &str = "\
luma-probe <command>
  list                        every monitor: identity, DDC, capabilities, values, modes, HDR
  get <monitor> <vcp>         read a VCP code (hex, e.g. 10 = brightness)
  set <monitor> <vcp> <value> write a VCP code (value decimal, or hex with 0x)
      [--force]               needed for 04 05 06 08 0A (resets), 60 (input), D6 (power)
  sweep <monitor>             brightness 30 % -> 70 % -> previous value, timing each step
  refresh <monitor> <hz>      change the refresh rate (not saved across reboots)
  hdr <monitor> on|off        switch HDR
  input <monitor> <hex>       switch the input (asks first; the PC may lose the screen)
  power <monitor> off         VCP 0xD6 = 0x04
  selfcheck                   read-only checks (used by CI; 0 monitors is accepted)
<monitor> is the number shown by `list`, or a part of the name.";

fn confirm(question: &str) -> bool {
    #[allow(clippy::print_stdout, reason = "a CLI asks its question")]
    {
        print!("{question} [y/N] ");
    }
    let _ = std::io::stdout().flush();
    let mut line = String::new();
    // End of input or an error counts as "no".
    std::io::stdin().lock().read_line(&mut line).is_ok() && matches!(line.trim(), "y" | "Y" | "yes")
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if !cfg!(windows) {
        #[allow(clippy::print_stdout, reason = "a CLI prints its results")]
        {
            println!("unsupported: luma-probe needs Windows 11");
        }
        return ExitCode::SUCCESS;
    }
    warnings::install();
    let mut report = Report::create(args.first().map_or("help", String::as_str));
    match &report.path {
        Some(p) => report.line(&format!("report: {}", p.display())),
        None => report.line("report: (could not create the report file)"),
    }
    report.line(&format!(
        "luma-probe {} | {}",
        env!("CARGO_PKG_VERSION"),
        args.join(" ")
    ));
    report.line(&format!(
        "windows build: {}",
        luma_platform::sysinfo::windows_build()
            .map_or_else(|| "unknown".to_string(), |b| b.to_string())
    ));
    report.line(&format!(
        "probe elevated (administrator): {}",
        match luma_platform::sysinfo::is_elevated() {
            Some(true) => "yes",
            Some(false) => "no",
            None => "unknown",
        }
    ));
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let mut displays = luma_platform::WinDisplays::new();
    let mut env = commands::Env {
        sleep: &mut std::thread::sleep,
        confirm: &mut confirm,
    };
    let code = commands::run(&mut displays, &args, &mut env, &mut report).unwrap_or_else(|| {
        for l in USAGE.lines() {
            report.line(l);
        }
        commands::EXIT_USAGE
    });
    if let Some(p) = &report.path {
        report.line(&format!("report: {}", p.display()));
    }
    ExitCode::from(u8::try_from(code).unwrap_or(1))
}
