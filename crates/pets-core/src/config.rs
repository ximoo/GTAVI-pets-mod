//! Companion Pets configuration (`cp_config.h` / `config.cpp`).

use std::fs;
use std::path::Path;
use std::sync::{Mutex, OnceLock};

use crate::log;
use crate::persist::write_atomic;

/// File name read below the plugin directory.
pub const INI_FILE_NAME: &str = "GTA-VI-PETs.ini";

/// Default ini written when `GTA-VI-PETs.ini` is missing.
pub const DEFAULT_INI: &str = concat!(
    "; GTA-VI-PETs.ini — standalone pet MOD settings\n",
    "; Disable=1           kill switch (load does nothing; no in-game pause entry to re-enable)\n",
    "; SafeMode=1          log probes only, never hook (use on first test)\n",
    "; BootDelay=20        seconds after attach before looking for title\n",
    "; ImageWait=600       max seconds to wait for larp-image-* / Scarlett PDB\n",
    "; TitleSettle=15      seconds to wait after title first appears, before scan\n",
    "; TeleportDistance=50 warp pet behind player when farther than this (meters)\n",
    "; WhistleVolume=50    the whistle when you call the pet to follow, 0 (none) to 100\n",
    "; IdleBarkSeconds=30  idle barking: at most one bark this often; 0 = no limit (fights, finds and fetch always bark)\n",
    "; SearchRadius=20     Search (Num+): look for drugs within this many meters of you\n",
    "; RoamRadius=8        Roam (Num9): wander within this many meters of the spot\n",
    "; RoamWait=8          Roam: seconds idling between walks\n",
    "; ShowHud=1           mini corner HUD when menu closed (0 = hide)\n",
    "; VehSeatOffsetX/Y/Z  hitch attach offset in vehicle-local meters (0 = auto)\n",
    "; VehExitOffset=1.8    metres from the player (or the vehicle left side) where the pet is put down when it leaves a ride\n",
    "; AttackLethal=1      extra scripted damage while attacking (only with AttackHold=0)\n",
    "; AttackDps=45        damage per second applied in melee range\n",
    "; AttackHold=1        police-dog hold: target kept alive until you aim at it\n",
    "; HoldSeconds=120     hold mode: pet lets go after this long (Mouse4: let go now)\n",
    "; AttackCharge=0      1 = charge from a distance (one lunge, then the pet stops; blocks takedowns)\n",
    "; WatchAuto=0         1 = log a game dog's attack by itself (read-only, for mod development)\n",
    "; HoldKillBelow=50    hold mode: a pin spares the target at this health or more, kills below it (0 = never)\n",
    "; HoldFastPin=1       hold mode: drop the target to 45% health on contact, so the pin comes early\n",
    "; HoldForcePin=1      hold mode: order tackles instead of waiting for the AI to pick them\n",
    "; AutoDefend=1        go for the closest ped fighting you when the pet has no target (Num3: stay out)\n",
    "; HoldTakedown=0      hold mode: knock the target out when reached (looks dead; experimental)\n",
    "; OverlayWindowMatch=Americas  FG title must contain this (empty=always show)\n",
    "; RealFollow=1         follow by pathing only (0 = keep the old teleport fallback)\n",
    "; AdoptScanMs=500      how often the world is scanned for cats and dogs to befriend\n",
    "; AdoptRange=4.0       show the bond prompt within this many meters\n",
    "; AdoptInteractRange=3.0  hold-to-bond only works within this many meters\n",
    "; BondHoldMs=600       hold time for one bonding step\n",
    "; BondCooldownMs=1500  gap between two bonding steps\n",
    "; BondHitsPerLevel=3   steps needed for the next bond level\n",
    "; WildTameHits=3       calm-hold steps needed to recruit a wild animal\n",
    "; WildTameHoldMs=900   hold time for one calming step\n",
    "; WildTameCooldownMs=600  gap between two calming steps\n",
    "; WildWeakenFrac=0.35  a wild animal at or below this health fraction counts as subdued\n",
    "; ReviveHoldMs=1200    hold time to revive a downed pet\n",
    "; BleedoutMs=45000     time a downed pet has before it dies\n",
    "; MaxBonded=3          roster capacity (one active + the rest stabled)\n",
    "; FollowStopDistance=3.5 / FollowWalkDistance=8 / FollowRunDistance=18 / FollowLoseDistance=50\n",
    "; StuckMs=2000         how long a stuck pet waits before the recovery step\n",
    "; AllowEnteringInteriors=0  wait at the door instead of following indoors\n",
    "; VehicleSeatAuto=1    pick the seat from the vehicle class\n",
    "; AllowTruckBed=1      allow pickup/truck cargo beds\n",
    "; InvincibleDog=0      same as invincible in pets.json (either turns it on)\n",
    "Disable=0\n",
    "SafeMode=0\n",
    "BootDelay=20\n",
    "ImageWait=600\n",
    "TitleSettle=15\n",
    "TeleportDistance=50\n",
    "WhistleVolume=50\n",
    "IdleBarkSeconds=30\n",
    "SearchRadius=20\n",
    "RoamRadius=8\n",
    "RoamWait=8\n",
    "ShowHud=1\n",
    "VehSeatOffsetX=0\n",
    "VehSeatOffsetY=0\n",
    "VehSeatOffsetZ=0\n",
    "VehExitOffset=1.8\n",
    "AttackLethal=1\n",
    "AttackDps=45\n",
    "AttackHold=1\n",
    "HoldSeconds=120\n",
    "AttackCharge=0\n",
    "WatchAuto=0\n",
    "HoldKillBelow=50\n",
    "HoldFastPin=1\n",
    "HoldForcePin=1\n",
    "AutoDefend=1\n",
    "HoldTakedown=0\n",
    "OverlayWindowMatch=Americas\n",
    "RealFollow=1\n",
    "AdoptScanMs=500\n",
    "AdoptRange=4.0\n",
    "AdoptInteractRange=3.0\n",
    "BondHoldMs=600\n",
    "BondCooldownMs=1500\n",
    "BondHitsPerLevel=3\n",
    "WildTameHits=3\n",
    "WildTameHoldMs=900\n",
    "WildTameCooldownMs=600\n",
    "WildWeakenFrac=0.35\n",
    "ReviveHoldMs=1200\n",
    "BleedoutMs=45000\n",
    "MaxBonded=3\n",
    "FollowStopDistance=3.5\n",
    "FollowWalkDistance=8.0\n",
    "FollowRunDistance=18.0\n",
    "FollowLoseDistance=50.0\n",
    "StuckMs=2000\n",
    "AllowEnteringInteriors=0\n",
    "VehicleSeatAuto=1\n",
    "AllowTruckBed=1\n",
    "InvincibleDog=0\n",
);

