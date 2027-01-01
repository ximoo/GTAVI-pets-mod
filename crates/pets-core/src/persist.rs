//! Companion Pets persistence (`cp_persist.h` / `persist.cpp`): `Settings` and the
//! `GTA-VI-PETs/pets.json` save/load.
//!
//! The C++ reads JSON with a handful of substring searches and `atof` / `strstr`; the
//! helpers below keep those exact semantics so a file written by either side reads the same.

use std::fs;
use std::path::{Path, PathBuf};

use crate::breeds::{
    breed_default_alligator, breed_default_cat, breed_default_dog, breed_default_wildlife,
    species_from_key, species_key, Species,
};
use crate::i18n::{lang_from, lang_str, Language};
use crate::log;

/// `data_dir`: the plugin's `GTA-VI-PETs` folder.
pub fn data_dir(dll_dir: &Path) -> PathBuf {
    dll_dir.join("GTA-VI-PETs")
}

/// `pets_path`: `GTA-VI-PETs/pets.json`.
pub fn pets_path(dll_dir: &Path) -> PathBuf {
    data_dir(dll_dir).join("pets.json")
}

/// Writes `text` to `path` with a `tmp -> atomic rename` transaction. On failure the old file is
/// left untouched and `k9: persist: write failed file=<...>` is logged (design §2.4).
pub fn write_atomic(path: &Path, text: &str) -> bool {
    if let Some(parent) = path.parent() {
        if fs::create_dir_all(parent).is_err() {
            log(&format!("k9: persist: write failed file={}", path.display()));
            return false;
        }
    }
    let name = path
        .file_name()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "file".to_string());
    let tmp = path.with_file_name(format!("{name}.{}.tmp", std::process::id()));
    if fs::write(&tmp, text).is_err() || fs::rename(&tmp, path).is_err() {
        let _ = fs::remove_file(&tmp);
        log(&format!("k9: persist: write failed file={}", path.display()));
        return false;
    }
    true
}

/// `cp::Settings`.
#[derive(Clone, Debug, PartialEq)]
pub struct Settings {
    pub lang: String,
    pub breed_id: String,
    pub name: String,
    pub species: String,
    pub hunger: f32,
    pub affection: f32,
    pub sniff: bool,              // look for drugs while following
    pub spawn_on_boot: bool,      // summon by itself once per game start
    pub invincible: bool,
    pub blip: bool,
    pub hud: bool,
    /// 0 top left, 1 top centre, 2 top right, 3 bottom right, 4 bottom left, 5 beside the minimap
    pub hud_pos: i32,
    /// "breed=1A2B3C4D;...": the look of each breed
    pub looks: String,
    /// where the pet rides: 0 front, 1 back, 2 truck bed
    pub seat: i32,
    /// "x,y,z;x,y,z": places where the pet roams by itself
    pub homes: String,
    pub vehicle_passenger: bool,
    pub attack_enabled: bool,
    pub never_attack_player: bool,
    /// Bond level 0..=3; missing from JSON means 0 when adopted, otherwise 3.
    pub bond_level: i32,
    /// Steps towards the next level, clamped to `0..BondHitsPerLevel`.
    pub bond_xp: i32,
    /// True for a companion befriended on the street.
    pub adopted: bool,
    /// Roster key of the active companion.
    pub active_uid: String,
    /// True = pick the seat from the vehicle class.
    pub seat_auto: bool,
    /// Tutorial bit mask, "0" when none seen.
    pub tut_flags: String,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            lang: "en".to_string(),
            breed_id: breed_default_dog().id.to_string(),
            name: "Chop".to_string(),
            species: "dog".to_string(),
            hunger: 80.0,
            affection: 80.0,
            sniff: true,
            spawn_on_boot: true,
            invincible: true,
            blip: true,
            hud: true,
            hud_pos: 5,
            looks: String::new(),
            seat: 0,
            homes: String::new(),
            vehicle_passenger: true,
            attack_enabled: true,
            never_attack_player: true,
            bond_level: 3,
            bond_xp: 0,
            adopted: false,
            active_uid: String::new(),
            seat_auto: true,
            tut_flags: "0".to_string(),
        }
    }
}

