//! VISE C ABI 1.10 host adapter for GTA-VI-PETs.
//!
//! Host glue: lifecycle, native dispatch, game image identity,
//! menu state, event bus and drawing all go through `vise_host_api_v1`. Native calls never fall
//! back to ViceHook's fiber-gated bridge; a missing hash is reported once with its hex value.

#![forbid(unsafe_op_in_unsafe_fn)]

pub mod adapters;
pub mod assets;
pub mod draw;
pub mod pet_host;

pub use pets_win as win;

/// Stable domain API facade (§12.2/§12.3). Host adapters implement `pets_core::ports::*`
/// and are injected into `PetsEngine` at the composition root once their VISE bindings land;
/// no port is substituted with an empty adapter.
pub use pets_core::api::{ApiVersion, Command, Event, PetsEngine, PetsError, PetsResult, Ports};
pub use pets_core::ports as domain_ports;

use std::ffi::CString;
use std::fs::File;
use std::io::Write;
use std::path::PathBuf;
use std::collections::HashSet;
use std::sync::atomic::{AtomicPtr, AtomicU32, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::Instant;

use pets_abi::{
    vise_host_api_v1, vise_native_ctx_v1, vise_status_t, vise_str_view_t,
    vise_target_image_info_v1, VISE_ERR_NOT_FOUND, VISE_EVENT_EMIT_NONE, VISE_LOG_INFO,
    VISE_NATIVE_MAX_ARGS, VISE_OK,
};
use pets_native::NativeResult;

/// Capability bits cached from `query_capability` at plugin init.
pub const CAP_NATIVES: u32 = 1 << 0;
pub const CAP_OVERLAY_DRAW: u32 = 1 << 1;
pub const CAP_KEYBOARD: u32 = 1 << 2;
pub const CAP_EVENTS: u32 = 1 << 3;
pub const CAP_PAUSE_MENU: u32 = 1 << 4;
pub const CAP_SCRIPT_TICK: u32 = 1 << 5;
pub const CAP_HOOKS: u32 = 1 << 6;
pub const CAP_TARGET_IMAGE: u32 = 1 << 7;
pub const CAP_LOG_READ: u32 = 1 << 8;

static HOST: AtomicPtr<vise_host_api_v1> = AtomicPtr::new(std::ptr::null_mut());
static CAPS: AtomicU32 = AtomicU32::new(0);

struct LogState {
    dir: OnceLock<PathBuf>,
    file: Mutex<Option<File>>,
    t0: OnceLock<Instant>,
}

static LOG: LogState = LogState {
    dir: OnceLock::new(),
    file: Mutex::new(None),
    t0: OnceLock::new(),
};

/// Bind the VISE ABI 1.10 host table and cache its runtime capabilities.
///
/// Returns `false` when the host ABI is older than 1.10 or the table is incomplete.
pub fn init_host(ptr: *const vise_host_api_v1) -> bool {
    if ptr.is_null() {
        return false;
    }
    // SAFETY: VISE passes a live host table for the life of the plugin.
    let host = unsafe { &*ptr };
    if host.abi_major != pets_abi::VISE_ABI_MAJOR
        || host.abi_minor < pets_abi::VISE_ABI_MINOR
        || host.size < std::mem::size_of::<vise_host_api_v1>() as u32
        || host.query_capability.is_none()
    {
        return false;
    }
    HOST.store(ptr as *mut vise_host_api_v1, Ordering::Release);
    let mut caps = 0u32;
    for (name, bit) in [
        ("natives", CAP_NATIVES),
        ("overlay_draw", CAP_OVERLAY_DRAW),
        ("keyboard", CAP_KEYBOARD),
        ("events", CAP_EVENTS),
        ("pause_menu", CAP_PAUSE_MENU),
        ("script_tick", CAP_SCRIPT_TICK),
        ("hooks", CAP_HOOKS),
        ("target_image", CAP_TARGET_IMAGE),
        ("log_read", CAP_LOG_READ),
    ] {
        let mut present = 0i32;
        let ok = unsafe {
            (host.query_capability.unwrap())(
                host.ctx,
                vise_str_view_t::from_bytes(name.as_bytes()),
                &mut present,
            )
        };
        if ok == VISE_OK && present != 0 {
            caps |= bit;
        }
    }
    CAPS.store(caps, Ordering::Release);
    true
}

/// Clear the host table (called during shutdown).
pub fn shutdown_host() {
    HOST.store(std::ptr::null_mut(), Ordering::Release);
    CAPS.store(0, Ordering::Release);
    if let Ok(mut guard) = LOG.file.lock() {
        *guard = None;
    }
}

/// Borrow the bound host table; only valid between `init_host` and `shutdown_host`.
pub fn host() -> Option<&'static vise_host_api_v1> {
    let p = HOST.load(Ordering::Acquire);
    if p.is_null() {
        None
    } else {
        // SAFETY: the pointer is owned by VISE and kept alive through shutdown; `shutdown_host`
        // publishes its null store with Release before callbacks finish.
        Some(unsafe { &*p })
    }
}

