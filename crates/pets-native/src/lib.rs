//! `pets-native` — native result marshalling and the deduplicated native hash table.
//!
//! Native calls go through VISE ABI 1.1 `invoke_native` in `pets-host`; [`NativeResult`] holds the
//! returned script cells (zero-extended from `vise_native_ctx_v1::returns`).
//!
//! The C++ plugin passes 64-bit hashes to `nativeInit(uint64_t)`; see [`hashes`] for the table.
//!
//! Pure-logic building blocks for runtime probing: [`sig`] (byte-signature patterns and address
//! parsing), [`mem`] (read/write memory abstraction, mock and Windows current-process backend)
//! and [`pe`] (PE header parsing / image identity verification).
//!
//! Code-patch primitives: [`patch`] (pure logic — the 16-byte `FF 25` absolute jump, masked
//! verification, RIP range checks), [`rva`] (module-relative read/write/signature checks),
//! [`iat`] (import-table slot discovery, replacement and restore) and, on 64-bit Windows,
//! [`hook`] (thread-safe writes: suspend the process's other threads, check their RIPs,
//! `VirtualProtect` + write + `FlushInstructionCache`, plus [`hook::install_detour`] with a
//! trampoline) and [`live`] (OS wrappers: module base, export lookup, current-process
//! read/write, executable blocks and trampoline calls).

#![forbid(unsafe_op_in_unsafe_fn)]

pub mod hashes;
#[cfg(all(windows, target_pointer_width = "64"))]
pub mod hook;
pub mod iat;
pub mod live;
pub mod mem;
pub mod patch;
pub mod pe;
pub mod rva;
pub mod sig;

/// Full 64-bit native hashes (`hashes::full64` re-exported at the crate root).
pub use hashes::full64 as hashes64;

/// Byte-signature patterns, address parsing and the ordered [`sig::SigTable`].
pub use sig::{parse_addr, Pattern, PatternError, SigTable};
/// Memory access trait, error type and the in-memory mock.
pub use mem::{MemError, Memory, MockMemory, Protect};
/// PE header parsing and image identity checks.
pub use pe::{parse_pe, read_pe_from_memory, ImageCheck, Mismatch, PeError, PeHeaders};
/// Pure-logic code-patch helpers: 16-byte absolute jump, variable-length detours, masked
/// verification, RIP checks.
pub use patch::{
    build_trampoline_len, chain_signature_matches, decode_abs_jump, decode_rel32_jump,
    diff_positions, encode_abs_jump, encode_rel32_jump, rip_in_range, site_matches,
    trampoline_return_target_len, verify, verify_masked, DetourKind, OriginalBytes, DETOUR_LEN,
    REL32_JUMP_LEN, TRAMPOLINE_TAIL_LEN,
};
/// RVA helpers: module-relative read/write/signature checks.
pub use rva::{image_contains, read_rva, read_rva_checked, read_rva_vec, rva_to_addr, verify_rva, write_rva, RvaError};
/// Import Address Table (IAT) hooking: find, replace and restore slots.
pub use iat::{find_iat_slots_by_pointer, install_iat_hook, remove_iat_hook, IatError, IatPatch};
/// OS wrappers for the current process (Windows x64; error stubs elsewhere).
pub use live::{
    alloc_exec, call_attr_trampoline, call_create_file_w, call_ctx_trampoline,
    call_entity_from_id, call_resolve_entity, call_set_param, call_setter_trampoline,
    call_text_trampoline, get_last_error, install_detour as install_live_detour,
    install_detour_kind, is_supported as live_supported, main_module_base,
    prepare_chained_detour, prepare_detour, raw_bytes,
    read_memory, read_raw_bytes, read_raw_i32, read_raw_u32, read_raw_u64, resolve_export,
    set_last_error, utf16_path_to_string, write_memory, write_raw, write_raw_bytes, write_raw_i32,
    write_raw_u32, DetourHandle, ExecBlock,
};
/// Thread-safe code writes for the current process (64-bit Windows).
#[cfg(all(windows, target_pointer_width = "64"))]
pub use hook::{
    alloc_near, install_abs_jump, install_detour as install_hook_detour, install_detour_kind as install_hook_detour_kind,
    patch_quiet, prepare_chained_detour as hook_prepare_chained_detour,
    prepare_detour as hook_prepare_detour, read_bytes, restore_bytes, PatchError, PatchGuard,
};

use pets_abi::Entity;

/// Number of cells [`NativeResult`] holds.
const RESULT_CELLS: usize = 16;

/// Result of one native call: snapshot of the returned script cells.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NativeResult {
    cells: [u64; RESULT_CELLS],
}

impl Default for NativeResult {
    fn default() -> Self {
        Self { cells: [0; RESULT_CELLS] }
    }
}