/// `cp::Config`.
#[derive(Clone, Debug, PartialEq)]
pub struct Config {
    /// `[pets] enabled`: master switch; `0` stops spawning/interaction/ztick without clearing roster or keys.
    pub enabled: bool,
    /// `[pets] language`: single source for UI language (design §2.4).
    pub language: String,
    pub disabled: bool,
    pub safe_mode: bool,
    pub boot_delay_s: u32,
    pub image_wait_s: u32,
    pub title_settle_s: u32,
    pub teleport_distance: f32,
    pub whistle_volume: i32,
    pub idle_bark_s: i32,
    pub search_radius: f32,
    pub roam_radius: f32,
    pub roam_wait_s: f32,
    pub show_hud: bool,
    pub veh_seat_offset_x: f32,
    pub veh_seat_offset_y: f32,
    pub veh_seat_offset_z: f32,
    /// Distance from the player (or the vehicle's left side) where a leaving pet is set down.
    pub veh_exit_offset: f32,
    pub attack_lethal: bool,
    pub attack_dps: f32,
    pub auto_defend: bool,
    pub attack_hold: bool,
    pub attack_charge: bool,
    pub watch_auto: bool,
    pub hold_kill_below: i32,
    pub hold_force_pin: bool,
    pub hold_fast_pin: bool,
    pub hold_takedown: bool,
    pub hold_seconds: f32,
    pub overlay_window_match: String,
    pub real_follow: bool,
    pub adopt_scan_ms: u32,
    pub adopt_range: f32,
    pub adopt_interact_range: f32,
    pub bond_hold_ms: u32,
    pub bond_cooldown_ms: u32,
    pub bond_hits_per_level: u32,
    pub wild_tame_hits: u32,
    pub wild_tame_hold_ms: u32,
    pub wild_tame_cooldown_ms: u32,
    pub wild_weaken_frac: f32,
    pub revive_hold_ms: u32,
    pub bleedout_ms: u32,
    pub max_bonded: u32,
    pub follow_stop_distance: f32,
    pub follow_walk_distance: f32,
    pub follow_run_distance: f32,
    pub follow_lose_distance: f32,
    pub stuck_ms: u32,
    pub allow_entering_interiors: bool,
    pub vehicle_seat_auto: bool,
    pub allow_truck_bed: bool,
    pub invincible_dog: bool,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            enabled: true,
            language: "en".to_string(),
            disabled: false,
            safe_mode: false,
            boot_delay_s: 20,
            image_wait_s: 600,
            title_settle_s: 15,
            teleport_distance: 50.0,
            whistle_volume: 50,
            idle_bark_s: 30,
            search_radius: 20.0,
            roam_radius: 8.0,
            roam_wait_s: 8.0,
            show_hud: true,
            veh_seat_offset_x: 0.0,
            veh_seat_offset_y: 0.0,
            veh_seat_offset_z: 0.0,
            veh_exit_offset: 1.8,
            attack_lethal: true,
            attack_dps: 45.0,
            auto_defend: true,
            attack_hold: true,
            attack_charge: false,
            watch_auto: false,
            hold_kill_below: 50,
            hold_force_pin: true,
            hold_fast_pin: true,
            hold_takedown: false,
            hold_seconds: 120.0,
            overlay_window_match: "Americas".to_string(),
            real_follow: true,
            adopt_scan_ms: 500,
            adopt_range: 4.0,
            adopt_interact_range: 3.0,
            bond_hold_ms: 600,
            bond_cooldown_ms: 1500,
            bond_hits_per_level: 3,
            wild_tame_hits: 3,
            wild_tame_hold_ms: 900,
            wild_tame_cooldown_ms: 600,
            wild_weaken_frac: 0.35,
            revive_hold_ms: 1200,
            bleedout_ms: 45000,
            max_bonded: 3,
            follow_stop_distance: 3.5,
            follow_walk_distance: 8.0,
            follow_run_distance: 18.0,
            follow_lose_distance: 50.0,
            stuck_ms: 2000,
            allow_entering_interiors: false,
            vehicle_seat_auto: true,
            allow_truck_bed: true,
            invincible_dog: false,
        }
    }
}

/// `cp::config_get`.
pub fn config_get() -> Config {
    cfg_lock().clone()
}

/// `cp::config_set_runtime`.
pub fn config_set_runtime(c: &Config) {
    *cfg_lock() = c.clone();
}

static CFG_RUNTIME: OnceLock<Mutex<Config>> = OnceLock::new();

fn cfg_lock() -> std::sync::MutexGuard<'static, Config> {
    CFG_RUNTIME
        .get_or_init(|| Mutex::new(Config::default()))
        .lock()
        .unwrap_or_else(|e| e.into_inner())
}

fn env_small(name: &str) -> Option<String> {
    let raw = std::env::var_os(name)?;
    let s = raw.to_string_lossy().into_owned();
    let units = s.encode_utf16().count();
    if units == 0 || units >= 32 {
        return None;
    }
    Some(s)
}

fn env_truthy(env: &dyn Fn(&str) -> Option<String>, name: &str) -> bool {
    match env(name) {
        Some(s) => matches!(s.as_bytes().first(), Some(b'1' | b't' | b'T' | b'y' | b'Y')),
        None => false,
    }
}

fn env_uint(env: &dyn Fn(&str) -> Option<String>, name: &str, def: u32) -> u32 {
    match env(name) {
        Some(s) => c_atoi(&s) as u32,
        None => def,
    }
}

/// `_wtoi` / `atoi`: leading whitespace, optional sign, decimal digits; 0 when there are none.
fn c_atoi(s: &str) -> i32 {
    let b = s.as_bytes();
    let mut i = 0;
    while i < b.len() && b[i].is_ascii_whitespace() {
        i += 1;
    }
    let mut neg = false;
    if i < b.len() && (b[i] == b'+' || b[i] == b'-') {
        neg = b[i] == b'-';
        i += 1;
    }
    let mut v: i64 = 0;
    while i < b.len() && b[i].is_ascii_digit() {
        v = v.saturating_mul(10).saturating_add((b[i] - b'0') as i64);
        i += 1;
    }
    if neg {
        (-v).clamp(i32::MIN as i64, i32::MAX as i64) as i32
    } else {
        v.min(i32::MAX as i64) as i32
    }
}

/// `atof`: parses the leading floating-point literal and ignores the rest.
fn c_atof(s: &str) -> f32 {
    let t = s.trim_start_matches(|c: char| c.is_ascii_whitespace());
    let b = t.as_bytes();
    let mut i = 0;
    let mut neg = false;
    if i < b.len() && (b[i] == b'+' || b[i] == b'-') {
        neg = b[i] == b'-';
        i += 1;
    }
    let head: String = t[i..].chars().take(8).collect::<String>().to_ascii_lowercase();
    if head.starts_with("inf") {
        return if neg { f32::NEG_INFINITY } else { f32::INFINITY };
    }
    if head.starts_with("nan") {
        return f32::NAN;
    }
    let mut j = i;
    let mut digits = 0;
    while j < b.len() && b[j].is_ascii_digit() {
        j += 1;
        digits += 1;
    }
    if j < b.len() && b[j] == b'.' {
        j += 1;
        while j < b.len() && b[j].is_ascii_digit() {
            j += 1;
            digits += 1;
        }
    }
    if digits == 0 {
        return 0.0;
    }
    let mant_end = j;
    if j < b.len() && (b[j] == b'e' || b[j] == b'E') {
        let mut k = j + 1;
        if k < b.len() && (b[k] == b'+' || b[k] == b'-') {
            k += 1;
        }
        let exp_start = k;
        while k < b.len() && b[k].is_ascii_digit() {
            k += 1;
        }
        if k > exp_start {
            j = k;
        } else {
            j = mant_end;
        }
    }
    t[..j].parse::<f64>().map(|v| v as f32).unwrap_or(0.0)
}

fn clamp_u32(v: i32, lo: u32, hi: u32) -> u32 {
    v.clamp(lo as i32, hi as i32) as u32
}

fn clamp_f32(v: f32, lo: f32, hi: f32) -> f32 {
    if v.is_nan() {
        lo
    } else {
        v.clamp(lo, hi)
    }
}

fn parse_bool(s: &str, def: bool) -> bool {
    if s.is_empty() {
        return def;
    }
    matches!(s.as_bytes()[0], b'1' | b't' | b'T' | b'y' | b'Y')
}

