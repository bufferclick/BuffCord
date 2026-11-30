//! Native Windows memory optimization, real process-tree RAM telemetry (BC.exe + all child
//! WebView2 processes), working-set trimming across the entire process tree, single-instance
//! mutex, and foreground/dialog ownership checks.

use serde::Serialize;
#[cfg(target_os = "windows")]
use std::collections::{HashMap, HashSet, VecDeque};
#[cfg(target_os = "windows")]
use std::ffi::OsStr;
#[cfg(target_os = "windows")]
use std::os::windows::ffi::OsStrExt;

/// Real-time memory footprint across BuffCord (`BC.exe`) and all of its child WebView2 processes.
#[derive(Debug, Clone, Copy, Default, Serialize)]
pub struct MemoryStats {
    pub total_mb: u64,
    pub host_mb: u64,
    pub webview_mb: u64,
    pub process_count: u32,
}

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
            for title in [
                "BuffCord",
                "BuffCord - Game Mode (Listening for Pings)",
                "BuffCord - Call-Safe Mode",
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

/// Collects BuffCord's own PID plus every child/descendant process PID (including all
/// `msedgewebview2.exe` browser, renderer, GPU, network, audio, and utility processes
/// belonging to BuffCord's WebView2 instance).
#[cfg(target_os = "windows")]
fn collect_process_tree_pids(webview_browser_pid: Option<u32>) -> (u32, Vec<u32>) {
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W,
        TH32CS_SNAPPROCESS,
    };
    use windows::Win32::System::Threading::GetCurrentProcessId;

    let self_pid = unsafe { GetCurrentProcessId() };
    let mut children_map: HashMap<u32, Vec<u32>> = HashMap::new();

    unsafe {
        if let Ok(snap) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) {
            let mut entry = PROCESSENTRY32W {
                dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
                ..Default::default()
            };
            if Process32FirstW(snap, &mut entry).is_ok() {
                loop {
                    children_map
                        .entry(entry.th32ParentProcessID)
                        .or_default()
                        .push(entry.th32ProcessID);
                    if Process32NextW(snap, &mut entry).is_err() {
                        break;
                    }
                }
            }
            let _ = CloseHandle(snap);
        }
    }

    let mut visited = HashSet::new();
    let mut queue = VecDeque::new();
    visited.insert(self_pid);
    queue.push_back(self_pid);

    if let Some(wv_pid) = webview_browser_pid {
        if wv_pid != 0 && visited.insert(wv_pid) {
            queue.push_back(wv_pid);
        }
    }

    while let Some(pid) = queue.pop_front() {
        if let Some(kids) = children_map.get(&pid) {
            for &kid in kids {
                if kid != 0 && visited.insert(kid) {
                    queue.push_back(kid);
                }
            }
        }
    }

    let mut pids: Vec<u32> = visited.into_iter().collect();
    pids.sort_unstable();
    (self_pid, pids)
}

#[cfg(target_os = "windows")]
fn process_memory_bytes(pid: u32, self_pid: u32) -> Option<u64> {
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::ProcessStatus::{
        K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS, PROCESS_MEMORY_COUNTERS_EX,
    };
    use windows::Win32::System::Threading::{
        GetCurrentProcess, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_VM_READ,
    };

    unsafe {
        let mut counters = PROCESS_MEMORY_COUNTERS_EX::default();
        let cb = std::mem::size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32;
        counters.cb = cb;

        let ok = if pid == self_pid {
            K32GetProcessMemoryInfo(
                GetCurrentProcess(),
                (&raw mut counters).cast::<PROCESS_MEMORY_COUNTERS>(),
                cb,
            )
            .as_bool()
        } else if let Ok(handle) =
            OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_VM_READ, false, pid)
        {
            let res = K32GetProcessMemoryInfo(
                handle,
                (&raw mut counters).cast::<PROCESS_MEMORY_COUNTERS>(),
                cb,
            )
            .as_bool();
            let _ = CloseHandle(handle);
            res
        } else {
            false
        };

        if !ok {
            return None;
        }

        // Physical resident private-bounded working set: avoids double-counting shared DLLs
        // across multi-process WebView2 helpers and drops immediately after K32EmptyWorkingSet.
        let ws = counters.WorkingSetSize as u64;
        let priv_bytes = counters.PrivateUsage as u64;
        if priv_bytes > 0 {
            Some(ws.min(priv_bytes))
        } else {
            Some(ws)
        }
    }
}