impl Settings {
    /// `Settings::lang_enum`.
    pub fn lang_enum(&self) -> Language {
        lang_from(&self.lang)
    }

    /// `Settings::set_lang`.
    pub fn set_lang(&mut self, l: Language) {
        self.lang = lang_str(l).to_string();
    }

    /// `Settings::species_enum`.
    pub fn species_enum(&self) -> Species {
        species_from_key(&self.species).unwrap_or(Species::Dog)
    }

    /// `Settings::set_species`: switches the species and resets the breed to its default.
    pub fn set_species(&mut self, s: Species) {
        self.species = species_key(s).to_string();
        self.breed_id = match s {
            Species::Cat => breed_default_cat().id,
            Species::Alligator => breed_default_alligator().id,
            Species::Wildlife => breed_default_wildlife().id,
            Species::Dog => breed_default_dog().id,
        }
        .to_string();
    }

    /// Applies a `pets.json` body onto `self`, field for field in the C++ read order.
    fn apply_json(&mut self, json: &str, hits_per_level: i32) {
        let s = self;
        s.lang = get_str(json, "lang", &s.lang);
        s.breed_id = get_str(json, "breed_id", &s.breed_id);
        s.name = get_str(json, "name", &s.name);
        s.species = get_str(json, "species", &s.species);
        s.hunger = get_num(json, "hunger", s.hunger);
        s.affection = get_num(json, "affection", s.affection);
        s.sniff = get_bool(json, "sniff", s.sniff);
        s.spawn_on_boot = get_bool(json, "spawn_on_boot", s.spawn_on_boot);
        s.invincible = get_bool(json, "invincible", s.invincible);
        s.blip = get_bool(json, "blip", s.blip);
        s.hud = get_bool(json, "hud", s.hud);
        s.hud_pos = get_num(json, "hud_pos", s.hud_pos as f32) as i32;
        if !(0..=5).contains(&s.hud_pos) {
            s.hud_pos = 5;
        }
        s.homes = get_str(json, "homes", &s.homes);
        s.seat = get_num(json, "seat", 0.0) as i32;
        s.looks = get_str(json, "looks", &s.looks);
        if !(0..=2).contains(&s.seat) {
            s.seat = 0;
        }
        s.vehicle_passenger = get_bool(json, "vehicle_passenger", s.vehicle_passenger);
        s.attack_enabled = get_bool(json, "attack_enabled", s.attack_enabled);
        s.never_attack_player = get_bool(json, "never_attack_player", s.never_attack_player);
        s.adopted = get_bool(json, "adopted", s.adopted);
        let default_level = if s.adopted { 0.0 } else { 3.0 };
        s.bond_level = (get_num(json, "bond_level", default_level) as i32).clamp(0, 3);
        let hits = hits_per_level.clamp(1, 10);
        s.bond_xp = (get_num(json, "bond_xp", 0.0) as i32).clamp(0, hits - 1);
        s.active_uid = get_str(json, "active_uid", &s.active_uid);
        s.seat_auto = get_bool(json, "seat_auto", s.seat_auto);
        s.tut_flags = get_str(json, "tut_flags", &s.tut_flags);
    }

    /// Builds settings from a JSON body; missing keys keep the defaults.
    pub fn from_json(json: &str) -> Settings {
        Settings::from_json_with(json, 3)
    }

    /// Like [`Settings::from_json`], clamping `bond_xp` to `BondHitsPerLevel`.
    pub fn from_json_with(json: &str, hits_per_level: i32) -> Settings {
        let mut s = Settings::default();
        s.apply_json(json, hits_per_level);
        s
    }

