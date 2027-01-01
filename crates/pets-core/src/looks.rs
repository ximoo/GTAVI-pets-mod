//! Companion Pets looks (`cp_looks.h` / `looks.cpp`) and the per-breed look string
//! (`saved_look` / `save_look` / `pet_look_step` / `pet_look_label` from `pet.cpp`).
//!
//! The looks (outfits) that build 1.0.2.1 has for each animal model, read from the game's
//! outfit table. They have no names.

/// One breed's outfit ids.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LookRow {
    pub breed: &'static str,
    pub looks: &'static [u32],
}

const ROWS: &[LookRow] = &[
    LookRow { breed: "crm_dog_boxer_f_00", looks: &[0x4C051B3F, 0x129F2FE8] },
    LookRow { breed: "crm_dog_boxer_m_00", looks: &[0x3D111B55, 0x3E408F81] },
    LookRow { breed: "crm_dog_boxerstray_m_00", looks: &[0x11D19AC3, 0x8E60F6E9] },
    LookRow { breed: "crm_dog_bulldogfrench_f_00", looks: &[0xB1B3C207, 0xDFA3FE14] },
    LookRow { breed: "crm_dog_bulldogfrench_m_00", looks: &[0xFE7C209C, 0xC19E8010, 0x7DD791A4] },
    LookRow { breed: "crm_dog_bulldogfrenchstray_m_00", looks: &[0x26FF5318] },
    LookRow { breed: "crm_dog_carolina_m_00", looks: &[0x904E0F50, 0xF2CB34C0, 0xF80D6AFA, 0x297FC462, 0xE0B3EBBF] },
    LookRow { breed: "crm_dog_carolinastray_f_00", looks: &[0xF00CAF25] },
    LookRow { breed: "crm_dog_carolinastray_m_00", looks: &[0x66AA1243, 0xCBAF45E0, 0x8B88CD3D] },
    LookRow { breed: "crm_dog_catahoulacur_f_00", looks: &[0xF8264FE3, 0x40F45BC4, 0x664DDB39, 0x5494FC05] },
    LookRow { breed: "crm_dog_catahoulacur_m_00", looks: &[0x02BE1EC3, 0x3FEEB009, 0xF9D2ECD6, 0xB46AEFAA, 0x93EAF5C5] },
    LookRow { breed: "crm_dog_catahoulacurstray_m_00", looks: &[0x7667A6ED, 0xEFC4DFBB] },
    LookRow { breed: "crm_dog_chihuahua_f_00", looks: &[0x44EF43A5, 0xF0A595A8] },
    LookRow { breed: "crm_dog_chihuahua_m_00", looks: &[0xC6D2A3F7, 0xF585BD86] },
    LookRow { breed: "crm_dog_chihuahuastray_m_00", looks: &[0xBBA6F40D] },
    LookRow { breed: "crm_dog_collieborder_f_00", looks: &[0x141E0093, 0x3E336685] },
    LookRow { breed: "crm_dog_collieborder_m_00", looks: &[0xC7404B0B, 0x99BC6262] },
    LookRow { breed: "crm_dog_collieborderstray_m_00", looks: &[0x72FAAF10] },
    LookRow { breed: "crm_dog_foxhoundamerican_f_00", looks: &[0xDC100F1D, 0xF3B53F16, 0x947C7D68] },
    LookRow { breed: "crm_dog_foxhoundamerican_m_00", looks: &[0xA2E04EB6, 0x7198A649, 0xD211F31E] },
    LookRow { breed: "crm_dog_malinoisbelgian_f_00", looks: &[0x473223A6, 0x3FF26B81] },
    LookRow { breed: "crm_dog_malinoisbelgian_m_00", looks: &[0x08474071, 0xDD7165D8, 0x38B16C46, 0xDBB9D199, 0x1138D373, 0x671CD661, 0x4C8FD8C3, 0xE0A4FCD1] },
    LookRow { breed: "crm_dog_maltese_f_00", looks: &[0xA5EC6AA8, 0x55C9A12F] },
    LookRow { breed: "crm_dog_maltese_m_00", looks: &[0x0C7009D0, 0x0F716F3E, 0x58A378F5] },
    LookRow { breed: "crm_dog_pinscherdoberman_f_00", looks: &[0x4A570F27, 0xB2FD8221, 0xAAA89A98, 0x6F81DD13] },
    LookRow { breed: "crm_dog_pinscherdoberman_m_00", looks: &[0x514E0ADD, 0xCA4B1F96, 0xB1DB6235, 0xCD2F6FB6, 0xFD16AEA1] },
    LookRow { breed: "crm_dog_poodlestandard_f_00", looks: &[0x27A1823F, 0xB8F3D115] },
    LookRow { breed: "crm_dog_poodlestandard_m_00", looks: &[0xFF1E0BE6, 0x2A54C96E, 0xB6FED156, 0x4554F0F8] },
    LookRow { breed: "crm_dog_retrieverlabrador_m_00", looks: &[0x06630342, 0x4FCE447C, 0x43B1F47D] },
    LookRow { breed: "crm_dog_retrieverlabradorstray_f_00", looks: &[0xC02BA8B5] },
    LookRow { breed: "crm_dog_retrieverlabradorstray_m_00", looks: &[0x42B937CF, 0x0D5E454C] },
    LookRow { breed: "crm_dog_rottweiler_f_00", looks: &[0x03C30665, 0x77442FB1, 0xDC67413A, 0xCC9C77F9] },
    LookRow { breed: "crm_dog_rottweiler_m_00", looks: &[0xA40B0961, 0x84601312, 0x854C49F8, 0xFC07C844, 0x24C0CE0C, 0x749FDC2B, 0x3823E543] },
    LookRow { breed: "crm_dog_rottweilerstray_m_00", looks: &[0x82147C1E, 0x0B74E73F] },
    LookRow { breed: "crm_dog_shepherdaustralian_m_00", looks: &[0x883DD5DC, 0x0977D61E] },
    LookRow { breed: "crm_dog_shepherdgerman_f_00", looks: &[0x42DB4F10, 0x01857B2C, 0x2940D6D6, 0x15FFEBB6] },
    LookRow { breed: "crm_dog_shepherdgerman_m_00", looks: &[0x14A6042A, 0xE09B7111, 0x135F721E, 0x9EF77B9B, 0x2F27B50F, 0x12FEC974, 0xA0F2D691, 0xDA6BD82F, 0xE769ECEC, 0xFA08FA65] },
    LookRow { breed: "crm_dog_shepherdgermanstray_m_00", looks: &[0x8AA1D31A, 0xF783E897] },
    LookRow { breed: "crm_dog_terrierbullpitamerican_f_00", looks: &[0x8B8E719D, 0x2029955C, 0x52F1B906, 0x8864C39D] },
    LookRow { breed: "crm_dog_terrierbullpitamerican_m_00", looks: &[0x200D4755, 0x749CB97D, 0xDB63BA27, 0x437FC1ED, 0x1894C868, 0x1A76CE96] },
    LookRow { breed: "crm_dog_terrierbullpitamericanstray_m_00", looks: &[0x778A0AD8, 0xF2D9150F] },
    LookRow { breed: "crm_dog_terrieryorkshire_f_00", looks: &[0xA3AD970B, 0x14B5CEB2, 0x815FF835] },
    LookRow { breed: "crm_dog_terrieryorkshire_m_00", looks: &[0x8FCF9290, 0xB049AAE6] },
    LookRow { breed: "crm_cat_feral_m_00", looks: &[0x2C0848EB, 0x951059D1, 0xA21EC17E, 0x5D93E676, 0x33AEEABF] },
    LookRow { breed: "crm_cat_shorthairamerican_m_00", looks: &[0xD34F0BAB, 0x6AA827E3, 0x33DD49E7, 0xB99A9BDB, 0x779F9CEC, 0xF59EAA58, 0x8EB3C163, 0x5155E520, 0x1EA9ECB8] },
    LookRow { breed: "crr_alligator_american_m_00", looks: &[0x51861C79, 0xF8F22E80, 0xC43758DB, 0xBED15B73, 0x43E65FD1, 0xEB6A739F, 0x735F837C, 0xDA76AF6F, 0xC28DEC51] },
    LookRow { breed: "crr_alligator_american_m_01", looks: &[0xFAE122C9, 0x9A509506, 0x9CB4FB0F, 0x20B1FBAE] },
    LookRow { breed: "crr_alligator_american_m_02", looks: &[0xEF8E2795, 0xEAD9494C] },
    LookRow { breed: "crr_alligator_legendary_m_00", looks: &[0xE66DAE1F] },
];

