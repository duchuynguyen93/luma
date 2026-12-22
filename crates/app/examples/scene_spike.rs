// Release builds on Windows are GUI exes: no console window.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
//! M0 spike: flyout with the 3D scene of two mock monitors.
//! `cargo run -p luma-app --example scene_spike`

fn main() -> std::process::ExitCode {
    luma::run_scene_spike()
}
