#![cfg(all(windows, target_pointer_width = "64"))]
//! Thread-safe code writing for the current process (Windows x64).
//!
//! This layer writes and restores bytes in executable memory. [`install_abs_jump`] only writes
//! the 16-byte jump and hands back the original bytes; [`install_detour`] adds a callable
//! **trampoline**: it allocates executable memory, stores the overwritten 16 bytes followed by an
//! absolute jump back to `site + 16`, and writes the detour to the site. [`Detour`] owns that
//! block and restores the site on [`Detour::uninstall`] (or best-effort in `Drop`).
//!
//! The trampoline copies the first 16 bytes verbatim. Relocating instructions is out of scope:
//! a site whose first 16 bytes contain a RIP-relative operand or a relative branch must not be
//! used with [`install_detour`] (each real site has to be checked on the target build).
//!
//! # Write protocol ([`patch_quiet`])
//!
//! 1. [`PatchGuard::suspend_others`] snapshots the process's threads via
//!    `CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD)`, then `OpenThread` + `SuspendThread` on every
//!    thread owned by this process except the caller.
//! 2. Every suspended thread's `Rip` is read with `GetThreadContext`; if any lies in
//!    `[addr, addr + len)`, the guard is dropped (threads resumed) and [`PatchError::ThreadInRange`]
//!    is returned.
//! 3. `VirtualProtect(PAGE_EXECUTE_READWRITE)` → `copy_nonoverlapping` → `FlushInstructionCache`
//!    → restore the old protection.
//! 4. The guard's `Drop` resumes and closes every thread.
//!
//! Thread handles collected before any `SuspendThread` call, and the guard's vector is
//! pre-sized, so no allocation happens while other threads are suspended. The lane between the
//! snapshot and each `SuspendThread` is open to new threads (as in the upstream helper); a
//! thread created in that window is not suspended.
//!
//! Like the upstream helper, only each suspended thread's current `Rip` is checked; a return
//! address on a thread's stack that points into the range is not examined.
//!
//! # Verification status
//!
//! The pure parts (RIP range checks, the [`Context`] layout, error formatting, dropping an
//! empty guard, range validation that returns before any syscall, and the trampoline byte
//! layout) are unit-tested. The syscall paths (`suspend_others`, `thread_rips` /
//! `check_any_rip_in`, `patch_quiet`, `read_bytes`, `install_abs_jump`, `restore_bytes`,
//! `install_detour`) were smoke-tested once against a throwaway standalone process
//! (self-allocated buffer, a suspended spinner thread, resume verified by a progress counter)
//! but have **not been exercised against a live game process**; in particular the trampoline
//! has not yet been called from a live detour.

use crate::mem::windows::MemoryBasicInformation;
use crate::mem::{MemError, Memory, ProcessMemory};
use crate::patch::{self, DetourKind, DETOUR_LEN};
use std::ffi::c_void;
use std::fmt;
use std::mem::size_of;

type Handle = *mut c_void;
type Bool = i32;

const INVALID_HANDLE_VALUE: Handle = usize::MAX as Handle;
const TH32CS_SNAPTHREAD: u32 = 0x0000_0004;
const ERROR_NO_MORE_FILES: u32 = 0x0000_0012;

const THREAD_SUSPEND_RESUME: u32 = 0x0002;
const THREAD_GET_CONTEXT: u32 = 0x0008;
const THREAD_QUERY_INFORMATION: u32 = 0x0040;
const THREAD_ACCESS: u32 = THREAD_SUSPEND_RESUME | THREAD_GET_CONTEXT | THREAD_QUERY_INFORMATION;

const PAGE_EXECUTE_READWRITE: u32 = 0x40;
const MEM_COMMIT: u32 = 0x0000_1000;
const MEM_RESERVE: u32 = 0x0000_2000;
const MEM_RELEASE: u32 = 0x0000_8000;
const MEM_FREE: u32 = 0x0001_0000;

/// `SYSTEM_INFO` (winnt.h, x64): 48 bytes.
#[repr(C)]
#[derive(Clone, Copy)]
struct SystemInfo {
    architecture: u16,
    reserved: u16,
    page_size: u32,
    min_app_addr: *mut c_void,
    max_app_addr: *mut c_void,
    active_mask: usize,
    num_processors: u32,
    processor_type: u32,
    allocation_granularity: u32,
    processor_level: u16,
    processor_revision: u16,
}

impl Default for SystemInfo {
    fn default() -> Self {
        // SAFETY: every field is an integer or pointer; zero is a valid placeholder filled by
        // `GetSystemInfo` before any field is read.
        unsafe { std::mem::zeroed() }
    }
}

/// Size of the trampoline stub: the overwritten [`DETOUR_LEN`] bytes followed by an absolute
/// jump back to `site + DETOUR_LEN`.
pub const TRAMPOLINE_LEN: usize = DETOUR_LEN * 2;

/// `CONTEXT_AMD64`: selects the x64 `CONTEXT` layout in `ContextFlags`.
pub const CONTEXT_AMD64: u32 = 0x0010_0000;
/// `CONTEXT_CONTROL` = `CONTEXT_AMD64 | 0x1`: control registers, including `Rip` and `Rsp`.
pub const CONTEXT_CONTROL: u32 = CONTEXT_AMD64 | 0x1;
/// `CONTEXT_INTEGER` = `CONTEXT_AMD64 | 0x2`: general-purpose registers.
pub const CONTEXT_INTEGER: u32 = CONTEXT_AMD64 | 0x2;
/// `CONTEXT_FULL` = `CONTEXT_CONTROL | CONTEXT_INTEGER | CONTEXT_FLOATING_POINT`.
pub const CONTEXT_FULL: u32 = CONTEXT_CONTROL | CONTEXT_INTEGER | 0x8;

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct ThreadEntry32 {
    size: u32,
    usage_count: u32,
    thread_id: u32,
    owner_process_id: u32,
    base_priority: i32,
    delta_priority: i32,
    flags: u32,
}

/// x64 `CONTEXT` (winnt.h, `DECLSPEC_ALIGN(16)`): 1232 bytes, `Rip` at offset 248.
///
/// Field offsets follow the Windows SDK layout: `P1Home..P6Home` (0x00), `ContextFlags` (0x30),
/// `MxCsr` (0x34), segment words and `EFlags` (0x38..0x48), `Dr0..Dr7` (0x48..0x78),
/// `Rax..R15` (0x78..0xF8), `Rip` (0xF8 = 248), then the floating-point save area and the
/// `VectorRegister[26]` / `VectorControl` / debug tail. The floating-point area is kept as raw
/// bytes: only `Rip` is read here.
#[repr(C, align(16))]
#[derive(Clone, Copy)]
pub struct Context {
    pub p1_home: u64,
    pub p2_home: u64,
    pub p3_home: u64,
    pub p4_home: u64,
    pub p5_home: u64,
    pub p6_home: u64,
    pub context_flags: u32,
    pub mx_csr: u32,
    pub seg_cs: u16,
    pub seg_ds: u16,
    pub seg_es: u16,
    pub seg_fs: u16,
    pub seg_gs: u16,
    pub seg_ss: u16,
    pub eflags: u32,
    pub dr0: u64,
    pub dr1: u64,
    pub dr2: u64,
    pub dr3: u64,
    pub dr6: u64,
    pub dr7: u64,
    pub rax: u64,
    pub rcx: u64,
    pub rdx: u64,
    pub rbx: u64,
    pub rsp: u64,
    pub rbp: u64,
    pub rsi: u64,
    pub rdi: u64,
    pub r8: u64,
    pub r9: u64,
    pub r10: u64,
    pub r11: u64,
    pub r12: u64,
    pub r13: u64,
    pub r14: u64,
    pub r15: u64,
    /// Instruction pointer (offset 248).
    pub rip: u64,
    /// `FltSave` union member (512 bytes).
    pub flt_save: [u8; 512],
    /// `VectorRegister[26]` (416 bytes).
    pub vector_register: [[u8; 16]; 26],
    pub vector_control: u64,
    pub debug_control: u64,
    pub last_branch_to_rip: u64,
    pub last_branch_from_rip: u64,
    pub last_exception_to_rip: u64,
    pub last_exception_from_rip: u64,
}