pub fn caps() -> u32 {
    CAPS.load(Ordering::Acquire)
}

pub fn has_cap(bit: u32) -> bool {
    caps() & bit != 0
}

/// Set the directory for `GTA-VI-PETs.log` and open it.
pub fn open_log(dir: &PathBuf) {
    let _ = LOG.dir.set(dir.clone());
    if let Ok(mut guard) = LOG.file.lock() {
        *guard = File::create(dir.join("GTA-VI-PETs.log")).ok();
    }
    LOG.t0.get_or_init(Instant::now);
}

pub fn log_dir() -> Option<&'static PathBuf> {
    LOG.dir.get()
}

/// Write one line to `GTA-VI-PETs.log` and VISE's host log (with `[GTA-VI-PETs]` prefix).
pub fn log_line(line: &str) {
    let t = LOG.t0.get_or_init(Instant::now).elapsed().as_secs_f64();
    if let Ok(mut guard) = LOG.file.lock() {
        if let Some(f) = guard.as_mut() {
            let _ = writeln!(f, "{t:8.2} {line}");
            let _ = f.flush();
        }
    }
    if let Some(h) = host() {
        if let Some(log) = h.log {
            let msg = format!("[GTA-VI-PETs] {line}");
            // SAFETY: `msg` is a live UTF-8 buffer for the synchronous call.
            unsafe { log(h.ctx, VISE_LOG_INFO, vise_str_view_t::from_str(&msg)) };
        }
    }
}

/// Hashes whose `invoke_native` call failed; each gets exactly one explicit log line.
static WARNED_NATIVES: OnceLock<Mutex<HashSet<u64>>> = OnceLock::new();

fn warn_native_failure(id: u64, status: vise_status_t) {
    let fresh = {
        let mut set = WARNED_NATIVES
            .get_or_init(|| Mutex::new(HashSet::new()))
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        set.insert(id)
    };
    if fresh {
        log_line(&format!(
            "vise_native: native 0x{id:016X} unavailable (status={status}); no ViceHook fallback"
        ));
    }
}

/// Invoke a hash-addressed game native strictly through VISE ABI 1.1 `invoke_native`.
/// Must be called on the script tick thread.
pub fn vise_native_status(id: u64, args: &[u64]) -> (vise_status_t, NativeResult) {
    if !has_cap(CAP_NATIVES) {
        warn_native_failure(id, VISE_ERR_NOT_FOUND);
        return (VISE_ERR_NOT_FOUND, NativeResult::default());
    }
    let Some(h) = host() else {
        warn_native_failure(id, VISE_ERR_NOT_FOUND);
        return (VISE_ERR_NOT_FOUND, NativeResult::default());
    };
    let Some(invoke) = h.invoke_native else {
        warn_native_failure(id, VISE_ERR_NOT_FOUND);
        return (VISE_ERR_NOT_FOUND, NativeResult::default());
    };
    let mut ctx = vise_native_ctx_v1::default();
    let n = args.len().min(VISE_NATIVE_MAX_ARGS);
    ctx.arg_count = n as u32;
    ctx.args[..n].copy_from_slice(&args[..n]);
    // SAFETY: called on the script thread inside `register_tick`; `ctx.size` is set to
    // `sizeof`, `arg_count <= 32`, `flags == 0`, and caller-owned pointer args stay alive
    // for the synchronous call (natives-abi-1.1.md §5).
    let st = unsafe { invoke(h.ctx, id, &mut ctx) };
    if st != VISE_OK {
        warn_native_failure(id, st);
        return (st, NativeResult::default());
    }
    (st, NativeResult::from_vise_returns(&ctx.returns))
}