/// Measures the true live RAM footprint across `BC.exe` AND all of its child WebView2 processes.
#[cfg(target_os = "windows")]
pub fn measure_memory(webview_browser_pid: Option<u32>) -> MemoryStats {
    let (self_pid, pids) = collect_process_tree_pids(webview_browser_pid);
    let mut host_bytes: u64 = 0;
    let mut webview_bytes: u64 = 0;
    let mut count: u32 = 0;

    for pid in pids {
        if let Some(bytes) = process_memory_bytes(pid, self_pid) {
            count = count.saturating_add(1);
            if pid == self_pid {
                host_bytes = host_bytes.saturating_add(bytes);
            } else {
                webview_bytes = webview_bytes.saturating_add(bytes);
            }
        }
    }

    let to_mb = |b: u64| (b + 524_288) / (1024 * 1024);
    let host_mb = to_mb(host_bytes);
    let webview_mb = to_mb(webview_bytes);
    let total_mb = to_mb(host_bytes.saturating_add(webview_bytes));

    MemoryStats {
        total_mb,
        host_mb,
        webview_mb,
        process_count: count.max(1),
    }
}

#[cfg(not(target_os = "windows"))]
pub fn measure_memory(_webview_browser_pid: Option<u32>) -> MemoryStats {
    MemoryStats::default()
}

/// Aggressively releases unused physical RAM pages from `BC.exe` AND every child WebView2
/// process in BuffCord's process tree.
#[cfg(target_os = "windows")]
pub fn trim_process_tree(webview_browser_pid: Option<u32>) {
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::ProcessStatus::K32EmptyWorkingSet;
    use windows::Win32::System::Threading::{
        GetCurrentProcess, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SET_QUOTA,
    };

    let (self_pid, pids) = collect_process_tree_pids(webview_browser_pid);

    unsafe {
        let _ = K32EmptyWorkingSet(GetCurrentProcess());
        for pid in pids {
            if pid == self_pid {
                continue;
            }
            if let Ok(handle) = OpenProcess(
                PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SET_QUOTA,
                false,
                pid,
            ) {
                let _ = K32EmptyWorkingSet(handle);
                let _ = CloseHandle(handle);
            }
        }
    }
}

#[cfg(not(target_os = "windows"))]
pub fn trim_process_tree(_webview_browser_pid: Option<u32>) {}

/// Convenience wrapper for measuring `BC.exe` + all child processes.
pub fn measure_process_tree_memory() -> MemoryStats {
    measure_memory(None)
}

/// Convenience wrapper for trimming working set across `BC.exe` + all child processes.
pub fn trim_process_tree_memory() {
    trim_process_tree(None);
}

/// Checks if a Windows HWND is currently minimized (`IsIconic`).
#[cfg(target_os = "windows")]
pub fn is_window_minimized(hwnd_raw: isize) -> bool {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::WindowsAndMessaging::IsIconic;
    unsafe { IsIconic(HWND(hwnd_raw as *mut core::ffi::c_void)).as_bool() }
}

#[cfg(not(target_os = "windows"))]
pub fn is_window_minimized(_hwnd_raw: isize) -> bool {
    false
}

/// Flashes the Windows taskbar button when a ping arrives while unfocused.
#[cfg(target_os = "windows")]
pub fn flash_taskbar_window(hwnd_raw: isize) {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::WindowsAndMessaging::{
        FlashWindowEx, FLASHWINFO, FLASHW_ALL, FLASHW_TIMERNOFG,
    };
    let info = FLASHWINFO {
        cbSize: std::mem::size_of::<FLASHWINFO>() as u32,
        hwnd: HWND(hwnd_raw as *mut core::ffi::c_void),
        dwFlags: FLASHW_ALL | FLASHW_TIMERNOFG,
        uCount: 3,
        dwTimeout: 0,
    };
    unsafe {
        let _ = FlashWindowEx(&info);
    }
}

#[cfg(not(target_os = "windows"))]
pub fn flash_taskbar_window(_hwnd_raw: isize) {}

