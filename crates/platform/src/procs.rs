// Copied from duchuynguyen93/soundlane @e91902a (MIT) `crates/platform/src/procs.rs`, renamed for Luma.
//! Process list (ToolHelp snapshot). Names only: no `OpenProcess`, so protected and anti-cheat
//! processes are listed like any other.

use luma_core::mock::MockDisplays;
use luma_core::{BackendError, ProcInfo};

#[cfg(windows)]
mod native;
#[cfg(windows)]
pub use native::WinProcesses;

#[cfg(not(windows))]
mod unported;
#[cfg(not(windows))]
pub use unported::WinProcesses;

pub trait Processes {
    /// Every running process (pid + lower-case exe name).
    fn snapshot(&mut self) -> Result<Vec<ProcInfo>, BackendError>;
}

impl Processes for MockDisplays {
    fn snapshot(&mut self) -> Result<Vec<ProcInfo>, BackendError> {
        Ok(self.processes.clone())
    }
}