/// Reads `key=value`, honouring `[pets]` as the authoritative section while still accepting the
/// 0.1.0 flat top-level keys. Keys inside other sections (e.g. `[keys]`) never shadow config keys.
fn read_ini_value(text: &str, key: &str, def: &str) -> String {
    let want = format!("{key}=");
    let mut section = String::new();
    let mut flat: Option<String> = None;
    for line in text.split('\n') {
        let bytes = line.as_bytes();
        let mut end = bytes.len();
        while end > 0 && matches!(bytes[end - 1], b'\r' | b' ' | b'\t') {
            end -= 1;
        }
        let line = &line[..end];
        let trimmed = line.trim_start();
        if trimmed.starts_with('[') && trimmed.ends_with(']') {
            section = trimmed[1..trimmed.len() - 1].trim().to_ascii_lowercase();
            continue;
        }
        if let Some(v) = line.strip_prefix(&want) {
            if section == "pets" {
                return v.to_string();
            }
            if section.is_empty() && flat.is_none() {
                flat = Some(v.to_string());
            }
        }
    }
    flat.unwrap_or_else(|| def.to_string())
}

fn parse_config(text: &str, env: &dyn Fn(&str) -> Option<String>) -> Config {
    let get = |key: &str, def: &str| read_ini_value(text, key, def);
    let mut c = Config::default();

    c.enabled = parse_bool(&get("enabled", "1"), true);
    c.language = get("language", "en");
    if c.language.is_empty() {
        c.language = "en".to_string();
    }
    c.disabled = parse_bool(&get("Disable", "0"), false);
    c.safe_mode = parse_bool(&get("SafeMode", "0"), false);
    c.boot_delay_s = c_atoi(&get("BootDelay", "20")) as u32;
    c.image_wait_s = c_atoi(&get("ImageWait", "600")) as u32;
    c.title_settle_s = c_atoi(&get("TitleSettle", "15")) as u32;
    c.teleport_distance = c_atof(&get("TeleportDistance", "50"));
    c.roam_radius = c_atof(&get("RoamRadius", "8"));
    c.roam_wait_s = c_atof(&get("RoamWait", "8"));
    c.show_hud = parse_bool(&get("ShowHud", "1"), true);
    c.veh_seat_offset_x = c_atof(&get("VehSeatOffsetX", "0"));
    c.veh_seat_offset_y = c_atof(&get("VehSeatOffsetY", "0"));
    c.veh_seat_offset_z = c_atof(&get("VehSeatOffsetZ", "0"));
    c.veh_exit_offset = clamp_f32(c_atof(&get("VehExitOffset", "1.8")), 0.5, 6.0);
    c.attack_lethal = parse_bool(&get("AttackLethal", "1"), true);
    c.attack_dps = c_atof(&get("AttackDps", "45"));
    c.attack_hold = parse_bool(&get("AttackHold", "1"), true);
    c.attack_charge = parse_bool(&get("AttackCharge", "0"), false);
    c.watch_auto = parse_bool(&get("WatchAuto", "0"), false);
    c.hold_kill_below = c_atoi(&get("HoldKillBelow", "50"));
    if c.hold_kill_below < 0 {
        c.hold_kill_below = 0;
    }
    if c.hold_kill_below > 1000 {
        c.hold_kill_below = 1000;
    }
    c.hold_fast_pin = parse_bool(&get("HoldFastPin", "1"), true);
    c.hold_force_pin = parse_bool(&get("HoldForcePin", "1"), true);
    c.auto_defend = parse_bool(&get("AutoDefend", "1"), true);
    c.hold_takedown = parse_bool(&get("HoldTakedown", "0"), false);
    c.hold_seconds = c_atof(&get("HoldSeconds", "120"));
    c.real_follow = parse_bool(&get("RealFollow", "1"), true);
    c.adopt_scan_ms = clamp_u32(c_atoi(&get("AdoptScanMs", "500")), 100, 2000);
    c.adopt_range = clamp_f32(c_atof(&get("AdoptRange", "4.0")), 1.0, 10.0);
    c.adopt_interact_range = clamp_f32(c_atof(&get("AdoptInteractRange", "3.0")), 1.0, 6.0);
    c.bond_hold_ms = clamp_u32(c_atoi(&get("BondHoldMs", "600")), 200, 3000);
    c.bond_cooldown_ms = clamp_u32(c_atoi(&get("BondCooldownMs", "1500")), 0, 5000);
    c.bond_hits_per_level = clamp_u32(c_atoi(&get("BondHitsPerLevel", "3")), 1, 10);
    c.wild_tame_hits = clamp_u32(c_atoi(&get("WildTameHits", "3")), 1, 10);
    c.wild_tame_hold_ms = clamp_u32(c_atoi(&get("WildTameHoldMs", "900")), 300, 3000);
    c.wild_tame_cooldown_ms = clamp_u32(c_atoi(&get("WildTameCooldownMs", "600")), 0, 5000);
    c.wild_weaken_frac = clamp_f32(c_atof(&get("WildWeakenFrac", "0.35")), 0.05, 0.95);
    c.revive_hold_ms = clamp_u32(c_atoi(&get("ReviveHoldMs", "1200")), 500, 5000);
    c.bleedout_ms = clamp_u32(c_atoi(&get("BleedoutMs", "45000")), 5000, 180000);
    c.max_bonded = clamp_u32(c_atoi(&get("MaxBonded", "3")), 1, 8);
    c.follow_stop_distance = clamp_f32(c_atof(&get("FollowStopDistance", "3.5")), 1.0, 10.0);
    c.follow_walk_distance = clamp_f32(c_atof(&get("FollowWalkDistance", "8.0")), 4.0, 20.0);
    c.follow_run_distance = clamp_f32(c_atof(&get("FollowRunDistance", "18.0")), 8.0, 40.0);
    c.follow_lose_distance = clamp_f32(c_atof(&get("FollowLoseDistance", "50.0")), 20.0, 200.0);
    c.stuck_ms = clamp_u32(c_atoi(&get("StuckMs", "2000")), 500, 10000);
    c.allow_entering_interiors = parse_bool(&get("AllowEnteringInteriors", "0"), false);
    c.vehicle_seat_auto = parse_bool(&get("VehicleSeatAuto", "1"), true);
    c.allow_truck_bed = parse_bool(&get("AllowTruckBed", "1"), true);
    c.invincible_dog = parse_bool(&get("InvincibleDog", "0"), false);

    if env_truthy(env, "COMPANION_PETS_DISABLE") {
        c.disabled = true;
    }
    if env_truthy(env, "COMPANION_PETS_SAFE") {
        c.safe_mode = true;
    }
    c.boot_delay_s = env_uint(env, "COMPANION_PETS_BOOT_DELAY", c.boot_delay_s);

    if c.boot_delay_s > 600 {
        c.boot_delay_s = 600;
    }
    if c.image_wait_s < 30 {
        c.image_wait_s = 30;
    }
    if c.title_settle_s > 300 {
        c.title_settle_s = 300;
    }
    if c.teleport_distance < 10.0 {
        c.teleport_distance = 10.0;
    }
    if c.teleport_distance > 500.0 {
        c.teleport_distance = 500.0;
    }
    c.whistle_volume = c_atoi(&get("WhistleVolume", "50")).clamp(0, 100);
    c.idle_bark_s = c_atoi(&get("IdleBarkSeconds", "30")).clamp(0, 3600);
    c.search_radius = c_atof(&get("SearchRadius", "20"));
    if !(c.search_radius >= 5.0) {
        c.search_radius = 5.0;
    }
    if c.search_radius > 60.0 {
        c.search_radius = 60.0;
    }
    if !(c.roam_radius >= 2.0) {
        c.roam_radius = 2.0;
    }
    if c.roam_radius > 60.0 {
        c.roam_radius = 60.0;
    }
    if !(c.roam_wait_s >= 0.0) {
        c.roam_wait_s = 0.0;
    }
    if c.roam_wait_s > 120.0 {
        c.roam_wait_s = 120.0;
    }
    if c.attack_dps < 5.0 {
        c.attack_dps = 5.0;
    }
    if c.attack_dps > 500.0 {
        c.attack_dps = 500.0;
    }
    if !(c.hold_seconds >= 10.0) {
        c.hold_seconds = 10.0;
    }
    if c.hold_seconds > 600.0 {
        c.hold_seconds = 600.0;
    }
    c.overlay_window_match = get("OverlayWindowMatch", "Americas");
    while c
        .overlay_window_match
        .ends_with(|ch| ch == ' ' || ch == '\r')
    {
        c.overlay_window_match.pop();
    }
    let trimmed = c.overlay_window_match.trim_start_matches(' ');
    if trimmed.len() != c.overlay_window_match.len() {
        c.overlay_window_match = trimmed.to_string();
    }

    c
}

