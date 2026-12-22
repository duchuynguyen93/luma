// Copied from duchuynguyen93/soundlane @e91902a (MIT) `crates/core/src/error.rs`, adapted for Luma:
// the raw code is kept as `u32` because Win32 error codes and HRESULTs are both printed.
//! Error shared by every display backend (real Windows one, unported stub, mock).

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum BackendError {
    /// This OS has no implementation (non-Windows builds).
    #[error("unsupported on this OS")]
    Unsupported,
    /// A monitor or process that was asked for does not exist (any more).
    #[error("not found: {0}")]
    NotFound(String),
    /// A system call failed. `code` is the raw Win32 error or HRESULT when there is one.
    #[error("{what} failed{}", code.map(|c| format!(" (error 0x{c:08X})")).unwrap_or_default())]
    Failed { what: String, code: Option<u32> },
}

impl BackendError {
    pub fn failed(what: impl Into<String>, code: Option<u32>) -> Self {
        Self::Failed {
            what: what.into(),
            code,
        }
    }
}
