//! Live (current-process, Windows x64) wrappers for the hook runtime.
//!
//! The pure layers ([`crate::hook`], [`crate::mem`], [`crate::patch`], [`crate::rva`],
//! [`crate::iat`]) do the actual work; this module adds the few thing that need OS entry points
//! or `unsafe` call trampolines:
//!
//! * module base / export resolution (`GetModuleHandleW` + `GetProcAddress`),
//! * current-process read/write through [`crate::mem::ProcessMemory`],
//! * a [`DetourHandle`] wrapper around [`crate::hook::Detour`],
//! * executable allocations ([`ExecBlock`]),
//! * calling a detour trampoline or an IAT original pointer with a fixed, simplified ABI.
//!
//! # Verification status
//!
//! `main_module_base`, `resolve_export`, `read_memory`, `alloc_exec` and the pointer helpers are
//! unit-tested against the test process itself. Detour install/remove and the trampoline call
//! ABIs are **not** yet exercised against the game: the argument/return layouts
//! (`call_setter_trampoline`, `call_attr_trampoline`, `call_text_trampoline`) are placeholder
//! simplified ABIs that have to be calibrated on the real build (§6 item 1).
//!
//! On any other platform every entry point returns an error (or `None`) so the rest of the crate
//! still compiles; the game target is 64-bit Windows only.

/// Whether live OS wrappers are compiled in (64-bit Windows).
pub const fn is_supported() -> bool {
    cfg!(all(windows, target_pointer_width = "64"))
}

/// Read `len` bytes from `ptr` into a new vector (null pointer or zero length -> empty).
///
/// `len` is capped at 8 KiB: callbacks feed this small labels, and a wild length from a
/// mismatched ABI must not become a multi-megabyte read.
pub fn raw_bytes(ptr: *const u8, len: usize) -> Vec<u8> {
    if ptr.is_null() || len == 0 {
        return Vec::new();
    }
    let len = len.min(8 * 1024);
    // SAFETY: the caller passes a pointer/length pair from a live callback; the cap bounds the
    // read, and the source is copied into an owned buffer immediately.
    let slice = unsafe { std::slice::from_raw_parts(ptr, len) };
    slice.to_vec()
}

/// Copy as much of `data` as fits into `out[..out_cap]`; returns the number of bytes copied.
///
/// A null `out` or zero capacity copies nothing and returns 0.
pub fn write_raw(out: *mut u8, out_cap: usize, data: &[u8]) -> usize {
    if out.is_null() || out_cap == 0 {
        return 0;
    }
    let n = data.len().min(out_cap);
    // SAFETY: `out` is non-null and at least `out_cap >= n` bytes were offered by the callback
    // ABI; `data` is a valid slice disjoint from the output buffer.
    unsafe {
        std::ptr::copy_nonoverlapping(data.as_ptr(), out, n);
    }
    n
}

/// Maximum number of UTF-16 code units read from a NUL-terminated path pointer.
pub const MAX_PATH_UNITS: usize = 32_768;

/// Read a NUL-terminated UTF-16 string from `ptr` (null -> `None`).
pub fn utf16_path_to_string(ptr: *const u16) -> Option<String> {
    if ptr.is_null() {
        return None;
    }
    let mut units = Vec::new();
    for i in 0..MAX_PATH_UNITS {
        // SAFETY: `ptr` is the path pointer handed to the callback; reading stops at the first
        // NUL and at `MAX_PATH_UNITS`, and every unit is read once.
        let unit = unsafe { *ptr.add(i) };
        if unit == 0 {
            break;
        }
        units.push(unit);
    }
    Some(String::from_utf16_lossy(&units))
}

#[cfg(all(windows, target_pointer_width = "64"))]
mod imp {
    use crate::hook::{
        install_detour as hook_install_detour, install_detour_kind as hook_install_detour_kind,
        prepare_chained_detour as hook_prepare_chained_detour,
        prepare_detour as hook_prepare_detour, Detour, PatchError,
    };
    use crate::mem::{Memory, ProcessMemory};
    use crate::patch::DetourKind;
    use std::ffi::c_void;

    type Handle = *mut c_void;