impl Default for Context {
    fn default() -> Self {
        // SAFETY: a zeroed CONTEXT is a valid value: every field is an integer, integer array
        // or byte array, and `GetThreadContext` fills it in before it is read.
        unsafe { std::mem::zeroed() }
    }
}

impl fmt::Debug for Context {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Context")
            .field("context_flags", &format_args!("{:#X}", self.context_flags))
            .field("rip", &format_args!("{:#X}", self.rip))
            .field("rsp", &format_args!("{:#X}", self.rsp))
            .finish_non_exhaustive()
    }
}

#[link(name = "kernel32", kind = "raw-dylib")]
extern "system" {
    fn GetCurrentProcess() -> Handle;
    fn GetCurrentProcessId() -> u32;
    fn GetCurrentThreadId() -> u32;
    fn GetLastError() -> u32;
    fn CloseHandle(object: Handle) -> Bool;
    fn CreateToolhelp32Snapshot(flags: u32, process_id: u32) -> Handle;
    fn Thread32First(snapshot: Handle, entry: *mut ThreadEntry32) -> Bool;
    fn Thread32Next(snapshot: Handle, entry: *mut ThreadEntry32) -> Bool;
    fn OpenThread(access: u32, inherit_handle: Bool, thread_id: u32) -> Handle;
    fn SuspendThread(thread: Handle) -> u32;
    fn ResumeThread(thread: Handle) -> u32;
    fn GetThreadContext(thread: Handle, context: *mut Context) -> Bool;
    fn VirtualProtect(address: *mut c_void, size: usize, new_protect: u32, old_protect: *mut u32) -> Bool;
    fn VirtualAlloc(address: *mut c_void, size: usize, allocation_type: u32, protect: u32) -> *mut c_void;
    fn VirtualFree(address: *mut c_void, size: usize, free_type: u32) -> Bool;
    fn VirtualQuery(address: *const c_void, info: *mut MemoryBasicInformation, len: usize) -> usize;
    fn GetSystemInfo(info: *mut SystemInfo);
    fn FlushInstructionCache(process: Handle, base: *const c_void, size: usize) -> Bool;
}

/// Error returned by the patch / hook primitives.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PatchError {
    /// The operation is not available on this platform.
    Unsupported,
    /// A process handle could not be opened (reserved for cross-process callers).
    OpenProcess(u32),
    /// `OpenThread` failed; carries `GetLastError()`.
    OpenThread(u32),
    /// `CreateToolhelp32Snapshot` / `Thread32First` / `Thread32Next` failed; carries `GetLastError()`.
    Snapshot(u32),
    /// `SuspendThread` failed; carries `GetLastError()`.
    Suspend(u32),
    /// `ResumeThread` failed; carries `GetLastError()`.
    Resume(u32),
    /// `GetThreadContext` failed; carries `GetLastError()`.
    GetContext(u32),
    /// A suspended thread's instruction pointer lies inside the bytes about to be written.
    ThreadInRange { tid: u32, rip: u64 },
    /// `VirtualProtect` failed; carries `GetLastError()`.
    Protect(u32),
    /// `VirtualAlloc` failed; carries `GetLastError()`.
    Alloc(u32),
    /// The write or `FlushInstructionCache` failed; carries `GetLastError()` (0 for flush-only
    /// failures where the code is not meaningful).
    Write(u32),
    /// The range could not be read; carries the requested `(addr, len)`.
    Unreadable { addr: u64, len: usize },
    /// The site bytes do not match the expected pattern (or the pattern itself is invalid).
    SiteMismatch,
    /// The snapshot contained no other threads of the current process.
    NoThreads,
    /// `addr` was zero or `addr + len` overflowed `u64`.
    InvalidRange,
}

impl fmt::Display for PatchError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            PatchError::Unsupported => f.write_str("operation unsupported"),
            PatchError::OpenProcess(code) => write!(f, "OpenProcess failed (error {code})"),
            PatchError::OpenThread(code) => write!(f, "OpenThread failed (error {code})"),
            PatchError::Snapshot(code) => write!(f, "thread snapshot failed (error {code})"),
            PatchError::Suspend(code) => write!(f, "SuspendThread failed (error {code})"),
            PatchError::Resume(code) => write!(f, "ResumeThread failed (error {code})"),
            PatchError::GetContext(code) => write!(f, "GetThreadContext failed (error {code})"),
            PatchError::ThreadInRange { tid, rip } => {
                write!(f, "thread {tid} is executing inside the patch range (RIP=0x{rip:X})")
            }
            PatchError::Protect(code) => write!(f, "VirtualProtect failed (error {code})"),
            PatchError::Alloc(code) => write!(f, "VirtualAlloc failed (error {code})"),
            PatchError::Write(code) => write!(f, "code write failed (error {code})"),
            PatchError::Unreadable { addr, len } => {
                write!(f, "memory unreadable: addr=0x{addr:X} len={len}")
            }
            PatchError::SiteMismatch => f.write_str("site bytes do not match the expected pattern"),
            PatchError::NoThreads => f.write_str("no other threads found in the current process"),
            PatchError::InvalidRange => f.write_str("invalid patch range"),
        }
    }
}

impl std::error::Error for PatchError {}

/// Owns a `CreateToolhelp32Snapshot` handle. On failure the `Err` branch is taken with a `-1`
/// handle, so a valid wrapper always holds a real handle.
struct Snapshot(Handle);

impl Drop for Snapshot {
    fn drop(&mut self) {
        // SAFETY: `self.0` is a handle returned by `CreateToolhelp32Snapshot` and not yet closed.
        unsafe {
            CloseHandle(self.0);
        }
    }
}

struct SuspendedThread {
    tid: u32,
    handle: Handle,
}

/// Read the suspended thread's instruction pointer via `GetThreadContext`.
fn read_rip(thread: &SuspendedThread) -> Result<u64, PatchError> {
    let mut context = Context::default();
    context.context_flags = CONTEXT_CONTROL;
    // SAFETY: `thread.handle` is a suspended thread handle opened with THREAD_GET_CONTEXT;
    // `context` is a 16-aligned CONTEXT with ContextFlags set.
    let ok = unsafe { GetThreadContext(thread.handle, &mut context) };
    if ok == 0 {
        // SAFETY: reads the calling thread's last error.
        return Err(PatchError::GetContext(unsafe { GetLastError() }));
    }
    Ok(context.rip)
}

/// Holds every other thread of the current process suspended until dropped.
///
/// Creation is the only fallible step ([`PatchGuard::suspend_others`]). Dropping the guard
/// (including on error paths) resumes every thread it suspended and closes its handle, even if
/// an earlier `ResumeThread` reported failure.
pub struct PatchGuard {
    threads: Vec<SuspendedThread>,
}