    /// The `pets.json` body, byte for byte as `settings_save` writes it.
    pub fn to_json(&self) -> String {
        let b = |v: bool| if v { "true" } else { "false" };
        format!(
            concat!(
                "{{\n",
                "  \"lang\": \"{lang}\",\n",
                "  \"breed_id\": \"{breed_id}\",\n",
                "  \"name\": \"{name}\",\n",
                "  \"species\": \"{species}\",\n",
                "  \"hunger\": {hunger},\n",
                "  \"affection\": {affection},\n",
                "  \"sniff\": {sniff},\n",
                "  \"spawn_on_boot\": {spawn_on_boot},\n",
                "  \"invincible\": {invincible},\n",
                "  \"blip\": {blip},\n",
                "  \"hud\": {hud},\n",
                "  \"hud_pos\": {hud_pos},\n",
                "  \"looks\": \"{looks}\",\n",
                "  \"seat\": {seat},\n",
                "  \"homes\": \"{homes}\",\n",
                "  \"vehicle_passenger\": {vehicle_passenger},\n",
                "  \"attack_enabled\": {attack_enabled},\n",
                "  \"never_attack_player\": {never_attack_player},\n",
                "  \"bond_level\": {bond_level},\n",
                "  \"bond_xp\": {bond_xp},\n",
                "  \"adopted\": {adopted},\n",
                "  \"active_uid\": \"{active_uid}\",\n",
                "  \"seat_auto\": {seat_auto},\n",
                "  \"tut_flags\": \"{tut_flags}\"\n",
                "}}\n"
            ),
            lang = self.lang,
            breed_id = self.breed_id,
            name = self.name,
            species = self.species,
            hunger = self.hunger,
            affection = self.affection,
            sniff = b(self.sniff),
            spawn_on_boot = b(self.spawn_on_boot),
            invincible = b(self.invincible),
            blip = b(self.blip),
            hud = b(self.hud),
            hud_pos = self.hud_pos,
            looks = self.looks,
            seat = self.seat,
            homes = self.homes,
            vehicle_passenger = b(self.vehicle_passenger),
            attack_enabled = b(self.attack_enabled),
            never_attack_player = b(self.never_attack_player),
            bond_level = self.bond_level,
            bond_xp = self.bond_xp,
            adopted = b(self.adopted),
            active_uid = self.active_uid,
            seat_auto = b(self.seat_auto),
            tut_flags = self.tut_flags,
        )
    }
}

/// `Settings` body for the active view: `pets.json` is no longer the language source (design §2.4),
/// so `"lang"` is omitted. Kept separate from `to_json` for legacy round-trip compatibility.
pub fn settings_to_active_json(s: &Settings) -> String {
    s.to_json()
        .lines()
        .filter(|line| !line.trim_start().starts_with("\"lang\":"))
        .collect::<Vec<_>>()
        .join("\n")
        + "\n"
}

/// Reads the legacy `pets.json` `"lang"` value once so it can be migrated into
/// `GTA-VI-PETs.ini [pets] language`; returns `None` when no legacy value exists.
pub fn legacy_language_from_json(dll_dir: &Path) -> Option<String> {
    let json = fs::read_to_string(pets_path(dll_dir)).ok()?;
    let pat = "\"lang\"";
    let p = json.find(pat)?;
    let colon = json[p..].find(':')?;
    let q = json[p + colon..].find('"')?;
    let start = p + colon + q + 1;
    let end = json[start..].find('"')?;
    Some(json[start..start + end].to_string())
}

/// `cp::settings_load`: defaults when `pets.json` is missing or unreadable.
pub fn settings_load(dll_dir: &Path) -> Settings {
    match fs::read_to_string(pets_path(dll_dir)) {
        Ok(json) => Settings::from_json(&json),
        Err(_) => Settings::default(),
    }
}

/// `cp::settings_save`: writes `pets.json`, creating the data folder if needed.
/// Returns false (and logs) when the file cannot be written.
pub fn settings_save(dll_dir: &Path, s: &Settings) -> bool {
    write_atomic(&pets_path(dll_dir), &s.to_json())
}

/// Writes the `pets.json` active view (no `"lang"`) atomically; used by release and Apply.
pub fn settings_save_active_view(dll_dir: &Path, s: &Settings) -> bool {
    write_atomic(&pets_path(dll_dir), &settings_to_active_json(s))
}

// --- Minimal JSON without a dependency (settings only), matching persist.cpp. ---

