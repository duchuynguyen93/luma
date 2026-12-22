// Copied from duchuynguyen93/soundlane @e91902a (MIT) `crates/platform/src/instance/unported.rs`, renamed for Luma.
// Copied from duchuynguyen93/timbre @7f21409 (MIT), renamed for Soundlane.
use super::Instance;

pub struct Guard;

impl Guard {
    pub fn take_show_request(&self) -> bool {
        false
    }
}

pub fn acquire(_notify_existing: bool) -> Instance {
    Instance::First(Guard)
}
