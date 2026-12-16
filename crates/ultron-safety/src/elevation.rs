//! Is a process running elevated (as administrator)? Windows only.

use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::Security::{GetTokenInformation, TokenElevation, TOKEN_ELEVATION, TOKEN_QUERY};
use windows::Win32::System::Threading::{
    OpenProcess, OpenProcessToken, PROCESS_QUERY_LIMITED_INFORMATION,
};

use crate::SafetyError;

/// Closes a handle on drop.
struct OwnedHandle(HANDLE);

impl Drop for OwnedHandle {
    fn drop(&mut self) {
        if !self.0.is_invalid() {
            // SAFETY: the handle was returned by OpenProcess/OpenProcessToken,
            // is owned by this wrapper and closed exactly once.
            unsafe {
                let _ = CloseHandle(self.0);
            }
        }
    }
}

/// True if process `pid` has an elevated token.
pub fn is_process_elevated(pid: u32) -> Result<bool, SafetyError> {
    let err = |reason: String| SafetyError::Elevation { pid, reason };

    // SAFETY: OpenProcess has no memory-safety preconditions; the returned
    // handle is closed by OwnedHandle.
    let process = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }
        .map_err(|e| err(e.to_string()))?;
    let process = OwnedHandle(process);

    let mut token = HANDLE::default();
    // SAFETY: `process.0` is a valid process handle and `token` is a valid
    // out-pointer for the duration of the call.
    unsafe { OpenProcessToken(process.0, TOKEN_QUERY, &mut token) }
        .map_err(|e| err(e.to_string()))?;
    let token = OwnedHandle(token);

    let mut elevation = TOKEN_ELEVATION::default();
    let mut returned = 0u32;
    // SAFETY: the buffer points at a TOKEN_ELEVATION of exactly the size
    // passed, and `returned` is a valid out-pointer.
    unsafe {
        GetTokenInformation(
            token.0,
            TokenElevation,
            Some(&mut elevation as *mut TOKEN_ELEVATION as *mut core::ffi::c_void),
            std::mem::size_of::<TOKEN_ELEVATION>() as u32,
            &mut returned,
        )
    }
    .map_err(|e| err(e.to_string()))?;
    Ok(elevation.TokenIsElevated != 0)
}

/// Fail-safe variant for the gate: a process we can't inspect (access
/// denied, usually because it is elevated or protected) counts as elevated.
pub fn is_process_elevated_or_unknown(pid: u32) -> bool {
    is_process_elevated(pid).unwrap_or_else(|e| {
        tracing::warn!("{e}; treating as elevated");
        true
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Reads this test process's own token. Ignored by default per the
    /// project rule for tests that touch live system state.
    #[test]
    #[ignore]
    fn own_process_elevation_is_readable() {
        let r = is_process_elevated(std::process::id());
        assert!(r.is_ok(), "{r:?}");
    }

    #[test]
    fn missing_process_is_an_error_and_fails_safe() {
        // PIDs are multiples of 4 on Windows; this one can't exist.
        assert!(is_process_elevated(3).is_err());
        assert!(is_process_elevated_or_unknown(3));
    }
}