fn get_str(json: &str, key: &str, def: &str) -> String {
    let pat = format!("\"{key}\"");
    let Some(mut p) = json.find(&pat) else {
        return def.to_string();
    };
    let Some(c) = json[p..].find(':') else {
        return def.to_string();
    };
    p += c;
    let Some(q) = json[p..].find('"') else {
        return def.to_string();
    };
    p += q;
    let Some(e) = json[p + 1..].find('"') else {
        return def.to_string();
    };
    json[p + 1..p + 1 + e].to_string()
}

fn get_num(json: &str, key: &str, def: f32) -> f32 {
    let pat = format!("\"{key}\"");
    let Some(mut p) = json.find(&pat) else {
        return def;
    };
    let Some(c) = json[p..].find(':') else {
        return def;
    };
    p += c;
    c_atof(&json[p + 1..])
}

fn get_bool(json: &str, key: &str, def: bool) -> bool {
    let pat = format!("\"{key}\"");
    let Some(mut p) = json.find(&pat) else {
        return def;
    };
    let Some(c) = json[p..].find(':') else {
        return def;
    };
    p += c;
    let t = json[p..].find("true");
    let f = json[p..].find("false");
    if let Some(t) = t {
        if f.map_or(true, |f| t < f) {
            return true;
        }
    }
    if f.is_some() {
        return false;
    }
    def
}