impl PatchGuard {
    /// Suspend every thread of the current process except the calling thread.
    ///
    /// Returns [`PatchError::NoThreads`] when the snapshot lists only the caller (or every
    /// listed thread exited before it could be opened). Threads that exit between the snapshot
    /// and `OpenThread`/`SuspendThread` are skipped, as in upstream `patchQuiet`. On any failure
    /// every thread already suspended by this call is resumed before returning.
    pub fn suspend_others() -> Result<PatchGuard, PatchError> {
        // SAFETY: both calls take no arguments and return ids of the calling process/thread.
        let (pid, current_tid) = unsafe { (GetCurrentProcessId(), GetCurrentThreadId()) };

        // SAFETY: flags/pid are plain integers; the returned handle is checked and wrapped.
        let raw = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0) };
        if raw == INVALID_HANDLE_VALUE || raw.is_null() {
            // SAFETY: reads the calling thread's last error.
            return Err(PatchError::Snapshot(unsafe { GetLastError() }));
        }
        let snapshot = Snapshot(raw);

        // SAFETY: zeroed THREADENTRY32 is valid; `size` is set below as the API requires.
        let mut entry = ThreadEntry32 { size: size_of::<ThreadEntry32>() as u32, ..Default::default() };
        // SAFETY: `snapshot` is a live snapshot handle and `entry` is writable with `size` set.
        let mut ok = unsafe { Thread32First(snapshot.0, &mut entry) };
        if ok == 0 {
            // SAFETY: reads the calling thread's last error.
            let err = unsafe { GetLastError() };
            return Err(if err == ERROR_NO_MORE_FILES {
                PatchError::NoThreads
            } else {
                PatchError::Snapshot(err)
            });
        }

        let mut tids: Vec<u32> = Vec::new();
        loop {
            if entry.owner_process_id == pid && entry.thread_id != current_tid {
                tids.push(entry.thread_id);
            }
            entry.size = size_of::<ThreadEntry32>() as u32;
            // SAFETY: same live snapshot handle; `entry` is writable with `size` set.
            ok = unsafe { Thread32Next(snapshot.0, &mut entry) };
            if ok == 0 {
                // SAFETY: reads the calling thread's last error.
                let err = unsafe { GetLastError() };
                if err != ERROR_NO_MORE_FILES {
                    return Err(PatchError::Snapshot(err));
                }
                break;
            }
        }
        drop(snapshot);
        if tids.is_empty() {
            return Err(PatchError::NoThreads);
        }

        // Exact capacity: pushes below never allocate, so nothing allocates while threads are
        // suspended.
        let mut guard = PatchGuard { threads: Vec::with_capacity(tids.len()) };
        for tid in tids {
            // SAFETY: opens the listed thread with the rights needed to suspend and read RIP.
            let handle = unsafe { OpenThread(THREAD_ACCESS, 0, tid) };
            if handle.is_null() {
                // Thread exited between snapshot and open: skip it (upstream `patchQuiet`:
                // `if (!h) continue;`).
                continue;
            }
            // SAFETY: `handle` is a valid thread handle with THREAD_SUSPEND_RESUME.
            let prev_count = unsafe { SuspendThread(handle) };
            if prev_count == u32::MAX {
                // SAFETY: `handle` was opened above and is not owned by any guard entry.
                unsafe {
                    CloseHandle(handle);
                }
                continue;
            }
            guard.threads.push(SuspendedThread { tid, handle });
        }
        if guard.threads.is_empty() {
            return Err(PatchError::NoThreads);
        }
        Ok(guard)
    }

    /// Number of threads currently held suspended by this guard.
    pub fn suspended_count(&self) -> usize {
        self.threads.len()
    }

    /// `(tid, rip)` of every suspended thread, in snapshot order (diagnostics / logging).
    ///
    /// Returns `Err(PatchError::GetContext(_))` when any thread's context could not be read.
    pub fn thread_rips(&self) -> Result<Vec<(u32, u64)>, PatchError> {
        self.threads
            .iter()
            .map(|thread| read_rip(thread).map(|rip| (thread.tid, rip)))
            .collect()
    }

    /// Check every suspended thread's `Rip` against `[start, start + len)`.
    ///
    /// Returns `Ok(Some((tid, rip)))` for the first thread inside the range, `Ok(None)` when no
    /// thread is inside, and `Err(PatchError::GetContext(_))` when a thread's context could not
    /// be read (the caller must treat that as "not proven safe").
    pub fn check_any_rip_in(&self, start: u64, len: usize) -> Result<Option<(u32, u64)>, PatchError> {
        if len == 0 {
            return Ok(None);
        }
        for thread in &self.threads {
            let rip = read_rip(thread)?;
            if patch::rip_in_range(rip, start, len) {
                return Ok(Some((thread.tid, rip)));
            }
        }
        Ok(None)
    }

    /// Convenience wrapper around [`PatchGuard::check_any_rip_in`]: returns the first
    /// `(tid, rip)` inside the range, or `None` when none is inside **or** a context could not
    /// be read. Safety-relevant callers (`patch_quiet`) use `check_any_rip_in` and propagate
    /// the error.
    pub fn any_rip_in(&self, start: u64, len: usize) -> Option<(u32, u64)> {
        self.check_any_rip_in(start, len).ok().flatten()
    }

    /// Resume every suspended thread now and close its handle, reporting the first
    /// `ResumeThread` failure. Remaining threads are still resumed/closed; `Drop` then has
    /// nothing left to do.
    pub fn resume(mut self) -> Result<(), PatchError> {
        let threads = std::mem::take(&mut self.threads);
        let mut first_error = None;
        for thread in &threads {
            // SAFETY: `thread.handle` is a live suspended thread handle opened for resume.
            let resumed = unsafe { ResumeThread(thread.handle) };
            if resumed == u32::MAX && first_error.is_none() {
                // SAFETY: reads the calling thread's last error.
                first_error = Some(PatchError::Resume(unsafe { GetLastError() }));
            }
            // SAFETY: `thread.handle` is owned by this guard and closed exactly once.
            unsafe {
                CloseHandle(thread.handle);
            }
        }
        match first_error {
            Some(err) => Err(err),
            None => Ok(()),
        }
    }

    /// Empty guard that holds no threads; only available to tests.
    #[cfg(test)]
    pub(crate) fn empty_for_test() -> Self {
        Self { threads: Vec::new() }
    }
}

impl Drop for PatchGuard {
    fn drop(&mut self) {
        for thread in &self.threads {
            // SAFETY: each handle was opened and suspended in `suspend_others` and is closed
            // exactly once here; `ResumeThread` failure cannot be acted on from `Drop`.
            unsafe {
                ResumeThread(thread.handle);
                CloseHandle(thread.handle);
            }
        }
    }
}

impl fmt::Debug for PatchGuard {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PatchGuard")
            .field("tids", &self.threads.iter().map(|t| t.tid).collect::<Vec<_>>())
            .finish()
    }
}

/// Write `data` to `addr` while the process's other threads are suspended.
///
/// Steps: [`PatchGuard::suspend_others`] → refuse with [`PatchError::ThreadInRange`] if any
/// suspended thread's `Rip` lies in `[addr, addr + data.len())` (a thread whose context cannot
/// be read is skipped, as in upstream `patchQuiet`) → `VirtualProtect` to
/// `PAGE_EXECUTE_READWRITE` → `copy_nonoverlapping` → `FlushInstructionCache` → restore the old
/// protection. The guard resumes every thread when it is dropped, on success and on error.
///
/// Only the suspended threads' current `Rip` is checked (as in the upstream helper); return
/// addresses on thread stacks that point into the range are not examined.
///
/// Empty `data` returns `Ok(())` immediately. `addr == 0` or `addr + len` overflowing `u64`
/// returns [`PatchError::InvalidRange`] before any thread is touched.
pub fn patch_quiet(addr: u64, data: &[u8]) -> Result<(), PatchError> {
    if data.is_empty() {
        return Ok(());
    }
    let len = data.len();
    if !patch::is_valid_range(addr, len) {
        return Err(PatchError::InvalidRange);
    }

    // A single-threaded process has nothing to suspend: write directly (upstream `patchQuiet`
    // also proceeds when the thread snapshot lists no other thread).
    let guard = match PatchGuard::suspend_others() {
        Ok(guard) => guard,
        Err(PatchError::NoThreads) => PatchGuard { threads: Vec::new() },
        Err(err) => return Err(err),
    };
    // Upstream `patchQuiet`: `if (GetThreadContext(h, &ctx) && ctx.Rip >= ... && ctx.Rip < ...)
    // clear = false;` — a thread whose context cannot be read (e.g. one that is exiting and
    // fails with ERROR_GEN_FAILURE) is treated as not inside the range.
    let mut hit = None;
    for thread in &guard.threads {
        if let Ok(rip) = read_rip(thread) {
            if patch::rip_in_range(rip, addr, len) {
                hit = Some((thread.tid, rip));
                break;
            }
        }
    }
    if let Some((tid, rip)) = hit {
        return Err(PatchError::ThreadInRange { tid, rip });
    }

    let mut old_protect = 0u32;
    // SAFETY: `addr`/`len` describe the caller's target range; the old protection is stored in
    // `old_protect` and restored below.
    let protected = unsafe {
        VirtualProtect(addr as *mut c_void, len, PAGE_EXECUTE_READWRITE, &mut old_protect)
    };
    if protected == 0 {
        // SAFETY: reads the calling thread's last error.
        return Err(PatchError::Protect(unsafe { GetLastError() }));
    }

    // SAFETY: `VirtualProtect` succeeded for `[addr, addr + len)`, and no other thread can be
    // executing inside it (checked above); `data` is a valid readable slice of `len` bytes and
    // the range cannot overlap `data` unless the caller aliased the site on purpose.
    unsafe {
        std::ptr::copy_nonoverlapping(data.as_ptr(), addr as *mut u8, len);
    }

    // SAFETY: the process pseudo-handle is valid; `[addr, addr + len)` was just written.
    let mut failure = if unsafe { FlushInstructionCache(GetCurrentProcess(), addr as *const c_void, len) } == 0 {
        // SAFETY: reads the calling thread's last error.
        Some(PatchError::Write(unsafe { GetLastError() }))
    } else {
        None
    };

    let mut ignored = 0u32;
    // SAFETY: restores the protection value returned by the earlier `VirtualProtect`.
    if unsafe { VirtualProtect(addr as *mut c_void, len, old_protect, &mut ignored) } == 0
        && failure.is_none()
    {
        // SAFETY: reads the calling thread's last error.
        failure = Some(PatchError::Protect(unsafe { GetLastError() }));
    }

    // `guard` drops here, resuming all suspended threads.
    match failure {
        Some(err) => Err(err),
        None => Ok(()),
    }
}

