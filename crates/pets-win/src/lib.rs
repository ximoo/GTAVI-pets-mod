//! Kernel32 / user32 declarations and the wide-string helpers the plugin needs.

use std::ffi::c_void;
use std::os::windows::ffi::OsStrExt;
use std::path::Path;

#[repr(C)]
pub struct RECT {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

#[repr(C)]
#[derive(Default, Clone, Copy)]
pub struct SystemTime {
    pub year: u16,
    pub month: u16,
    pub day_of_week: u16,
    pub day: u16,
    pub hour: u16,
    pub minute: u16,
    pub second: u16,
    pub milliseconds: u16,
}

pub const SM_CXSCREEN: i32 = 0;
pub const SM_CYSCREEN: i32 = 1;
pub const INVALID_FILE_ATTRIBUTES: u32 = 0xFFFF_FFFF;

#[link(name = "kernel32", kind = "raw-dylib")]
extern "system" {
    pub fn DisableThreadLibraryCalls(module: *mut c_void) -> i32;
    pub fn GetModuleFileNameW(module: *mut c_void, filename: *mut u16, size: u32) -> u32;
    pub fn GetModuleHandleW(name: *const u16) -> *mut c_void;
    pub fn GetProcAddress(module: *mut c_void, name: *const u8) -> *const c_void;
    pub fn GetFileAttributesW(name: *const u16) -> u32;
    pub fn GetPrivateProfileIntW(
        section: *const u16,
        key: *const u16,
        default: i32,
        filename: *const u16,
    ) -> u32;
    pub fn GetPrivateProfileStringW(
        section: *const u16,
        key: *const u16,
        default: *const u16,
        out: *mut u16,
        size: u32,
        filename: *const u16,
    ) -> u32;
    pub fn WritePrivateProfileStringW(
        section: *const u16,
        key: *const u16,
        value: *const u16,
        filename: *const u16,
    ) -> i32;
    pub fn GetUserDefaultUILanguage() -> u16;
    pub fn GetTickCount64() -> u64;
    pub fn GetLocalTime(out: *mut SystemTime);
    pub fn GetCurrentProcessId() -> u32;
    pub fn GetCurrentProcess() -> *mut c_void;
    pub fn GetCurrentThreadId() -> u32;
    pub fn LoadLibraryW(name: *const u16) -> *mut c_void;
    pub fn SetUnhandledExceptionFilter(
        filter: Option<unsafe extern "system" fn(*mut c_void) -> i32>,
    ) -> *const c_void;
}

#[link(name = "user32", kind = "raw-dylib")]
extern "system" {
    pub fn GetForegroundWindow() -> *mut c_void;
    pub fn GetClientRect(hwnd: *mut c_void, rc: *mut RECT) -> i32;
    pub fn GetSystemMetrics(index: i32) -> i32;
    pub fn GetAsyncKeyState(vk: i32) -> i16;
    pub fn IsWindowVisible(hwnd: *mut c_void) -> i32;
    pub fn IsHungAppWindow(hwnd: *mut c_void) -> i32;
    pub fn GetWindowThreadProcessId(hwnd: *mut c_void, pid: *mut u32) -> u32;
    pub fn GetClassNameW(hwnd: *mut c_void, name: *mut u16, size: i32) -> i32;
    pub fn EnumWindows(
        cb: Option<unsafe extern "system" fn(*mut c_void, isize) -> i32>,
        lparam: isize,
    ) -> i32;
}

#[link(name = "winmm", kind = "raw-dylib")]
extern "system" {
    pub fn PlaySoundW(sound: *const u16, module: *mut c_void, flags: u32) -> i32;
}

pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// A top-level window of this process: its handle, class name and whether it is visible.
pub struct OwnWindow {
    pub hwnd: *mut c_void,
    pub class: String,
    pub visible: bool,
}

struct EnumOwn {
    pid: u32,
    found: Vec<OwnWindow>,
}

unsafe extern "system" fn enum_own_window(hwnd: *mut c_void, lparam: isize) -> i32 {
    // SAFETY: `lparam` is the `EnumOwn` the caller keeps alive across `EnumWindows`.
    let out = unsafe { &mut *(lparam as *mut EnumOwn) };
    // SAFETY: plain user32 queries on the hwnd handed to us by EnumWindows; the PID out-pointer is
    // a stack variable of ours.
    let (pid, visible) = unsafe {
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, &mut pid);
        (pid, IsWindowVisible(hwnd) != 0)
    };
    if pid == out.pid {
        out.found.push(OwnWindow { hwnd, class: class_name(hwnd), visible });
    }
    1
}

/// Class name of `hwnd` (`GetClassNameW`), empty when the window has none.
pub fn class_name(hwnd: *mut c_void) -> String {
    let mut buf = [0u16; 128];
    // SAFETY: a writable stack buffer of `buf.len()` wide characters and its length.
    let n = unsafe { GetClassNameW(hwnd, buf.as_mut_ptr(), buf.len() as i32) };
    if n <= 0 {
        return String::new();
    }
    String::from_utf16_lossy(&buf[..n as usize])
}

/// Every top-level window of this process (visible or not), with its class name, in the z-order
/// `EnumWindows` reports. The game window, this plugin's overlay window and any host backdrop
/// window are all here, so a hang on any of them is seen, not only on the first visible one.
pub fn own_windows() -> Vec<OwnWindow> {
    let mut out = EnumOwn {
        // SAFETY: plain kernel32 query.
        pid: unsafe { GetCurrentProcessId() },
        found: Vec::new(),
    };
    // SAFETY: the callback only reads the PID and appends to `out`, which outlives the call.
    unsafe {
        EnumWindows(Some(enum_own_window), &mut out as *mut EnumOwn as isize);
    }
    out.found
}

/// Whether Windows considers `hwnd` an AppHang window (not pumping messages for ~5 s).
pub fn window_is_hung(hwnd: *mut c_void) -> bool {
    if hwnd.is_null() {
        return false;
    }
    // SAFETY: plain user32 query on a window handle of this process.
    unsafe { IsHungAppWindow(hwnd) != 0 }
}

pub fn wide_path(p: &Path) -> Vec<u16> {
    p.as_os_str().encode_wide().chain(std::iter::once(0)).collect()
}