/// Invoke a native and return its result cells (zeroed on failure, with a one-time warning).
pub fn vise_native(id: u64, args: &[u64]) -> NativeResult {
    vise_native_status(id, args).1
}

/// Bool-returning native: VISE treats a void native (`return_count == 0`) or a non-zero
/// `returns[0]` as success, matching ViceHook's `invoke_bool`.
pub fn vise_native_bool(id: u64, args: &[u64]) -> bool {
    if !has_cap(CAP_NATIVES) {
        warn_native_failure(id, VISE_ERR_NOT_FOUND);
        return false;
    }
    let Some(h) = host() else {
        warn_native_failure(id, VISE_ERR_NOT_FOUND);
        return false;
    };
    let Some(invoke) = h.invoke_native else {
        warn_native_failure(id, VISE_ERR_NOT_FOUND);
        return false;
    };
    let mut ctx = vise_native_ctx_v1::default();
    let n = args.len().min(VISE_NATIVE_MAX_ARGS);
    ctx.arg_count = n as u32;
    ctx.args[..n].copy_from_slice(&args[..n]);
    // SAFETY: script thread, borrowed pointer args remain live for the call.
    let st = unsafe { invoke(h.ctx, id, &mut ctx) };
    if st != VISE_OK {
        warn_native_failure(id, st);
        return false;
    }
    ctx.return_count == 0 || ctx.returns[0] != 0
}

/// Out-pointer native entry used by `platform::ViceHook` (`nativeInit`/`Push64`/`Call` shape).
pub fn vise_raw_native(id: u64, args: &[u64]) -> Option<[u64; 2]> {
    let (st, r) = vise_native_status(id, args);
    if st == VISE_OK {
        Some([r.u64(0), r.u64(1)])
    } else {
        None
    }
}

/// VISE's native registry is the authority on whether a hash exists; `invoke_native` reports
/// absence via [`warn_native_failure`].
pub fn native_exists(id: u64) -> bool {
    has_cap(CAP_NATIVES) && id != 0
}

/// Matched game image base: VISE `target_image` (ABI 1.2) first, ViceHook `getGameBase()` second.
pub fn game_base() -> u64 {
    if let Some(h) = host() {
        if let Some(target_image) = h.target_image {
            let mut info = vise_target_image_info_v1 {
                size: std::mem::size_of::<vise_target_image_info_v1>() as u32,
                coff_timestamp: 0,
                base_address: 0,
                image_size: 0,
                build: vise_str_view_t { data: std::ptr::null(), len: 0 },
            };
            // SAFETY: `info.size` is set to `sizeof`; the borrowed build view is unused here.
            let st = unsafe { target_image(h.ctx, &mut info) };
            if st == VISE_OK && info.base_address != 0 {
                return info.base_address;
            }
        }
    }
    // SAFETY: plain value query.
    unsafe { pets_abi::getGameBase() as usize as u64 }
}

/// Whether VISE (or any UI capturing input) currently owns keyboard input.
pub fn vise_menu_open() -> bool {
    if let Some(h) = host() {
        if let Some(is_menu_open) = h.is_menu_open {
            let mut open = 0i32;
            // SAFETY: plain out-scalar query.
            let st = unsafe { is_menu_open(h.ctx, &mut open) };
            return st == VISE_OK && open != 0;
        }
    }
    false
}

/// Emit a named event on the VISE host event bus (ABI 1.3), when available.
pub fn emit_event(name: &str, payload_json: &str) {
    if !has_cap(CAP_EVENTS) {
        return;
    }
    if let Some(h) = host() {
        if let Some(emit) = h.emit_event {
            // SAFETY: UTF-8 views live for the synchronous call.
            unsafe {
                let _ = emit(
                    h.ctx,
                    vise_str_view_t::from_str(name),
                    vise_str_view_t::from_str(payload_json),
                    VISE_EVENT_EMIT_NONE,
                );
            }
        }
    }
}

/// Show a VISE/ViceHook notification toast.
pub fn notify(text: &str) {
    if let Ok(c) = CString::new(text) {
        // SAFETY: `c` is a live NUL-terminated UTF-8 buffer for the call.
        unsafe { pets_abi::showNotification(c.as_ptr() as *const u8) };
    }
}