/// Read `len` bytes at `addr` from the current process via [`ProcessMemory`]
/// (`VirtualQuery` + `ReadProcessMemory`).
///
/// Empty reads return an empty buffer. `addr == 0`, overflow, or a range that is not committed
/// and readable yield [`PatchError::InvalidRange`] / [`PatchError::Unreadable`].
pub fn read_bytes(addr: u64, len: usize) -> Result<Vec<u8>, PatchError> {
    if len == 0 {
        return Ok(Vec::new());
    }
    if !patch::is_valid_range(addr, len) {
        return Err(PatchError::InvalidRange);
    }
    let mut buf = vec![0u8; len];
    let memory = ProcessMemory::new_current();
    match memory.read(addr, &mut buf) {
        Ok(()) => Ok(buf),
        Err(MemError::InvalidAddr(_)) => Err(PatchError::InvalidRange),
        Err(_) => Err(PatchError::Unreadable { addr, len }),
    }
}

/// Verify a 16-byte hook site and overwrite it with an absolute jump to `target`.
///
/// Reads the current 16 bytes at `site`, checks them with [`patch::verify`] against
/// `expected`/`mask` (a mismatch, or an invalid pattern, returns [`PatchError::SiteMismatch`]),
/// then writes [`patch::encode_abs_jump`]`(target)` through [`patch_quiet`]. Returns the original
/// 16 bytes so the site can be restored with [`restore_bytes`].
///
/// No trampoline is created: instructions overwritten at `site` are not relocated or callable
/// through this layer.
pub fn install_abs_jump(
    site: u64,
    expected: &[u8],
    mask: &[u8],
    target: u64,
) -> Result<[u8; DETOUR_LEN], PatchError> {
    let current = read_bytes(site, DETOUR_LEN)?;
    let mut original = [0u8; DETOUR_LEN];
    original.copy_from_slice(&current);
    if !patch::verify(&original, expected, mask) {
        return Err(PatchError::SiteMismatch);
    }
    patch_quiet(site, &patch::encode_abs_jump(target))?;
    Ok(original)
}

/// Put `original` back at `site` through [`patch_quiet`] (the restore half of
/// [`install_abs_jump`]).
pub fn restore_bytes(site: u64, original: &[u8; DETOUR_LEN]) -> Result<(), PatchError> {
    patch_quiet(site, original)
}

/// Address the trampoline jumps back to (`site + DETOUR_LEN`).
///
/// Returns `None` when `site` is zero or the addition overflows `u64`.
pub fn trampoline_return(site: u64) -> Option<u64> {
    if site == 0 {
        return None;
    }
    site.checked_add(DETOUR_LEN as u64)
}

/// Build the [`TRAMPOLINE_LEN`]-byte stub placed in executable memory: the overwritten
/// [`DETOUR_LEN`] bytes verbatim, then an absolute jump to `return_addr`.
///
/// The copied bytes are **not** relocated; see the module note about RIP-relative operands.
pub fn build_trampoline(original: &[u8; DETOUR_LEN], return_addr: u64) -> [u8; TRAMPOLINE_LEN] {
    let mut out = [0u8; TRAMPOLINE_LEN];
    out[..DETOUR_LEN].copy_from_slice(original);
    out[DETOUR_LEN..].copy_from_slice(&patch::encode_abs_jump(return_addr));
    out
}

/// Read the return address encoded in the tail of a trampoline stub, or `None` when the buffer
/// is not [`TRAMPOLINE_LEN`] bytes or its tail is not an absolute jump.
pub fn trampoline_return_target(bytes: &[u8]) -> Option<u64> {
    if bytes.len() != TRAMPOLINE_LEN {
        return None;
    }
    patch::decode_abs_jump(&bytes[DETOUR_LEN..])
}

/// Executable allocation holding one trampoline stub or code block.
pub struct ExecBlock {
    ptr: *mut u8,
    len: usize,
}

// SAFETY: the block owns an independent `VirtualAlloc` region; moving the handle between
// threads does not invalidate the address or the ownership, and `VirtualFree` may run on any
// thread.
unsafe impl Send for ExecBlock {}

impl ExecBlock {
    pub fn alloc(len: usize) -> Result<Self, PatchError> {
        if len == 0 {
            return Err(PatchError::InvalidRange);
        }
        // SAFETY: a fresh reservation/commit request with no caller-supplied address; the
        // returned pointer is checked for null and owned by the returned block.
        let raw = unsafe {
            VirtualAlloc(std::ptr::null_mut(), len, MEM_COMMIT | MEM_RESERVE, PAGE_EXECUTE_READWRITE)
        };
        if raw.is_null() {
            // SAFETY: reads the calling thread's last error.
            return Err(PatchError::Alloc(unsafe { GetLastError() }));
        }
        Ok(Self { ptr: raw as *mut u8, len })
    }

    /// Address of the executable block.
    pub fn address(&self) -> u64 {
        self.ptr as u64
    }

    /// Size in bytes requested at allocation.
    pub fn len(&self) -> usize {
        self.len
    }

    /// Always `false`; [`ExecBlock::alloc`] rejects zero-length allocations.
    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// Write `data` at `offset` inside the block and flush the instruction cache.
    pub fn write(&self, offset: usize, data: &[u8]) -> Result<(), PatchError> {
        let end = offset.checked_add(data.len()).ok_or(PatchError::InvalidRange)?;
        if end > self.len {
            return Err(PatchError::InvalidRange);
        }
        if data.is_empty() {
            return Ok(());
        }
        // SAFETY: `[offset, offset + data.len())` was bounds-checked against the live
        // allocation owned by `self`; the source slice is disjoint from it.
        unsafe {
            std::ptr::copy_nonoverlapping(data.as_ptr(), self.ptr.add(offset), data.len());
        }
        // SAFETY: the process pseudo-handle is valid and the written range is owned by `self`.
        if unsafe { FlushInstructionCache(GetCurrentProcess(), self.ptr.add(offset) as *const c_void, data.len()) } == 0 {
            // SAFETY: reads the calling thread's last error.
            return Err(PatchError::Write(unsafe { GetLastError() }));
        }
        Ok(())
    }
}