/// Rewrites one `Key=value` line of `GTA-VI-PETs.ini` below `dll_dir` (case-insensitive key
/// match, duplicates collapsed, key appended when missing). Returns `false` when the file cannot
/// be written; the caller reloads with [`config_load`] afterwards.
pub fn config_write_key(dll_dir: &Path, key: &str, value: &str) -> bool {
    let path = dll_dir.join(INI_FILE_NAME);
    let text = match fs::read(&path) {
        Ok(b) => String::from_utf8_lossy(&b).into_owned(),
        Err(_) => format!("[pets]\n{DEFAULT_INI}"),
    };
    let wanted = key.trim().to_ascii_lowercase();
    let mut out = String::with_capacity(text.len() + key.len() + value.len() + 4);
    // Headerless top-level keys (0.1.0 INI layout) are the implicit `[pets]` section.
    let mut in_pets = true;
    let mut explicit_pets = false;
    let mut replaced = false;
    let mut insert_at: Option<usize> = None;
    for line in text.split_inclusive('\n') {
        let trimmed = line.trim_start();
        let is_header = trimmed.starts_with('[') && trimmed.contains(']');
        if is_header {
            let section = trimmed
                .trim_start_matches('[')
                .split(']')
                .next()
                .unwrap_or("")
                .trim()
                .to_ascii_lowercase();
            in_pets = section == "pets";
            if in_pets {
                explicit_pets = true;
                insert_at = None;
            } else if explicit_pets && insert_at.is_none() {
                // Insert a missing key before the section that ends `[pets]`.
                insert_at = Some(out.len());
            }
            out.push_str(line);
            continue;
        }
        let assignment = in_pets && !trimmed.starts_with(';') && !trimmed.starts_with('#');
        let name = assignment
            .then(|| trimmed.split_once('=').map(|(k, _)| k.trim().to_ascii_lowercase()))
            .flatten();
        if name.as_deref() == Some(wanted.as_str()) {
            if replaced {
                continue;
            }
            replaced = true;
            out.push_str(&format!("{key}={value}\n"));
        } else {
            out.push_str(line);
        }
    }
    if !replaced {
        let entry = format!("{key}={value}\n");
        match insert_at {
            Some(at) => out.insert_str(at, &entry),
            None => {
                if !out.is_empty() && !out.ends_with('\n') {
                    out.push('\n');
                }
                if explicit_pets {
                    out.push_str(&entry);
                } else {
                    out.push_str(&format!("[pets]\n{entry}"));
                }
            }
        }
    }
    if !write_atomic(&path, &out) {
        log("config: cannot write GTA-VI-PETs.ini");
        return false;
    }
    true
}

// ---------------------------------------------------------------------------
// Versioned UI layout / theme manifest (`config/ui_layout.json`, §12.4 / )
// ---------------------------------------------------------------------------

pub const EMBEDDED_UI_LAYOUT_JSON: &str = include_str!("../../../config/ui_layout.json");

#[derive(Clone, Debug, PartialEq)]
pub struct UiColors {
    pub pink: u32,
    pub cyan: u32,
    pub bg: u32,
    pub card: u32,
    pub text: u32,
    pub dim: u32,
    pub scrim: u32,
    pub selection: u32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct UiGeometry {
    pub scrim: [f32; 4],
    pub frame: [f32; 4],
    pub frame_inner: [f32; 4],
    pub title: [f32; 3],
    pub rule: [f32; 4],
    pub row_x: f32,
    pub row_y0: f32,
    pub row_step: f32,
    pub row_w: f32,
    pub row_h: f32,
    pub row_text_y_offset: f32,
    pub row_font: f32,
    pub selection_x: f32,
    pub selection_y_offset: f32,
    pub selection_w: f32,
    pub selection_h: f32,
    pub label_x: f32,
    pub value_x: f32,
    pub hint: [f32; 3],
}

#[derive(Clone, Debug, PartialEq)]
pub struct UiSettings {
    pub row_count: usize,
    pub back_suppress_ms: u64,
    pub title_key: String,
    pub hint_key: String,
    pub on_key: String,
    pub off_key: String,
    pub labels: Vec<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct UiLayout {
    pub schema_version: u32,
    pub event_queue_max: usize,
    pub settings: UiSettings,
    pub colors: UiColors,
    pub geometry: UiGeometry,
}

fn ui_color(v: &crate::ports_assets::Json) -> Result<u32, &'static str> {
    let s = v.as_str().ok_or("ui color must be a string")?;
    let hex = s.strip_prefix("0x").or_else(|| s.strip_prefix("0X")).unwrap_or(s);
    u32::from_str_radix(hex, 16).map_err(|_| "invalid ui color")
}

fn ui_num(v: &crate::ports_assets::Json) -> Result<f32, &'static str> {
    let s = v.as_str().ok_or("ui geometry must be a decimal string")?;
    s.parse::<f32>().map_err(|_| "invalid ui geometry")
}

fn ui_arr<const N: usize>(v: &crate::ports_assets::Json) -> Result<[f32; N], &'static str> {
    let items = v.as_array().ok_or("ui geometry must be an array")?;
    if items.len() != N {
        return Err("ui geometry array length mismatch");
    }
    let mut out = [0.0f32; N];
    for (i, x) in items.iter().enumerate() {
        out[i] = ui_num(x)?;
    }
    Ok(out)
}

fn ui_int(v: &crate::ports_assets::Json, key: &str) -> Result<u64, &'static str> {
    v.integer(key).and_then(|n| u64::try_from(n).ok()).ok_or("invalid ui integer")
}