    #[link(name = "kernel32", kind = "raw-dylib")]
    extern "system" {
        fn GetModuleHandleW(module_name: *const u16) -> Handle;
        fn GetProcAddress(module: Handle, name: *const u8) -> *const c_void;
        fn GetLastError() -> u32;
        fn SetLastError(error: u32);
    }

    /// Re-export of the executable allocation used for trampolines.
    pub use crate::hook::ExecBlock;

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    fn c_name(s: &str) -> Vec<u8> {
        let mut v = s.as_bytes().to_vec();
        v.push(0);
        v
    }

    /// Base address of the main executable module (`GetModuleHandleW(NULL)`).
    pub fn main_module_base() -> Result<u64, String> {
        // SAFETY: `NULL` asks for the main module; no pointer is dereferenced.
        let handle = unsafe { GetModuleHandleW(std::ptr::null()) };
        if handle.is_null() {
            // SAFETY: reads the calling thread's last error.
            let code = unsafe { GetLastError() };
            return Err(format!("GetModuleHandleW(NULL) failed (error {code})"));
        }
        Ok(handle as usize as u64)
    }

    /// Address of `name` exported by the loaded `module`, or `None` when the module is not
    /// loaded or the export is missing.
    pub fn resolve_export(module: &str, name: &str) -> Option<u64> {
        let module_w = wide(module);
        // SAFETY: the string is NUL-terminated and NUL-free inside; lookup only.
        let handle = unsafe { GetModuleHandleW(module_w.as_ptr()) };
        if handle.is_null() {
            return None;
        }
        let name_c = c_name(name);
        // SAFETY: `handle` is a live module handle and `name_c` is NUL-terminated.
        let proc = unsafe { GetProcAddress(handle, name_c.as_ptr()) };
        if proc.is_null() {
            None
        } else {
            Some(proc as usize as u64)
        }
    }

    /// Read `out.len()` bytes from the current process at `addr`.
    pub fn read_memory(addr: u64, out: &mut [u8]) -> Result<(), String> {
        ProcessMemory::new_current()
            .read(addr, out)
            .map_err(|e| format!("read 0x{addr:X} (+{}): {e}", out.len()))
    }

    /// Write `data` to the current process at `addr` (temporarily making the page writable).
    pub fn write_memory(addr: u64, data: &[u8]) -> Result<(), String> {
        ProcessMemory::new_current()
            .write(addr, data)
            .map_err(|e| format!("write 0x{addr:X} (+{}): {e}", data.len()))
    }

    /// Allocate `len` bytes of executable memory.
    pub fn alloc_exec(len: usize) -> Result<ExecBlock, String> {
        ExecBlock::alloc(len).map_err(|e| e.to_string())
    }

    /// Owned installed detour (site restored on [`DetourHandle::uninstall`] or drop).
    #[derive(Debug)]
    pub struct DetourHandle {
        inner: Option<Detour>,
    }

    // SAFETY: the detour owns an independent executable allocation and a site address; moving
    // the handle between threads does not invalidate either.
    unsafe impl Send for DetourHandle {}

    impl DetourHandle {
        pub fn site(&self) -> u64 {
            self.inner.as_ref().map(|d| d.site()).unwrap_or(0)
        }

        pub fn target(&self) -> u64 {
            self.inner.as_ref().map(|d| d.target()).unwrap_or(0)
        }

        /// Entry address of the trampoline that runs the overwritten bytes.
        pub fn trampoline(&self) -> u64 {
            self.inner.as_ref().map(|d| d.trampoline()).unwrap_or(0)
        }

        pub fn is_installed(&self) -> bool {
            self.inner.as_ref().is_some_and(|d| d.is_installed())
        }

        /// Write the prepared patch to the site (a no-op when already committed).
        pub fn commit(&mut self) -> Result<(), String> {
            match self.inner.as_mut() {
                Some(detour) => detour.commit().map_err(|e| e.to_string()),
                None => Ok(()),
            }
        }

        /// Restore the original bytes and keep the trampoline alive (upstream never frees it).
        pub fn uninstall(mut self) -> Result<(), String> {
            match self.inner.take() {
                Some(detour) => detour.uninstall().map_err(|e| e.to_string()),
                None => Ok(()),
            }
        }
    }