impl fmt::Debug for ExecBlock {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ExecBlock")
            .field("addr", &format_args!("{:#X}", self.ptr as usize))
            .field("len", &self.len)
            .finish()
    }
}

impl Drop for ExecBlock {
    fn drop(&mut self) {
        // SAFETY: `self.ptr` came from `VirtualAlloc(MEM_RESERVE | MEM_COMMIT)` and is released
        // once here with `MEM_RELEASE` (size 0 releases the whole allocation).
        unsafe {
            VirtualFree(self.ptr as *mut c_void, 0, MEM_RELEASE);
        }
    }
}

/// A prepared or installed detour plus its trampoline.
///
/// `prepare_*` verifies the site and builds the trampoline without touching the site;
/// [`Detour::commit`] writes the patch through [`patch_quiet`]; [`Detour::uninstall`] restores
/// the original bytes. The upstream hooks never free their trampolines (a thread may still be
/// on its way out through one), so a successful [`Detour::uninstall`] leaks the executable block
/// on purpose; a detour that was prepared but never committed frees it on drop.
pub struct Detour {
    site: u64,
    target: u64,
    original: Vec<u8>,
    patch: Vec<u8>,
    trampoline: u64,
    block: Option<ExecBlock>,
    installed: bool,
    committed: bool,
    chain: bool,
}

impl Detour {
    pub fn site(&self) -> u64 {
        self.site
    }

    pub fn target(&self) -> u64 {
        self.target
    }

    /// Entry address of the trampoline that runs the original bytes.
    pub fn trampoline(&self) -> u64 {
        self.trampoline
    }

    /// Original site bytes captured by `prepare_*` (16, 14, 13 or 5 bytes for a chain).
    pub fn original(&self) -> &[u8] {
        &self.original
    }

    pub fn is_installed(&self) -> bool {
        self.installed
    }

    /// Whether this detour chains in front of another mod's `E9 rel32` hook.
    pub fn is_chained(&self) -> bool {
        self.chain
    }

    /// Write the prepared patch over the site through [`patch_quiet`].
    pub fn commit(&mut self) -> Result<(), PatchError> {
        if self.installed {
            return Ok(());
        }
        patch_quiet(self.site, &self.patch)?;
        self.installed = true;
        self.committed = true;
        Ok(())
    }

    /// Put the original bytes back at the site. The trampoline is kept alive (upstream never
    /// frees it).
    ///
    /// On error the detour is left as-is and `Drop` retries the restore.
    pub fn uninstall(mut self) -> Result<(), PatchError> {
        if self.installed {
            patch_quiet(self.site, &self.original)?;
            self.installed = false;
        }
        if self.committed {
            if let Some(block) = self.block.take() {
                std::mem::forget(block);
            }
        }
        Ok(())
    }
}

impl fmt::Debug for Detour {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Detour")
            .field("site", &format_args!("{:#X}", self.site))
            .field("target", &format_args!("{:#X}", self.target))
            .field("trampoline", &format_args!("{:#X}", self.trampoline))
            .field("installed", &self.installed)
            .field("chain", &self.chain)
            .finish()
    }
}

impl Drop for Detour {
    fn drop(&mut self) {
        if self.installed {
            match patch_quiet(self.site, &self.original) {
                Ok(()) => self.installed = false,
                Err(_) => {
                    // The site still jumps into our hook; keep the trampoline alive rather than
                    // freeing code a thread might still be running.
                    if let Some(block) = self.block.take() {
                        std::mem::forget(block);
                    }
                    return;
                }
            }
        }
        // A committed detour leaks its trampoline like upstream; a prepared-but-never-committed
        // detour frees its block on drop.
        if self.committed {
            if let Some(block) = self.block.take() {
                std::mem::forget(block);
            }
        }
    }
}

/// Find a `MEM_FREE` region within `jmp rel32` reach of `to` and allocate `n` bytes of
/// `PAGE_EXECUTE_READWRITE` memory there (upstream `allocNear`, `heavy_weight.cpp:3329`).
///
/// Scans allocation granules downward from `to & ~(gran - 1)` then upward, within
/// `±0x7FF00000`, and commits the first free region of at least `n` bytes.
pub fn alloc_near(to: u64, n: usize) -> Option<*mut u8> {
    if n == 0 || to < 0x10000 {
        return None;
    }
    let mut si = SystemInfo::default();
    // SAFETY: `si` is a writable SYSTEM_INFO.
    unsafe { GetSystemInfo(&mut si) };
    let gran = u64::from(si.allocation_granularity);
    if gran == 0 || !gran.is_power_of_two() {
        return None;
    }
    let reach: u64 = 0x7FF0_0000;
    let min = si.min_app_addr as usize as u64;
    let max = si.max_app_addr as usize as u64;
    let base = to & !(gran - 1);
    for dir in [-1i128, 1i128] {
        let mut a: i128 = base as i128 + if dir > 0 { gran as i128 } else { 0 };
        let steps = reach / gran;
        for _ in 0..steps {
            if a < min as i128 || a > max as i128 {
                break;
            }
            let addr = a as u64;
            let mut mbi = MemoryBasicInformation::default();
            // SAFETY: `mbi` is a writable MEMORY_BASIC_INFORMATION of the right size.
            let got = unsafe {
                VirtualQuery(addr as *const c_void, &mut mbi, size_of::<MemoryBasicInformation>())
            };
            if got == size_of::<MemoryBasicInformation>()
                && mbi.state == MEM_FREE
                && mbi.region_size >= n
            {
                // SAFETY: the queried range is free; reserve and commit `n` bytes there.
                let p = unsafe {
                    VirtualAlloc(
                        addr as *mut c_void,
                        n,
                        MEM_RESERVE | MEM_COMMIT,
                        PAGE_EXECUTE_READWRITE,
                    )
                };
                if !p.is_null() {
                    return Some(p as *mut u8);
                }
            }
            a += dir * gran as i128;
        }
    }
    None
}

/// Verify the site against `expected`/`mask` (the full signature — at least
/// [`DetourKind::len`] bytes, e.g. the 15-byte `kSigRow` for the 13-byte `MovRaxJmp13`) and
/// build a [`Detour`] with the upstream trampoline layout
/// `overwritten || FF 25 00 00 00 00 || back` (`overwritten` = the first `kind.len()` bytes).
///
/// Nothing is written to the site until [`Detour::commit`].
pub fn prepare_detour(
    site: u64,
    expected: &[u8],
    mask: &[u8],
    target: u64,
    kind: DetourKind,
) -> Result<Detour, PatchError> {
    let len = kind.len();
    let check_len = if expected.is_empty() && mask.is_empty() {
        len
    } else {
        expected.len().max(len)
    };
    if !patch::is_valid_range(site, check_len) {
        return Err(PatchError::InvalidRange);
    }
    let current = read_bytes(site, check_len)?;
    if !patch::site_matches(&current, expected, mask) {
        return Err(PatchError::SiteMismatch);
    }
    let original = current[..len].to_vec();
    let return_addr = site.checked_add(len as u64).ok_or(PatchError::InvalidRange)?;
    let stub = patch::build_trampoline_len(&original, return_addr);
    let block = ExecBlock::alloc(64)?;
    block.write(0, &stub)?;
    let trampoline = block.address();
    Ok(Detour {
        site,
        target,
        original,
        patch: kind.encode(target),
        trampoline,
        block: Some(block),
        installed: false,
        committed: false,
        chain: false,
    })
}

/// [`prepare_detour`] followed by [`Detour::commit`].
pub fn install_detour_kind(
    site: u64,
    expected: &[u8],
    mask: &[u8],
    target: u64,
    kind: DetourKind,
) -> Result<Detour, PatchError> {
    let mut detour = prepare_detour(site, expected, mask, target, kind)?;
    detour.commit()?;
    Ok(detour)
}