/// Checks whether the current Windows foreground window belongs to BuffCord or a
/// native dialog owned by BuffCord (e.g. file upload picker, avatar picker, or
/// WebView2 screen-share picker dialog).
#[allow(dead_code)]
#[cfg(target_os = "windows")]
pub fn is_foreground_owned_by_buffcord(
    main_hwnd: isize,
    webview_browser_pid: Option<u32>,
) -> bool {
    use windows::Win32::Foundation::HWND;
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

        let (_self_pid, tree_pids) = collect_process_tree_pids(webview_browser_pid);
        let mut fg_pid: u32 = 0;
        GetWindowThreadProcessId(fg, Some(&mut fg_pid));
        if tree_pids.contains(&fg_pid) {
            return true;
        }

        if let Ok(owner) = GetWindow(fg, GW_OWNER) {
            if owner == main {
                return true;
            }
            let mut owner_pid: u32 = 0;
            GetWindowThreadProcessId(owner, Some(&mut owner_pid));
            if tree_pids.contains(&owner_pid) {
                return true;
            }
        }

        let root_owner = GetAncestor(fg, GA_ROOTOWNER);
        root_owner == main
    }
}

#[allow(dead_code)]
#[cfg(not(target_os = "windows"))]
pub fn is_foreground_owned_by_buffcord(
    _main_hwnd: isize,
    _webview_browser_pid: Option<u32>,
) -> bool {
    false
}

/// Opens an external HTTP(S) link in the user's default Windows browser on a detached
/// COM-STA worker thread so `ShellExecuteW` never pumps re-entrant Win32 messages into
/// `tao`'s main event loop (which would otherwise crash the app!).
#[cfg(target_os = "windows")]
pub fn open_external_url(url: &str) {
    use windows::core::PCWSTR;
    use windows::Win32::System::Com::{
        CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE,
    };
    use windows::Win32::UI::Shell::ShellExecuteW;
    use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

    if !(url.starts_with("https://") || url.starts_with("http://")) {
        return;
    }
    let url_owned = url.to_string();
    std::thread::spawn(move || {
        let op = wide_null("open");
        let target = wide_null(&url_owned);
        unsafe {
            let com_hr = CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE);
            let _ = ShellExecuteW(
                None,
                PCWSTR(op.as_ptr()),
                PCWSTR(target.as_ptr()),
                PCWSTR::null(),
                PCWSTR::null(),
                SW_SHOWNORMAL,
            );
            if com_hr.is_ok() {
                CoUninitialize();
            }
        }
    });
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

/// Reads UTF-8 text from the native Windows clipboard (`CF_UNICODETEXT`).
#[cfg(target_os = "windows")]
pub fn read_clipboard_text() -> Option<String> {
    use windows::Win32::Foundation::HGLOBAL;
    use windows::Win32::System::DataExchange::{CloseClipboard, GetClipboardData, OpenClipboard};
    use windows::Win32::System::Memory::{GlobalLock, GlobalUnlock};

    const CF_UNICODETEXT: u32 = 13;
    unsafe {
        if OpenClipboard(None).is_err() {
            return None;
        }
        let result = (|| {
            let handle = GetClipboardData(CF_UNICODETEXT).ok()?;
            let ptr = GlobalLock(HGLOBAL(handle.0)) as *const u16;
            if ptr.is_null() {
                return None;
            }
            let mut len = 0usize;
            while *ptr.add(len) != 0 && len < 2 * 1024 * 1024 {
                len += 1;
            }
            let slice = std::slice::from_raw_parts(ptr, len);
            let text = String::from_utf16_lossy(slice);
            let _ = GlobalUnlock(HGLOBAL(handle.0));
            Some(text)
        })();
        let _ = CloseClipboard();
        result
    }
}

#[cfg(not(target_os = "windows"))]
pub fn read_clipboard_text() -> Option<String> {
    None
}

/// Writes UTF-8 text to the native Windows clipboard (`CF_UNICODETEXT`).
#[cfg(target_os = "windows")]
pub fn write_clipboard_text(text: &str) {
    use windows::Win32::Foundation::HANDLE;
    use windows::Win32::System::DataExchange::{
        CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData,
    };
    use windows::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE};

    const CF_UNICODETEXT: u32 = 13;
    let wide = wide_null(text);
    let byte_len = wide.len() * std::mem::size_of::<u16>();

    unsafe {
        if OpenClipboard(None).is_err() {
            return;
        }
        let _ = EmptyClipboard();
        if let Ok(hmem) = GlobalAlloc(GMEM_MOVEABLE, byte_len) {
            let ptr = GlobalLock(hmem) as *mut u16;
            if !ptr.is_null() {
                std::ptr::copy_nonoverlapping(wide.as_ptr(), ptr, wide.len());
                let _ = GlobalUnlock(hmem);
                let _ = SetClipboardData(CF_UNICODETEXT, Some(HANDLE(hmem.0)));
            }
        }
        let _ = CloseClipboard();
    }
}