    /// Verify the 16-byte site against `expected`/`mask`, install an absolute jump to `target`
    /// and return the owned detour (with its trampoline).
    pub fn install_detour(
        site: u64,
        expected: &[u8],
        mask: &[u8],
        target: u64,
    ) -> Result<DetourHandle, String> {
        hook_install_detour(site, expected, mask, target)
            .map(|inner| DetourHandle { inner: Some(inner) })
            .map_err(|e: PatchError| e.to_string())
    }

    /// Verify the site (length [`DetourKind::len`]) and build the detour and trampoline without
    /// writing to the site. Call [`DetourHandle::commit`] to make the patch live.
    pub fn prepare_detour(
        site: u64,
        expected: &[u8],
        mask: &[u8],
        target: u64,
        kind: DetourKind,
    ) -> Result<DetourHandle, String> {
        hook_prepare_detour(site, expected, mask, target, kind)
            .map(|inner| DetourHandle { inner: Some(inner) })
            .map_err(|e: PatchError| e.to_string())
    }

    /// Prepare a 5-byte `E9 rel32` chain in front of another mod's hook (`chainIn`).
    pub fn prepare_chained_detour(site: u64, sig: &[u8], target: u64) -> Result<DetourHandle, String> {
        hook_prepare_chained_detour(site, sig, target)
            .map(|inner| DetourHandle { inner: Some(inner) })
            .map_err(|e: PatchError| e.to_string())
    }

    /// [`prepare_detour`] followed by an immediate commit.
    pub fn install_detour_kind(
        site: u64,
        expected: &[u8],
        mask: &[u8],
        target: u64,
        kind: DetourKind,
    ) -> Result<DetourHandle, String> {
        hook_install_detour_kind(site, expected, mask, target, kind)
            .map(|inner| DetourHandle { inner: Some(inner) })
            .map_err(|e: PatchError| e.to_string())
    }

    /// Call the setter trampoline with the upstream `hookSet` ABI:
    /// `void __fastcall(uintptr_t store, uint64_t id, float v, uint64_t r9)`.
    pub fn call_setter_trampoline(
        trampoline: u64,
        store: usize,
        id: u64,
        value: f32,
        r9: u64,
    ) {
        if trampoline == 0 {
            return;
        }
        type F = unsafe extern "system" fn(usize, u64, f32, u64);
        // SAFETY: `trampoline` came from `prepare_detour` and stays allocated while installed.
        let f: F = unsafe { std::mem::transmute::<u64, F>(trampoline) };
        // SAFETY: all arguments are plain values in the Windows x64 C ABI registers
        // (RCX, RDX, XMM2, R9) matching upstream `hookSet`.
        unsafe { f(store, id, value, r9) }
    }

    /// Call the original attr function with the upstream `hookAttr` ABI:
    /// `void __fastcall(uint32_t ch, uint32_t attr, int32_t value, uint64_t r9)`.
    pub fn call_attr_trampoline(
        trampoline: u64,
        ch: u32,
        attr: u32,
        value: i32,
        r9: u64,
    ) {
        if trampoline == 0 {
            return;
        }
        type F = unsafe extern "system" fn(u32, u32, i32, u64);
        // SAFETY: `trampoline` is `kAttrTarget` (or an installed trampoline) with the upstream
        // signature.
        let f: F = unsafe { std::mem::transmute::<u64, F>(trampoline) };
        // SAFETY: all arguments are plain values (RCX, RDX, R8, R9).
        unsafe { f(ch, attr, value, r9) }
    }

    /// Call the game's `kEntityFromId` (`uintptr_t (*)(uint32_t id)` at `game + 0x04D9FA40`,
    /// Heavy Weight `guardedEntity`, `heavy_weight.cpp:704-710`). `base == 0` returns 0.
    pub fn call_entity_from_id(base: u64, id: u32) -> u64 {
        if base == 0 {
            return 0;
        }
        type F = unsafe extern "system" fn(u32) -> u64;
        // SAFETY: `base` passed the PE gate and the kEntityFromId signature check
        // (`HOLD_ENTITY_SIG`) before any hold runs.
        let f: F = unsafe { std::mem::transmute::<u64, F>(base.wrapping_add(0x04D9_FA40)) };
        // SAFETY: one plain u32 argument in ECX, as the game function takes.
        unsafe { f(id) }
    }

