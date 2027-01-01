//! VISE built-in pseudo-native hashes: SDK-side authority, **NOT** in the 1.0.2.1 native profile.
//!
//! Sources (kept in one place so business code never hand-writes a hash):
//! - VISE 0.9.10+ SDK built-in native handlers (`vise_natives.hpp` / `vise_core.dll`).
//! - `crates/pets-core/src/natives.rs` (0.1.0 baseline, `VISE_REQUEST_MODEL_OUTFIT` at line 151).
//! - `docs/DESIGN-COMPANION-2026-12-31.md:438` and
//!   `docs/IMPLEMENTATION-PLAN-2027-01-01.md:15,110,121`.
//!
//! These are re-exported as `pets_abi::natives::VISE::*`, so callers use one namespace for
//! both profile-generated hashes and VISE SDK built-ins.

/// VISE built-in pseudo-natives (absent from `natives.1.0.2.1.json`).
#[allow(non_snake_case)]
pub mod VISE {
    /// `"VISEMOR1"` — `(u64 model, u32 outfit)` → 16-byte outfit request (both cells zero on refusal).
    /// SDK-side authority; see `docs/DESIGN-COMPANION-2026-12-31.md:438`.
    pub const _REQUEST_MODEL_OUTFIT: u64 = 0x564953454D4F5231;

    /// `"VISEPED1"` — `(u64 model, Vector3 pos, f32 heading)` → spawned ped.
    /// SDK-side authority; see `docs/IMPLEMENTATION-PLAN-2027-01-01.md:121`.
    pub const _CREATE_PED: u64 = 0x5649534550454431;
}

#[cfg(test)]
mod tests {
    use super::VISE;
    use crate::natives;

    fn ascii_be8(s: &[u8; 8]) -> u64 {
        u64::from_be_bytes(*s)
    }

    #[test]
    fn request_model_outfit_matches_vise_magic() {
        assert_eq!(VISE::_REQUEST_MODEL_OUTFIT, ascii_be8(b"VISEMOR1"));
        assert_eq!(natives::VISE::_REQUEST_MODEL_OUTFIT, VISE::_REQUEST_MODEL_OUTFIT);
    }

    #[test]
    fn create_ped_matches_vise_magic() {
        assert_eq!(VISE::_CREATE_PED, ascii_be8(b"VISEPED1"));
        assert_eq!(natives::VISE::_CREATE_PED, VISE::_CREATE_PED);
    }

    #[test]
    fn pseudo_natives_are_not_in_1_0_2_1_profile() {
        assert!(natives::by_hash(VISE::_REQUEST_MODEL_OUTFIT).is_none());
        assert!(natives::by_hash(VISE::_CREATE_PED).is_none());
        assert!(natives::by_name("VISE::_CREATE_PED").is_none());
    }
}
