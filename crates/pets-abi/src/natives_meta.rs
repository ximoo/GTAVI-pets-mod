//! Metadata and lookup helpers for the build-time generated native table.
//!
//! The generated table lives in [`crate::natives`]; every entry comes from
//! `profiles/natives.1.0.2.1.json` (`hash/name/rva`, no parameter slots).

/// One row of `profiles/natives.1.0.2.1.json`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NativeEntry {
    /// Canonical rage.tools name, e.g. `PATH::GET_SAFE_COORD_FOR_PED`.
    pub name: &'static str,
    /// 64-bit native hash.
    pub hash: u64,
    /// Binary-verified handler RVA for build 1.0.2.1.
    pub rva: u64,
}

/// All 1.0.2.1 profile entries in canonical-name order.
pub fn all() -> &'static [NativeEntry] {
    crate::natives::NATIVES
}

/// Lookup by canonical `NAMESPACE::SYMBOL` name.
pub fn by_name(name: &str) -> Option<&'static NativeEntry> {
    all().iter().find(|e| e.name == name)
}

/// Lookup by 64-bit native hash.
pub fn by_hash(hash: u64) -> Option<&'static NativeEntry> {
    all().iter().find(|e| e.hash == hash)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::natives;
    use std::collections::HashSet;

    #[test]
    fn count_matches_profile() {
        assert_eq!(natives::NATIVE_COUNT, 6829);
        assert_eq!(all().len(), natives::NATIVE_COUNT);
        assert_eq!(natives::PROFILE_SCHEMA, "vise.native_map.v1");
        assert_eq!(natives::PROFILE_BUILD, "1.0.2.1");
    }

    #[test]
    fn names_and_hashes_are_unique() {
        let names: HashSet<_> = all().iter().map(|e| e.name).collect();
        let hashes: HashSet<_> = all().iter().map(|e| e.hash).collect();
        assert_eq!(names.len(), all().len());
        assert_eq!(hashes.len(), all().len());
    }

    #[test]
    fn entries_are_sorted_by_name() {
        assert!(all().windows(2).all(|w| w[0].name < w[1].name));
    }

    #[test]
    fn rva_fits_x64_image() {
        assert!(all().iter().all(|e| e.rva > 0 && e.rva < 0x1000_0000));
    }

    #[test]
    fn by_name_and_by_hash_agree() {
        for e in &all()[..64] {
            assert_eq!(by_name(e.name), Some(e));
            assert_eq!(by_hash(e.hash), Some(e));
        }
        assert!(by_name("NOSUCH::NATIVE").is_none());
        assert!(by_hash(0).is_none());
    }

    #[test]
    fn design_doc_hashes_match_generated_constants() {
        assert_eq!(
            natives::PATH::GET_SAFE_COORD_FOR_PED,
            0x75BE663549E37178
        );
        assert_eq!(
            natives::MISC::GET_GROUND_Z_AND_NORMAL_FOR_3D_COORD,
            0x9CE61954D5D63565
        );
        assert_eq!(
            natives::SHAPETEST::START_SHAPE_TEST_CAPSULE,
            0x7075537FD7A862E4
        );
        assert_eq!(
            natives::CAMERA::_SET_VIEW_MODE_FIRST_PERSON,
            0xF800DCFF50A3EC2B
        );
        assert_eq!(
            natives::PLAYER::_MARK_DISCOVERABLE_KNOWN,
            0xC4ED6B529523720E
        );
        assert_eq!(natives::ENTITY::_ADD_ENTITY_TAG, 0xCB597BC119FC3BCE);
        assert_eq!(
            natives::PLAYER::_ADD_INTERACTION_CONTEXT,
            0x916477ADD9DAFE41
        );
        assert_eq!(
            natives::PLAYER::_GET_PLAYER_CHARACTER_HASH,
            0x6BB683FC651CCE47
        );
        assert_eq!(
            natives::INVENTORY::_APPLY_INVENTORY_ITEM_TO_PED,
            0x33E80177B03DA5B6
        );
    }

    #[test]
    fn generated_constant_equals_table_entry() {
        assert_eq!(
            by_name("PATH::GET_SAFE_COORD_FOR_PED"),
            by_hash(natives::PATH::GET_SAFE_COORD_FOR_PED)
        );
        assert_eq!(
            by_name("ENTITY::DELETE_ENTITY").unwrap().hash,
            natives::ENTITY::DELETE_ENTITY
        );
    }

    #[test]
    fn legacy_gta_v_hashes_are_absent() {
        for h in [0x600638A24C4E34CB, 0x1F7C9589994A848D, 0x7FAEC5529C0A7083] {
            assert!(by_hash(h).is_none(), "legacy GTA V hash {h:016X} is in profile");
        }
    }

    #[test]
    fn forbidden_outfit_request_native_is_present_but_not_used() {
        assert!(by_hash(0x0D705C30D6E46F42).is_some());
        assert_eq!(
            by_hash(0x0D705C30D6E46F42).unwrap().name,
            "MISC::_REQUEST_OUTFIT_FROM_PED"
        );
    }
}