    /// Call the game's `kResolveRva` (`uintptr_t (*)(const uint64_t ref[2])` at
    /// `game + 0x0526E340`, Heavy Weight `guardedResolve`, `heavy_weight.cpp:691-702`).
    pub fn call_resolve_entity(base: u64, a: u64, b: u64) -> u64 {
        if base == 0 {
            return 0;
        }
        type F = unsafe extern "system" fn(*const u64) -> u64;
        // SAFETY: `base` passed the PE gate and the kResolveRva signature check
        // (`HOLD_RESOLVE_SIG`) before any hold runs.
        let f: F = unsafe { std::mem::transmute::<u64, F>(base.wrapping_add(0x0526_E340)) };
        #[repr(align(16))]
        struct Pair([u64; 2]);
        let pair = Pair([a, b]);
        // SAFETY: the game function reads the 16-byte `{a, b}` pair through its pointer argument;
        // `pair` is 16-byte aligned on the stack (upstream `alignas(16) uint64_t ref[2]`).
        unsafe { f(pair.0.as_ptr()) }
    }

    /// Call the game's `kSetParam` directly (`void (*)(uintptr_t store, uint32_t id, float v)`,
    /// Heavy Weight `guardedSetRaw`, `heavy_weight.cpp:712-722`) when the setter hook is not in.
    pub fn call_set_param(base: u64, store: u64, id: u32, value: f32) {
        if base == 0 {
            return;
        }
        type F = unsafe extern "system" fn(u64, u32, f32);
        // SAFETY: `base` passed the PE gate and the kSetParam signature check (`SETTER_SIG`).
        let f: F = unsafe { std::mem::transmute::<u64, F>(base.wrapping_add(0x04F9_5310)) };
        // SAFETY: RCX = store, EDX = id, XMM2 = float, matching the game setter ABI.
        unsafe { f(store, id, value) }
    }

    /// Call a one-pointer trampoline (`void __fastcall(uintptr_t ctx)`) used by the B6 row-field
    /// and make-text hooks (`hookRowField` / `hookText`, upstream `heavy_weight.cpp:3314,3896`).
    pub fn call_ctx_trampoline(trampoline: u64, ctx: usize) {
        if trampoline == 0 {
            return;
        }
        type F = unsafe extern "system" fn(usize);
        // SAFETY: `trampoline` is an installed B6 trampoline (or chained block tail).
        let f: F = unsafe { std::mem::transmute::<u64, F>(trampoline) };
        // SAFETY: one pointer argument in RCX.
        unsafe { f(ctx) }
    }

    /// Call a trampoline with the simplified text ABI: `(input ptr, input len, out ptr, out cap)
    /// -> out len`, taking the UTF-8 result from the output buffer.
    ///
    /// ABI placeholder: the real UI text signatures are 待实机标定.
    pub fn call_text_trampoline(trampoline: u64, input: &str, out_cap: usize) -> String {
        if trampoline == 0 {
            return input.to_string();
        }
        let cap = out_cap.max(1);
        let mut out = vec![0u8; cap];
        type F = unsafe extern "system" fn(*const u8, usize, *mut u8, usize) -> usize;
        // SAFETY: `trampoline` is an executable entry installed by the runtime.
        let f: F = unsafe { std::mem::transmute::<u64, F>(trampoline) };
        // SAFETY: both buffers are valid for the duration of the call and live on this stack.
        let n = unsafe { f(input.as_ptr(), input.len(), out.as_mut_ptr(), out.len()) };
        let n = n.min(out.len());
        String::from_utf8_lossy(&out[..n]).into_owned()
    }

    /// Forward a `CreateFileW` call to the original IAT target (`orig == 0` returns null).
    pub fn call_create_file_w(
        orig: u64,
        lp_file_name: *const u16,
        desired_access: u32,
        share_mode: u32,
        security_attributes: *mut c_void,
        creation_disposition: u32,
        flags_and_attributes: u32,
        template_file: *mut c_void,
    ) -> *mut c_void {
        if orig == 0 {
            return std::ptr::null_mut();
        }
        type F = unsafe extern "system" fn(
            *const u16,
            u32,
            u32,
            *mut c_void,
            u32,
            u32,
            *mut c_void,
        ) -> *mut c_void;
        // SAFETY: `orig` is the original IAT pointer captured before the hook was installed.
        let f: F = unsafe { std::mem::transmute::<u64, F>(orig) };
        // SAFETY: the arguments are forwarded verbatim from the caller's callback.
        unsafe {
            f(
                lp_file_name,
                desired_access,
                share_mode,
                security_attributes,
                creation_disposition,
                flags_and_attributes,
                template_file,
            )
        }
    }

