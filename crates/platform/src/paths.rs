// Copied from duchuynguyen93/soundlane @e91902a (MIT) `crates/platform/src/paths.rs`, renamed for Luma.
// Copied from duchuynguyen93/timbre @7f21409 (MIT), renamed for Soundlane.
//! Local data directories of Luma.

use std::path::PathBuf;

const APP_DIR: &str = "Luma";

/// `%APPDATA%\Luma` on Windows (macOS when developing: `~/Library/Application Support/Luma`).
pub fn config_dir() -> PathBuf {
    dirs::config_dir()
        .unwrap_or_else(std::env::temp_dir)
        .join(APP_DIR)
}

/// `config.json` inside [`config_dir`].
pub fn config_file() -> PathBuf {
    config_dir().join("config.json")
}

/// `hdr-restore.json` inside [`config_dir`]: HDR states from before a game preset.
pub fn hdr_restore_file() -> PathBuf {
    config_dir().join("hdr-restore.json")
}

/// `%LOCALAPPDATA%\Luma` on Windows: logs live here.
pub fn local_data_dir() -> PathBuf {
    dirs::data_local_dir()
        .unwrap_or_else(std::env::temp_dir)
        .join(APP_DIR)
}
