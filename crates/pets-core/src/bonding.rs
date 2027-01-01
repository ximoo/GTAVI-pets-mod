//! Bonding tuning and roster persistence (`companion-pets/bonding.dat`).
//!
//! The RDR2 Dog Companion keeps its tuning in `DogMeta.dat` and `Dog.dat`; we keep the same
//! keys in one INI-style file with a `[pet.N]` section per bonded companion. Key names from
//! RDR2 are accepted, including the upstream typo `attack_snakes_distace`.

use std::fs;
use std::path::{Path, PathBuf};

use crate::breeds::{breed_default_dog, species_key, Species};
use crate::log;
use crate::persist::{data_dir, write_atomic, Settings};

/// File name below `companion-pets/`.
pub const BONDING_FILE: &str = "bonding.dat";

/// Default tuning section written when the file is missing.
pub const DEFAULT_TUNING_TEXT: &str = concat!(
    "# tuning (defaults follow RDR2 DogMeta.dat; attack_snakes_distace accepted as an alias)\n",
    "base.max_health=350\n",
    "base.whistling_range=220\n",
    "bonding.1.max_health=400\n",
    "bonding.2.max_health=480\n",
    "bonding.3.max_health=560\n",
    "bonding.1.whistling_range=220\n",
    "bonding.2.whistling_range=280\n",
    "bonding.3.whistling_range=350\n",
    "ambient_dangers_detection_radius=40\n",
    "snakes_detection_radius=10\n",
    "attack_predators_distance=15\n",
    "attack_snakes_distance=5\n",
    "scan_surrounding_interval=1500\n",
    "low_health_threshold=0.3\n",
    "calmTimeout=10\n",
    "core_drain_rate=80\n",
    "core_drain_impact=0.01\n",
    "health_regen_rate=10\n",
    "auto_retrieve.min_distance=30\n",
    "unleash_range=30\n",
    "fetch_range_min=20\n",
    "fetch_range_max=70\n",
    "health_core=47\n",
    "will_attack_predators=1\n",
);

/// Higher-bonded health and whistle ranges, level 0..=3.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BondTuning {
    pub base_max_health: i32,
    pub base_whistling_range: i32,
    pub bond_max_health: [i32; 4],
    pub bond_whistling_range: [i32; 4],
    pub ambient_dangers_detection_radius: i32,
    pub snakes_detection_radius: i32,
    pub attack_predators_distance: i32,
    pub attack_snakes_distance: i32,
    pub scan_surrounding_interval: i32,
    pub low_health_threshold: f32,
    pub calm_timeout: f32,
    pub core_drain_rate: f32,
    pub core_drain_impact: f32,
    pub health_regen_rate: f32,
    pub auto_retrieve_min_distance: i32,
    pub unleash_range: i32,
    pub fetch_range_min: i32,
    pub fetch_range_max: i32,
    pub health_core: i32,
    pub will_attack_predators: bool,
}

impl Default for BondTuning {
    fn default() -> Self {
        Self {
            base_max_health: 350,
            base_whistling_range: 220,
            bond_max_health: [350, 400, 480, 560],
            bond_whistling_range: [220, 220, 280, 350],
            ambient_dangers_detection_radius: 40,
            snakes_detection_radius: 10,
            attack_predators_distance: 15,
            attack_snakes_distance: 5,
            scan_surrounding_interval: 1500,
            low_health_threshold: 0.3,
            calm_timeout: 10.0,
            core_drain_rate: 80.0,
            core_drain_impact: 0.01,
            health_regen_rate: 10.0,
            auto_retrieve_min_distance: 30,
            unleash_range: 30,
            fetch_range_min: 20,
            fetch_range_max: 70,
            health_core: 47,
            will_attack_predators: true,
        }
    }
}

impl BondTuning {
    /// Max health for a bond level (0..=3, clamped).
    pub fn max_health(&self, level: u8) -> i32 {
        self.bond_max_health[level.min(3) as usize]
    }

    /// Whistle range for a bond level (0..=3, clamped).
    pub fn whistling_range(&self, level: u8) -> i32 {
        self.bond_whistling_range[level.min(3) as usize]
    }