/// The full outfit table (49 breeds).
pub fn look_rows() -> &'static [LookRow] {
    ROWS
}

/// `cp::looks_of`: the outfit ids of a breed; empty for an unknown breed.
pub fn looks_of(breed: &str) -> &'static [u32] {
    ROWS.iter()
        .find(|r| r.breed == breed)
        .map_or(&[][..], |r| r.looks)
}

/// The look a pet starts with: the breed's first outfit, if it has any.
pub fn first_look(breed: &str) -> Option<u32> {
    looks_of(breed).first().copied()
}

/// `cp::look_index`: position of `look` in the breed's list.
pub fn look_index(all: &[u32], look: u32) -> Option<usize> {
    all.iter().position(|&l| l == look)
}

/// C `strtoul(s, nullptr, 16)` truncated to 32 bits.
fn strtoul_hex(s: &str) -> u32 {
    let b = s.as_bytes();
    let mut i = 0;
    while i < b.len() && matches!(b[i], b' ' | b'\t' | b'\n' | b'\r' | 0x0b | 0x0c) {
        i += 1;
    }
    let mut neg = false;
    if i < b.len() && (b[i] == b'+' || b[i] == b'-') {
        neg = b[i] == b'-';
        i += 1;
    }
    if i + 1 < b.len() && b[i] == b'0' && (b[i + 1] == b'x' || b[i + 1] == b'X') {
        i += 2;
    }
    let start = i;
    let mut val: u64 = 0;
    while i < b.len() {
        let d = match b[i] {
            b'0'..=b'9' => (b[i] - b'0') as u64,
            b'a'..=b'f' => (b[i] - b'a' + 10) as u64,
            b'A'..=b'F' => (b[i] - b'A' + 10) as u64,
            _ => break,
        };
        val = val.saturating_mul(16).saturating_add(d);
        i += 1;
    }
    if i == start {
        return 0;
    }
    let v = (val & 0xFFFF_FFFF) as u32;
    if neg {
        0u32.wrapping_sub(v)
    } else {
        v
    }
}