    /// Read `len` raw bytes (capped at 4096) from the current process; null address or an
    /// unreadable range yields `None`.
    pub fn read_raw_bytes(addr: u64, len: usize) -> Option<Vec<u8>> {
        if addr == 0 {
            return None;
        }
        if len == 0 {
            return Some(Vec::new());
        }
        let mut buf = vec![0u8; len.min(4096)];
        ProcessMemory::new_current().read(addr, &mut buf).ok()?;
        Some(buf)
    }

    /// Read a little-endian `u32` from the current process.
    pub fn read_raw_u32(addr: u64) -> Option<u32> {
        let b = read_raw_bytes(addr, 4)?;
        Some(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }

    /// Read a little-endian `i32` from the current process.
    pub fn read_raw_i32(addr: u64) -> Option<i32> {
        read_raw_u32(addr).map(|v| v as i32)
    }

    /// Read a little-endian `u64` from the current process.
    pub fn read_raw_u64(addr: u64) -> Option<u64> {
        let b = read_raw_bytes(addr, 8)?;
        let mut raw = [0u8; 8];
        raw.copy_from_slice(&b[..8]);
        Some(u64::from_le_bytes(raw))
    }

    /// Write `data` to the current process (temporarily making the page writable).
    pub fn write_raw_bytes(addr: u64, data: &[u8]) -> bool {
        addr != 0 && !data.is_empty() && ProcessMemory::new_current().write(addr, data).is_ok()
    }

    /// Write a little-endian `u32` to the current process.
    pub fn write_raw_u32(addr: u64, value: u32) -> bool {
        write_raw_bytes(addr, &value.to_le_bytes())
    }

    /// Write a little-endian `i32` to the current process.
    pub fn write_raw_i32(addr: u64, value: i32) -> bool {
        write_raw_bytes(addr, &value.to_le_bytes())
    }

    /// `GetLastError()` of the calling thread.
    pub fn get_last_error() -> u32 {
        // SAFETY: reads the calling thread's last error.
        unsafe { GetLastError() }
    }

    /// `SetLastError(code)` for the calling thread.
    pub fn set_last_error(code: u32) {
        // SAFETY: writes the calling thread's last error.
        unsafe { SetLastError(code) }
    }
}

#[cfg(not(all(windows, target_pointer_width = "64")))]
mod imp {
    use crate::patch::DetourKind;
    use std::ffi::c_void;
    use std::marker::PhantomData;

    /// Placeholder executable allocation: allocation always fails off 64-bit Windows.
    #[derive(Debug)]
    pub struct ExecBlock {
        _private: (),
    }

    impl ExecBlock {
        pub fn alloc(_len: usize) -> Result<Self, String> {
            Err("live hooks require 64-bit Windows".to_string())
        }
        pub fn address(&self) -> u64 {
            0
        }
        pub fn len(&self) -> usize {
            0
        }
        pub fn is_empty(&self) -> bool {
            true
        }
        pub fn write(&self, _offset: usize, _data: &[u8]) -> Result<(), String> {
            Err("live hooks require 64-bit Windows".to_string())
        }
    }

    pub fn main_module_base() -> Result<u64, String> {
        Err("live hooks require 64-bit Windows".to_string())
    }

    pub fn resolve_export(_module: &str, _name: &str) -> Option<u64> {
        None
    }

    pub fn read_memory(_addr: u64, _out: &mut [u8]) -> Result<(), String> {
        Err("live hooks require 64-bit Windows".to_string())
    }

    pub fn write_memory(_addr: u64, _data: &[u8]) -> Result<(), String> {
        Err("live hooks require 64-bit Windows".to_string())
    }

    pub fn alloc_exec(_len: usize) -> Result<ExecBlock, String> {
        Err("live hooks require 64-bit Windows".to_string())
    }