    /// Applies one `key=value` tuning line; unknown keys are ignored (reported by the caller).
    pub fn apply(&mut self, key: &str, value: &str) -> bool {
        let int = |v: &str, def: i32| v.trim().parse::<i32>().unwrap_or(def);
        let flt = |v: &str, def: f32| match v.trim().parse::<f32>() {
            Ok(x) if x.is_finite() => x,
            _ => def,
        };
        match key {
            "base.max_health" => self.base_max_health = int(value, self.base_max_health).clamp(1, 100_000),
            "base.whistling_range" => self.base_whistling_range = int(value, self.base_whistling_range).clamp(0, 10_000),
            "bonding.1.max_health" => self.bond_max_health[1] = int(value, self.bond_max_health[1]).clamp(1, 100_000),
            "bonding.2.max_health" => self.bond_max_health[2] = int(value, self.bond_max_health[2]).clamp(1, 100_000),
            "bonding.3.max_health" => self.bond_max_health[3] = int(value, self.bond_max_health[3]).clamp(1, 100_000),
            "bonding.1.whistling_range" => self.bond_whistling_range[1] = int(value, self.bond_whistling_range[1]).clamp(0, 10_000),
            "bonding.2.whistling_range" => self.bond_whistling_range[2] = int(value, self.bond_whistling_range[2]).clamp(0, 10_000),
            "bonding.3.whistling_range" => self.bond_whistling_range[3] = int(value, self.bond_whistling_range[3]).clamp(0, 10_000),
            "ambient_dangers_detection_radius" => self.ambient_dangers_detection_radius = int(value, self.ambient_dangers_detection_radius).clamp(0, 500),
            "snakes_detection_radius" => self.snakes_detection_radius = int(value, self.snakes_detection_radius).clamp(0, 500),
            "attack_predators_distance" => self.attack_predators_distance = int(value, self.attack_predators_distance).clamp(0, 500),
            "attack_snakes_distance" | "attack_snakes_distace" => self.attack_snakes_distance = int(value, self.attack_snakes_distance).clamp(0, 500),
            "scan_surrounding_interval" => self.scan_surrounding_interval = int(value, self.scan_surrounding_interval).clamp(100, 60_000),
            "low_health_threshold" => self.low_health_threshold = flt(value, self.low_health_threshold).clamp(0.0, 1.0),
            "calmTimeout" => self.calm_timeout = flt(value, self.calm_timeout).clamp(0.0, 600.0),
            "core_drain_rate" => self.core_drain_rate = flt(value, self.core_drain_rate).clamp(0.0, 10_000.0),
            "core_drain_impact" => self.core_drain_impact = flt(value, self.core_drain_impact).clamp(0.0, 10.0),
            "health_regen_rate" => self.health_regen_rate = flt(value, self.health_regen_rate).clamp(0.0, 10_000.0),
            "auto_retrieve.min_distance" => self.auto_retrieve_min_distance = int(value, self.auto_retrieve_min_distance).clamp(0, 500),
            "unleash_range" => self.unleash_range = int(value, self.unleash_range).clamp(0, 500),
            "fetch_range_min" => self.fetch_range_min = int(value, self.fetch_range_min).clamp(0, 500),
            "fetch_range_max" => self.fetch_range_max = int(value, self.fetch_range_max).clamp(0, 500),
            "health_core" => self.health_core = int(value, self.health_core).clamp(0, 10_000),
            "will_attack_predators" => self.will_attack_predators = matches!(value.trim().as_bytes().first(), Some(b'1' | b't' | b'T' | b'y' | b'Y')),
            _ => return false,
        }
        true
    }

    /// Render the tuning lines in the default order.
    pub fn render(&self) -> String {
        let b = if self.will_attack_predators { 1 } else { 0 };
        format!(
            concat!(
                "# tuning (defaults follow RDR2 DogMeta.dat; attack_snakes_distace accepted as an alias)\n",
                "base.max_health={}\n",
                "base.whistling_range={}\n",
                "bonding.1.max_health={}\n",
                "bonding.2.max_health={}\n",
                "bonding.3.max_health={}\n",
                "bonding.1.whistling_range={}\n",
                "bonding.2.whistling_range={}\n",
                "bonding.3.whistling_range={}\n",
                "ambient_dangers_detection_radius={}\n",
                "snakes_detection_radius={}\n",
                "attack_predators_distance={}\n",
                "attack_snakes_distance={}\n",
                "scan_surrounding_interval={}\n",
                "low_health_threshold={}\n",
                "calmTimeout={}\n",
                "core_drain_rate={}\n",
                "core_drain_impact={}\n",
                "health_regen_rate={}\n",
                "auto_retrieve.min_distance={}\n",
                "unleash_range={}\n",
                "fetch_range_min={}\n",
                "fetch_range_max={}\n",
                "health_core={}\n",
                "will_attack_predators={}\n",
            ),
            self.base_max_health,
            self.base_whistling_range,
            self.bond_max_health[1],
            self.bond_max_health[2],
            self.bond_max_health[3],
            self.bond_whistling_range[1],
            self.bond_whistling_range[2],
            self.bond_whistling_range[3],
            self.ambient_dangers_detection_radius,
            self.snakes_detection_radius,
            self.attack_predators_distance,
            self.attack_snakes_distance,
            self.scan_surrounding_interval,
            self.low_health_threshold,
            self.calm_timeout,
            self.core_drain_rate,
            self.core_drain_impact,
            self.health_regen_rate,
            self.auto_retrieve_min_distance,
            self.unleash_range,
            self.fetch_range_min,
            self.fetch_range_max,
            self.health_core,
            b,
        )
    }
}