/// Prepare the upstream "chain in front of another mod's hook" detour (`chainIn`,
/// `heavy_weight.cpp:3343`).
///
/// The site must start with `E9 rel32` (another mod's jump) followed by the game's unchanged
/// bytes matching `sig[5..]`. A 64-byte block is allocated near the site by [`alloc_near`]:
/// `block + 0` jumps to `target` and `block + 32` jumps to the other mod's destination (the
/// trampoline). The patch is a 5-byte `E9 rel32` to the block; nothing is written until
/// [`Detour::commit`].
pub fn prepare_chained_detour(site: u64, sig: &[u8], target: u64) -> Result<Detour, PatchError> {
    if sig.len() < patch::REL32_JUMP_LEN {
        return Err(PatchError::SiteMismatch);
    }
    if !patch::is_valid_range(site, sig.len()) {
        return Err(PatchError::InvalidRange);
    }
    let current = read_bytes(site, sig.len())?;
    if !patch::chain_signature_matches(&current, sig) {
        return Err(PatchError::SiteMismatch);
    }
    let next = patch::decode_rel32_jump(site, &current).ok_or(PatchError::SiteMismatch)?;
    let ptr = alloc_near(site, 64).ok_or(PatchError::Alloc(0))?;
    let block = ExecBlock { ptr, len: 64 };
    let block_addr = block.address();
    let mut front = Vec::with_capacity(14);
    front.extend_from_slice(&patch::JMP_PREFIX);
    front.extend_from_slice(&target.to_le_bytes());
    block.write(0, &front)?;
    let mut back = Vec::with_capacity(14);
    back.extend_from_slice(&patch::JMP_PREFIX);
    back.extend_from_slice(&next.to_le_bytes());
    block.write(32, &back)?;
    let Some(patch) = patch::encode_rel32_jump(site, block_addr) else {
        return Err(PatchError::InvalidRange);
    };
    Ok(Detour {
        site,
        target,
        original: current[..patch::REL32_JUMP_LEN].to_vec(),
        patch: patch.to_vec(),
        trampoline: block_addr + 32,
        block: Some(block),
        installed: false,
        committed: false,
        chain: true,
    })
}