    /// Placeholder detour handle off 64-bit Windows.
    #[derive(Debug)]
    pub struct DetourHandle {
        _private: PhantomData<()>,
    }

    impl DetourHandle {
        pub fn site(&self) -> u64 {
            0
        }
        pub fn target(&self) -> u64 {
            0
        }
        pub fn trampoline(&self) -> u64 {
            0
        }
        pub fn is_installed(&self) -> bool {
            false
        }
        pub fn commit(&mut self) -> Result<(), String> {
            Err("live hooks require 64-bit Windows".to_string())
        }
        pub fn uninstall(self) -> Result<(), String> {
            Ok(())
        }
    }

    pub fn install_detour(
        _site: u64,
        _expected: &[u8],
        _mask: &[u8],
        _target: u64,
    ) -> Result<DetourHandle, String> {
        Err("live hooks require 64-bit Windows".to_string())
    }

    pub fn prepare_detour(
        _site: u64,
        _expected: &[u8],
        _mask: &[u8],
        _target: u64,
        _kind: DetourKind,
    ) -> Result<DetourHandle, String> {
        Err("live hooks require 64-bit Windows".to_string())
    }

    pub fn prepare_chained_detour(
        _site: u64,
        _sig: &[u8],
        _target: u64,
    ) -> Result<DetourHandle, String> {
        Err("live hooks require 64-bit Windows".to_string())
    }

    pub fn install_detour_kind(
        _site: u64,
        _expected: &[u8],
        _mask: &[u8],
        _target: u64,
        _kind: DetourKind,
    ) -> Result<DetourHandle, String> {
        Err("live hooks require 64-bit Windows".to_string())
    }

    pub fn call_setter_trampoline(
        _trampoline: u64,
        _store: usize,
        _id: u64,
        _value: f32,
        _r9: u64,
    ) {
    }

    pub fn call_attr_trampoline(
        _trampoline: u64,
        _ch: u32,
        _attr: u32,
        _value: i32,
        _r9: u64,
    ) {
    }

    pub fn call_entity_from_id(_base: u64, _id: u32) -> u64 {
        0
    }

    pub fn call_resolve_entity(_base: u64, _a: u64, _b: u64) -> u64 {
        0
    }

    pub fn call_set_param(_base: u64, _store: u64, _id: u32, _value: f32) {}

    pub fn call_ctx_trampoline(_trampoline: u64, _ctx: usize) {}

    pub fn call_text_trampoline(_trampoline: u64, input: &str, _out_cap: usize) -> String {
        input.to_string()
    }

    pub fn read_raw_bytes(_addr: u64, _len: usize) -> Option<Vec<u8>> {
        None
    }

    pub fn read_raw_u32(_addr: u64) -> Option<u32> {
        None
    }

    pub fn read_raw_i32(_addr: u64) -> Option<i32> {
        None
    }

    pub fn read_raw_u64(_addr: u64) -> Option<u64> {
        None
    }

    pub fn write_raw_bytes(_addr: u64, _data: &[u8]) -> bool {
        false
    }

    pub fn write_raw_u32(_addr: u64, _value: u32) -> bool {
        false
    }

    pub fn write_raw_i32(_addr: u64, _value: i32) -> bool {
        false
    }

    pub fn get_last_error() -> u32 {
        0
    }

    pub fn set_last_error(_code: u32) {}