/// Roster lifecycle for a bonded companion.
///
/// `Dismissed` is kept only to read 0.1.0 archives; on load it maps to `Released` and logs
/// `roster: legacy dismissed migrated uid=<uid>` (design §2.3).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RosterState {
    Active,
    Stabled,
    /// Legacy 0.1.0 dismissal, never written by 0.2+.
    Dismissed,
    /// Released into the world: history kept, does not occupy a roster slot.
    Released,
    Fallen,
}

impl RosterState {
    pub fn key(self) -> &'static str {
        match self {
            RosterState::Active => "active",
            RosterState::Stabled => "stabled",
            RosterState::Dismissed => "dismissed",
            RosterState::Released => "released",
            RosterState::Fallen => "fallen",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s.trim() {
            "active" => Some(RosterState::Active),
            "stabled" => Some(RosterState::Stabled),
            "dismissed" => Some(RosterState::Dismissed),
            "released" => Some(RosterState::Released),
            "fallen" => Some(RosterState::Fallen),
            _ => None,
        }
    }

    /// Only `Active` and `Stabled` occupy one of the `max` companion slots.
    pub fn occupies_slot(self) -> bool {
        matches!(self, RosterState::Active | RosterState::Stabled)
    }

    /// Read-time migration of 0.1.0 `Dismissed` to `Released`.
    pub fn migrated(self) -> Self {
        match self {
            RosterState::Dismissed => RosterState::Released,
            other => other,
        }
    }
}

/// One bonded companion in the roster.
#[derive(Clone, Debug, PartialEq)]
pub struct BondedPet {
    pub uid: String,
    pub name: String,
    pub species: String,
    pub breed_id: String,
    pub model: u64,
    pub look: u32,
    /// Stable catalog id (design §5.5); archive stores id, never an array index.
    pub outfit_id: String,
    /// Serialized saddle-bag entries for this archive (empty when none are stored).
    pub saddle_bag: String,
    pub bond_level: u8,
    pub bond_xp: u8,
    pub hunger: f32,
    pub affection: f32,
    pub state: RosterState,
    pub adopted_from_world: bool,
    pub adopted_at_ms: u64,
    pub last_seen: (f32, f32, f32),
    /// Wall-clock timestamp of the release transaction, 0 when not released.
    pub released_at_ms: u64,
    /// World position where the animal was left, `None` when not released.
    pub release_pos: Option<(f32, f32, f32)>,
}

impl BondedPet {
    pub fn new_world_adopt(uid: String, name: String, species: Species, breed_id: String, model: u64, look: u32, now_ms: u64) -> Self {
        Self {
            uid,
            name,
            species: species_key(species).to_string(),
            breed_id,
            model,
            look,
            outfit_id: String::new(),
            saddle_bag: String::new(),
            bond_level: 0,
            bond_xp: 0,
            hunger: 80.0,
            affection: 30.0,
            state: RosterState::Active,
            adopted_from_world: true,
            adopted_at_ms: now_ms,
            last_seen: (0.0, 0.0, 0.0),
            released_at_ms: 0,
            release_pos: None,
        }
    }

    /// Builds a roster entry from the single-pet `pets.json` settings (legacy companion).
    pub fn from_settings(s: &Settings) -> Self {
        Self {
            uid: "legacy-1".to_string(),
            name: s.name.clone(),
            species: s.species.clone(),
            breed_id: s.breed_id.clone(),
            model: 0,
            look: 0,
            outfit_id: String::new(),
            saddle_bag: String::new(),
            bond_level: s.bond_level.clamp(0, 3) as u8,
            bond_xp: s.bond_xp.max(0) as u8,
            hunger: s.hunger,
            affection: s.affection,
            state: RosterState::Active,
            adopted_from_world: s.adopted,
            adopted_at_ms: 0,
            last_seen: (0.0, 0.0, 0.0),
            released_at_ms: 0,
            release_pos: None,
        }
    }

}

/// Bounded list of bonded companions: one active, the rest stabled; released/fallen entries are
/// retained as read-only history and never occupy a slot (design §2.2).
#[derive(Clone, Debug, PartialEq)]
pub struct Roster {
    pub pets: Vec<BondedPet>,
    pub active_uid: String,
    pub max: usize,
}

impl Roster {
    pub fn new(max: usize) -> Self {
        Self { pets: Vec::new(), active_uid: String::new(), max: max.max(1) }
    }

    /// Number of companions that actually occupy a slot (`Active | Stabled`).
    pub fn active_or_stabled_count(&self) -> usize {
        self.pets.iter().filter(|p| p.state.occupies_slot()).count()
    }

    pub fn is_full(&self) -> bool {
        self.active_or_stabled_count() >= self.max
    }

