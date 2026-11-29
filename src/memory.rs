//! Native Windows memory optimization, working-set trimming, RAM telemetry,
//! single-instance mutex, and foreground/dialog ownership checks.

#[cfg(target_os = "windows")]
use std::ffi::OsStr;
#[cfg(target_os = "windows")]
use std::os::windows::ffi::OsStrExt;

/// Holds the Windows named mutex handle for single-instance enforcement.
pub struct SingleInstanceGuard {
    #[cfg(target_os = "windows")]
    _handle: windows::Win32::Foundation::HANDLE,
}

#[cfg(target_os = "windows")]
impl Drop for SingleInstanceGuard {
    fn drop(&mut self) {
        unsafe {
            let _ = windows::Win32::Foundation::CloseHandle(self._handle);
        }
    }
}

/// Ensures only one BuffCord instance runs at a time.
/// If another instance is already running, focuses its window and returns `None`.
#[cfg(target_os = "windows")]
pub fn acquire_single_instance() -> Option<SingleInstanceGuard> {
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::{GetLastError, ERROR_ALREADY_EXISTS};
    use windows::Win32::System::Threading::CreateMutexW;
    use windows::Win32::UI::WindowsAndMessaging::{
        FindWindowW, SetForegroundWindow, ShowWindow, SW_RESTORE,
    };

    let name = wide_null("Local\\Buffer.BuffCord.SingleInstance.v2");
    unsafe {
        let Ok(handle) = CreateMutexW(None, false, PCWSTR(name.as_ptr())) else {
            return None;
        };
        if GetLastError() == ERROR_ALREADY_EXISTS {
            let _ = windows::Win32::Foundation::CloseHandle(handle);
            // Attempt to restore any running BuffCord window
            for title in [
                "BuffCord — by Buffer",
                "BuffCord — Game Mode (Stripped • Listening for Pings)",
                "BuffCord — Call-Safe Game Mode",
            ] {
                let wtitle = wide_null(title);
                if let Ok(hwnd) = FindWindowW(PCWSTR::null(), PCWSTR(wtitle.as_ptr())) {
                    let _ = ShowWindow(hwnd, SW_RESTORE);
                    let _ = SetForegroundWindow(hwnd);
                    break;
                }
            }
            return None;
        }
        Some(SingleInstanceGuard { _handle: handle })
    }
}

#[cfg(not(target_os = "windows"))]
pub fn acquire_single_instance() -> Option<SingleInstanceGuard> {
    Some(SingleInstanceGuard {})
}

/// Aggressively releases unused physical RAM pages from the BuffCord host process.
#[cfg(target_os = "windows")]
pub fn trim_working_set() {
    use windows::Win32::System::ProcessStatus::K32EmptyWorkingSet;
    use windows::Win32::System::Threading::GetCurrentProcess;

    unsafe {
        let _ = K32EmptyWorkingSet(GetCurrentProcess());
    }
}

#[cfg(not(target_os = "windows"))]
pub fn trim_working_set() {}

/// Returns the current resident working set size of `BC.exe` in megabytes (rounded).
#[cfg(target_os = "windows")]
pub fn current_memory_mb() -> u64 {
    use windows::Win32::System::ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
    use windows::Win32::System::Threading::GetCurrentProcess;

    unsafe {
        let mut counters = PROCESS_MEMORY_COUNTERS::default();
        let cb = std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32;
        counters.cb = cb;
        if K32GetProcessMemoryInfo(GetCurrentProcess(), &mut counters, cb).as_bool() {
            (counters.WorkingSetSize as u64) / (1024 * 1024)
        } else {
            0
        }
    }
}

#[cfg(not(target_os = "windows"))]
pub fn current_memory_mb() -> u64 {
    0
}

/// Checks whether the current Windows foreground window belongs to BuffCord or a
/// native dialog owned by BuffCord (e.g., file upload picker for profile avatar /
/// attachments, or WebView2 screen-share picker dialog).
/// Prevents accidental Game Mode hibernation while picking files or screens!
#[cfg(target_os = "windows")]
pub fn is_foreground_owned_by_buffcord(main_hwnd: isize) -> bool {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::System::Threading::GetCurrentProcessId;
    use windows::Win32::UI::WindowsAndMessaging::{
        GetAncestor, GetForegroundWindow, GetWindow, GetWindowThreadProcessId, GA_ROOTOWNER,
        GW_OWNER,
    };

    unsafe {
        let fg = GetForegroundWindow();
        if fg.0.is_null() {
            return false;
        }
        let main = HWND(main_hwnd as *mut core::ffi::c_void);
        if fg == main {
            return true;
        }

        let our_pid = GetCurrentProcessId();
        let mut fg_pid: u32 = 0;
        GetWindowThreadProcessId(fg, Some(&mut fg_pid));
        if fg_pid == our_pid {
            return true;
        }

        if let Ok(owner) = GetWindow(fg, GW_OWNER) {
            if owner == main {
                return true;
            }
            let mut owner_pid: u32 = 0;
            GetWindowThreadProcessId(owner, Some(&mut owner_pid));
            if owner_pid == our_pid {
                return true;
            }
        }

        let root_owner = GetAncestor(fg, GA_ROOTOWNER);
        if root_owner == main {
            return true;
        }

        false
    }
}

#[cfg(not(target_os = "windows"))]
pub fn is_foreground_owned_by_buffcord(_main_hwnd: isize) -> bool {
    false
}

/// Opens an external HTTP(S) link in the user's default Windows browser.
#[cfg(target_os = "windows")]
pub fn open_external_url(url: &str) {
    use windows::core::PCWSTR;
    use windows::Win32::UI::Shell::ShellExecuteW;
    use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

    if !(url.starts_with("https://") || url.starts_with("http://")) {
        return;
    }
    let op = wide_null("open");
    let target = wide_null(url);
    unsafe {
        let _ = ShellExecuteW(
            None,
            PCWSTR(op.as_ptr()),
            PCWSTR(target.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        );
    }
}

#[cfg(not(target_os = "windows"))]
pub fn open_external_url(_url: &str) {}

/// Restores and focuses our native window from minimized / background state.
#[cfg(target_os = "windows")]
pub fn bring_hwnd_to_front(hwnd_raw: isize) {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::WindowsAndMessaging::{SetForegroundWindow, ShowWindow, SW_RESTORE};

    unsafe {
        let hwnd = HWND(hwnd_raw as *mut core::ffi::c_void);
        let _ = ShowWindow(hwnd, SW_RESTORE);
        let _ = SetForegroundWindow(hwnd);
    }
}

#[cfg(not(target_os = "windows"))]
pub fn bring_hwnd_to_front(_hwnd_raw: isize) {}

#[cfg(target_os = "windows")]
pub fn wide_null(s: &str) -> Vec<u16> {
    OsStr::new(s)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect()
}