/// Verify a 16-byte hook site, install an absolute jump to `target`, and return a [`Detour`]
/// whose [`Detour::trampoline`] runs the overwritten original bytes.
///
/// Steps: read the site, verify against `expected`/`mask` ([`patch::verify`]), allocate
/// [`TRAMPOLINE_LEN`] bytes of `PAGE_EXECUTE_READWRITE` memory ([`ExecBlock`]), write
/// [`build_trampoline`]`(original, site + 16)` and flush it, then write the detour through
/// [`patch_quiet`]. Any failure leaves the site untouched (or frees a fresh allocation).
///
/// The trampoline copies the first 16 bytes verbatim; the caller is responsible for choosing a
/// site whose prologue is position-independent.
pub fn install_detour(
    site: u64,
    expected: &[u8],
    mask: &[u8],
    target: u64,
) -> Result<Detour, PatchError> {
    if !patch::is_valid_range(site, DETOUR_LEN) {
        return Err(PatchError::InvalidRange);
    }
    let current = read_bytes(site, DETOUR_LEN)?;
    let mut original = [0u8; DETOUR_LEN];
    original.copy_from_slice(&current);
    if !patch::verify(&original, expected, mask) {
        return Err(PatchError::SiteMismatch);
    }
    let return_addr = trampoline_return(site).ok_or(PatchError::InvalidRange)?;
    let stub = build_trampoline(&original, return_addr);
    let block = ExecBlock::alloc(TRAMPOLINE_LEN)?;
    block.write(0, &stub)?;
    let trampoline = block.address();
    patch_quiet(site, &patch::encode_abs_jump(target))?;
    Ok(Detour {
        site,
        target,
        original: original.to_vec(),
        patch: patch::encode_abs_jump(target).to_vec(),
        trampoline,
        block: Some(block),
        installed: true,
        committed: true,
        chain: false,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::mem::{align_of, offset_of};

    fn runtime_offset(field: *const u64, base: *const Context) -> usize {
        field as usize - base as usize
    }

    #[test]
    fn context_size_and_alignment() {
        assert_eq!(size_of::<Context>(), 1232);
        assert_eq!(align_of::<Context>(), 16);
        assert_eq!(size_of::<ThreadEntry32>(), 28);
    }

    #[test]
    fn context_rip_offset_is_248() {
        assert_eq!(offset_of!(Context, rip), 248);
        // Runtime pointer-difference cross-check of the same fact.
        let ctx = Context::default();
        assert_eq!(runtime_offset(&ctx.rip as *const u64, &ctx as *const Context), 248);
        assert_eq!(runtime_offset(&ctx.rip as *const u64, &ctx as *const Context), 0xF8);
    }

    #[test]
    fn context_field_offsets_match_sdk() {
        assert_eq!(offset_of!(Context, p1_home), 0x00);
        assert_eq!(offset_of!(Context, p6_home), 0x28);
        assert_eq!(offset_of!(Context, context_flags), 0x30);
        assert_eq!(offset_of!(Context, mx_csr), 0x34);
        assert_eq!(offset_of!(Context, seg_cs), 0x38);
        assert_eq!(offset_of!(Context, eflags), 0x44);
        assert_eq!(offset_of!(Context, dr0), 0x48);
        assert_eq!(offset_of!(Context, dr7), 0x70);
        assert_eq!(offset_of!(Context, rax), 0x78);
        assert_eq!(offset_of!(Context, rsp), 0x98);
        assert_eq!(offset_of!(Context, r15), 0xF0);
        assert_eq!(offset_of!(Context, flt_save), 0x100);
        assert_eq!(offset_of!(Context, vector_register), 0x300);
        assert_eq!(offset_of!(Context, vector_control), 0x4A0);
        assert_eq!(offset_of!(Context, debug_control), 0x4A8);
        assert_eq!(offset_of!(Context, last_branch_to_rip), 0x4B0);
        assert_eq!(offset_of!(Context, last_exception_from_rip), 0x4C8);
    }

    #[test]
    fn context_default_zeroed_and_flags() {
        let mut ctx = Context::default();
        assert_eq!(ctx.rip, 0);
        assert_eq!(ctx.context_flags, 0);
        ctx.context_flags = CONTEXT_CONTROL;
        ctx.rip = 0x7FF6_0000_1234;
        let formatted = format!("{ctx:?}");
        assert!(formatted.contains("rip: 0x7FF600001234"));
        assert_eq!(CONTEXT_AMD64, 0x0010_0000);
        assert_eq!(CONTEXT_CONTROL, 0x0010_0001);
        assert_eq!(CONTEXT_INTEGER, 0x0010_0002);
        assert_eq!(CONTEXT_FULL, 0x0010_000B);
    }

    #[test]
    fn win32_constants() {
        assert_eq!(TH32CS_SNAPTHREAD, 0x4);
        assert_eq!(THREAD_SUSPEND_RESUME, 0x0002);
        assert_eq!(THREAD_GET_CONTEXT, 0x0008);
        assert_eq!(THREAD_QUERY_INFORMATION, 0x0040);
        assert_eq!(THREAD_ACCESS, 0x004A);
        assert_eq!(PAGE_EXECUTE_READWRITE, 0x40);
        assert_eq!(ERROR_NO_MORE_FILES, 18);
        assert_eq!(INVALID_HANDLE_VALUE, !0usize as Handle);
    }

    #[test]
    fn patch_error_display_and_traits() {
        let cases: [(PatchError, &str); 15] = [
            (PatchError::Unsupported, "unsupported"),
            (PatchError::OpenProcess(5), "OpenProcess"),
            (PatchError::OpenThread(5), "OpenThread"),
            (PatchError::Snapshot(8), "snapshot"),
            (PatchError::Suspend(6), "SuspendThread"),
            (PatchError::Resume(6), "ResumeThread"),
            (PatchError::GetContext(5), "GetThreadContext"),
            (PatchError::ThreadInRange { tid: 42, rip: 0x7FF6_1000 }, "42"),
            (PatchError::Protect(87), "VirtualProtect"),
            (PatchError::Alloc(87), "VirtualAlloc"),
            (PatchError::Write(0), "write"),
            (PatchError::Unreadable { addr: 0x1000, len: 16 }, "unreadable"),
            (PatchError::SiteMismatch, "site"),
            (PatchError::NoThreads, "no other threads"),
            (PatchError::InvalidRange, "invalid patch range"),
        ];
        for (err, needle) in cases {
            let text = err.to_string();
            assert!(text.contains(needle), "{err:?} -> {text:?} lacks {needle:?}");
            assert!(!text.is_empty());
            let copied = err;
            assert_eq!(copied, err);
        }
        assert!(PatchError::Unreadable { addr: 0x1000, len: 16 }
            .to_string()
            .contains("0x1000"));
        let boxed: Box<dyn std::error::Error> = Box::new(PatchError::SiteMismatch);
        assert!(boxed.to_string().contains("site"));
    }

    #[test]
    fn empty_guard_has_no_threads_and_drops_safely() {
        let guard = PatchGuard::empty_for_test();
        assert_eq!(guard.suspended_count(), 0);
        assert_eq!(guard.thread_rips(), Ok(Vec::new()));
        assert_eq!(guard.any_rip_in(0x1000, 16), None);
        assert_eq!(guard.check_any_rip_in(0x1000, 16), Ok(None));
        assert_eq!(guard.check_any_rip_in(0, usize::MAX), Ok(None));
        assert!(format!("{guard:?}").contains("PatchGuard"));
        assert!(guard.resume().is_ok());
        assert_eq!(PatchError::Resume(0), PatchError::Resume(0));
    }

    #[test]
    fn read_bytes_rejects_invalid_ranges_without_syscalls() {
        assert_eq!(read_bytes(0, 1), Err(PatchError::InvalidRange));
        assert_eq!(read_bytes(0, DETOUR_LEN), Err(PatchError::InvalidRange));
        assert_eq!(read_bytes(u64::MAX, 2), Err(PatchError::InvalidRange));
        assert_eq!(read_bytes(u64::MAX - 15, DETOUR_LEN), Err(PatchError::InvalidRange));
        // Empty reads are answered before touching the OS.
        assert_eq!(read_bytes(0, 0), Ok(Vec::new()));
        assert_eq!(read_bytes(0x1000, 0), Ok(Vec::new()));
    }

    #[test]
    fn patch_quiet_rejects_invalid_ranges_without_syscalls() {
        assert_eq!(patch_quiet(0, &[0x90]), Err(PatchError::InvalidRange));
        assert_eq!(patch_quiet(u64::MAX, &[0x90, 0x90]), Err(PatchError::InvalidRange));
        // Empty writes succeed immediately.
        assert_eq!(patch_quiet(0, &[]), Ok(()));
        assert_eq!(patch_quiet(0x1000, &[]), Ok(()));
        // Overflowing DETOUR_LEN range is rejected too.
        assert_eq!(patch_quiet(u64::MAX - 15, &[0u8; DETOUR_LEN]), Err(PatchError::InvalidRange));
    }

    #[test]
    fn install_and_restore_reject_zero_site() {
        assert_eq!(install_abs_jump(0, &[], &[], 0x401000), Err(PatchError::InvalidRange));
        assert_eq!(install_abs_jump(0, &[0xCC; 16], &[1; 16], 0), Err(PatchError::InvalidRange));
        let original = [0xCCu8; DETOUR_LEN];
        assert_eq!(restore_bytes(0, &original), Err(PatchError::InvalidRange));
        assert_eq!(restore_bytes(u64::MAX, &original), Err(PatchError::InvalidRange));
    }

    #[test]
    fn trampoline_stub_layout_and_return_target() {
        let original: [u8; DETOUR_LEN] = std::array::from_fn(|i| (i as u8).wrapping_mul(7) ^ 0xA5);
        let stub = build_trampoline(&original, 0x7FF6_1234_5678);
        assert_eq!(stub.len(), TRAMPOLINE_LEN);
        assert_eq!(TRAMPOLINE_LEN, 32);
        assert_eq!(&stub[..DETOUR_LEN], &original);
        assert_eq!(&stub[DETOUR_LEN..DETOUR_LEN + 6], &patch::JMP_PREFIX);
        assert_eq!(trampoline_return_target(&stub), Some(0x7FF6_1234_5678));
        // Bit-pattern targets round-trip even when non-canonical.
        for target in [0u64, 1, u64::MAX, 0xDEAD_BEEF_CAFE_BABE] {
            let stub = build_trampoline(&original, target);
            assert_eq!(trampoline_return_target(&stub), Some(target));
        }
    }

    #[test]
    fn trampoline_decode_rejects_bad_buffers() {
        let original = [0x90u8; DETOUR_LEN];
        let stub = build_trampoline(&original, 0x1000);
        assert_eq!(trampoline_return_target(&[]), None);
        assert_eq!(trampoline_return_target(&stub[..TRAMPOLINE_LEN - 1]), None);
        let mut longer = stub.to_vec();
        longer.push(0);
        assert_eq!(trampoline_return_target(&longer), None);
        let mut bad_pred = stub;
        bad_pred[DETOUR_LEN] = 0xE9;
        assert_eq!(trampoline_return_target(&bad_pred), None);
        let mut bad_pad = stub;
        bad_pad[TRAMPOLINE_LEN - 1] = 0x00;
        assert_eq!(trampoline_return_target(&bad_pad), None);
    }

    #[test]
    fn trampoline_return_boundaries() {
        assert_eq!(trampoline_return(0), None);
        assert_eq!(trampoline_return(0x1000), Some(0x1010));
        assert_eq!(trampoline_return(u64::MAX - 16), Some(u64::MAX));
        assert_eq!(trampoline_return(u64::MAX - 15), None);
        assert_eq!(trampoline_return(u64::MAX), None);
    }

    #[test]
    fn exec_block_alloc_write_read_and_free() {
        assert_eq!(ExecBlock::alloc(0).err(), Some(PatchError::InvalidRange));
        let block = ExecBlock::alloc(TRAMPOLINE_LEN).expect("VirtualAlloc should succeed");
        assert!(!block.ptr.is_null());
        // The allocation is RWX, so it can be written directly and read back.
        let pattern: [u8; 8] = [1, 2, 3, 4, 5, 6, 7, 8];
        // SAFETY: `block.ptr` is a live allocation of at least 32 bytes.
        unsafe {
            std::ptr::copy_nonoverlapping(pattern.as_ptr(), block.ptr, pattern.len());
        }
        // SAFETY: reading the 8 bytes just written to the live allocation.
        let read_back = unsafe { std::slice::from_raw_parts(block.ptr, 8) };
        assert_eq!(read_back, &pattern);
        // Dropping `block` calls VirtualFree; a second allocation must still work afterwards.
        drop(block);
        let again = ExecBlock::alloc(8).expect("alloc after free");
        assert!(!again.ptr.is_null());
    }

    #[test]
    fn win32_struct_layouts_match_sdk() {
        assert_eq!(size_of::<SystemInfo>(), 48);
        assert_eq!(size_of::<MemoryBasicInformation>(), 48);
        assert_eq!(offset_of!(MemoryBasicInformation, region_size), 24);
        assert_eq!(offset_of!(MemoryBasicInformation, state), 32);
        assert_eq!(MEM_FREE, 0x0001_0000);
    }

    extern "system" fn detour_target_fn() -> u32 {
        0x1234
    }

    fn call_u32(addr: u64) -> u32 {
        // SAFETY: the test only passes addresses of executable test stubs it just allocated.
        let f: unsafe extern "system" fn() -> u32 = unsafe { std::mem::transmute(addr) };
        // SAFETY: the stub follows the Windows x64 C ABI and takes no arguments.
        unsafe { f() }
    }

    fn fake_site(kind: DetourKind) -> (ExecBlock, u64, Vec<u8>) {
        let block = ExecBlock::alloc(64).expect("VirtualAlloc");
        let mut bytes = vec![0x90u8; kind.len()];
        // mov eax, 42; ret; nop padding
        let code = [0xB8u8, 0x2A, 0x00, 0x00, 0x00, 0xC3];
        bytes[..code.len()].copy_from_slice(&code);
        block.write(0, &bytes).expect("write fake site");
        let addr = block.address();
        (block, addr, bytes)
    }

    #[test]
    fn prepare_commit_uninstall_all_lengths_and_trampoline_layout() {
        let target = detour_target_fn as *const () as u64;
        for kind in DetourKind::ALL {
            let (block, addr, orig) = fake_site(kind);
            let mut detour = prepare_detour(addr, &orig, &vec![1u8; orig.len()], target, kind)
                .unwrap_or_else(|e| panic!("{kind:?}: {e}"));
            // Prepared, not committed: site bytes are untouched and the trampoline already runs.
            assert_eq!(read_bytes(addr, kind.len()).unwrap(), orig);
            assert!(!detour.is_installed());
            assert_eq!(detour.original(), orig.as_slice());
            assert_eq!(detour.trampoline() % 16, 0);

            let tramp = detour.trampoline();
            let stub = read_bytes(tramp, orig.len() + patch::TRAMPOLINE_TAIL_LEN).unwrap();
            assert_eq!(stub, patch::build_trampoline_len(&orig, addr + kind.len() as u64));
            assert_eq!(
                patch::trampoline_return_target_len(&stub, orig.len()),
                Some(addr + kind.len() as u64)
            );
            assert_eq!(call_u32(tramp), 42, "{kind:?} trampoline");

            detour.commit().unwrap();
            assert!(detour.is_installed());
            let patched = read_bytes(addr, kind.len()).unwrap();
            assert_eq!(patched, kind.encode(target), "{kind:?} patch bytes");
            assert_eq!(kind.decode(&patched), Some(target));
            assert_eq!(call_u32(addr), 0x1234, "{kind:?} detour call");

            detour.uninstall().unwrap();
            assert_eq!(read_bytes(addr, kind.len()).unwrap(), orig);
            assert_eq!(call_u32(addr), 42, "{kind:?} restored");
            drop(block);
        }
    }

    #[test]
    fn prepared_detour_rejects_mismatch_and_invalid_ranges() {
        let (block, addr, orig) = fake_site(DetourKind::AbsIndirect14);
        let bad = vec![0xCCu8; 14];
        assert_eq!(
            prepare_detour(addr, &bad, &vec![1u8; 14], 0x1000, DetourKind::AbsIndirect14).err(),
            Some(PatchError::SiteMismatch)
        );
        assert_eq!(
            prepare_detour(0, &[], &[], 0x1000, DetourKind::AbsIndirect14).err(),
            Some(PatchError::InvalidRange)
        );
        assert_eq!(
            prepare_detour(u64::MAX - 4, &[], &[], 0x1000, DetourKind::MovRaxJmp13).err(),
            Some(PatchError::InvalidRange)
        );
        // Empty expected/mask keeps the legacy "accept any bytes" semantics.
        let mut detour = prepare_detour(addr, &[], &[], 0x1000, DetourKind::AbsIndirect14).unwrap();
        detour.commit().unwrap();
        detour.uninstall().unwrap();
        assert_eq!(read_bytes(addr, 14).unwrap(), orig);
        drop(block);
    }

    #[test]
    fn chained_detour_goes_in_front_of_another_hook() {
        let next_block = ExecBlock::alloc(64).expect("VirtualAlloc");
        next_block.write(0, &[0xB8, 0x07, 0x00, 0x00, 0x00, 0xC3]).unwrap();
        let next = next_block.address();
        assert_eq!(call_u32(next), 7);

        let site_block = ExecBlock::alloc(64).expect("VirtualAlloc");
        let site = site_block.address();
        let sig: [u8; 15] = [0xE9, 0, 0, 0, 0, 0x56, 0x57, 0x48, 0x83, 0xEC, 0x28, 0x83, 0x79, 0x10, 0x00];
        let jump = patch::encode_rel32_jump(site, next).expect("next within rel32");
        let mut site_bytes = sig.to_vec();
        site_bytes[..5].copy_from_slice(&jump);
        site_bytes[5..15].copy_from_slice(&sig[5..15]);
        site_block.write(0, &site_bytes).unwrap();

        // Wrong tail bytes are rejected before any allocation.
        let mut bad = sig;
        bad[10] = 0xEE;
        assert_eq!(prepare_chained_detour(site, &bad, 0x1000).err(), Some(PatchError::SiteMismatch));

        let target = detour_target_fn as *const () as u64;
        let mut detour = prepare_chained_detour(site, &sig, target).expect("chain prepare");
        assert!(detour.is_chained());
        assert_eq!(detour.original(), &jump);
        assert_eq!(read_bytes(site, 5).unwrap(), jump);
        let tramp = detour.trampoline();
        assert_eq!(tramp % 32, 0);
        let block = tramp - 32;
        let front = read_bytes(block, 14).unwrap();
        assert_eq!(&front[..6], &patch::JMP_PREFIX);
        assert_eq!(&front[6..], &target.to_le_bytes());
        let back = read_bytes(tramp, 14).unwrap();
        assert_eq!(&back[..6], &patch::JMP_PREFIX);
        assert_eq!(&back[6..], &next.to_le_bytes());
        // The block must be within rel32 of the site.
        assert!(patch::encode_rel32_jump(site, block).is_some());

        detour.commit().unwrap();
        let patched = read_bytes(site, 5).unwrap();
        assert_eq!(patch::decode_rel32_jump(site, &patched), Some(block));
        assert_eq!(&read_bytes(site, 15).unwrap()[5..], &sig[5..]);
        assert_eq!(call_u32(site), 0x1234);
        assert_eq!(call_u32(tramp), 7);

        detour.uninstall().unwrap();
        assert_eq!(read_bytes(site, 5).unwrap(), jump);
        assert_eq!(call_u32(site), 7);
        drop(site_block);
        drop(next_block);
    }

    #[test]
    fn alloc_near_returns_memory_within_reach() {
        let block = ExecBlock::alloc(64).expect("VirtualAlloc");
        let here = block.address();
        let p = alloc_near(here, 64).expect("free page near an allocation");
        let dist = (p as u64).abs_diff(here);
        assert!(dist <= 0x7FFF_0000, "distance {dist:#x}");
        assert_eq!(p as usize % 0x10000, 0);
        // SAFETY: `p` came from `VirtualAlloc(MEM_RESERVE | MEM_COMMIT)` in `alloc_near`.
        assert_ne!(unsafe { VirtualFree(p as *mut c_void, 0, MEM_RELEASE) }, 0);
        assert!(alloc_near(0, 64).is_none());
        assert!(alloc_near(here, 0).is_none());
        drop(block);
    }

    #[test]
    fn install_detour_rejects_invalid_ranges_and_mismatch() {
        assert_eq!(install_detour(0, &[], &[], 0x401000).err(), Some(PatchError::InvalidRange));
        assert_eq!(
            install_detour(u64::MAX - 15, &[], &[], 0x401000).err(),
            Some(PatchError::InvalidRange)
        );
        // A readable static buffer whose bytes do not match the expected pattern is refused
        // before anything is written.
        static SITE: [u8; DETOUR_LEN] = [0x90; DETOUR_LEN];
        let addr = SITE.as_ptr() as u64;
        let expected = [0xCCu8; DETOUR_LEN];
        let mask = [1u8; DETOUR_LEN];
        assert_eq!(
            install_detour(addr, &expected, &mask, 0x401000).err(),
            Some(PatchError::SiteMismatch)
        );
        // The static bytes are still untouched.
        assert_eq!(read_bytes(addr, DETOUR_LEN), Ok(SITE.to_vec()));
    }
}