    pub fn len(&self) -> usize {
        self.pets.len()
    }

    pub fn is_empty(&self) -> bool {
        self.pets.is_empty()
    }

    pub fn find(&self, uid: &str) -> Option<&BondedPet> {
        self.pets.iter().find(|p| p.uid == uid)
    }

    pub fn find_mut(&mut self, uid: &str) -> Option<&mut BondedPet> {
        self.pets.iter_mut().find(|p| p.uid == uid)
    }

    pub fn active(&self) -> Option<&BondedPet> {
        if self.active_uid.is_empty() {
            self.pets.iter().find(|p| p.state == RosterState::Active)
        } else {
            self.find(&self.active_uid).filter(|p| p.state == RosterState::Active)
        }
    }

    /// Kept for callers of 0.1.0: history is never overwritten, so nothing is replaceable.
    pub fn replaceable(&self) -> Option<&str> {
        None
    }

    /// Read-only history rows (`Released | Fallen`).
    pub fn history(&self) -> Vec<&BondedPet> {
        self.pets
            .iter()
            .filter(|p| matches!(p.state, RosterState::Released | RosterState::Fallen | RosterState::Dismissed))
            .collect()
    }

    /// Adds a companion. History is never overwritten or deleted; a full `Active | Stabled`
    /// roster refuses a new companion with `AddError::Full`.
    pub fn add(&mut self, pet: BondedPet, _replace: bool) -> Result<(), AddError> {
        if self.pets.iter().any(|p| p.uid == pet.uid) {
            return Err(AddError::DuplicateUid);
        }
        if pet.state.occupies_slot() && self.is_full() {
            return Err(AddError::Full);
        }
        if !pet.state.occupies_slot() {
            self.pets.push(pet);
            return Ok(());
        }
        let activate = pet.state == RosterState::Active;
        let uid = pet.uid.clone();
        self.pets.push(pet);
        if activate {
            self.set_active(&uid);
        }
        Ok(())
    }

    /// Releases `uid` into the world: state becomes `Released`, `released_at_ms`/`release_pos`
    /// are recorded, `active_uid` is cleared when it pointed at `uid` (no auto-promotion), and
    /// the archive is retained. Returns false when `uid` is unknown or already released/fallen.
    pub fn release(&mut self, uid: &str, now_ms: u64, pos: (f32, f32, f32)) -> bool {
        let Some(p) = self.find_mut(uid) else {
            return false;
        };
        if matches!(p.state, RosterState::Released | RosterState::Fallen | RosterState::Dismissed) {
            return false;
        }
        p.state = RosterState::Released;
        p.released_at_ms = now_ms;
        p.release_pos = Some(pos);
        if self.active_uid == uid {
            self.active_uid.clear();
        }
        true
    }

    /// Marks `uid` active and stables any other active companion. Released/Fallen history cannot
    /// be activated (design §2.3).
    pub fn set_active(&mut self, uid: &str) {
        if !self.find(uid).map_or(false, |p| p.state.occupies_slot()) {
            return;
        }
        for p in &mut self.pets {
            if p.uid == uid {
                p.state = RosterState::Active;
            } else if p.state == RosterState::Active {
                p.state = RosterState::Stabled;
            }
        }
        self.active_uid = uid.to_string();
    }

    /// Picks the next stabled companion in roster order, if any.
    pub fn next_stabled(&self) -> Option<&BondedPet> {
        self.pets.iter().find(|p| p.state == RosterState::Stabled)
    }