pub fn ui_layout_parse(json: &str) -> Result<UiLayout, &'static str> {
    use crate::ports_assets::Json;
    let root = Json::parse(json).map_err(|_| "invalid ui layout json")?;
    let version = ui_int(&root, "schema_version")? as u32;
    let keys = root.get("keys").ok_or("missing keys")?;
    let settings = root.get("settings").ok_or("missing settings")?;
    let colors = root.get("colors").ok_or("missing colors")?;
    let geometry = root.get("geometry").ok_or("missing geometry")?;
    let labels = settings.array("labels").ok_or("missing settings labels")?
        .iter().map(|v| v.as_str().map(str::to_string).ok_or("invalid label key"))
        .collect::<Result<Vec<_>, _>>()?;
    let get_color = |k: &str| ui_color(colors.get(k).ok_or("missing color")?);
    let get_num = |k: &str| ui_num(geometry.get(k).ok_or("missing geometry")?);
    Ok(UiLayout {
        schema_version: version,
        event_queue_max: ui_int(keys, "event_queue_max")? as usize,
        settings: UiSettings {
            row_count: ui_int(settings, "row_count")? as usize,
            back_suppress_ms: ui_int(settings, "back_suppress_ms")?,
            title_key: settings.string("title_key").ok_or("missing title_key")?.to_string(),
            hint_key: settings.string("hint_key").ok_or("missing hint_key")?.to_string(),
            on_key: settings.string("on_key").ok_or("missing on_key")?.to_string(),
            off_key: settings.string("off_key").ok_or("missing off_key")?.to_string(),
            labels,
        },
        colors: UiColors {
            pink: get_color("pink")?,
            cyan: get_color("cyan")?,
            bg: get_color("bg")?,
            card: get_color("card")?,
            text: get_color("text")?,
            dim: get_color("dim")?,
            scrim: get_color("scrim")?,
            selection: get_color("selection")?,
        },
        geometry: UiGeometry {
            scrim: ui_arr(geometry.get("scrim").ok_or("missing scrim")?)?,
            frame: ui_arr(geometry.get("frame").ok_or("missing frame")?)?,
            frame_inner: ui_arr(geometry.get("frame_inner").ok_or("missing frame_inner")?)?,
            title: ui_arr(geometry.get("title").ok_or("missing title")?)?,
            rule: ui_arr(geometry.get("rule").ok_or("missing rule")?)?,
            row_x: get_num("row_x")?,
            row_y0: get_num("row_y0")?,
            row_step: get_num("row_step")?,
            row_w: get_num("row_w")?,
            row_h: get_num("row_h")?,
            row_text_y_offset: get_num("row_text_y_offset")?,
            row_font: get_num("row_font")?,
            selection_x: get_num("selection_x")?,
            selection_y_offset: get_num("selection_y_offset")?,
            selection_w: get_num("selection_w")?,
            selection_h: get_num("selection_h")?,
            label_x: get_num("label_x")?,
            value_x: get_num("value_x")?,
            hint: ui_arr(geometry.get("hint").ok_or("missing hint")?)?,
        },
    })
}

/// Embedded UI layout (single source of truth; disk override is loaded by the host at startup).
pub fn ui_layout() -> &'static UiLayout {
    static LAYOUT: OnceLock<UiLayout> = OnceLock::new();
    LAYOUT.get_or_init(|| {
        ui_layout_parse(EMBEDDED_UI_LAYOUT_JSON).expect("embedded config/ui_layout.json must be valid")
    })
}

/// Load `config/ui_layout.json` from `dir`, falling back to the embedded manifest.
pub fn ui_layout_load(dir: &Path) -> UiLayout {
    fs::read_to_string(dir.join("config").join("ui_layout.json"))
        .ok()
        .and_then(|s| ui_layout_parse(&s).ok())
        .unwrap_or_else(|| ui_layout().clone())
}

/// Renders the whole `GTA-VI-PETs.ini` for a settings Apply transaction (design §3.4).
/// `[pets]` writes **every** boolean key as `key=value`, so switching a toggle off always sticks
/// (C5), and `[keys]` carries the full key map (C7 / D6).
pub fn config_render_full(c: &Config, key_lines: &[(String, String)]) -> String {
    let b = |v: bool| if v { "1" } else { "0" };
    let mut out = String::from("[pets]\n");
    out.push_str(&format!("enabled={}\n", b(c.enabled)));
    out.push_str(&format!("language={}\n", c.language));
    // Boot / image / title timing keys parsed by `parse_config` (never reset on Apply).
    out.push_str(&format!("BootDelay={}\n", c.boot_delay_s));
    out.push_str(&format!("ImageWait={}\n", c.image_wait_s));
    out.push_str(&format!("TitleSettle={}\n", c.title_settle_s));
    out.push_str(&format!("RoamWait={}\n", c.roam_wait_s));
    out.push_str(&format!("WatchAuto={}\n", b(c.watch_auto)));
    // All 14 K9 configuration keys, full overwrite (no bitwise OR / no write-true-only branch).
    out.push_str(&format!("ShowHud={}\n", b(c.show_hud)));
    out.push_str(&format!("AttackLethal={}\n", b(c.attack_lethal)));
    out.push_str(&format!("AutoDefend={}\n", b(c.auto_defend)));
    out.push_str(&format!("RealFollow={}\n", b(c.real_follow)));
    out.push_str(&format!("AllowTruckBed={}\n", b(c.allow_truck_bed)));
    out.push_str(&format!("InvincibleDog={}\n", b(c.invincible_dog)));
    out.push_str(&format!("AllowEnteringInteriors={}\n", b(c.allow_entering_interiors)));
    out.push_str(&format!("WhistleVolume={}\n", c.whistle_volume));
    out.push_str(&format!("SearchRadius={}\n", c.search_radius));
    out.push_str(&format!("RoamRadius={}\n", c.roam_radius));
    out.push_str(&format!("TeleportDistance={}\n", c.teleport_distance));
    out.push_str(&format!("Disable={}\n", b(c.disabled)));
    out.push_str(&format!("SafeMode={}\n", b(c.safe_mode)));
    out.push_str(&format!("IdleBarkSeconds={}\n", c.idle_bark_s));
    out.push_str(&format!("AttackDps={}\n", c.attack_dps));
    out.push_str(&format!("AttackHold={}\n", b(c.attack_hold)));
    out.push_str(&format!("HoldSeconds={}\n", c.hold_seconds));
    out.push_str(&format!("AttackCharge={}\n", b(c.attack_charge)));
    out.push_str(&format!("HoldKillBelow={}\n", c.hold_kill_below));
    out.push_str(&format!("HoldFastPin={}\n", b(c.hold_fast_pin)));
    out.push_str(&format!("HoldForcePin={}\n", b(c.hold_force_pin)));
    out.push_str(&format!("HoldTakedown={}\n", b(c.hold_takedown)));
    out.push_str(&format!("OverlayWindowMatch={}\n", c.overlay_window_match));
    out.push_str(&format!("VehSeatOffsetX={}\n", c.veh_seat_offset_x));
    out.push_str(&format!("VehSeatOffsetY={}\n", c.veh_seat_offset_y));
    out.push_str(&format!("VehSeatOffsetZ={}\n", c.veh_seat_offset_z));
    out.push_str(&format!("VehExitOffset={}\n", c.veh_exit_offset));
    out.push_str(&format!("AdoptScanMs={}\n", c.adopt_scan_ms));
    out.push_str(&format!("AdoptRange={}\n", c.adopt_range));
    out.push_str(&format!("AdoptInteractRange={}\n", c.adopt_interact_range));
    out.push_str(&format!("BondHoldMs={}\n", c.bond_hold_ms));
    out.push_str(&format!("BondCooldownMs={}\n", c.bond_cooldown_ms));
    out.push_str(&format!("BondHitsPerLevel={}\n", c.bond_hits_per_level));
    out.push_str(&format!("WildTameHits={}\n", c.wild_tame_hits));
    out.push_str(&format!("WildTameHoldMs={}\n", c.wild_tame_hold_ms));
    out.push_str(&format!("WildTameCooldownMs={}\n", c.wild_tame_cooldown_ms));
    out.push_str(&format!("WildWeakenFrac={}\n", c.wild_weaken_frac));
    out.push_str(&format!("ReviveHoldMs={}\n", c.revive_hold_ms));
    out.push_str(&format!("BleedoutMs={}\n", c.bleedout_ms));
    out.push_str(&format!("MaxBonded={}\n", c.max_bonded));
    out.push_str(&format!("FollowStopDistance={}\n", c.follow_stop_distance));
    out.push_str(&format!("FollowWalkDistance={}\n", c.follow_walk_distance));
    out.push_str(&format!("FollowRunDistance={}\n", c.follow_run_distance));
    out.push_str(&format!("FollowLoseDistance={}\n", c.follow_lose_distance));
    out.push_str(&format!("StuckMs={}\n", c.stuck_ms));
    out.push_str(&format!("VehicleSeatAuto={}\n", b(c.vehicle_seat_auto)));
    out.push_str("\n[keys]\n");
    for (action, value) in key_lines {
        out.push_str(&format!("{action}={value}\n"));
    }
    out
}