/// `saved_look`: looks up `"breed=HEX"` in the `"a=1;b=2"` look string; 0 when absent.
pub fn saved_look(looks: &str, breed: &str) -> u32 {
    let hay = format!(";{looks}");
    let needle = format!(";{breed}=");
    let Some(p) = hay.find(&needle) else {
        return 0;
    };
    strtoul_hex(&hay[p + breed.len() + 2..])
}

/// `save_look`: replaces (or appends) the breed's `"breed=%08X"` entry, keeping the others.
pub fn save_look(looks: &mut String, breed: &str, look: u32) {
    let prefix = format!("{breed}=");
    let len = looks.len();
    let mut rest = String::new();
    let mut p = 0;
    while p < len {
        let e = looks[p..].find(';').map_or(len, |i| p + i);
        let one = &looks[p..e];
        if !one.is_empty() && !one.starts_with(&prefix) {
            rest.push_str(one);
            rest.push(';');
        }
        p = e + 1;
    }
    *looks = format!("{rest}{breed}={look:08X}");
}

/// `pet_look_step`: moves to the next/previous outfit of the breed, stores it and returns it.
/// `None` when the breed has no outfits.
pub fn look_step(looks: &mut String, breed: &str, dir: i32) -> Option<u32> {
    let all = looks_of(breed);
    if all.is_empty() {
        return None;
    }
    let n = all.len() as i32;
    let i = look_index(all, saved_look(looks, breed)).map_or(-1, |x| x as i32);
    let idx = if i < 0 { 0 } else { (i + dir + n).rem_euclid(n) as usize };
    let look = all[idx];
    save_look(looks, breed, look);
    Some(look)
}