    /// Legacy single pet settings become a one-entry roster at bond level 3 when the file is new.
    pub fn from_legacy(s: &Settings, max: usize) -> Self {
        let mut roster = Roster::new(max);
        if s.adopted {
            roster.pets.push(BondedPet::from_settings(s));
        } else {
            let mut pet = BondedPet::from_settings(s);
            pet.bond_level = 3;
            pet.bond_xp = 0;
            roster.pets.push(pet);
        }
        if let Some(first) = roster.pets.first() {
            roster.active_uid = first.uid.clone();
        }
        roster
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AddError {
    Full,
    DuplicateUid,
}

/// Parsed `bonding.dat`.
#[derive(Clone, Debug, PartialEq)]
pub struct BondingFile {
    pub tuning: BondTuning,
    pub roster: Roster,
}

/// `companion-pets/bonding.dat`.
pub fn bonding_path(dll_dir: &Path) -> PathBuf {
    data_dir(dll_dir).join(BONDING_FILE)
}

impl BondingFile {
    pub fn render(&self) -> String {
        let mut out = self.tuning.render();
        for (i, p) in self.roster.pets.iter().enumerate() {
            out.push_str(&format!(
                "\n[pet.{i}]\nuid={}\nname={}\nspecies={}\nbreed_id={}\nmodel={}\nlook={}\noutfit_id={}\nsaddle_bag={}\nbond_level={}\nbond_xp={}\nhunger={}\naffection={}\nstate={}\nadopted_from_world={}\nadopted_at_ms={}\nlast_seen={}\nreleased_at_ms={}\nrelease_pos={}\n",
                p.uid,
                p.name,
                p.species,
                p.breed_id,
                p.model,
                p.look,
                p.outfit_id,
                p.saddle_bag,
                p.bond_level,
                p.bond_xp,
                p.hunger,
                p.affection,
                p.state.key(),
                if p.adopted_from_world { 1 } else { 0 },
                p.adopted_at_ms,
                format!("{:.3},{:.3},{:.3}", p.last_seen.0, p.last_seen.1, p.last_seen.2),
                p.released_at_ms,
                p.release_pos
                    .map(|(x, y, z)| format!("{x:.3},{y:.3},{z:.3}"))
                    .unwrap_or_default(),
            ));
        }
        out
    }
}

fn parse_last_seen(s: &str) -> Option<(f32, f32, f32)> {
    let mut it = s.split(',').map(|p| p.trim().parse::<f32>().ok());
    let x = it.next()??;
    let y = it.next()??;
    let z = it.next()??;
    if x.is_finite() && y.is_finite() && z.is_finite() {
        Some((x, y, z))
    } else {
        None
    }
}

/// Parses `bonding.dat`; blank lines, comments, bad lines and unknown keys are skipped.
/// Unknown keys are logged once per key.
pub fn parse_bonding(text: &str, max: usize) -> BondingFile {
    let mut tuning = BondTuning::default();
    let mut roster = Roster::new(max);
    let mut unknown: Vec<String> = Vec::new();
    let mut current: Option<usize> = None;
    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with(';') {
            continue;
        }
        if line.starts_with('[') && line.ends_with(']') {
            let inner = &line[1..line.len() - 1];
            if let Some(rest) = inner.strip_prefix("pet.") {
                if rest.parse::<usize>().is_ok() {
                    roster.pets.push(empty_pet());
                    current = Some(roster.pets.len() - 1);
                    continue;
                }
            }
            current = None;
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let key = key.trim();
        let value = value.trim();
        if key.is_empty() {
            continue;
        }
        match current {
            None => {
                if !tuning.apply(key, value) && !unknown.iter().any(|u| u == key) {
                    log(&format!("bonding: unknown tuning key '{key}'"));
                    unknown.push(key.to_string());
                }
            }
            Some(i) => {
                let pet = &mut roster.pets[i];
                match key {
                    "uid" => pet.uid = value.to_string(),
                    "name" => pet.name = value.to_string(),
                    "species" => pet.species = value.to_string(),
                    "breed_id" => pet.breed_id = value.to_string(),
                    "model" => pet.model = parse_u64(value).unwrap_or(pet.model),
                    "look" => pet.look = parse_u64(value).map(|v| v as u32).unwrap_or(pet.look),
                    "outfit_id" => pet.outfit_id = value.to_string(),
                    "saddle_bag" => pet.saddle_bag = value.to_string(),
                    "bond_level" => pet.bond_level = parse_i64(value).unwrap_or(pet.bond_level as i64).clamp(0, 3) as u8,
                    "bond_xp" => pet.bond_xp = parse_i64(value).unwrap_or(pet.bond_xp as i64).clamp(0, 9) as u8,
                    "hunger" => pet.hunger = parse_f32(value).unwrap_or(pet.hunger).clamp(0.0, 100.0),
                    "affection" => pet.affection = parse_f32(value).unwrap_or(pet.affection).clamp(0.0, 100.0),
                    "state" => pet.state = RosterState::parse(value).unwrap_or(pet.state),
                    "adopted_from_world" => pet.adopted_from_world = matches!(value.as_bytes().first(), Some(b'1' | b't' | b'T' | b'y' | b'Y')),
                    "adopted_at_ms" => pet.adopted_at_ms = parse_u64(value).unwrap_or(pet.adopted_at_ms),
                    "last_seen" => pet.last_seen = parse_last_seen(value).unwrap_or(pet.last_seen),
                    "released_at_ms" => pet.released_at_ms = parse_u64(value).unwrap_or(pet.released_at_ms),
                    "release_pos" => pet.release_pos = if value.trim().is_empty() { None } else { parse_last_seen(value) },
                    other => {
                        if !unknown.iter().any(|u| u == other) {
                            log(&format!("bonding: unknown pet key '{other}'"));
                            unknown.push(other.to_string());
                        }
                    }
                }
            }
        }
    }
    // Drop incomplete sections that never named a companion.
    roster.pets.retain(|p| !p.uid.is_empty() || !p.breed_id.is_empty());
    // 0.1.0 `Dismissed` archives are read once as `Released` history (design §2.3).
    for p in &mut roster.pets {
        if p.state == RosterState::Dismissed {
            p.state = RosterState::Released;
            log(&format!("roster: legacy dismissed migrated uid={}", p.uid));
        }
    }
    // Capacity is counted on Active|Stabled only; overflow entries become read-only history
    // instead of being dropped, preserving archives.
    let mut occupied = 0;
    for p in &mut roster.pets {
        if p.state.occupies_slot() {
            occupied += 1;
            if occupied > roster.max {
                p.state = RosterState::Released;
            }
        }
    }
    if roster.active_uid.is_empty() {
        if let Some(a) = roster.pets.iter().find(|p| p.state == RosterState::Active) {
            roster.active_uid = a.uid.clone();
        }
    }
    if !roster.active_uid.is_empty() && roster.find(&roster.active_uid).is_none() {
        roster.active_uid.clear();
    }
    BondingFile { tuning, roster }
}

fn empty_pet() -> BondedPet {
    BondedPet {
        uid: String::new(),
        name: String::new(),
        species: String::new(),
        breed_id: String::new(),
        model: 0,
        look: 0,
        outfit_id: String::new(),
        saddle_bag: String::new(),
        bond_level: 0,
        bond_xp: 0,
        hunger: 80.0,
        affection: 80.0,
        state: RosterState::Stabled,
        adopted_from_world: false,
        adopted_at_ms: 0,
        last_seen: (0.0, 0.0, 0.0),
        released_at_ms: 0,
        release_pos: None,
    }
}

fn parse_i64(s: &str) -> Option<i64> {
    s.trim().parse::<i64>().ok()
}

fn parse_u64(s: &str) -> Option<u64> {
    let t = s.trim();
    if let Some(hex) = t.strip_prefix("0x").or_else(|| t.strip_prefix("0X")) {
        u64::from_str_radix(hex, 16).ok()
    } else {
        t.parse::<u64>().ok()
    }
}

fn parse_f32(s: &str) -> Option<f32> {
    let v = s.trim().parse::<f32>().ok()?;
    if v.is_finite() {
        Some(v)
    } else {
        None
    }
}

/// Loads `bonding.dat`; when it is missing, synthesises a roster from `pets.json` settings and
/// writes the file. Corrupt files fall back to defaults with the settings roster.
pub fn bonding_load(dll_dir: &Path, settings: &Settings, max: usize) -> BondingFile {
    let path = bonding_path(dll_dir);
    if !path.exists() {
        let file = BondingFile {
            tuning: BondTuning::default(),
            roster: Roster::from_legacy(settings, max),
        };
        let _ = write_atomic(&path, &file.render());
        return file;
    }
    match fs::read_to_string(&path) {
        Ok(text) => parse_bonding(&text, max),
        Err(_) => BondingFile {
            tuning: BondTuning::default(),
            roster: Roster::from_legacy(settings, max),
        },
    }
}

/// Writes `bonding.dat` with `tmp -> atomic rename`; false when the file cannot be written.
pub fn bonding_save(dll_dir: &Path, file: &BondingFile) -> bool {
    write_atomic(&bonding_path(dll_dir), &file.render())
}

/// Convenience for tests and hosts: the default dog breed id.
pub fn default_breed_id() -> &'static str {
    breed_default_dog().id
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU32, Ordering};