/// Atomically writes a fully rendered INI (`tmp -> atomic rename`).
/// Callers should pass the full `[keys]` map; as a safety net, existing key bindings on disk are
/// merged underneath `key_lines` so a partial override can never wipe custom key bindings (§2.4).
pub fn config_write_full(dll_dir: &Path, c: &Config, key_lines: &[(String, String)]) -> bool {
    let path = dll_dir.join(INI_FILE_NAME);
    let mut merged: Vec<(String, String)> = Vec::new();
    if let Ok(b) = fs::read(&path) {
        let text = String::from_utf8_lossy(&b);
        let mut in_keys = false;
        for line in text.lines() {
            let trimmed = line.trim();
            if trimmed.starts_with('[') && trimmed.ends_with(']') {
                in_keys = trimmed[1..trimmed.len() - 1].trim().eq_ignore_ascii_case("keys");
                continue;
            }
            if !in_keys
                || trimmed.is_empty()
                || trimmed.starts_with(';')
                || trimmed.starts_with('#')
            {
                continue;
            }
            if let Some((k, v)) = trimmed.split_once('=') {
                let k = k.trim();
                if !k.is_empty() && !merged.iter().any(|(ek, _)| ek.eq_ignore_ascii_case(k)) {
                    merged.push((k.to_string(), v.trim().to_string()));
                }
            }
        }
    }
    for (k, v) in key_lines {
        if let Some(pos) = merged.iter().position(|(ek, _)| ek.eq_ignore_ascii_case(k)) {
            merged[pos] = (k.clone(), v.clone());
        } else {
            merged.push((k.clone(), v.clone()));
        }
    }
    write_atomic(&path, &config_render_full(c, &merged))
}