/// `pet_look_label`: `"3 / 10"`, or `"- / 10"` when the saved look is not in the table.
pub fn look_label(looks: &str, breed: &str) -> String {
    let all = looks_of(breed);
    match look_index(all, saved_look(looks, breed)) {
        Some(i) => format!("{} / {}", i + 1, all.len()),
        None => format!("- / {}", all.len()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn table_lookup() {
        assert_eq!(look_rows().len(), 49);
        let gsd = looks_of("crm_dog_shepherdgerman_m_00");
        assert_eq!(gsd.len(), 10);
        assert_eq!(gsd[0], 0x14A6042A);
        assert_eq!(gsd[9], 0xFA08FA65);
        assert_eq!(looks_of("crm_dog_shepherdgerman_f_00"), &[0x42DB4F10, 0x01857B2C, 0x2940D6D6, 0x15FFEBB6]);
        assert_eq!(looks_of("crm_cat_feral_m_00").len(), 5);
        assert_eq!(looks_of("crr_alligator_legendary_m_00"), &[0xE66DAE1F]);
        assert!(looks_of("not_a_breed").is_empty());
        assert_eq!(first_look("crm_dog_chihuahua_f_00"), Some(0x44EF43A5));
        assert_eq!(first_look("not_a_breed"), None);
    }

    #[test]
    fn wildlife_breeds_have_no_outfits() {
        for breed in ["crm_bear_blackamerican_m_00", "crm_tiger_bengal_m_00"] {
            assert!(looks_of(breed).is_empty());
            assert_eq!(first_look(breed), None);
            let mut s = String::from("crm_dog_boxer_m_00=3D111B55");
            let before = s.clone();
            assert_eq!(look_step(&mut s, breed, 1), None);
            assert_eq!(look_step(&mut s, breed, -1), None);
            assert_eq!(s, before);
            assert_eq!(look_label(&s, breed), "- / 0");
        }
    }

    #[test]
    fn saved_look_parses_hex_entries() {
        let gsd = "crm_dog_shepherdgerman_m_00";
        assert_eq!(saved_look("", gsd), 0);
        assert_eq!(saved_look("crm_dog_shepherdgerman_m_00=14A6042A", gsd), 0x14A6042A);
        let multi = "crm_dog_boxer_m_00=3d111b55;crm_dog_shepherdgerman_m_00=E09B7111;crm_cat_feral_m_00=2C0848EB";
        assert_eq!(saved_look(multi, gsd), 0xE09B7111);
        assert_eq!(saved_look(multi, "crm_dog_boxer_m_00"), 0x3D111B55);
        assert_eq!(saved_look(multi, "crm_cat_feral_m_00"), 0x2C0848EB);
        // A breed name must start an entry after ';' or at the string start.
        assert_eq!(saved_look("x_crm_dog_boxer_m_00=1", "crm_dog_boxer_m_00"), 0);
        // strtoul stops at the first non-hex digit and returns 0 without digits.
        assert_eq!(saved_look("crm_dog_boxer_m_00=zz", "crm_dog_boxer_m_00"), 0);
        assert_eq!(saved_look("crm_dog_boxer_m_00=12G4", "crm_dog_boxer_m_00"), 0x12);
    }

    #[test]
    fn save_look_replaces_and_keeps_others() {
        let gsd = "crm_dog_shepherdgerman_m_00";
        let mut s = String::new();
        save_look(&mut s, gsd, 0x14A6042A);
        assert_eq!(s, "crm_dog_shepherdgerman_m_00=14A6042A");
        save_look(&mut s, "crm_dog_boxer_m_00", 0x3D111B55);
        assert_eq!(s, "crm_dog_shepherdgerman_m_00=14A6042A;crm_dog_boxer_m_00=3D111B55");
        save_look(&mut s, gsd, 0x37);
        assert_eq!(s, "crm_dog_boxer_m_00=3D111B55;crm_dog_shepherdgerman_m_00=00000037");
        assert_eq!(saved_look(&s, gsd), 0x37);
        assert_eq!(saved_look(&s, "crm_dog_boxer_m_00"), 0x3D111B55);
    }

    #[test]
    fn look_step_cycles_and_labels() {
        let gsd = "crm_dog_shepherdgerman_m_00";
        let mut s = String::new();
        assert_eq!(look_label(&s, gsd), "- / 10");
        assert_eq!(look_step(&mut s, gsd, 1), Some(0x14A6042A));
        assert_eq!(look_label(&s, gsd), "1 / 10");
        assert_eq!(look_step(&mut s, gsd, 1), Some(0xE09B7111));
        assert_eq!(look_label(&s, gsd), "2 / 10");
        assert_eq!(look_step(&mut s, gsd, -1), Some(0x14A6042A));
        assert_eq!(look_step(&mut s, gsd, -1), Some(0xFA08FA65));
        assert_eq!(look_label(&s, gsd), "10 / 10");
        assert_eq!(saved_look(&s, gsd), 0xFA08FA65);
        assert_eq!(look_step(&mut s, "not_a_breed", 1), None);
        assert_eq!(look_index(looks_of(gsd), 0xE09B7111), Some(1));
        assert_eq!(look_index(looks_of(gsd), 0x12345678), None);
    }
}
