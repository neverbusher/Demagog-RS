//! One GUI instance per user session.
//!
//! Two windows would share `settings.json` and the last one to save would win.
//! The first instance holds a named mutex; a second one focuses the existing
//! window and exits. CLI modes bypass this check.

#[cfg(windows)]
use std::ffi::c_void;

const MUTEX_NAME: &str = r"Local\Demagog-RS-single-instance";

#[cfg(windows)]
#[link(name = "kernel32")]
unsafe extern "system" {
    fn CreateMutexW(attributes: *mut c_void, initial_owner: i32, name: *const u16) -> *mut c_void;
    fn CloseHandle(handle: *mut c_void) -> i32;
}

/// Keeps the named mutex alive for as long as the GUI runs.
pub struct SingleInstanceGuard {
    #[cfg(windows)]
    handle: *mut c_void,
}

#[cfg(windows)]
impl Drop for SingleInstanceGuard {
    fn drop(&mut self) {
        if !self.handle.is_null() {
            unsafe { CloseHandle(self.handle) };
        }
    }
}

/// Returns `None` when another GUI instance already owns the mutex (and tries
/// to bring its window to the front). On non-Windows platforms this is a no-op.
pub fn acquire() -> Option<SingleInstanceGuard> {
    acquire_named(MUTEX_NAME, true)
}

#[cfg(windows)]
fn acquire_named(name: &str, focus_existing: bool) -> Option<SingleInstanceGuard> {
    use std::ptr::null_mut;

    let wide: Vec<u16> = name.encode_utf16().chain(std::iter::once(0)).collect();
    let handle = unsafe { CreateMutexW(null_mut(), 0, wide.as_ptr()) };
    if handle.is_null() {
        // Fail open: a broken mutex must not prevent the app from starting.
        return Some(SingleInstanceGuard { handle });
    }
    let already_exists = std::io::Error::last_os_error().raw_os_error() == Some(183); // ERROR_ALREADY_EXISTS
    if already_exists {
        // The second handle must be closed, otherwise the mutex would outlive
        // the first instance.
        unsafe { CloseHandle(handle) };
        if focus_existing {
            focus_existing_window();
        }
        return None;
    }
    Some(SingleInstanceGuard { handle })
}

#[cfg(windows)]
fn focus_existing_window() {
    #[link(name = "user32")]
    unsafe extern "system" {
        fn EnumWindows(
            callback: unsafe extern "system" fn(*mut c_void, isize) -> i32,
            lparam: isize,
        ) -> i32;
        fn IsWindowVisible(hwnd: *mut c_void) -> i32;
        fn GetWindowTextW(hwnd: *mut c_void, text: *mut u16, max_count: i32) -> i32;
        fn ShowWindow(hwnd: *mut c_void, command: i32) -> i32;
        fn SetForegroundWindow(hwnd: *mut c_void) -> i32;
    }

    const SW_RESTORE: i32 = 9;

    unsafe extern "system" fn focus_window(hwnd: *mut c_void, _lparam: isize) -> i32 {
        if unsafe { IsWindowVisible(hwnd) } == 0 {
            return 1;
        }
        let mut text = [0u16; 128];
        let len = unsafe { GetWindowTextW(hwnd, text.as_mut_ptr(), text.len() as i32) };
        if len <= 0 {
            return 1;
        }
        let title = String::from_utf16_lossy(&text[..len as usize]);
        if !title.starts_with("Demagog-RS") {
            return 1;
        }
        unsafe {
            ShowWindow(hwnd, SW_RESTORE);
            SetForegroundWindow(hwnd);
        }
        0
    }

    unsafe { EnumWindows(focus_window, 0) };
}

#[cfg(not(windows))]
fn acquire_named(_name: &str, _focus_existing: bool) -> Option<SingleInstanceGuard> {
    Some(SingleInstanceGuard {})
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(windows)]
    #[test]
    fn only_one_guard_per_mutex_name() {
        let name = format!(
            "Local\\demagog-single-instance-test-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        );

        let first = acquire_named(&name, false).expect("first instance");
        assert!(acquire_named(&name, false).is_none());
        drop(first);

        let after_release = acquire_named(&name, false).expect("mutex released with the guard");
        drop(after_release);
    }
}