/// C `atof`: leading whitespace, an optional sign and the longest numeric prefix; 0 otherwise.
fn c_atof(s: &str) -> f32 {
    let b = s.as_bytes();
    let mut i = 0;
    while i < b.len() && matches!(b[i], b' ' | b'\t' | b'\n' | b'\r' | 0x0b | 0x0c) {
        i += 1;
    }
    let start = i;
    if i < b.len() && (b[i] == b'+' || b[i] == b'-') {
        i += 1;
    }
    let mut digits = false;
    while i < b.len() && b[i].is_ascii_digit() {
        i += 1;
        digits = true;
    }
    if i < b.len() && b[i] == b'.' {
        i += 1;
        while i < b.len() && b[i].is_ascii_digit() {
            i += 1;
            digits = true;
        }
    }
    if digits && i < b.len() && (b[i] == b'e' || b[i] == b'E') {
        let save = i;
        i += 1;
        if i < b.len() && (b[i] == b'+' || b[i] == b'-') {
            i += 1;
        }
        let exp_start = i;
        while i < b.len() && b[i].is_ascii_digit() {
            i += 1;
        }
        if i == exp_start {
            i = save;
        }
    }
    if !digits {
        return 0.0;
    }
    s[start..i].parse::<f64>().map(|v| v as f32).unwrap_or(0.0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU32, Ordering};

    static TMP_SEQ: AtomicU32 = AtomicU32::new(0);

    fn temp_dir(tag: &str) -> PathBuf {
        let n = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("pets-k9-{tag}-{}-{n}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn defaults_match_cpp_struct() {
        let s = Settings::default();
        assert_eq!(s.lang, "en");
        assert_eq!(s.breed_id, breed_default_dog().id);
        assert_eq!(s.name, "Chop");
        assert_eq!(s.species, "dog");
        assert_eq!((s.hunger, s.affection), (80.0, 80.0));
        assert!(s.sniff && s.spawn_on_boot && s.invincible && s.blip && s.hud);
        assert_eq!(s.hud_pos, 5);
        assert_eq!(s.looks, "");
        assert_eq!(s.seat, 0);
        assert_eq!(s.homes, "");
        assert!(s.vehicle_passenger && s.attack_enabled && s.never_attack_player);
        assert_eq!(s.lang_enum(), Language::En);
        assert_eq!(s.species_enum(), Species::Dog);
    }

    #[test]
    fn set_species_picks_default_breed() {
        let mut s = Settings::default();
        s.set_species(Species::Cat);
        assert_eq!(s.species, "cat");
        assert_eq!(s.breed_id, breed_default_cat().id);
        assert_eq!(s.species_enum(), Species::Cat);
        s.set_species(Species::Alligator);
        assert_eq!(s.species, "alligator");
        assert_eq!(s.breed_id, breed_default_alligator().id);
        assert_eq!(s.species_enum(), Species::Alligator);
        s.set_species(Species::Wildlife);
        assert_eq!(s.species, "wildlife");
        assert_eq!(s.breed_id, breed_default_wildlife().id);
        assert_eq!(s.species_enum(), Species::Wildlife);
        s.set_species(Species::Dog);
        assert_eq!(s.species, "dog");
        assert_eq!(s.breed_id, breed_default_dog().id);
        s.set_lang(Language::Zh);
        assert_eq!(s.lang, "zh");
        assert_eq!(s.lang_enum(), Language::Zh);
    }

    #[test]
    fn json_roundtrip() {
        let mut s = Settings::default();
        s.lang = "zh".to_string();
        s.breed_id = "crm_dog_shepherdgerman_m_00".to_string();
        s.name = "旺财".to_string();
        s.hunger = 0.0;
        s.affection = 4.88434;
        s.sniff = false;
        s.hud_pos = 2;
        s.looks = "crm_dog_shepherdgerman_m_00=14A6042A".to_string();
        s.seat = 2;
        s.homes = "1,2,3;4,5,6".to_string();
        s.attack_enabled = false;
        assert_eq!(Settings::from_json(&s.to_json()), s);
    }

    #[test]
    fn wildlife_species_roundtrips_through_file() {
        let dir = temp_dir("wildlife");
        let mut s = Settings::default();
        s.set_species(Species::Wildlife);
        let breed = s.breed_id.clone();
        assert!(settings_save(&dir, &s));
        let back = settings_load(&dir);
        assert_eq!(back, s);
        assert_eq!(back.species_enum(), Species::Wildlife);
        assert_eq!(back.breed_id, breed);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn file_roundtrip_and_missing_file() {
        let dir = temp_dir("persist");
        assert_eq!(settings_load(&dir), Settings::default());

        let mut s = Settings::default();
        s.name = "Rex".to_string();
        s.species = "cat".to_string();
        s.hunger = 42.5;
        s.hud = false;
        s.blip = false;
        s.hud_pos = 0;
        s.seat = 1;
        s.vehicle_passenger = false;
        s.never_attack_player = false;
        assert!(settings_save(&dir, &s));
        assert!(dir.join("GTA-VI-PETs").join("pets.json").is_file());
        assert_eq!(settings_load(&dir), s);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn bonding_keys_default_and_clamp() {
        // A pre-bonding pets.json: not adopted, so the old companion reads as level 3.
        let old = r#"{"name": "Chop", "seat": 1}"#;
        let s = Settings::from_json(old);
        assert_eq!(s.bond_level, 3);
        assert_eq!(s.bond_xp, 0);
        assert!(!s.adopted);
        assert_eq!(s.active_uid, "");
        assert!(s.seat_auto);
        assert_eq!(s.tut_flags, "0");

        // Adopted without an explicit level starts at 0.
        let adopted = r#"{"adopted": true, "bond_level": 9, "bond_xp": 99}"#;
        let s = Settings::from_json(adopted);
        assert!(s.adopted);
        assert_eq!(s.bond_level, 3, "level clamps to 3");
        assert_eq!(s.bond_xp, 2, "xp clamps to BondHitsPerLevel-1");
        let s = Settings::from_json_with(r#"{"adopted": true, "bond_xp": 99}"#, 5);
        assert_eq!(s.bond_level, 0);
        assert_eq!(s.bond_xp, 4);
        let s = Settings::from_json_with(r#"{"adopted": true, "bond_xp": 2}"#, 1);
        assert_eq!(s.bond_xp, 0);

        // Negative values clamp; a full body round-trips.
        let mut s = Settings::from_json(r#"{"bond_level": -4, "bond_xp": -2}"#);
        assert_eq!((s.bond_level, s.bond_xp), (0, 0));
        s.bond_level = 2;
        s.bond_xp = 1;
        s.adopted = true;
        s.active_uid = "pet-7".to_string();
        s.seat_auto = false;
        s.tut_flags = "3".to_string();
        assert_eq!(Settings::from_json(&s.to_json()), s);
    }

    #[test]
    fn parsing_clamps_and_cpp_quirks() {
        let j = r#"{
  "lang": "zh",
  "breed_id": "crm_dog_boxer_m_00",
  "name": "Chop",
  "sight": 9,
  "hud_pos": 9,
  "seat": 7,
  "hunger": 33.25,
  "sniff": false,
  "invincible": 1
}"#;
        let s = Settings::from_json(j);
        assert_eq!(s.lang, "zh");
        assert_eq!(s.breed_id, "crm_dog_boxer_m_00");
        assert_eq!(s.hunger, 33.25);
        assert!(!s.sniff);
        assert_eq!(s.hud_pos, 5, "out-of-range hud_pos falls back to 5");
        assert_eq!(s.seat, 0, "out-of-range seat falls back to 0");
        assert!(s.invincible, "non-true/false tokens keep the default");
        assert!(s.attack_enabled);

        // C++ get_bool scans for the first "true"/"false" after the key's colon, so a later
        // field can satisfy an earlier key; keep that exact behaviour.
        let q = r#"{"blip": 1, "hud": false}"#;
        assert!(!Settings::from_json(q).blip);
        assert!(!Settings::from_json(q).hud);

        // Missing colon or quote keeps the default; `atof` returns 0 for non-numeric text.
        let r = r#"{"name": "Bear", "hunger": "x", "affection": -12.5}"#;
        let s = Settings::from_json(r);
        assert_eq!(s.name, "Bear");
        assert_eq!(s.hunger, 0.0);
        assert_eq!(s.affection, -12.5);

        // The shipped release/vodka/plugins/companion-pets/pets.json body.
        let shipped = r#"{
  "lang": "zh",
  "breed_id": "crm_dog_shepherdgerman_m_00",
  "name": "Chop",
  "species": "dog",
  "hunger": 0,
  "affection": 4.88434,
  "sniff": true,
  "spawn_on_boot": true,
  "invincible": true,
  "blip": true,
  "hud": true,
  "hud_pos": 5,
  "looks": "crm_dog_shepherdgerman_m_00=14A6042A",
  "seat": 0,
  "homes": "",
  "vehicle_passenger": true,
  "attack_enabled": true,
  "never_attack_player": true
}
"#;
        let s = Settings::from_json(shipped);
        assert_eq!(s.lang, "zh");
        assert_eq!(s.breed_id, "crm_dog_shepherdgerman_m_00");
        assert_eq!(s.hunger, 0.0);
        assert_eq!(s.affection, 4.88434);
        assert_eq!(s.looks, "crm_dog_shepherdgerman_m_00=14A6042A");
        assert_eq!(s.hud_pos, 5);
        assert!(s.vehicle_passenger && s.attack_enabled && s.never_attack_player);
    }

    #[test]
    fn atomic_write_replaces_without_leftover_tmp() {
        let dir = temp_dir("atomic");
        let path = dir.join("GTA-VI-PETs").join("bonding.dat");
        assert!(write_atomic(&path, "first\n"));
        assert!(write_atomic(&path, "second\n"));
        assert_eq!(fs::read_to_string(&path).unwrap(), "second\n");
        assert_eq!(fs::read_dir(path.parent().unwrap()).unwrap().count(), 1, "no tmp leftover");
        // Directory as target cannot be renamed over: failure leaves the old file intact.
        assert!(!write_atomic(path.parent().unwrap(), "bad\n"));
        assert_eq!(fs::read_to_string(&path).unwrap(), "second\n");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn active_view_omits_lang_and_legacy_migration_reads_once() {
        let dir = temp_dir("lang-migrate");
        let mut s = Settings::default();
        s.lang = "zh".to_string();
        s.name = "豆包".to_string();
        assert!(settings_save(&dir, &s));
        assert_eq!(legacy_language_from_json(&dir).as_deref(), Some("zh"));
        assert!(settings_save_active_view(&dir, &s));
        let json = fs::read_to_string(pets_path(&dir)).unwrap();
        assert!(!json.contains("\"lang\":"), "pets.json no longer stores language");
        assert_eq!(legacy_language_from_json(&dir), None);
        assert_eq!(Settings::from_json(&json).name, "豆包", "free UTF-8 name round-trips");
        let _ = fs::remove_dir_all(&dir);
    }
}