/// `cp::config_load`: reads `GTA-VI-PETs.ini` below `dll_dir`, writes the default file when it
/// is missing, applies the environment overrides and publishes the result as the runtime config.
pub fn config_load(dll_dir: &Path) -> Config {
    let path = dll_dir.join(INI_FILE_NAME);
    if !path.exists() {
        let _ = write_atomic(&path, DEFAULT_INI);
    }
    let text = fs::read(&path)
        .map(|b| String::from_utf8_lossy(&b).into_owned())
        .unwrap_or_default();
    let c = parse_config(&text, &|name| env_small(name));
    config_set_runtime(&c);
    log(&format!(
        "config: OverlayWindowMatch=\"{}\"",
        c.overlay_window_match
    ));
    c
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU32, Ordering};

    fn no_env(_: &str) -> Option<String> {
        None
    }

    fn temp_dir(tag: &str) -> PathBuf {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "pets-k9-{}-{}-{}",
            std::process::id(),
            tag,
            n
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("create temp dir");
        dir
    }

    #[test]
    fn defaults_match_cpp_struct() {
        let d = Config::default();
        assert!(!d.disabled);
        assert!(!d.safe_mode);
        assert_eq!(d.boot_delay_s, 20);
        assert_eq!(d.image_wait_s, 600);
        assert_eq!(d.title_settle_s, 15);
        assert_eq!(d.teleport_distance, 50.0);
        assert_eq!(d.whistle_volume, 50);
        assert_eq!(d.idle_bark_s, 30);
        assert_eq!(d.search_radius, 20.0);
        assert_eq!(d.roam_radius, 8.0);
        assert_eq!(d.roam_wait_s, 8.0);
        assert!(d.show_hud);
        assert_eq!(d.veh_seat_offset_x, 0.0);
        assert_eq!(d.veh_seat_offset_y, 0.0);
        assert_eq!(d.veh_seat_offset_z, 0.0);
        assert_eq!(d.veh_exit_offset, 1.8);
        assert!(d.attack_lethal);
        assert_eq!(d.attack_dps, 45.0);
        assert!(d.auto_defend);
        assert!(d.attack_hold);
        assert!(!d.attack_charge);
        assert!(!d.watch_auto);
        assert_eq!(d.hold_kill_below, 50);
        assert!(d.hold_force_pin);
        assert!(d.hold_fast_pin);
        assert!(!d.hold_takedown);
        assert_eq!(d.hold_seconds, 120.0);
        assert_eq!(d.overlay_window_match, "Americas");
        assert!(d.real_follow);
        assert_eq!(d.adopt_scan_ms, 500);
        assert_eq!(d.adopt_range, 4.0);
        assert_eq!(d.adopt_interact_range, 3.0);
        assert_eq!(d.bond_hold_ms, 600);
        assert_eq!(d.bond_cooldown_ms, 1500);
        assert_eq!(d.bond_hits_per_level, 3);
        assert_eq!(d.wild_tame_hits, 3);
        assert_eq!(d.wild_tame_hold_ms, 900);
        assert_eq!(d.wild_tame_cooldown_ms, 600);
        assert_eq!(d.wild_weaken_frac, 0.35);
        assert_eq!(d.revive_hold_ms, 1200);
        assert_eq!(d.bleedout_ms, 45000);
        assert_eq!(d.max_bonded, 3);
        assert_eq!(d.follow_stop_distance, 3.5);
        assert_eq!(d.follow_walk_distance, 8.0);
        assert_eq!(d.follow_run_distance, 18.0);
        assert_eq!(d.follow_lose_distance, 50.0);
        assert_eq!(d.stuck_ms, 2000);
        assert!(!d.allow_entering_interiors);
        assert!(d.vehicle_seat_auto);
        assert!(d.allow_truck_bed);
        assert!(!d.invincible_dog);
    }

    #[test]
    fn default_ini_parses_to_defaults() {
        let c = parse_config(DEFAULT_INI, &no_env);
        assert_eq!(c, Config::default());
    }

    #[test]
    fn bonding_and_follow_keys_clamp() {
        let text = concat!(
            "RealFollow=0\n",
            "AdoptScanMs=5\n",
            "AdoptRange=99\n",
            "AdoptInteractRange=nan\n",
            "BondHoldMs=99999\n",
            "BondCooldownMs=-5\n",
            "BondHitsPerLevel=0\n",
            "WildTameHits=99\n",
            "WildTameHoldMs=1\n",
            "WildTameCooldownMs=-5\n",
            "WildWeakenFrac=nan\n",
            "ReviveHoldMs=1\n",
            "BleedoutMs=1\n",
            "MaxBonded=99\n",
            "FollowStopDistance=0\n",
            "FollowWalkDistance=999\n",
            "FollowRunDistance=1\n",
            "FollowLoseDistance=nan\n",
            "StuckMs=1\n",
            "AllowEnteringInteriors=1\n",
            "VehicleSeatAuto=0\n",
            "AllowTruckBed=0\n",
            "InvincibleDog=1\n",
            "VehExitOffset=nan\n",
        );
        let c = parse_config(text, &no_env);
        assert!(!c.real_follow);
        assert_eq!(c.adopt_scan_ms, 100);
        assert_eq!(c.adopt_range, 10.0);
        assert_eq!(c.adopt_interact_range, 1.0);
        assert_eq!(c.bond_hold_ms, 3000);
        assert_eq!(c.bond_cooldown_ms, 0);
        assert_eq!(c.bond_hits_per_level, 1);
        assert_eq!(c.wild_tame_hits, 10);
        assert_eq!(c.wild_tame_hold_ms, 300);
        assert_eq!(c.wild_tame_cooldown_ms, 0);
        assert_eq!(c.wild_weaken_frac, 0.05);
        assert_eq!(c.revive_hold_ms, 500);
        assert_eq!(c.bleedout_ms, 5000);
        assert_eq!(c.max_bonded, 8);
        assert_eq!(c.follow_stop_distance, 1.0);
        assert_eq!(c.follow_walk_distance, 20.0);
        assert_eq!(c.follow_run_distance, 8.0);
        assert_eq!(c.follow_lose_distance, 20.0);
        assert_eq!(c.stuck_ms, 500);
        assert!(c.allow_entering_interiors);
        assert!(!c.vehicle_seat_auto);
        assert!(!c.allow_truck_bed);
        assert!(c.invincible_dog);
        assert_eq!(c.veh_exit_offset, 0.5);
    }

    #[test]
    fn missing_ini_is_created_and_loads_defaults() {
        let dir = temp_dir("missing");
        let path = dir.join(INI_FILE_NAME);
        assert!(!path.exists());
        let c = config_load(&dir);
        assert_eq!(c, Config::default());
        assert!(path.exists());
        let text = fs::read_to_string(&path).expect("read default ini");
        assert_eq!(text, DEFAULT_INI);
        assert_eq!(config_get(), Config::default());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn ini_parsing_keys_values_and_edges() {
        let text = concat!(
            "; Disable=1 ignored comment\n",
            "Disable=y\r\n",
            "  SafeMode=1 leading space ignored\n",
            "BootDelay=42   \n",
            "ImageWait=10\n",
            "TitleSettle=999\n",
            "TeleportDistance=5\n",
            "WhistleVolume=200\n",
            "IdleBarkSeconds=-3\n",
            "SearchRadius=abc\n",
            "RoamRadius=999\n",
            "RoamWait=-4\n",
            "ShowHud=t\n",
            "VehSeatOffsetX=-1.25\n",
            "VehSeatOffsetY=2.5abc\n",
            "VehSeatOffsetZ=.75\n",
            "VehExitOffset=2.5\n",
            "AttackLethal=n\n",
            "AttackDps=9999\n",
            "AttackHold=no\n",
            "AttackCharge=1\n",
            "WatchAuto=Y\n",
            "HoldKillBelow=5000\n",
            "HoldFastPin=0\n",
            "HoldForcePin=false\n",
            "AutoDefend=N\n",
            "HoldTakedown=true\n",
            "HoldSeconds=5\n",
            "OverlayWindowMatch=  Americas  \n",
            "UnknownKey=123\n",
            "Disable=0\n",
        );
        let c = parse_config(text, &no_env);
        assert!(c.disabled);
        assert!(!c.safe_mode);
        assert_eq!(c.boot_delay_s, 42);
        assert_eq!(c.image_wait_s, 30);
        assert_eq!(c.title_settle_s, 300);
        assert_eq!(c.teleport_distance, 10.0);
        assert_eq!(c.whistle_volume, 100);
        assert_eq!(c.idle_bark_s, 0);
        assert_eq!(c.search_radius, 5.0);
        assert_eq!(c.roam_radius, 60.0);
        assert_eq!(c.roam_wait_s, 0.0);
        assert!(c.show_hud);
        assert_eq!(c.veh_seat_offset_x, -1.25);
        assert_eq!(c.veh_seat_offset_y, 2.5);
        assert_eq!(c.veh_seat_offset_z, 0.75);
        assert_eq!(c.veh_exit_offset, 2.5);
        assert!(!c.attack_lethal);
        assert_eq!(c.attack_dps, 500.0);
        assert!(!c.attack_hold);
        assert!(c.attack_charge);
        assert!(c.watch_auto);
        assert_eq!(c.hold_kill_below, 1000);
        assert!(!c.hold_fast_pin);
        assert!(!c.hold_force_pin);
        assert!(!c.auto_defend);
        assert!(c.hold_takedown);
        assert_eq!(c.hold_seconds, 10.0);
        assert_eq!(c.overlay_window_match, "Americas");
    }

    #[test]
    fn parse_bool_and_nullenv_semantics() {
        assert!(parse_bool("", true));
        assert!(!parse_bool("", false));
        assert!(parse_bool("1", false));
        assert!(parse_bool("true", false));
        assert!(parse_bool("TRUE", false));
        assert!(parse_bool("y", false));
        assert!(parse_bool("yes", false));
        assert!(!parse_bool("0", true));
        assert!(!parse_bool("on", true));

        assert_eq!(c_atoi("  -12abc"), -12);
        assert_eq!(c_atoi("+7"), 7);
        assert_eq!(c_atoi("abc"), 0);
        assert_eq!(c_atoi(""), 0);
        assert_eq!(c_atof(" 1.5m"), 1.5);
        assert_eq!(c_atof("1e2"), 100.0);
        assert_eq!(c_atof("1e"), 1.0);
        assert_eq!(c_atof("zzz"), 0.0);
        assert!(c_atof("nan").is_nan());
    }

    #[test]
    fn env_overrides_and_clamps() {
        let env = |name: &str| -> Option<String> {
            match name {
                "COMPANION_PETS_DISABLE" => Some("1".to_string()),
                "COMPANION_PETS_SAFE" => Some("yes".to_string()),
                "COMPANION_PETS_BOOT_DELAY" => Some("999".to_string()),
                _ => None,
            }
        };
        let c = parse_config("Disable=0\nSafeMode=0\nBootDelay=5\n", &env);
        assert!(c.disabled);
        assert!(c.safe_mode);
        assert_eq!(c.boot_delay_s, 600);

        let env_false = |name: &str| -> Option<String> {
            match name {
                "COMPANION_PETS_DISABLE" => Some("0".to_string()),
                "COMPANION_PETS_BOOT_DELAY" => Some("7".to_string()),
                _ => None,
            }
        };
        let c = parse_config("", &env_false);
        assert!(!c.disabled);
        assert_eq!(c.boot_delay_s, 7);
    }

    #[test]
    fn nan_clamps_follow_cpp() {
        let c = parse_config("SearchRadius=nan\nRoamRadius=nan\nRoamWait=nan\nHoldSeconds=nan\nAttackDps=nan\n", &no_env);
        assert_eq!(c.search_radius, 5.0);
        assert_eq!(c.roam_radius, 2.0);
        assert_eq!(c.roam_wait_s, 0.0);
        assert_eq!(c.hold_seconds, 10.0);
        assert!(c.attack_dps.is_nan());
    }

    #[test]
    fn runtime_config_roundtrip() {
        let mut c = Config::default();
        c.whistle_volume = 77;
        config_set_runtime(&c);
        assert_eq!(config_get(), c);
        config_set_runtime(&Config::default());
    }

    #[test]
    fn write_key_replaces_duplicates_and_keeps_comments() {
        let dir = temp_dir("writekey");
        let path = dir.join(INI_FILE_NAME);
        fs::write(
            &path,
            "; comment ShowHud=0\nShowHud=1\nAttackLethal=0\nshowhud=1\n",
        )
        .unwrap();
        assert!(config_write_key(&dir, "ShowHud", "0"));
        let text = fs::read_to_string(&path).unwrap();
        assert!(text.starts_with("; comment ShowHud=0\n"), "comments stay");
        let live = text.lines().filter(|l| !l.trim_start().starts_with(';'));
        assert_eq!(live.filter(|l| l.starts_with("ShowHud=")).count(), 1, "duplicates collapse");
        assert!(text.contains("ShowHud=0\n"));
        assert!(text.contains("AttackLethal=0\n"), "other keys untouched");
        let c = parse_config(&text, &no_env);
        assert!(!c.show_hud);
        assert!(!c.attack_lethal);

        assert!(config_write_key(&dir, "RealFollow", "0"));
        let text = fs::read_to_string(&path).unwrap();
        assert!(text.ends_with("RealFollow=0\n"), "missing key is appended");
        assert!(!parse_config(&text, &no_env).real_follow);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn write_key_defaults_when_file_missing() {
        let dir = temp_dir("writenew");
        assert!(config_write_key(&dir, "WhistleVolume", "85"));
        let text = fs::read_to_string(dir.join(INI_FILE_NAME)).unwrap();
        let c = parse_config(&text, &no_env);
        assert_eq!(c.whistle_volume, 85);
        assert_eq!(c.show_hud, Config::default().show_hud);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn pets_section_is_language_and_enabled_truth() {
        let text = concat!(
            "ShowHud=1\n",
            "[pets]\n",
            "enabled=0\n",
            "language=zh\n",
            "[keys]\n",
            "bond_revive=69\n",
            "enabled=1\n",
        );
        let c = parse_config(text, &no_env);
        assert!(!c.enabled, "[pets] enabled wins over flat/[keys]");
        assert_eq!(c.language, "zh");
        assert!(!c.disabled, "enabled=0 does not clear the roster or disable the dll");

        let migrated = parse_config("[pets]\nlanguage=tr\n", &no_env);
        assert_eq!(migrated.language, "tr");
    }

    #[test]
    fn config_render_full_overwrites_every_bool_and_keys() {
        let mut c = Config::default();
        c.enabled = false;
        c.language = "zh".into();
        c.show_hud = false;
        c.attack_lethal = false;
        c.auto_defend = false;
        c.real_follow = false;
        c.allow_truck_bed = false;
        c.invincible_dog = true;
        c.allow_entering_interiors = true;
        let keys = vec![
            ("bond_revive".to_string(), "69".to_string()),
            ("wild_calm".to_string(), "69".to_string()),
            ("interact_menu".to_string(), "77".to_string()),
        ];
        let text = config_render_full(&c, &keys);
        for line in [
            "enabled=0", "language=zh", "ShowHud=0", "AttackLethal=0", "AutoDefend=0",
            "RealFollow=0", "AllowTruckBed=0", "InvincibleDog=1", "AllowEnteringInteriors=1",
        ] {
            assert!(text.lines().any(|l| l == line), "missing full-overwrite line {line}");
        }
        assert!(text.contains("\n[keys]\nbond_revive=69\nwild_calm=69\ninteract_menu=77\n"));
        let back = parse_config(&text, &no_env);
        assert_eq!(back.enabled, false);
        assert_eq!(back.language, "zh");
        assert!(!back.show_hud && !back.attack_lethal && !back.auto_defend && !back.real_follow);
        assert!(back.invincible_dog && back.allow_entering_interiors);
    }

    #[test]
    fn config_write_full_is_atomic_and_replaces_stale_toggles() {
        let dir = temp_dir("configfull");
        let path = dir.join(INI_FILE_NAME);
        fs::write(&path, "[pets]\nShowHud=1\nAttackLethal=1\nlanguage=en\n").unwrap();
        let mut c = Config::default();
        c.enabled = true;
        c.language = "zh".into();
        c.show_hud = false;
        c.attack_lethal = false;
        assert!(config_write_full(&dir, &c, &[("interact_menu".into(), "77".into())]));
        let text = fs::read_to_string(&path).unwrap();
        assert!(!text.contains("ShowHud=1"));
        assert!(text.contains("ShowHud=0") && text.contains("AttackLethal=0"));
        let back = parse_config(&text, &no_env);
        assert!(!back.show_hud, "turning a toggle off sticks (C5)");
        assert_eq!(back.language, "zh");
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 1, "no tmp leftover");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn config_write_full_roundtrips_all_parsed_keys_and_keeps_custom_keys() {
        let dir = temp_dir("configroundtrip");
        let path = dir.join(INI_FILE_NAME);
        fs::write(
            &path,
            "[pets]\nenabled=1\nlanguage=en\nBootDelay=37\nImageWait=321\nTitleSettle=9\nRoamWait=12.5\nWatchAuto=1\nOverlayWindowMatch=ViceCity\n\n[keys]\ninteract_menu=77\nbond_revive=88\n",
        )
        .unwrap();
        let c = config_load(&dir);
        assert_eq!(c.boot_delay_s, 37);
        assert_eq!(c.image_wait_s, 321);
        assert_eq!(c.title_settle_s, 9);
        assert_eq!((c.roam_wait_s * 10.0).round() as i32, 125);
        assert!(c.watch_auto);
        assert_eq!(c.overlay_window_match, "ViceCity");

        // Apply with a single key override: existing custom [keys] must not be wiped.
        assert!(config_write_full(&dir, &c, &[("interact_menu".into(), "91".into())]));
        let back = config_load(&dir);
        assert_eq!(back, c, "full INI render preserves every parsed field");
        let text = fs::read_to_string(&path).unwrap();
        for line in [
            "BootDelay=37",
            "ImageWait=321",
            "TitleSettle=9",
            "RoamWait=12.5",
            "WatchAuto=1",
            "OverlayWindowMatch=ViceCity",
        ] {
            assert!(text.lines().any(|l| l == line), "missing {line}");
        }
        assert!(text.contains("interact_menu=91"));
        assert!(text.contains("bond_revive=88"), "custom key kept on partial override");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn write_key_only_matches_pets_section() {
        let dir = temp_dir("writepets");
        let path = dir.join(INI_FILE_NAME);
        fs::write(
            &path,
            "[pets]\nShowHud=1\n\n[keys]\nShowHud=77\nmenu_toggle=77\n",
        )
        .unwrap();
        assert!(config_write_key(&dir, "ShowHud", "0"));
        let text = fs::read_to_string(&path).unwrap();
        assert!(text.contains("[pets]\nShowHud=0\n"), "pets key updated");
        assert!(text.contains("[keys]\nShowHud=77\n"), "keys key untouched");
        assert!(config_write_key(&dir, "AllowTruckBed", "1"));
        let text = fs::read_to_string(&path).unwrap();
        let pets = text.split("[keys]").next().unwrap();
        assert!(pets.contains("AllowTruckBed=1"), "missing key added to [pets]");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn versioned_ui_layout_matches_embedded_manifest() {
        let ui = ui_layout();
        assert_eq!(ui.schema_version, 1);
        assert_eq!(ui.event_queue_max, 128);
        assert_eq!(ui.settings.row_count, ui.settings.labels.len());
        assert_eq!(ui.settings.row_count, 14);
        assert_eq!(ui.settings.back_suppress_ms, 300);
        assert_eq!(ui.colors.pink, 0xFF2D_7AFF);
        assert_eq!(ui.colors.dim, 0x9AA6_C4FF);
        assert_eq!(ui.geometry.frame, [0.30, 0.10, 0.40, 0.80]);
        assert_eq!(ui_layout_parse(EMBEDDED_UI_LAYOUT_JSON).unwrap(), *ui);
    }
}