impl NativeResult {
    /// Raw cell `i` (panics if `i >= 16`).
    pub fn u64(&self, i: usize) -> u64 {
        self.cells[i]
    }

    /// Cell `i` reinterpreted as `i64`.
    pub fn i64(&self, i: usize) -> i64 {
        self.cells[i] as i64
    }

    /// Low 32 bits of cell `i`, reinterpreted as `i32`.
    pub fn i32(&self, i: usize) -> i32 {
        self.cells[i] as u32 as i32
    }

    /// Low 32 bits of cell `i`.
    pub fn u32(&self, i: usize) -> u32 {
        self.cells[i] as u32
    }

    /// Low 32 bits of cell `i`, reinterpreted as `f32`.
    pub fn f32(&self, i: usize) -> f32 {
        f32::from_bits(self.cells[i] as u32)
    }

    /// `bool` result: the low byte of cell `i` (`(r[0] & 0xFF) != 0`, as in the C++ helpers).
    pub fn bool(&self, i: usize) -> bool {
        (self.cells[i] & 0xFF) != 0
    }

    /// `Entity` result: `a` from cell 0, `b` from cell 1.
    pub fn entity(&self) -> Entity {
        Entity { a: self.cells[0], b: self.cells[1] }
    }

    /// `Vector3` result (two packed cells): `x` = low 32 bits of cell 0, `y` = high 32 bits of
    /// cell 0, `z` = low 32 bits of cell 1.
    pub fn vec3(&self) -> (f32, f32, f32) {
        let c0 = self.cells[0];
        let c1 = self.cells[1];
        (
            f32::from_bits(c0 as u32),
            f32::from_bits((c0 >> 32) as u32),
            f32::from_bits(c1 as u32),
        )
    }

    /// Build a result from VISE ABI 1.1 `vise_native_ctx_v1::returns` (4 cells, zero-extended).
    pub fn from_vise_returns(returns: &[u64; 4]) -> Self {
        let mut cells = [0u64; RESULT_CELLS];
        cells[..4].copy_from_slice(returns);
        Self { cells }
    }

    /// All 16 result cells.
    pub fn cells(&self) -> &[u64; RESULT_CELLS] {
        &self.cells
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> NativeResult {
        // cell0: 0x4000_0000_3FC0_0000 -> x = 1.5 (lo), y = 2.0 (hi)
        // cell1: 0x0000_0000_4049_0FDB -> z = pi (lo)
        // cell2: low 32 bits 0xFFFFFF01 -> i32 -255, u32 0xFFFFFF01, low byte 1 -> bool true
        // cell5: all ones -> i64 -1
        NativeResult {
            cells: [
                0x4000_0000_3FC0_0000,
                0x0000_0000_4049_0FDB,
                0x0000_0000_FFFF_FF01,
                7,
                0,
                0xFFFF_FFFF_FFFF_FFFF,
                0,
                0,
                0,
                0,
                0,
                0,
                0,
                0,
                0,
                0,
            ],
        }
    }

    #[test]
    fn scalars() {
        let r = sample();
        assert_eq!(r.u64(3), 7);
        assert_eq!(r.i64(3), 7);
        assert_eq!(r.i64(5), -1);
        assert_eq!(r.i32(2), -255);
        assert_eq!(r.u32(2), 0xFFFF_FF01);
        assert_eq!(r.f32(0), 1.5);
        assert_eq!(r.f32(1), std::f32::consts::PI);
        assert!(r.bool(2));
        assert!(!r.bool(4));
        assert!(r.bool(5));
    }

    #[test]
    fn entity_and_vec3() {
        let r = sample();
        let e = r.entity();
        let (a, b) = (e.a, e.b);
        assert_eq!(a, 0x4000_0000_3FC0_0000);
        assert_eq!(b, 0x0000_0000_4049_0FDB);
        let (x, y, z) = r.vec3();
        assert_eq!((x, y), (1.5, 2.0));
        assert!((z - std::f32::consts::PI).abs() < 1e-6);
    }

    #[test]
    fn default_is_zeroed() {
        let r = NativeResult::default();
        assert_eq!(r.cells(), &[0u64; 16]);
        let e = r.entity();
        let (a, b) = (e.a, e.b);
        assert_eq!((a, b), (0, 0));
        assert!(!r.bool(0));
    }

    #[test]
    fn hashes_are_full_64_bit() {
        assert_eq!(hashes::N_PLAYER_PED_ID, 0x6471_F11F_F69D_8A77);
        assert_eq!(hashes::N_PLAYER_PED_ID, hashes64::N_PLAYER_PED_ID);
        assert_eq!(hashes::N_DOES_ENTITY_EXIST, 0xD1F0_E988_2BD4_2914);
    }
}