#[cfg(not(target_os = "windows"))]
pub fn write_clipboard_text(_text: &str) {}

/// Opens the native Windows File Open dialog and returns the selected file path.
#[cfg(target_os = "windows")]
pub fn pick_open_file(hwnd_raw: isize) -> Option<std::path::PathBuf> {
    use windows::core::{PCWSTR, PWSTR};
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::Controls::Dialogs::{
        GetOpenFileNameW, OFN_FILEMUSTEXIST, OFN_NOCHANGEDIR, OFN_PATHMUSTEXIST, OPENFILENAMEW,
    };

    let mut file_buf = vec![0u16; 4096];
    let filter: Vec<u16> = "All Files (*.*)\0*.*\0Images (*.png;*.jpg;*.gif;*.webp)\0*.png;*.jpg;*.jpeg;*.gif;*.webp\0\0"
        .encode_utf16()
        .collect();
    let title = wide_null("Attach a file in BuffCord");

    let mut ofn = OPENFILENAMEW {
        lStructSize: std::mem::size_of::<OPENFILENAMEW>() as u32,
        hwndOwner: HWND(hwnd_raw as *mut core::ffi::c_void),
        lpstrFilter: PCWSTR(filter.as_ptr()),
        nFilterIndex: 1,
        lpstrFile: PWSTR(file_buf.as_mut_ptr()),
        nMaxFile: file_buf.len() as u32,
        lpstrTitle: PCWSTR(title.as_ptr()),
        Flags: OFN_FILEMUSTEXIST | OFN_PATHMUSTEXIST | OFN_NOCHANGEDIR,
        ..Default::default()
    };

    unsafe {
        if GetOpenFileNameW(&mut ofn).as_bool() {
            let end = file_buf.iter().position(|&c| c == 0).unwrap_or(0);
            if end > 0 {
                return Some(std::path::PathBuf::from(String::from_utf16_lossy(
                    &file_buf[..end],
                )));
            }
        }
    }
    None
}

#[cfg(not(target_os = "windows"))]
pub fn pick_open_file(_hwnd_raw: isize) -> Option<std::path::PathBuf> {
    None
}

/// Checks directly via Win32 `GetAsyncKeyState` whether Ctrl + Shift + Alt are all held down.
#[cfg(target_os = "windows")]
pub fn ctrl_shift_alt_held() -> bool {
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        GetAsyncKeyState, VK_CONTROL, VK_MENU, VK_SHIFT,
    };
    unsafe {
        GetAsyncKeyState(VK_CONTROL.0 as i32) < 0
            && GetAsyncKeyState(VK_SHIFT.0 as i32) < 0
            && GetAsyncKeyState(VK_MENU.0 as i32) < 0
    }
}

#[cfg(not(target_os = "windows"))]
pub fn ctrl_shift_alt_held() -> bool {
    false
}

/// Strips common tracking query parameters (ClearURLs plugin).
pub fn clean_url_tracking(url: &str) -> String {
    let Some((base, query)) = url.split_once('?') else {
        return url.to_string();
    };
    let (query_part, frag) = match query.split_once('#') {
        Some((q, f)) => (q, Some(f)),
        None => (query, None),
    };
    let kept: Vec<&str> = query_part
        .split('&')
        .filter(|pair| {
            let key = pair.split('=').next().unwrap_or("").to_ascii_lowercase();
            !(key.starts_with("utm_")
                || matches!(
                    key.as_str(),
                    "fbclid"
                        | "gclid"
                        | "dclid"
                        | "si"
                        | "igsh"
                        | "igshid"
                        | "mc_cid"
                        | "mc_eid"
                        | "ref_src"
                        | "ref_url"
                        | "feature"
                ))
        })
        .collect();

    let mut out = base.to_string();
    if !kept.is_empty() {
        out.push('?');
        out.push_str(&kept.join("&"));
    }
    if let Some(f) = frag {
        out.push('#');
        out.push_str(f);
    }
    out
}
