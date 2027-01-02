//! Centralized **structural** safety boundaries (§12.4 allowed exception).
//!
//! Every constant here bounds a buffer, a wire-format width, or an ABI dispatch slot to
//! prevent overflow / runaway allocation. Business thresholds (roster capacity, follow
//! distances, hunger/bond decay, XP curves, UI geometry, key bindings, look hashes) are
//! **not** allowed here — they belong in versioned config / embedded manifests.
//!
//! Authoritative sources are cited per constant. Duplicate ABI values are re-exported from
//! their single definition in [`crate`] rather than restated.

/// Maximum argument cells in one `vise_native_ctx_v1` call (`VISE_NATIVE_MAX_ARGS`,
/// `sdk/include/vise.h`, mirrored at `crates/pets-abi/src/lib.rs:51`).
pub use crate::VISE_NATIVE_MAX_ARGS as NATIVE_ARG_CELLS_MAX;

/// Maximum return cells in one `vise_native_ctx_v1` call (`VISE_NATIVE_MAX_RETURNS`,
/// `sdk/include/vise.h`, mirrored at `crates/pets-abi/src/lib.rs:52`).
pub use crate::VISE_NATIVE_MAX_RETURNS as NATIVE_RETURN_CELLS_MAX;

/// Hex digits of a 64-bit native hash in `profiles/natives.1.0.2.1.json` (`hash` field).
pub const NATIVE_HASH_HEX_DIGITS: usize = 16;

/// UTF-16 code units accepted for an environment variable name before `env_small` rejects it
/// (`crates/pets-core/src/config.rs:248-256`: `units == 0 || units >= 32`).
pub const ENV_NAME_UTF16_MAX: usize = 32;

/// Leading characters scanned by `c_atof` before parsing a float
/// (`crates/pets-core/src/config.rs:306`: `chars().take(8)`).
pub const FLOAT_PARSE_PREFIX_MAX: usize = 8;

/// Byte stride of one `GET_PED_NEARBY_PEDS` list entry
/// (`crates/pets-core/src/natives.rs:765`: `K_NEARBY_ENTRY_SIZE`).
pub const NEARBY_PED_ENTRY_SIZE: u32 = 16;

/// Hard ceiling on `GET_PED_NEARBY_PEDS` capacity when decoding an untrusted game buffer
/// (`crates/pets-core/src/natives.rs:766`: `K_NEARBY_MAX_CAPACITY`).
pub const NEARBY_PED_LIST_MAX_CAPACITY: u32 = 4096;

/// Byte length of the `TASK_GRAPPLE` stack block
/// (`crates/pets-core/src/natives.rs:880`: `K_GRAPPLE_BLOCK = 0x100`).
pub const GRAPPLE_BLOCK_BYTES: usize = 256;

/// Hard ceiling on results collected from one `objects_near` volume query
/// (`crates/pets-core/src/natives.rs:404`: `n.min(256)`), bounding heap growth.
pub const OBJECT_SCAN_MAX_RESULTS: u32 = 256;

/// Maximum queued input events pending the script tick
/// (`crates/pets-core/src/input.rs:824` / `crates/gta-vi-pets/src/companion.rs:38` 0.1.0 baseline: 64).
/// Bounds queue memory and guarantees a bounded drain per tick; not a gameplay threshold.
pub const KEY_EVENT_QUEUE_MAX: usize = 64;

/// Most rows the game's own vertical list menu accepts from one mod
/// (VISE `scripts/lib/list_menu_helpers.luau`: `ListMenu.MAX_ROWS`, one lent label per row).
pub const LIST_MENU_MAX_ROWS: usize = 12;

/// Longest words for one list-menu row in bytes (UTF-8), matching the VISE list-menu helper.
pub const LIST_MENU_MAX_WORDS: usize = 255;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn abi_limits_match_struct_layout() {
        assert_eq!(NATIVE_ARG_CELLS_MAX, 32);
        assert_eq!(NATIVE_RETURN_CELLS_MAX, 4);
        assert_eq!(
            std::mem::size_of::<crate::vise_native_ctx_v1>(),
            16 + (NATIVE_ARG_CELLS_MAX + NATIVE_RETURN_CELLS_MAX) * 8
        );
    }

    #[test]
    fn structural_bounds_are_positive_and_nonzero() {
        for v in [
            NATIVE_HASH_HEX_DIGITS,
            ENV_NAME_UTF16_MAX,
            FLOAT_PARSE_PREFIX_MAX,
            GRAPPLE_BLOCK_BYTES,
            KEY_EVENT_QUEUE_MAX,
        ] {
            assert!(v > 0);
        }
        for v in [NEARBY_PED_ENTRY_SIZE, NEARBY_PED_LIST_MAX_CAPACITY, OBJECT_SCAN_MAX_RESULTS] {
            assert!(v > 0);
        }
    }

    #[test]
    fn nearby_list_safety_bound_matches_entry_stride() {
        assert_eq!(NEARBY_PED_LIST_MAX_CAPACITY * NEARBY_PED_ENTRY_SIZE, 65536);
    }
}