    static TMP_SEQ: AtomicU32 = AtomicU32::new(0);

    fn temp_dir(tag: &str) -> PathBuf {
        let n = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("pets-k9-bond-{tag}-{}-{n}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn default_tuning_matches_design_values() {
        let t = BondTuning::default();
        assert_eq!(t.base_max_health, 350);
        assert_eq!(t.max_health(0), 350);
        assert_eq!(t.max_health(1), 400);
        assert_eq!(t.max_health(2), 480);
        assert_eq!(t.max_health(3), 560);
        assert_eq!(t.max_health(9), 560);
        assert_eq!(t.whistling_range(0), 220);
        assert_eq!(t.whistling_range(2), 280);
        assert_eq!(t.whistling_range(3), 350);
        assert_eq!(t.whistling_range(99), 350);
        assert_eq!(t.ambient_dangers_detection_radius, 40);
        assert_eq!(t.health_core, 47);
        assert!(t.will_attack_predators);
    }

    #[test]
    fn default_tuning_text_parses_to_defaults() {
        let parsed = parse_bonding(DEFAULT_TUNING_TEXT, 3);
        assert_eq!(parsed.tuning, BondTuning::default());
        assert!(parsed.roster.is_empty());
        // Re-render is stable.
        assert_eq!(parsed.tuning.render(), DEFAULT_TUNING_TEXT);
    }

    #[test]
    fn tuning_alias_and_clamps() {
        let text = concat!(
            "attack_snakes_distace=9\n",
            "base.max_health=0\n",
            "low_health_threshold=5\n",
            "will_attack_predators=0\n",
            "unknown.key=1\n",
            "garbage line\n",
            "calmTimeout=nan\n",
        );
        let parsed = parse_bonding(text, 3);
        assert_eq!(parsed.tuning.attack_snakes_distance, 9);
        assert_eq!(parsed.tuning.base_max_health, 1);
        assert_eq!(parsed.tuning.low_health_threshold, 1.0);
        assert!(!parsed.tuning.will_attack_predators);
        assert_eq!(parsed.tuning.calm_timeout, 10.0, "nan falls back to default");
    }

    #[test]
    fn roster_round_trip() {
        let pet = BondedPet::new_world_adopt(
            "pet-1".to_string(),
            "Lucky".to_string(),
            Species::Dog,
            "crm_dog_maltese_m_00".to_string(),
            0xDEAD_BEEF,
            0x1234_5678,
            1_700_000_000,
        );
        let mut roster = Roster::new(3);
        roster.add(pet, false).unwrap();
        let file = BondingFile { tuning: BondTuning::default(), roster };
        let text = file.render();
        let back = parse_bonding(&text, 3);
        assert_eq!(back, file);
    }

    #[test]
    fn legacy_pet_is_bond_level_three() {
        let mut s = Settings::default();
        s.name = "OldBuddy".to_string();
        let file = bonding_load(&temp_dir("legacy"), &s, 3);
        assert_eq!(file.roster.len(), 1);
        let pet = file.roster.active().unwrap();
        assert_eq!(pet.name, "OldBuddy");
        assert_eq!(pet.bond_level, 3);
        assert!(!pet.adopted_from_world);
        assert_eq!(file.roster.active_uid, "legacy-1");
    }

    #[test]
    fn missing_file_is_created_and_reloaded() {
        let dir = temp_dir("missing");
        let mut s = Settings::default();
        s.adopted = true;
        s.bond_level = 0;
        s.bond_xp = 2;
        let file = bonding_load(&dir, &s, 3);
        assert!(bonding_path(&dir).is_file());
        let pet = file.roster.active().unwrap();
        assert_eq!(pet.bond_level, 0, "adopted legacy pet keeps its level");
        assert_eq!(pet.bond_xp, 2);
        let again = bonding_load(&dir, &s, 3);
        assert_eq!(again, file);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn roster_capacity_counts_only_active_and_stabled() {
        let mut s = Settings::default();
        s.adopted = true;
        s.bond_level = 1;
        let mut r = Roster::from_legacy(&s, 1);
        assert!(r.is_full());
        assert_eq!(r.active_or_stabled_count(), 1);
        let second = BondedPet::new_world_adopt(
            "pet-2".into(),
            "Second".into(),
            Species::Cat,
            "crm_cat_ringtail_f_00".into(),
            1,
            2,
            1,
        );
        assert_eq!(r.add(second.clone(), false), Err(AddError::Full));
        assert_eq!(r.add(second, true), Err(AddError::Full));
        // Release: the archive stays, but the slot is freed immediately.
        assert!(r.release("legacy-1", 1000, (1.0, 2.0, 3.0)));
        assert!(!r.is_full());
        assert_eq!(r.len(), 1, "released archive is never deleted");
        assert_eq!(r.active_uid, "", "no auto-promotion on release");
        let third = BondedPet::new_world_adopt("pet-3".into(), "Third".into(), Species::Dog, "b".into(), 3, 3, 3);
        r.add(third, false).unwrap();
        assert_eq!(r.active_or_stabled_count(), 1);
        assert_eq!(r.len(), 2, "history + active coexist");
        assert_eq!(r.active_uid, "pet-3");
        assert_eq!(r.find("legacy-1").unwrap().state, RosterState::Released);
        assert_eq!(r.find("legacy-1").unwrap().release_pos, Some((1.0, 2.0, 3.0)));
        assert!(r.release("pet-3", 2000, (0.0, 0.0, 0.0)));
        assert!(!r.release("pet-3", 3000, (1.0, 1.0, 1.0)), "release is idempotent");
        assert_eq!(r.active_or_stabled_count(), 0);
    }

    #[test]
    fn set_active_swaps_the_active_pet() {
        let mut r = Roster::new(3);
        let a = BondedPet::new_world_adopt("a".into(), "A".into(), Species::Dog, "da".into(), 0, 0, 1);
        let b = BondedPet::new_world_adopt("b".into(), "B".into(), Species::Cat, "cb".into(), 0, 0, 2);
        r.add(a, false).unwrap();
        r.add(b, false).unwrap();
        assert_eq!(r.active_uid, "b");
        r.set_active("a");
        assert_eq!(r.active_uid, "a");
        assert_eq!(r.find("a").unwrap().state, RosterState::Active);
        assert_eq!(r.find("b").unwrap().state, RosterState::Stabled);
        assert_eq!(r.next_stabled().unwrap().uid, "b");
    }

    #[test]
    fn duplicate_uids_are_rejected() {
        let mut r = Roster::new(3);
        let a = BondedPet::new_world_adopt("a".into(), "A".into(), Species::Dog, "d".into(), 0, 0, 1);
        r.add(a.clone(), false).unwrap();
        assert_eq!(r.add(a, false), Err(AddError::DuplicateUid));
    }

    #[test]
    fn parse_skips_bad_and_caps_active_slots() {
        let text = concat!(
            "[pet.0]\nuid=a\nname=A\nstate=bogus\nbond_level=9\nhunger=500\nlast_seen=1,2,3\n",
            "[pet.1]\nuid=b\nname=B\nstate=stabled\nlast_seen=x,y,z\n",
            "[pet.2]\nuid=c\nname=C\n",
            "[pet.3]\nuid=d\nname=D\n",
            "[other]\nuid=e\n",
        );
        let parsed = parse_bonding(text, 2);
        assert_eq!(parsed.roster.len(), 4, "history is not dropped");
        assert_eq!(parsed.roster.active_or_stabled_count(), 2);
        assert_eq!(parsed.roster.pets[0].name, "A");
        assert_eq!(parsed.roster.pets[0].state, RosterState::Stabled);
        assert_eq!(parsed.roster.pets[0].bond_level, 3);
        assert_eq!(parsed.roster.pets[0].hunger, 100.0);
        assert_eq!(parsed.roster.pets[1].last_seen, (0.0, 0.0, 0.0));
        assert_eq!(parsed.roster.pets[2].state, RosterState::Released);
        assert!(parsed.roster.active_uid.is_empty());
    }

    #[test]
    fn legacy_dismissed_migrates_to_released_history() {
        let text = concat!(
            "[pet.0]\nuid=old-1\nname=Buddy\nstate=dismissed\n",
            "[pet.1]\nuid=cur-1\nname=Rex\nstate=active\n",
        );
        let parsed = parse_bonding(text, 3);
        let old = parsed.roster.find("old-1").unwrap();
        assert_eq!(old.state, RosterState::Released);
        assert_eq!(parsed.roster.active_or_stabled_count(), 1);
        assert_eq!(parsed.roster.history().len(), 1);
        assert_eq!(parsed.roster.active_uid, "cur-1");
    }

    #[test]
    fn release_fields_round_trip_and_outfit_id_survives() {
        let mut pet = BondedPet::new_world_adopt(
            "r-1".into(), "小白".into(), Species::Dog, "d".into(), 1, 2, 10,
        );
        pet.outfit_id = "pets.outfit.dog.harness.01".into();
        let mut roster = Roster::new(3);
        roster.add(pet, false).unwrap();
        assert!(roster.release("r-1", 1700000000, (12.5, -3.25, 4.0)));
        let file = BondingFile { tuning: BondTuning::default(), roster };
        let back = parse_bonding(&file.render(), 3);
        assert_eq!(back, file);
        let released = back.roster.find("r-1").unwrap();
        assert_eq!(released.released_at_ms, 1700000000);
        assert_eq!(released.release_pos, Some((12.5, -3.25, 4.0)));
        assert_eq!(released.outfit_id, "pets.outfit.dog.harness.01");
        assert!(back.roster.is_full() == false);
    }

    #[test]
    fn saddle_bag_field_round_trips_without_affecting_existing_fields() {
        let mut pet = BondedPet::new_world_adopt(
            "horse-1".into(), "Shadow".into(), Species::Dog, "h".into(), 1, 2, 10,
        );
        pet.species = "horse".into();
        pet.outfit_id = "pets.mount.horse.tack.default".into();
        pet.saddle_bag = "L:prop.medkit@11,22;R:prop.torch@33,44".into();
        let mut roster = Roster::new(3);
        roster.add(pet, false).unwrap();
        let file = BondingFile { tuning: BondTuning::default(), roster };
        let text = file.render();
        assert!(text.contains("saddle_bag=L:prop.medkit@11,22;R:prop.torch@33,44\n"));
        let back = parse_bonding(&text, 3);
        assert_eq!(back, file);
        assert_eq!(back.roster.find("horse-1").unwrap().saddle_bag,
            "L:prop.medkit@11,22;R:prop.torch@33,44");
    }

    #[test]
    fn save_and_reload_via_files() {
        let dir = temp_dir("save");
        let mut s = Settings::default();
        s.adopted = true;
        let mut file = bonding_load(&dir, &s, 3);
        file.tuning.bond_max_health[3] = 700;
        file.roster.pets[0].name = "Rex".to_string();
        assert!(bonding_save(&dir, &file));
        let back = bonding_load(&dir, &s, 3);
        assert_eq!(back, file);
        let _ = fs::remove_dir_all(&dir);
    }
}
