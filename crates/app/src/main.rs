// Copied from duchuynguyen93/soundlane @e91902a (MIT) `crates/app/src/main.rs`, renamed for Luma.
// Release builds on Windows are GUI exes: no console window.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() -> std::process::ExitCode {
    luma::run()
}
