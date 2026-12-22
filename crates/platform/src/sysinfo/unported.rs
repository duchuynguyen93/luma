// Copied from duchuynguyen93/soundlane @e91902a (MIT) `crates/platform/src/sysinfo/unported.rs`, renamed for Luma.
//! Non-Windows stand-ins: nothing is known.

pub fn windows_build() -> Option<u32> {
    None
}

pub fn is_elevated() -> Option<bool> {
    None
}