    pub fn call_create_file_w(
        _orig: u64,
        _lp_file_name: *const u16,
        _desired_access: u32,
        _share_mode: u32,
        _security_attributes: *mut c_void,
        _creation_disposition: u32,
        _flags_and_attributes: u32,
        _template_file: *mut c_void,
    ) -> *mut c_void {
        std::ptr::null_mut()
    }

}

pub use imp::{
    alloc_exec, call_attr_trampoline, call_create_file_w, call_ctx_trampoline,
    call_entity_from_id, call_resolve_entity, call_set_param, call_setter_trampoline,
    call_text_trampoline, get_last_error, install_detour,
    install_detour_kind, main_module_base,
    prepare_chained_detour, prepare_detour, read_memory, read_raw_bytes, read_raw_i32,
    read_raw_u32, read_raw_u64, resolve_export, set_last_error, write_memory, write_raw_bytes,
    write_raw_i32, write_raw_u32, DetourHandle, ExecBlock,
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pointer_helpers_handle_null_and_bounds() {
        assert_eq!(raw_bytes(std::ptr::null(), 16), Vec::<u8>::new());
        assert_eq!(raw_bytes(b"abc".as_ptr(), 0), Vec::<u8>::new());
        assert_eq!(raw_bytes(b"abc".as_ptr(), 3), b"abc".to_vec());
        // The read length is capped at 8 KiB.
        let big = vec![7u8; 16 * 1024];
        assert_eq!(raw_bytes(big.as_ptr(), big.len()).len(), 8 * 1024);

        let mut out = [0u8; 4];
        assert_eq!(write_raw(out.as_mut_ptr(), out.len(), b"abcdef"), 4);
        assert_eq!(&out, b"abcd");
        assert_eq!(write_raw(std::ptr::null_mut(), 4, b"x"), 0);
        assert_eq!(write_raw(out.as_mut_ptr(), 0, b"x"), 0);
        assert_eq!(write_raw(out.as_mut_ptr(), 4, b""), 0);
    }

    #[test]
    fn utf16_path_decoding() {
        assert_eq!(utf16_path_to_string(std::ptr::null()), None);
        let path: Vec<u16> = "C:\\saves\\slot.sav".encode_utf16().chain([0u16]).collect();
        assert_eq!(
            utf16_path_to_string(path.as_ptr()).as_deref(),
            Some("C:\\saves\\slot.sav")
        );
        let empty = [0u16];
        assert_eq!(utf16_path_to_string(empty.as_ptr()).as_deref(), Some(""));
    }

    #[test]
    fn utf16_path_stops_at_max_units() {
        let long = vec![b'A' as u16; MAX_PATH_UNITS + 64];
        let got = utf16_path_to_string(long.as_ptr()).unwrap();
        assert_eq!(got.len(), MAX_PATH_UNITS);
    }

    #[test]
    fn platform_flag_matches_cfg() {
        assert_eq!(is_supported(), cfg!(all(windows, target_pointer_width = "64")));
    }

    #[cfg(all(windows, target_pointer_width = "64"))]
    #[test]
    fn main_module_base_is_inside_current_process() {
        let base = main_module_base().expect("GetModuleHandleW(NULL)");
        assert!(base > 0x1000);
        let mut mz = [0u8; 2];
        read_memory(base, &mut mz).expect("main module header readable");
        assert_eq!(&mz, b"MZ");
    }

    #[cfg(all(windows, target_pointer_width = "64"))]
    #[test]
    fn resolve_kernel32_exports() {
        let create_file = resolve_export("kernel32.dll", "CreateFileW");
        assert!(create_file.is_some());
        assert!(resolve_export("kernel32.dll", "CreateFileW").unwrap() > 0x1000);
        assert_eq!(resolve_export("kernel32.dll", "NoSuchExport_ZZZ"), None);
        assert_eq!(resolve_export("no_such_module_zzz.dll", "CreateFileW"), None);
        // KernelBase also exports CreateFileW on supported Windows versions.
        let kbase = resolve_export("kernelbase.dll", "CreateFileW");
        assert!(kbase.is_some());
    }

    #[cfg(all(windows, target_pointer_width = "64"))]
    #[test]
    fn read_and_write_process_memory_round_trip() {
        let block = ExecBlock::alloc(64).expect("VirtualAlloc");
        assert_eq!(block.address() % 0x1000, 0);
        assert_eq!(block.len(), 64);
        assert!(!block.is_empty());
        block.write(0, &[1, 2, 3, 4]).unwrap();
        assert!(block.write(64, &[1]).is_err());
        let mut got = [0u8; 4];
        read_memory(block.address(), &mut got).expect("read back");
        assert_eq!(got, [1, 2, 3, 4]);
        write_memory(block.address() + 4, &[9, 8]).expect("write");
        let mut got = [0u8; 6];
        read_memory(block.address(), &mut got).expect("read back");
        assert_eq!(got, [1, 2, 3, 4, 9, 8]);
        assert!(read_memory(0, &mut got).is_err());
    }

    #[cfg(all(windows, target_pointer_width = "64"))]
    #[test]
    fn alloc_exec_rejects_zero_and_returns_usable_block() {
        assert!(alloc_exec(0).is_err());
        let block = alloc_exec(32).expect("alloc");
        assert_eq!(block.len(), 32);
        assert_eq!(block.address() % 16, 0);
        block.write(0, &[0xCC; 16]).unwrap();
        assert!(block.write(20, &[0u8; 16]).is_err());
    }

    #[cfg(all(windows, target_pointer_width = "64"))]
    #[test]
    fn null_trampolines_are_safe_passthroughs() {
        call_setter_trampoline(0, 0, 0xEFC8_58C0, 42.5, 0);
        call_attr_trampoline(0, 1, 2, 3, 0);
        call_ctx_trampoline(0, 0);
        assert_eq!(call_text_trampoline(0, "hello", 16), "hello");
        let ptr = call_create_file_w(
            0,
            std::ptr::null(),
            0,
            0,
            std::ptr::null_mut(),
            0,
            0,
            std::ptr::null_mut(),
        );
        assert!(ptr.is_null());
    }

    #[cfg(all(windows, target_pointer_width = "64"))]
    #[test]
    fn raw_memory_helpers_round_trip_current_process() {
        let mut cell = [0u8; 16];
        let addr = cell.as_mut_ptr() as u64;
        assert_eq!(read_raw_u32(addr), Some(0));
        assert!(write_raw_u32(addr, 0x1122_3344));
        assert_eq!(read_raw_u32(addr), Some(0x1122_3344));
        assert!(write_raw_i32(addr + 4, -7));
        assert_eq!(read_raw_i32(addr + 4), Some(-7));
        assert!(write_raw_bytes(addr + 8, &0x0102_0304_0506_0708u64.to_le_bytes()));
        assert_eq!(read_raw_u64(addr + 8), Some(0x0102_0304_0506_0708));
        assert_eq!(read_raw_bytes(addr, 4), Some(vec![0x44, 0x33, 0x22, 0x11]));
        assert_eq!(read_raw_bytes(addr, 0), Some(Vec::new()));
        // Null / unmapped addresses fail cleanly.
        assert_eq!(read_raw_u32(0), None);
        assert_eq!(read_raw_u64(0), None);
        assert_eq!(read_raw_i32(1), None);
        assert_eq!(read_raw_bytes(0, 4), None);
        assert!(!write_raw_u32(0, 1));
        assert!(!write_raw_bytes(0, &[1]));
        // Last-error save/restore round-trips.
        set_last_error(1234);
        assert_eq!(get_last_error(), 1234);
        set_last_error(0);
        assert_eq!(get_last_error(), 0);
    }

    #[cfg(all(windows, target_pointer_width = "64"))]
    #[test]
    fn prepare_and_commit_detour_handle_round_trip() {
        use crate::patch::DetourKind;
        let block = ExecBlock::alloc(64).expect("VirtualAlloc");
        let orig = [0x90u8; 14];
        block.write(0, &orig).unwrap();
        let site = block.address();
        let mut handle = prepare_detour(site, &orig, &[1u8; 14], 0x1000, DetourKind::AbsIndirect14)
            .expect("prepare");
        assert!(!handle.is_installed());
        assert_eq!(read_raw_bytes(site, 14).unwrap(), orig.to_vec());
        handle.commit().expect("commit");
        assert!(handle.is_installed());
        assert_eq!(&read_raw_bytes(site, 14).unwrap()[..6], &[0xFF, 0x25, 0, 0, 0, 0]);
        handle.uninstall().expect("uninstall");
        assert_eq!(read_raw_bytes(site, 14).unwrap(), orig.to_vec());
        drop(block);
    }

    #[cfg(all(windows, target_pointer_width = "64"))]
    #[test]
    fn install_detour_rejects_mismatch_without_writing() {
        static SITE: [u8; 16] = [0x90; 16];
        let site = SITE.as_ptr() as u64;
        let expected = [0xCCu8; 16];
        let mask = [1u8; 16];
        let err = install_detour(site, &expected, &mask, 0x401000).unwrap_err();
        assert!(err.contains("site"), "{err}");
        let mut got = [0u8; 16];
        read_memory(site, &mut got).unwrap();
        assert_eq!(got, [0x90; 16]);
    }
}
