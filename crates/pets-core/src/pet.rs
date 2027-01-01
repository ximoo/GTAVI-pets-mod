//! Companion Pets runtime (`cp_pet.h` / `pet.cpp`): the dog state machine.
//!
//! Every native / platform call (block `natives.cpp`, `cp_platform.cpp`, the spawn queue, the overlay, the
//! audio thread) goes through [`Host`], whose methods default to silent no-ops so the whole machine can be
//! driven from a recording fake in tests. State lives in [`Pet`]; module-level functions mirror `cp_pet.h`
//! and lock the crate-global [`PET`] like the C++ globals did.

use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};

use crate::bonding::{
    bonding_load, bonding_save, BondTuning, BondedPet, BondingFile, Roster, RosterState,
};
use crate::breeds::{
    breed_find_by_hash, breed_model_available, breed_next_available, breeds_for, species_from_key,
    PetSize, Species,
};
use crate::config::Config;
use crate::hud::{HudDir, HudMode, HudSniff, HudStance, HudState, ToastKind};
use crate::i18n::{name_presets, tr, Language};
use crate::looks;
use crate::persist::{legacy_language_from_json, settings_save_active_view, Settings};
use crate::wildlife;
use crate::features::clearance;
use crate::vehicle::{
    bed_anchor, classify_from_probe, default_seat, model_lookup, next_seat,
    seat_candidates, BedShape, BoneProbe, SeatKind, SeatOffsets, VehicleClass, WheelAnchors,
    CLASS_RECHECK_MS,
};

macro_rules! logf {
    ($($arg:tt)*) => { crate::log(&format!($($arg)*)) };
}

// §12.5 S2 equivalent extraction into feature modules (child modules of `pet`).
pub use crate::features::pet_types::*;
#[path = "features/pet_host_port.rs"]
pub(crate) mod pet_host_port;
pub use pet_host_port::Host;
#[path = "features/pet_combat.rs"]
pub(crate) mod pet_combat;
#[path = "features/pet_vehicle.rs"]
pub(crate) mod pet_vehicle;
#[path = "features/pet_bonding.rs"]
pub(crate) mod pet_bonding;
#[path = "features/pet_release.rs"]
pub(crate) mod pet_release;
#[path = "features/pet_access.rs"]
pub(crate) mod pet_access;
pub use pet_access::*;

/// `VehSeatOffset` values: non-finite input (the ini parser's `c_atof("nan")`) means "auto" (0),
/// so one bad line cannot poison the attach offset with NaN.
fn finite_or_zero(v: f32) -> f32 {
    if v.is_finite() { v } else { 0.0 }
}

// ---------------------------------------------------------------------------

/// Four-phase release transaction state (design §2.3); single source of truth in
/// `features::release::ReleaseStage`.
pub(crate) use crate::features::release::ReleaseStage as ReleasePhase;

#[derive(Clone, Debug, PartialEq)]
pub struct ReleaseOp {
    pub phase: ReleasePhase,
    pub uid: String,
    pub name: String,
    pub ent: Entity,
    pub frames: i32,
    pub pos: (f32, f32, f32),
    pub started_ms: u64,
    /// Exact log lines emitted by the four release phases (also sent to `crate::log`).
    pub logs: Vec<String>,
}

impl Default for ReleaseOp {
    fn default() -> Self {
        Self {
            phase: ReleasePhase::Idle,
            uid: String::new(),
            name: String::new(),
            ent: Entity::default(),
            frames: 0,
            pos: (0.0, 0.0, 0.0),
            started_ms: 0,
            logs: Vec::new(),
        }
    }
}

/// `cp::Drug` (`cp_drugs.h`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Drug {
    pub model: u64,
    pub name: &'static str,
}

/// `cp::kDrugs`.
pub const K_DRUGS: [Drug; 5] = [
    Drug { model: 0xD272163847A7E566, name: "acid" },
    Drug { model: 0x33812FEADA58AB2F, name: "cocaine" },
    Drug { model: 0x6617D8869E9FB710, name: "weed" },
    Drug { model: 0x4622341466E1FC28, name: "meth" },
    Drug { model: 0x984F3DE9F93EE2CD, name: "lean" },
];

/// `cp::drug_display`: Chinese display name for a drug key; the key itself otherwise.
pub fn drug_display(name: &'static str, zh: bool) -> &'static str {
    if !zh {
        return name;
    }
    match name {
        "acid" => "致幻剂",
        "cocaine" => "可卡因",
        "weed" => "大麻",
        "meth" => "冰毒",
        "lean" => "止咳水",
        _ => name,
    }
}

// ---------------------------------------------------------------------------
// Constants (pet.cpp)
// ---------------------------------------------------------------------------

pub const K_ROAM_REFRESH_MS: u64 = 45000;
pub const K_ROAM_STRAY_RETRY_MS: u64 = 15000;

/// `kDogFallbacks`: Scarlett 1.0.2.1 dog fallbacks, tried in order after the primary breed.
pub const K_DOG_FALLBACKS: [u64; 7] = [
    0x61DC03E7FFBA9BC1, // cmp_chop_m_00 — companion Chop
    0x1CFE14F55D98CE23, // crm_dog_shepherdgerman_m_00
    0x90672F82474E460F, // crm_dog_retrieverlabrador_m_00
    0x9358E3A84ADD3C63, // crm_dog_malinoisbelgian_m_00
    0x3CD15BC7AE86F886, // crm_dog_rottweiler_m_00
    0xDD858E36C43748F1, // crm_dog_boxer_m_00
    0xDBBA7C3D07B76953, // crm_dog_collieborder_m_00
];
pub const K_DOG_FALLBACK_LABELS: [&str; 7] = [
    "cmp_chop_m_00",
    "crm_dog_shepherdgerman_m_00",
    "crm_dog_retrieverlabrador_m_00",
    "crm_dog_malinoisbelgian_m_00",
    "crm_dog_rottweiler_m_00",
    "crm_dog_boxer_m_00",
    "crm_dog_collieborder_m_00",
];

pub const MODEL_AMBIENT_MALEBODY: u64 = 0x64C136F030398043;
pub const MODEL_AMBIENT_FEMALEBODY: u64 = 0xC9888B65009B33B7;
pub const MODEL_CMP_CHOP_M_00: u64 = 0x61DC03E7FFBA9BC1;

pub const K_ENTER_TIMEOUT_MS: u64 = 6000;
pub const K_FAR_STUCK_MS: u64 = 4000;
pub const K_ATTACK_TIMEOUT_MS: u64 = 45000;
pub const K_ATTACK_REISSUE_MS: u64 = 2000;
pub const K_VEH_ATTEMPT_COOLDOWN_MS: u64 = 2500;
/// after spawn OK before dismiss; after gone before summon
pub const K_OP_COOLDOWN_MS: u64 = 1500;
pub const K_DISMISS_GONE_TIMEOUT_MS: u64 = 3000;
/// don't trust EXISTS=0 on the delete frame
pub const K_DISMISS_GONE_CONFIRM_FRAMES: i32 = 5;
/// clear_tasks/mission now; DELETE next tick
pub const K_DISMISS_DELETE_DELAY_FRAMES: i32 = 1;
pub const K_VEH_MAX_ATTEMPTS: i32 = 4;
pub const K_ENTER_TASK_MAX_DIST: f32 = 8.0;
pub const K_ATTACK_ACQUIRE_RANGE: f32 = 28.0;
pub const K_BONE_SPINE3: i32 = 24818;
pub const K_BONE_RHAND: i32 = 57005;
pub const K_BONE_HEAD: i32 = 31086;

pub const K_TASK_IN_POSE: i32 = 113;
pub const K_TASK_POSING: i32 = 163;
pub const K_TASK_ON_FOOT: i32 = 16;
pub const K_TASK_WEAPON_OUT: i32 = 445;
pub const K_GROUP_SPORTS: u32 = 0xDCE4BB7D;

pub const K_ORPHAN_CAP: usize = 8;
/// Wait before re-asking a look the host refused/failed to apply: never retries every tick,
/// and never leaves one ped/look permanently stuck after a refusal (`DESIGN-COMPANION §5.5`).
pub const K_LOOK_RETRY_MS: u64 = 3000;

/// Native ids used raw through `Host::call_entity_raw` / `Host::call_entity_entity`.
pub const NATIVE_GET_PED_IS_GRAPPLING: u64 = 0xEE449C98F1661C40;
pub const NATIVE_GET_PED_IS_BEING_GRAPPLED: u64 = 0x4A74FBEAC42030DA;
pub const NATIVE_GET_PED_GRAPPLER: u64 = 0x9DD62CE82F48514A;
pub const NATIVE_GET_IS_ANIMAL: u64 = 0x0BAB99D665EFF0E3;
pub const NATIVE_GET_ENTITY_ATTACHED_TO: u64 = 0x75A99B7EA928EC77;
pub const NATIVE_IS_PED_FATALLY_INJURED: u64 = 0xA912A57F27C6BAF8;
pub const NATIVE_IS_PED_IN_WRITHE: u64 = 0xD91829BF21492ADE;
pub const NATIVE_WAS_PED_KNOCKED_OUT: u64 = 0x153112DE9E89808C;
pub const NATIVE_IS_PED_CUFFED: u64 = 0x436EF97A8B1AA64C;
pub const NATIVE_TASK_WANDER_IN_AREA: u64 = 0x5C5F0CEA1FABCB93;

pub const REL_COMPANION: u32 = 0x880E50D5;
pub const REL_PLAYER: u32 = 0x6F0783F5;

// Bonding / adoption / real follow / downed (design 2 and 4).
pub const K_FOLLOW_EVAL_MS: u64 = 250;
pub const K_FOLLOW_HYSTERESIS_MS: u64 = 500;
pub const K_FOLLOW_STOP_DIST: f32 = 3.5;
pub const K_FOLLOW_REISSUE_SLOW_MS: u64 = 8000;
pub const K_FOLLOW_REISSUE_FAST_MS: u64 = 3000;
pub const K_FOLLOW_REISSUE_RUN_MS: u64 = 2000;
pub const K_FOLLOW_STUCK_MOVE: f32 = 0.2;
pub const K_FOLLOW_STUCK_PROGRESS: f32 = 0.5;
pub const K_FOLLOW_LOST_DIST: f32 = 50.0;
pub const K_FOLLOW_MAX_CP: f32 = 150.0;
pub const K_REVIVE_HEALTH_FRAC: f32 = 0.3;
pub const K_WAIT_OUTSIDE_MS: u64 = 2000;
pub const K_BOND_COOLDOWN_CAP_MS: u64 = 5000;
/// How long a real-seat `TASK_ENTER_VEHICLE` gets before the visible hitch takes over.
pub const K_REAL_SEAT_WAIT_MS: u64 = 3000;
pub const K_VEH_LEAVE_WAIT_MS: u64 = 3000;
/// After the `TASK_LEAVE_VEHICLE` wait, how long the `task_leave_any` fallback gets before the
/// pet is shown waiting outside.
pub const K_VEH_LEAVE_RETRY_MS: u64 = 2000;
/// `TASK_ENTER_VEHICLE` seat numbers: -1 driver, 0 front passenger, 1.. rear.
pub const K_SEAT_INDEX_FRONT: i32 = 0;
pub const K_SEAT_INDEX_BACK: i32 = 1;

/// `tut_flags` bits.
pub const K_TUT_BOND_1: u32 = 1 << 0;
pub const K_TUT_BOND_2: u32 = 1 << 1;
pub const K_TUT_BOND_3: u32 = 1 << 2;

// Hold / police-dog takedown.
pub const K_HOLD_FLOOR: i32 = 50;
pub const K_HOLD_RELEASE_MS: u64 = 3000;
pub const K_HOLD_PIN_GRACE_MS: u64 = 2000;
pub const K_REAL_PIN_MS: u64 = 1000;
pub const K_FORCE_FAR: f32 = 2.6;
pub const K_FORCE_NEAR: f32 = 2.15;
pub const K_FORCE_TOO_CLOSE_MS: u64 = 6000;
pub const K_FORCE_TRY_MS: u64 = 1500;
pub const K_FORCE_FIGHT_MS: u64 = 1500;
pub const K_FORCE_SERIES: i32 = 6;
pub const K_FORCE_REST_MS: u64 = 10000;
pub const K_FORCE_REFUSED_MS: u64 = 1000;
pub const K_FORCE_AFTER_PIN_MS: u64 = 5000;
pub const K_GRAB_LOST_MS: u64 = 250;

/// `kSitPoses`.
#[derive(Clone, Copy, Debug)]
pub struct SitPose {
    pub name: &'static str,
    pub species: Species,
    pub small: bool,
}

pub const K_SIT_POSES: [SitPose; 6] = [
    SitPose { name: "ANIMAL_DOG_SIT_SMALL", species: Species::Dog, small: true },
    SitPose { name: "ANIMAL_DOG_SIT", species: Species::Dog, small: false },
    SitPose { name: "ANIMAL_DOG_REST_SMALL", species: Species::Dog, small: true },
    SitPose { name: "ANIMAL_DOG_REST", species: Species::Dog, small: false },
    SitPose { name: "ANIMAL_CAT_SIT", species: Species::Cat, small: false },
    SitPose { name: "ANIMAL_CAT_REST", species: Species::Cat, small: false },
];
pub const K_SIT_CHECK_MS: u64 = 1500;

pub const K_PAWS: [&str; 6] = ["SKEL_L_Foot", "SKEL_R_Foot", "SKEL_L_Hand", "SKEL_R_Hand", "SKEL_L_Toe0", "SKEL_R_Toe0"];
pub const K_MOUTH: [&str; 5] = ["SKEL_Head", "skel_head", "head", "SKEL_Jaw", "FB_Jaw_000"];

pub const K_AIM_MEMORY_MS: u64 = 700;
pub const K_ATTACK_BUFFER_MS: u64 = 500;
pub const K_RETICLE_RANGE: f32 = 45.0;
pub const K_AUTO_BACKOFF_MS: u64 = 3000;
pub const K_AUTO_RANGE: f32 = 30.0;
pub const K_AUTO_SCAN_MS: u64 = 500;
pub const K_AUTO_CALM_MS: u64 = 5000;
pub const K_AUTO_HOPELESS_TRIES: i32 = 3;
pub const K_AUTO_GIVE_UP_MS: u64 = 15000;
pub const K_RISE_MAX_MS: u64 = 2000;

pub const K_HOME_RADIUS: f32 = 15.0;
pub const K_HOME_FLOOR: f32 = 5.0;
pub const K_HOME_SETTLE_MS: u64 = 6000;
pub const K_HOME_OUT_MS: u64 = 1000;
pub const K_HOME_BACK_MAX_MS: u64 = 15000;

pub const K_BED_SETTLE_MS: u64 = 1500;
pub const K_BED_WALK_MS: u64 = 10000;
pub const K_BED_STEP: f32 = 0.5;
pub const K_BED_LEFT: f32 = 1.5;
pub const K_BED_NEAR: f32 = 3.0;

pub const K_PLAY_LEAVE_DIST: f32 = 60.0;
pub const K_FETCH_LEAVE_DIST: f32 = 130.0;
pub const K_FETCH_LOOK_MS: u64 = 1500;
pub const K_FETCH_MAX_MS: u64 = 45000;
pub const K_GET_UP_MS: u64 = 700;
pub const K_MOUTH_DIST: f32 = 1.6;
pub const K_TURN_MS: u64 = 500;
pub const K_BARK_EVERY_MS: u64 = 2500;
pub const K_EXCITED_HOLD_MS: u64 = 2500;

pub const K_SNIFF_RANGE: f32 = 20.0;
pub const K_SNIFF_SAME: f32 = 2.5;
pub const K_SNIFF_WALK_MS: u64 = 20000;
pub const K_SNIFF_START_MS: u64 = 5000;
pub const K_SNIFF_MS: u64 = 3500;
pub const K_TELL_MS: u64 = 3000;
pub const K_TELL_MAX_MS: u64 = 300000;
pub const K_TELL_NEAR: f32 = 4.0;
pub const K_SNIFF_AGAIN_MS: u64 = 20000;
pub const K_DOOR_AGAIN_MS: u64 = 60000;
pub const K_SEARCH_INNER: i32 = 4;
pub const K_SEARCH_POINTS: i32 = 12;
pub const K_SEARCH_SMELL: f32 = 10.0;
pub const K_SEARCH_POINT_MS: u64 = 9000;
pub const K_TELL_POSES: [&str; 2] = ["ANIMAL_DOG_BARK_UP", "ANIMAL_DOG_BARK_GROUND"];

/// `OverlayIcon` values the HUD snapshot needs (`cp_overlay.h`).
pub const OVERLAY_ICON_DOG: i32 = 2;
pub const OVERLAY_ICON_CAT: i32 = 3;
pub const OVERLAY_ICON_ALLIGATOR: i32 = 15;
pub const OVERLAY_ICON_WILDLIFE: i32 = 16;

/// `joaat` / `GET_HASH_KEY`: the game's Jenkins one-at-a-time string hash.
pub fn joaat(s: &str) -> u32 {
    let mut h: u32 = 0;
    for &c in s.as_bytes() {
        h = h.wrapping_add(c.to_ascii_lowercase() as u32);
        h = h.wrapping_add(h << 10);
        h ^= h >> 6;
    }
    h = h.wrapping_add(h << 3);
    h ^= h >> 11;
    h = h.wrapping_add(h << 15);
    h
}

// ---------------------------------------------------------------------------
/// Resolves `tr(lang, key)` and substitutes the C `%s` placeholders with `args`.
fn fmt_args(fmt: &str, args: &[&str]) -> String {
    let mut out = String::new();
    let mut rest = fmt;
    for a in args {
        match rest.find("%s") {
            Some(p) => {
                out.push_str(&rest[..p]);
                out.push_str(a);
                rest = &rest[p + 2..];
            }
            None => break,
        }
    }
    out.push_str(rest);
    out
}

/// `AutoSkip`: auto targets on which the tackles never took.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AutoSkip {
    pub ped: Entity,
    pub until: u64,
}

/// `cp::Find`: a place where drugs were already found or dismissed.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Find {
    pub at: Vector3,
    pub until: u64,
}

/// The crate-global pet (C++ file-scope globals `g_st`, `g_set` and the anonymous-namespace state).
#[derive(Clone, Debug)]
pub struct Pet {
    pub st: PetState,
    pub settings: Settings,
    pub dirty: bool,
    pub cfg: Config,
    pub data_dir: Option<PathBuf>,
    pub teleport_distance: f32,
    pub roam_radius: f32,
    pub roam_wait_s: f32,

    // op machine / spawning
    pub op: PetOp,
    pub fallback_idx: i32,
    pub want_human: bool,
    pub spawn_pos: Vector3,
    pub spawn_heading: f32,
    pub dismiss_watch: Ped,
    pub dismiss_started: u64,
    pub dismiss_frames: i32,
    pub dismiss_deleted: bool,
    pub dismiss_gone_streak: i32,
    /// Release transaction state; never deletes the released ped.
    pub release: ReleaseOp,
    pub cooldown_until: u64,
    pub ready_at: u64,
    /// A dismissed companion kept alive (hidden, frozen) so the next summon reuses its ped
    /// instead of spawning a fresh one.
    pub stowed: Ped,

    // looks
    pub look_for: Ped,
    pub look_asked: u32,
    /// Accepted look request awaiting the host's applied/refused outcome: `(ped, look)`.
    /// The success line `look: <breed> gets <look>` is only logged once the host reports
    /// applied; a refusal clears it and re-arms `look_asked` for a later retry.
    pub look_pending: Option<(Ped, u32)>,
    /// Look that was last refused/failed; only that look waits for `look_retry_at`.
    pub look_retry_look: u32,
    /// Earliest tick time the refused look may be asked again.
    pub look_retry_at: u64,
    /// Last `(model, equipped, want, fresh)` logged by the look tick.
    pub look_log: (u64, u32, u32, bool),

    // attack / combat
    pub hold_dict: i32,
    pub hold_dict_tried: bool,
    pub last_attack_dps: u64,
    pub attack_armed: bool,
    pub chase_best: f32,
    pub chase_since: u64,
    pub last_befriend: u64,
    pub auto_backoff: bool,

    // sitting / riding
    pub sit_pose: i32,
    pub sit_at: u64,
    pub sit_checked: bool,
    pub ride_misses: i32,
    pub ride_total: i32,
    pub ride_point: Vector3,
    pub ride_spot: Entity,
    pub ride_loose: i32,
    pub ride_free: bool,
    pub ride_told: bool,
    pub ride_sat_well: bool,
    pub ride_good: i32,
    pub ride_check: i32,
    pub ride_check_at: u64,
    pub ride_at: Vector3,
    pub ride_bone: i32,
    pub ride_floor: f32,
    pub ride_floor_known: bool,
    pub ride_start: Vector3,
    pub no_sit_models: Vec<u64>,
    pub veh_boat_told: i32,

    // play / fetch
    pub play: bool,
    pub play_walking: bool,
    pub play_last: u64,
    pub drop_at: u64,
    pub drop_calms: i32,
    pub drop_calmed_at: u64,
    pub excited: bool,
    pub excited_stage: i32,
    pub excited_at: u64,
    pub excited_wish: u64,
    pub fetch_sent: bool,
    pub getup_at: u64,
    pub fetch: Fetch,
    pub toy: Entity,
    pub fetch_at: u64,
    pub fetch_goal: Vector3,
    pub fetch_guess: Vector3,
    pub toy_model: u64,
    pub hand_last: u32,
    pub hand_sporty: bool,
    pub hand_had: bool,
    pub hand: Entity,
    pub brought: [Entity; 8],
    pub brought_n: usize,
    pub fetch_want_logged: u64,

    // roam / home
    pub home_roam: bool,
    pub home_inside: i32,
    pub home_last_in: Vector3,
    pub home_scale: f32,
    pub home_out_since: u64,
    pub home_back_at: u64,
    pub home_declined: bool,
    pub home_last_check: u64,
    pub home_since: u64,
    pub aboard_at: u64,

    // bed
    pub bed: Bed,
    pub bed_last: u64,
    pub bed_since: u64,
    pub bed_at: u64,
    pub bed_following: bool,
    pub bed_declined: bool,
    pub bed_pos: Vector3,
    pub bed_floor: Vector3,
    pub bed_spot: Vector3,

    // rise
    pub rise: Rise,
    pub rise_at: u64,

    // hold / pin (police-dog takedown)
    pub hold_target: Entity,
    pub hold_active: bool,
    pub hold_protected: bool,
    pub hold_softened: bool,
    pub hold_player_shoots: bool,
    pub hold_floor_bad: bool,
    pub hold_pin_seen: u64,
    pub hold_protect_bad: bool,
    pub hold_floor: i32,
    pub lethal: bool,
    pub hold_spare: bool,
    pub hold_pins: i32,
    pub hold_attack: bool,
    pub force_close_since: u64,
    pub force_tries: i32,
    pub force_at: u64,
    pub hold_pin_start: u64,
    pub force_next: u64,
    pub pin_target: Entity,
    pub pin_pos: Vector3,
    pub hold_pending: Entity,
    pub hold_pending_due: u64,
    pub script_ms: u64,
    pub hold_last_log: u64,
    pub hold_aim_armed: bool,
    pub hold_not_aiming_since: u64,
    pub pin_pending: Entity,

    // auto defend / targeting
    pub auto_paused: bool,
    pub auto_skips: [AutoSkip; 6],
    pub auto_skip_next: usize,
    pub auto_not_before: u64,
    pub auto_attack: bool,
    pub auto_started: u64,
    pub auto_fight_seen: u64,
    pub auto_enemy_seen: u64,
    pub auto_last_scan: u64,
    pub auto_told: u64,
    pub auto_up_at: u64,
    pub last_aimed: Entity,
    pub last_aimed_at: u64,
    pub aim_last: u64,
    pub attack_wanted_until: u64,
    pub attack_wanted_last: u64,
    pub friend_off: bool,

    // owner-safety guard statics
    pub guard_logged: u64,
    pub guard_since: u64,
    pub guard_last_seen: u64,
    pub guard_since_for: Entity,

    // health / quiet
    pub hurt_at: u64,
    pub health_last: u64,
    pub health_before: i32,
    pub health_before_for: Ped,
    pub quiet_last: u64,
    pub quiet_barked: u64,
    pub quiet_refreshed: u64,
    pub quiet_muted: bool,
    pub quiet_was_playing: bool,
    pub quiet_for: Ped,

    // sniff / search
    pub sniffing: bool,
    pub sniff: Sniff,
    pub sniff_drug: Option<usize>,
    pub finds: [Find; 32],
    pub find_count: usize,
    pub sniff_last: u64,
    pub sniff_since: u64,
    pub sniff_spot: Vector3,
    pub sniff_walk_to: Vector3,
    pub sniff_drug_at: Entity,
    pub sniff_closest: f32,
    pub sniff_nearer_at: u64,
    pub sniff_moved_from: Vector3,
    pub sniff_retried: bool,
    pub tell_step: i32,
    pub tell_seen: bool,
    pub sniff_outside: bool,
    pub sniff_smelled: u64,
    pub sniff_told_objects: bool,
    pub searching: bool,
    pub search_at: Vector3,
    pub search_heading: f32,
    pub search_point: i32,
    pub search_since: u64,
    pub search_nearer: u64,
    pub search_closest: f32,

    // boot / tick
    pub boot_done: bool,
    pub boot_since: u64,
    pub boot_from: Vector3,
    pub last_tick: u64,

    // bonding / adoption / roster
    pub candidate: Option<AdoptCandidate>,
    pub roster: Roster,
    pub bond_cfg: BondTuning,
    pub bond_cooldown_until: u64,
    pub interact_latch: bool,
    pub last_adopt_scan: u64,
    pub adopt_seq: u64,
    pub roster_sel: usize,
    pub prompt_shown: bool,
    pub pending_roster: Option<String>,
    pub force_spawn: bool,
 /// Wildlife taming progress for the current wild candidate .
    pub wild_tame: wildlife::TameState,

    // real follow / downed
    pub follow_eval_at: u64,
    pub follow_reissue_at: u64,
    pub follow_band: i32,
    pub follow_cand: i32,
    pub follow_band_since: u64,
    pub stuck_at: u64,
    pub stuck_pos: Vector3,
    pub stuck_player_at: Vector3,
    pub waiting_door_at: u64,
    pub downed_at: u64,
    pub revive_progress: u64,

    // vehicle seating
    pub allow_escort_hide: bool,
    pub veh_enter_at: u64,
    pub veh_attempted: Vehicle,
    pub veh_real_seat_done: bool,
    pub veh_leave_at: u64,
    pub veh_leave_stage: i32,
    pub veh_leaving: Vehicle,
    pub veh_class_at: u64,
    pub veh_waiting: bool,

    // orphans
    pub orphans: [Ped; K_ORPHAN_CAP],
    pub orphan_n: usize,

    // companion runtime loop (F1-F7, §4 / §5.4)
    pub companion: Option<crate::features::companion::CompanionState>,
    pub companion_player_in_vehicle: bool,
    pub companion_interior: i32,
    pub companion_play: Option<crate::features::play::PlaySession>,
    pub companion_play_at: u64,
}

impl Default for Pet {
    fn default() -> Self {
        Self {
            st: PetState::default(),
            settings: Settings::default(),
            dirty: false,
            cfg: Config::default(),
            data_dir: None,
            teleport_distance: 50.0,
            roam_radius: 8.0,
            roam_wait_s: 8.0,
            op: PetOp::Idle,
            fallback_idx: -1,
            want_human: false,
            spawn_pos: Vector3::default(),
            spawn_heading: 0.0,
            dismiss_watch: Ped::default(),
            dismiss_started: 0,
            dismiss_frames: 0,
            dismiss_deleted: false,
            dismiss_gone_streak: 0,
            release: ReleaseOp::default(),
            cooldown_until: 0,
            ready_at: 0,
            stowed: Ped::default(),
            look_for: Ped::default(),
            look_asked: 0,
            look_pending: None,
            look_retry_look: 0,
            look_retry_at: 0,
            look_log: (0, 0, 0, false),
            hold_dict: 0,
            hold_dict_tried: false,
            last_attack_dps: 0,
            attack_armed: false,
            chase_best: 0.0,
            chase_since: 0,
            last_befriend: 0,
            auto_backoff: false,
            sit_pose: -1,
            sit_at: 0,
            sit_checked: false,
            ride_misses: 0,
            ride_total: 0,
            ride_point: Vector3::default(),
            ride_spot: Entity::default(),
            ride_loose: 0,
            ride_free: false,
            ride_told: false,
            ride_sat_well: false,
            ride_good: 0,
            ride_check: 0,
            ride_check_at: 0,
            ride_at: Vector3::default(),
            ride_bone: 0,
            ride_floor: 0.0,
            ride_floor_known: false,
            ride_start: Vector3::default(),
            no_sit_models: Vec::new(),
            veh_boat_told: -1,
            play: false,
            play_walking: false,
            play_last: 0,
            drop_at: 0,
            drop_calms: 0,
            drop_calmed_at: 0,
            excited: false,
            excited_stage: 0,
            excited_at: 0,
            excited_wish: 0,
            fetch_sent: false,
            getup_at: 0,
            fetch: Fetch::None,
            toy: Entity::default(),
            fetch_at: 0,
            fetch_goal: Vector3::default(),
            fetch_guess: Vector3::default(),
            toy_model: 0,
            hand_last: 0,
            hand_sporty: false,
            hand_had: false,
            hand: Entity::default(),
            brought: [Entity::default(); 8],
            brought_n: 0,
            fetch_want_logged: 0,
            home_roam: false,
            home_inside: 0,
            home_last_in: Vector3::default(),
            home_scale: 1.0,
            home_out_since: 0,
            home_back_at: 0,
            home_declined: false,
            home_last_check: 0,
            home_since: 0,
            aboard_at: 0,
            bed: Bed::None,
            bed_last: 0,
            bed_since: 0,
            bed_at: 0,
            bed_following: false,
            bed_declined: false,
            bed_pos: Vector3::default(),
            bed_floor: Vector3::default(),
            bed_spot: Vector3::default(),
            rise: Rise::None,
            rise_at: 0,
            hold_target: Entity::default(),
            hold_active: false,
            hold_protected: false,
            hold_softened: false,
            hold_player_shoots: false,
            hold_floor_bad: false,
            hold_pin_seen: 0,
            hold_protect_bad: false,
            hold_floor: K_HOLD_FLOOR,
            lethal: false,
            hold_spare: true,
            hold_pins: 0,
            hold_attack: false,
            force_close_since: 0,
            force_tries: 0,
            force_at: 0,
            hold_pin_start: 0,
            force_next: 0,
            pin_target: Entity::default(),
            pin_pos: Vector3::default(),
            hold_pending: Entity::default(),
            hold_pending_due: 0,
            script_ms: 0,
            hold_last_log: 0,
            hold_aim_armed: false,
            hold_not_aiming_since: 0,
            pin_pending: Entity::default(),
            auto_paused: false,
            auto_skips: [AutoSkip::default(); 6],
            auto_skip_next: 0,
            auto_not_before: 0,
            auto_attack: false,
            auto_started: 0,
            auto_fight_seen: 0,
            auto_enemy_seen: 0,
            auto_last_scan: 0,
            auto_told: 0,
            auto_up_at: 0,
            last_aimed: Entity::default(),
            last_aimed_at: 0,
            aim_last: 0,
            attack_wanted_until: 0,
            attack_wanted_last: 0,
            friend_off: false,
            guard_logged: 0,
            guard_since: 0,
            guard_last_seen: 0,
            guard_since_for: Entity::default(),
            hurt_at: 0,
            health_last: 0,
            health_before: -1,
            health_before_for: Ped::default(),
            quiet_last: 0,
            quiet_barked: 0,
            quiet_refreshed: 0,
            quiet_muted: false,
            quiet_was_playing: false,
            quiet_for: Ped::default(),
            sniffing: false,
            sniff: Sniff::None,
            sniff_drug: None,
            finds: [Find::default(); 32],
            find_count: 0,
            sniff_last: 0,
            sniff_since: 0,
            sniff_spot: Vector3::default(),
            sniff_walk_to: Vector3::default(),
            sniff_drug_at: Entity::default(),
            sniff_closest: 0.0,
            sniff_nearer_at: 0,
            sniff_moved_from: Vector3::default(),
            sniff_retried: false,
            tell_step: -1,
            tell_seen: false,
            sniff_outside: false,
            sniff_smelled: 0,
            sniff_told_objects: false,
            searching: false,
            search_at: Vector3::default(),
            search_heading: 0.0,
            search_point: 0,
            search_since: 0,
            search_nearer: 0,
            search_closest: 0.0,
            boot_done: false,
            boot_since: 0,
            boot_from: Vector3::default(),
            last_tick: 0,
            candidate: None,
            roster: Roster::new(3),
            bond_cfg: BondTuning::default(),
            bond_cooldown_until: 0,
            interact_latch: false,
            last_adopt_scan: 0,
            adopt_seq: 0,
            roster_sel: 0,
            prompt_shown: false,
            pending_roster: None,
            force_spawn: false,
            wild_tame: wildlife::TameState::default(),
            follow_eval_at: 0,
            follow_reissue_at: 0,
            follow_band: -1,
            follow_cand: -1,
            follow_band_since: 0,
            stuck_at: 0,
            stuck_pos: Vector3::default(),
            stuck_player_at: Vector3::default(),
            waiting_door_at: 0,
            downed_at: 0,
            revive_progress: 0,
            allow_escort_hide: false,
            veh_enter_at: 0,
            veh_attempted: Vehicle::default(),
            veh_real_seat_done: false,
            veh_leave_at: 0,
            veh_leave_stage: 0,
            veh_leaving: Vehicle::default(),
            veh_class_at: 0,
            veh_waiting: false,
            orphans: [Ped::default(); K_ORPHAN_CAP],
            orphan_n: 0,
            companion: None,
            companion_player_in_vehicle: false,
            companion_interior: 0,
            companion_play: None,
            companion_play_at: 0,
        }
    }
}

impl Pet {
    pub fn new() -> Self {
        Self::default()
    }

    // -----------------------------------------------------------------------
    // Small helpers
    // -----------------------------------------------------------------------

    fn lang(&self) -> Language {
        self.settings.lang_enum()
    }

    /// `ops_locked()`.
    pub fn ops_locked(&self) -> bool {
        self.op != PetOp::Idle && self.op != PetOp::Ready
    }

    /// `pet_ops_locked()`.
    pub fn ops_locked_public(&self) -> bool {
        self.ops_locked()
    }

    /// `pet_ops_ready()`.
    pub fn ops_ready(&self) -> bool {
        self.op == PetOp::Ready
    }

    /// Kill-switch tick (`enabled = 0`, design §2.4): stop spawning / interaction / ztick,
    /// clear the blip and prompt, and **never** summon, dismiss, release or rewrite the roster.
    pub fn tick_kill_switch(&mut self, host: &mut dyn Host) {
        let blip = self.st.blip;
        if blip != 0 {
            host.blip_remove(blip);
            self.st.blip = 0;
        }
        self.set_prompt_clear(host);
    }

    fn can_summon_now(&mut self, host: &mut dyn Host) -> bool {
        self.op == PetOp::Idle && !host.spawn_busy()
    }

    fn can_dismiss_now(&mut self, host: &mut dyn Host) -> bool {
        if self.op != PetOp::Ready {
            return false;
        }
        host.now_ms() >= self.ready_at + K_OP_COOLDOWN_MS
    }

    /// `alive()`: the ped exists and is not dead.
    pub fn alive(&mut self, host: &mut dyn Host) -> bool {
        if !self.st.ped.valid() {
            return false;
        }
        let exists = host.does_exist(self.st.ped);
        if !exists {
            return false;
        }
        !host.is_dead(self.st.ped)
    }

    fn set_wait_status(&mut self) {
        self.st.status = tr(self.lang(), "status_wait").to_string();
    }

    fn toast(&mut self, host: &mut dyn Host, text: &str) {
        host.toast(text, ToastKind::Normal, 2800);
    }

    fn status_toast(&mut self, host: &mut dyn Host) {
        let s = self.st.status.clone();
        host.toast(&s, ToastKind::Normal, 2800);
    }

    /// `pet_breed`.
    pub fn breed(&self) -> &'static crate::breeds::Breed {
        let list = breeds_for(self.settings.species_enum());
        &list[self.st.breed_idx % list.len()]
    }

    /// `pet_name`.
    /// Display name truth is `BondedPet.name` of the active roster entry (design §2.4).
    /// `settings.name` is only a legacy/active-view cache; presets are a last-resort fallback.
    pub fn name(&self) -> &str {
        if let Some(p) = self.roster.active() {
            if !p.name.is_empty() {
                return &p.name;
            }
        }
        if !self.settings.name.is_empty() {
            return &self.settings.name;
        }
        let names = name_presets(self.settings.lang_enum());
        if names.is_empty() {
            ""
        } else {
            names[self.st.name_idx % names.len()]
        }
    }

    fn species(&self) -> Species {
        self.settings.species_enum()
    }

    /// Data-driven species key for capability matrix lookups (§2.5). Reads the persisted key so
    /// matrix rows beyond the legacy enum resolve without any species-specific business branch.
    fn capability_species_key(&self) -> &str {
        let key = self.settings.species.trim();
        if !key.is_empty() {
            key
        } else {
            crate::breeds::species_key(self.species())
        }
    }

    /// §2.5 / §5.7 hard gate: read the single process-wide capability table, never a species branch.
    fn attack_capability_decision(&self) -> crate::features::capability::Decision {
        let caps = crate::state::active_capabilities();
        let species = self.capability_species_key();
        crate::features::capability::allow(
            &caps,
            species,
            crate::features::capability::Action::Attack,
        )
    }

    fn log_attack_capability_denied(&mut self, host: &mut dyn Host) {
        let species = self.capability_species_key();
        let line = self.attack_capability_decision()
            .log_line(species, crate::features::capability::Action::Attack);
        logf!("{line}");
        let text = tr(self.lang(), "status_staying").to_string();
        self.toast(host, &text);
    }


    // -----------------------------------------------------------------------
    // Follow / carry / dismiss
    // -----------------------------------------------------------------------

    /// `apply_follow`.
    pub fn apply_follow(&mut self, host: &mut dyn Host) {
        if !self.alive(host) || self.st.carried {
            return;
        }
        if self.st.veh_hitch || self.st.veh_escort {
            self.clear_attack_state(host);
            logf!("follow: riding along, stays aboard");
            return;
        }
        let player = host.player_ped();
        self.clear_attack_state(host);
        let ped = self.st.ped;
        self.befriend_owner(host, ped);
        self.restore_safe_combat_defaults(host, ped);
        host.set_blocking(ped, true);
        host.clear_tasks(ped, false);
        host.task_follow(ped, player);
        host.set_move_rate(ped, if self.settings.hunger < 30.0 { 0.85 } else { 1.05 });
        self.st.mode = Mode::Following;
        self.st.status = tr(self.lang(), "status_following").to_string();
        self.st.last_follow = host.now_ms();
        self.st.in_vehicle = false;
        self.st.veh_hitch = false;
        self.st.veh_escort = false;
        self.st.veh = Vehicle::default();
        self.st.veh_seat = -1;
        self.st.seat_kind = SeatKind::Auto;
        self.st.follow_state = FollowState::Following;
        self.st.stuck_count = 0;
        self.stuck_at = 0;
        self.st.last_progress_ms = host.now_ms();
        self.follow_band = -1;
        self.follow_cand = -1;
        self.follow_band_since = 0;
        self.follow_eval_at = 0;
        self.follow_reissue_at = 0;
        self.veh_waiting = false;
        self.veh_leave_stage = 0;
        self.veh_leaving = Vehicle::default();
        logf!(
            "pet task: FOLLOW pet a={:016X} b={:016X} → player a={:016X} b={:016X}",
            ped.a,
            ped.b,
            player.a,
            player.b
        );
    }

    fn put_down_at(&mut self, host: &mut dyn Host, mut pos: Vector3, heading: f32) {
        if !self.alive(host) {
            return;
        }
        let ped = self.st.ped;
        if host.is_attached(ped) {
            host.detach_entity(ped, true, true);
        }
        host.freeze_position(ped, false);
        host.set_collision(ped, true, true);
        host.set_can_ragdoll(ped, true);
        // Drop the permanent carry pair with the player; upstream leaves it and the pet walks
        // through the player after being put down.
        host.remove_all_no_collision_entities(ped);
        if let Some(gz) = host.get_ground_z(Vector3::make(pos.x, pos.y, pos.z + 2.0)) {
            pos.z = gz + 0.05;
        }
        host.set_coords(ped, pos, false);
        host.set_heading(ped, heading);
        self.st.carried = false;
        if self.st.mode == Mode::Carried {
            self.st.mode = Mode::Following;
        }
    }

    fn drop_carry(&mut self, host: &mut dyn Host, reason: &str) {
        if !self.st.carried && self.st.mode != Mode::Carried {
            return;
        }
        logf!("pet carry: drop ({})", reason);
        let player = host.player_ped();
        let veh = if player.valid() && host.in_any_vehicle(player) {
            host.vehicle_using(player)
        } else {
            Vehicle::default()
        };
        let (pos, heading) = if veh.valid() {
            // The player just sat down: put the pet beside the car instead of on the seat.
            match self.beside_pos(host, veh, self.cfg.veh_exit_offset) {
                Some(place) => place,
                None => (host.offset_from(player, Vector3::make(0.0, 0.8, 0.0)), host.heading(player)),
            }
        } else {
            (host.offset_from(player, Vector3::make(0.0, 0.8, 0.0)), host.heading(player))
        };
        self.put_down_at(host, pos, heading);
        self.st.status = tr(self.lang(), "status_put_down").to_string();
        self.status_toast(host);
        self.apply_follow(host);
    }

    /// Internal dismiss/stow op machine (roster swap, Fallen cleanup and leftover ped cleanup
    /// only). User-facing "解散" never enters here: it routes to [`Pet::begin_release_op`] (D2),
    /// which keeps the animal in the world and writes `RosterState::Released`.
    fn begin_dismiss_op(&mut self, host: &mut dyn Host, reason: &str) {
        self.begin_dismiss_op_keep(host, reason, true);
    }

    /// A live ped of the wanted breed is stowed when `keep` is set: hidden, frozen and parked so
    /// the next summon can reuse it with its outfit intact. Anything else (dead ped, a test human
    /// or a different model) goes through the delete-and-wait op machine as before.
    fn begin_dismiss_op_keep(&mut self, host: &mut dyn Host, reason: &str, keep: bool) {
        if host.spawn_busy() || self.op == PetOp::Spawning {
            logf!("pet dismiss: cancelling live spawn slot first");
            host.spawn_cancel();
        }
        if !self.st.ped.valid() {
            host.spawn_unpin_live();
            self.op = PetOp::Cooldown;
            self.cooldown_until = host.now_ms() + K_OP_COOLDOWN_MS;
            self.st.mode = Mode::Dismissed;
            self.set_wait_status();
            return;
        }
        let old = self.st.ped;
        let pin = host.spawn_live_pin_handle();
        let breed_model = self.breed().hash64;
        let stow = keep
            && host.does_exist(old)
            && !host.is_dead(old)
            && host.get_entity_model(old) == breed_model;
        if stow {
            logf!(
                "pet dismiss begin: {} a={:016X} b={:016X} live_pin=0x{:08X} stow=1",
                reason,
                old.a,
                old.b,
                pin
            );
            host.clear_tasks(old, true);
            host.set_mission(old);
            self.clear_pet_runtime_refs(host, reason);
            if host.is_attached(old) {
                host.detach_entity(old, true, true);
            }
            host.freeze_position(old, true);
            host.set_collision(old, false, false);
            host.set_blocking(old, false);
            host.set_entity_visible(old, false);
            if self.stowed.valid() && !same_entity(self.stowed, old) {
                self.drop_stowed(host, "replaced by a newer stow");
            }
            self.stowed = old;
            self.st.ped = Ped::default();
            self.st.mode = Mode::Dismissed;
            self.dismiss_watch = Ped::default();
            self.dismiss_started = 0;
            self.dismiss_frames = 0;
            self.dismiss_deleted = false;
            self.dismiss_gone_streak = 0;
            self.op = PetOp::Cooldown;
            self.cooldown_until = host.now_ms() + K_OP_COOLDOWN_MS;
            self.set_prompt_clear(host);
            let uid = self.st.uid.clone();
            // A roster swap stows the companion for later recall; it is still a bonded pet.
            self.set_roster_state(&uid, RosterState::Stabled);
            self.set_wait_status();
            self.status_toast(host);
            logf!(
                "pet dismiss: stowed a={:016X} b={:016X} — recall reuses it (cooldown {} ms)",
                old.a,
                old.b,
                K_OP_COOLDOWN_MS
            );
            return;
        }
        logf!(
            "pet dismiss begin: {} a={:016X} b={:016X} live_pin=0x{:08X}",
            reason,
            old.a,
            old.b,
            pin
        );
        host.clear_tasks(old, true);
        host.set_mission(old);
        self.clear_pet_runtime_refs(host, reason);
        self.st.ped = Ped::default();
        self.st.mode = Mode::Dismissed;
        self.dismiss_watch = Entity::new(old.a, old.b);
        self.dismiss_started = host.now_ms();
        self.dismiss_frames = 0;
        self.dismiss_deleted = false;
        self.dismiss_gone_streak = 0;
        self.op = PetOp::Dismissing;
        self.set_prompt_clear(host);
        // No RosterState::Dismissed write here: Fallen cleanup is finalised by `die()`, and
        // user dismiss is a release transaction (D2), never this delete path.
        self.set_wait_status();
        self.status_toast(host);
        logf!("pet dismiss: armed — delete deferred {} frame(s)", K_DISMISS_DELETE_DELAY_FRAMES);
    }
    /// Forgets the stowed companion, deleting its ped when it still exists.
    fn drop_stowed(&mut self, host: &mut dyn Host, why: &str) {
        let ped = self.stowed;
        self.stowed = Ped::default();
        if !ped.valid() {
            return;
        }
        let exists = host.does_exist(ped);
        logf!(
            "pet stow: dropping a={:016X} b={:016X} ({}, exists={})",
            ped.a,
            ped.b,
            why,
            exists as i32
        );
        if exists {
            host.delete_entity(ped);
        }
    }

    /// Brings the stowed companion back at the player's side without spawning a new ped, so the
    /// outfit it already wears (and any outfit the model request cannot put back) stays put.
    fn recall_stowed(&mut self, host: &mut dyn Host) {
        let ped = self.stowed;
        let player = host.player_ped();
        if !player.valid() {
            logf!("summon: player ped invalid");
            self.st.status = tr(self.lang(), "status_spawn_fail").to_string();
            return;
        }
        self.stowed = Ped::default();
        let breed = self.breed();
        logf!(
            "pet recall: reuse stowed a={:016X} b={:016X} breed={} model=0x{:016X}",
            ped.a,
            ped.b,
            breed.id,
            breed.hash64
        );
        self.reset_look_state();
        self.bind_active_ped(ped);
        self.restore_pet_visibility(host);
        self.spawn_pos = host.offset_from(player, Vector3::make(0.0, 2.0, 0.0));
        self.spawn_heading = host.heading(player);
        host.set_coords(ped, self.spawn_pos, false);
        host.set_heading(ped, self.spawn_heading);
        host.clear_tasks(ped, false);
        self.home_declined = false;
        self.home_roam = false;
        self.st.downed_until = 0;
        self.arm_ready(host, ped);
        logf!("pet recall: {} back at a={:016X} b={:016X}", breed.id, ped.a, ped.b);
    }

    // -----------------------------------------------------------------------
    // Teleport
    // -----------------------------------------------------------------------

    fn tick_teleport(&mut self, host: &mut dyn Host) {
        if self.sniffing {
            return;
        }
        if !self.alive(host)
            || self.st.carried
            || self.st.in_vehicle
            || self.st.veh_hitch
            || self.st.veh_escort
        {
            return;
        }
        if self.st.mode == Mode::EnteringVehicle
            || self.st.mode == Mode::Vehicle
            || self.st.mode == Mode::Carried
            || matches!(self.st.mode, Mode::Downed | Mode::Dead | Mode::Lost | Mode::Waiting)
        {
            return;
        }
        if self.st.mode == Mode::Spawning || self.st.mode == Mode::Dismissed || self.st.mode == Mode::Attacking {
            return;
        }
        if self.st.mode == Mode::Roaming {
            self.st.far_since = 0;
            return;
        }
        let player = host.player_ped();
        if !player.valid() {
            return;
        }
        if host.in_any_vehicle(player) && self.species() != Species::Alligator {
            return;
        }
        let a = host.coords(player);
        let b = host.coords(self.st.ped);
        let d = dist3(a, b);
        let now = host.now_ms();
        if d > self.teleport_distance {
            if self.st.far_since == 0 {
                self.st.far_since = now;
            }
            let due = d > self.teleport_distance * 1.5 || (now - self.st.far_since > K_FAR_STUCK_MS);
            if !due {
                return;
            }
            if now - self.st.last_teleport < 2000 {
                return;
            }
            let dest = host.offset_from(player, Vector3::make(0.0, -2.5, 0.0));
            let got_safe = host.get_safe_coord(dest, true, 16);
            let mut safe = got_safe.unwrap_or(dest);
            if let Some(gz) = host.get_ground_z(Vector3::make(safe.x, safe.y, safe.z + 5.0)) {
                safe.z = gz + 0.1;
            }
            logf!(
                "pet teleport: dist={:.1} threshold={:.1} -> ({:.2},{:.2},{:.2}) safe={}",
                d,
                self.teleport_distance,
                safe.x,
                safe.y,
                safe.z,
                got_safe.is_some() as i32
            );
            let ped = self.st.ped;
            host.clear_tasks(ped, true);
            host.set_coords(ped, safe, false);
            let h = host.heading(player);
            host.set_heading(ped, h);
            host.request_collision_at_coord(safe);
            self.st.last_teleport = now;
            self.st.far_since = 0;
            self.st.status = tr(self.lang(), "status_teleported").to_string();
            self.status_toast(host);
            self.apply_follow(host);
        } else {
            self.st.far_since = 0;
        }
    }

    // -----------------------------------------------------------------------
    // Bonding, adoption, roster, downed / revive (design 2)
    // -----------------------------------------------------------------------

    fn effective_invincible(&self) -> bool {
        self.settings.invincible || self.cfg.invincible_dog
    }

    fn display_name(&self) -> String {
        self.name().to_string()
    }

    fn set_prompt_clear(&mut self, host: &mut dyn Host) {
        self.st.prompt = None;
        if self.prompt_shown {
            self.prompt_shown = false;
            host.set_prompt(None);
        }
    }

    fn publish_prompt(&mut self, host: &mut dyn Host, prompt: PromptSpec) {
        if self.st.prompt.as_ref() != Some(&prompt) {
            host.set_prompt(Some(&prompt));
            self.prompt_shown = true;
            self.st.prompt = Some(prompt);
        }
    }

    /// Player can hold the interact key: on foot and not aiming / attacking.
    fn player_can_interact(&mut self, host: &mut dyn Host) -> bool {
        let player = host.player_ped();
        if !player.valid() || !host.does_exist(player) || host.is_dead(player) {
            return false;
        }
        if host.in_any_vehicle(player) {
            return false;
        }
        let idx = host.player_index();
        if host.free_aiming(idx) {
            return false;
        }
        true
    }

    fn tut_bit(&self, bit: u32) -> bool {
        self.settings
            .tut_flags
            .trim()
            .parse::<u32>()
            .map(|v| v & bit != 0)
            .unwrap_or(false)
    }

    fn set_tut_bit(&mut self, bit: u32) {
        let cur = self.settings.tut_flags.trim().parse::<u32>().unwrap_or(0);
        self.settings.tut_flags = (cur | bit).to_string();
        self.dirty = true;
    }

    fn toast_tutorial(&mut self, host: &mut dyn Host, bit: u32, key: &str) {
        if self.tut_bit(bit) {
            return;
        }
        self.set_tut_bit(bit);
        let text = tr(self.lang(), key).to_string();
        self.toast(host, &text);
    }


    /// i18n key of the current seat choice.
    pub fn seat_key(&self) -> &'static str {
        if self.st.seat_kind != SeatKind::Auto {
            return match self.st.seat_kind {
                SeatKind::Front => "seat_front",
                SeatKind::Back => "seat_back",
                SeatKind::Bed => "seat_bed",
                SeatKind::Deck => "seat_deck",
                SeatKind::None => "seat_none",
                SeatKind::Auto => "seat_auto",
            };
        }
        if !self.settings.seat_auto {
            match SeatKind::from_legacy(self.settings.seat) {
                SeatKind::Front => return "seat_front",
                SeatKind::Back => return "seat_back",
                SeatKind::Bed => return "seat_bed",
                _ => {}
            }
        }
        "seat_auto"
    }

    /// Cycles the seat preference: Auto -> Front -> Back -> Bed -> Auto.
    pub fn seat_step(&mut self, dir: i32) {
        let cur = if self.settings.seat_auto { -1 } else { self.settings.seat };
        let step = if dir < 0 { -1 } else { 1 };
        let mut next = cur + step;
        if next > 2 {
            next = -1;
        } else if next < -1 {
            next = 2;
        }
        // Deck/None are positional (boat deck), not a legible seat choice: keep the live seat
        // kind so the row keeps showing where the pet actually is, and save the preference.
        let riding_cargo = self.st.veh_hitch && matches!(self.st.seat_kind, SeatKind::Deck | SeatKind::None);
        if next < 0 {
            self.settings.seat_auto = true;
            self.settings.seat = 0;
            if !riding_cargo {
                self.st.seat_kind = SeatKind::Auto;
            }
        } else {
            self.settings.seat_auto = false;
            self.settings.seat = next;
            if !riding_cargo {
                self.st.seat_kind = SeatKind::from_legacy(next);
            }
        }
        self.dirty = true;
    }

    // -----------------------------------------------------------------------
    // Real follow (design 4)
    // -----------------------------------------------------------------------

    fn follow_rate(&mut self, host: &mut dyn Host, base: f32) -> f32 {
        let mut r = base;
        if self.settings.hunger < 30.0 {
            r *= 0.85;
        }
        let ped = self.st.ped;
        let max = host.get_entity_max_health(ped);
        let hp = host.get_entity_health(ped);
        if max > 0 && hp * 10 < max * 3 && r > 1.2 {
            r = 1.2;
        }
        let player = host.player_ped();
        let v = host.entity_velocity(player);
        let speed = (v.x * v.x + v.y * v.y + v.z * v.z).sqrt();
        if speed > 3.0 && r < 1.5 {
            r += 0.15;
        }
        r.clamp(0.5, 2.0)
    }

    fn reissue_follow_task(&mut self, host: &mut dyn Host, d: f32) {
        let now = host.now_ms();
        let ped = self.st.ped;
        let player = host.player_ped();
        let walk = self.cfg.follow_walk_distance;
        let run = self.cfg.follow_run_distance;
        if d > run {
            host.task_go_to_entity(ped, player, 3.0, 3.0);
            self.follow_reissue_at = now + K_FOLLOW_REISSUE_RUN_MS;
        } else if d > walk {
            host.task_go_to_entity(ped, player, 3.0, 1.5);
            self.follow_reissue_at = now + K_FOLLOW_REISSUE_FAST_MS;
        } else {
            host.task_follow(ped, player);
            self.follow_reissue_at = now + K_FOLLOW_REISSUE_SLOW_MS;
        }
    }

    fn wait_outside_interior(&mut self, host: &mut dyn Host, now: u64) {
        let ped = self.st.ped;
        if self.st.follow_state != FollowState::WaitingInterior {
            logf!("follow: waiting at the door (interiors differ)");
            self.st.follow_state = FollowState::WaitingInterior;
            self.waiting_door_at = now;
            self.st.stuck_count = 0;
            self.stuck_at = 0;
            self.follow_reissue_at = 0;
            let nm = self.display_name();
            let text = fmt_args(tr(self.lang(), "wait_outside_fmt"), &[&nm]);
            self.toast(host, &text);
            if self.alive(host) {
                host.clear_tasks(ped, false);
                host.task_stand(ped, -1);
            }
        }
        self.st.mode = Mode::Waiting;
        self.st.status = tr(self.lang(), "status_waiting_door").to_string();
    }

    fn enter_lost(&mut self, host: &mut dyn Host, _now: u64, why: &str) {
        if self.st.follow_state == FollowState::Lost {
            self.st.mode = Mode::Lost;
            return;
        }
        logf!("follow: lost ({})", why);
        let ped = self.st.ped;
        host.clear_tasks(ped, false);
        host.task_stand(ped, -1);
        self.st.follow_state = FollowState::Lost;
        self.st.mode = Mode::Lost;
        self.st.status = tr(self.lang(), "status_lost").to_string();
        self.follow_band = 4;
        self.follow_cand = 4;
        self.follow_reissue_at = 0;
        let pl = host.player_ped();
        let pp = host.coords(pl);
        self.stuck_player_at = pp;
        let nm = self.display_name();
        let text = fmt_args(tr(self.lang(), "lost_waiting_fmt"), &[&nm]);
        self.toast(host, &text);
    }

    fn resume_follow(&mut self, host: &mut dyn Host, now: u64) {
        self.st.follow_state = FollowState::Following;
        self.st.mode = Mode::Following;
        self.st.status = tr(self.lang(), "status_following").to_string();
        self.follow_band = -1;
        self.follow_cand = -1;
        self.follow_band_since = 0;
        self.follow_reissue_at = 0;
        self.st.stuck_count = 0;
        self.stuck_at = 0;
        self.st.last_progress_ms = now;
        self.st.last_pos = host.coords(self.st.ped);
        self.st.last_follow = now;
        let ped = self.st.ped;
        let player = host.player_ped();
        host.clear_tasks(ped, false);
        host.task_follow(ped, player);
        let rate = self.follow_rate(host, 1.05);
        host.set_move_rate(ped, rate);
    }

    fn tick_follow_stuck(&mut self, host: &mut dyn Host, now: u64, d: f32) {
        if self.stuck_at == 0 {
            self.stuck_at = now;
            self.st.last_progress_ms = now;
            self.st.last_pos = host.coords(self.st.ped);
            let pl = host.player_ped();
            self.stuck_player_at = host.coords(pl);
            return;
        }
        if now.saturating_sub(self.stuck_at) < 500 {
            return;
        }
        self.stuck_at = now;
        let ped = self.st.ped;
        let pos = host.coords(ped);
        let pl = host.player_ped();
        let pp = host.coords(pl);
        let moved = dist3(pos, self.st.last_pos);
        let d0 = dist3(self.st.last_pos, self.stuck_player_at);
        let improved = d0 - d >= K_FOLLOW_STUCK_PROGRESS;
        if moved >= K_FOLLOW_STUCK_MOVE || improved {
            self.st.last_pos = pos;
            self.stuck_player_at = pp;
            self.st.last_progress_ms = now;
            self.st.stuck_count = 0;
            return;
        }
        if now.saturating_sub(self.st.last_progress_ms) < self.cfg.stuck_ms as u64 {
            return;
        }
        self.st.last_progress_ms = now;
        self.stuck_player_at = pp;
        self.st.stuck_count = self.st.stuck_count.saturating_add(1);
        let count = self.st.stuck_count;
        logf!("follow: stuck ({}) d={:.1}", count, d);
        match count {
            1 => {
                host.clear_tasks(ped, false);
                self.reissue_follow_task(host, d);
            }
            2 => {
                let player = host.player_ped();
                let off = host.offset_from(player, Vector3::make(0.0, 2.0, 0.0));
                host.clear_tasks(ped, false);
                host.task_go_to_coord(ped, off, 2.0);
                self.follow_reissue_at = now + K_FOLLOW_REISSUE_FAST_MS;
                self.follow_band = 2;
                self.st.follow_state = FollowState::Catching;
            }
            _ => {
                let player = host.player_ped();
                host.clear_tasks(ped, false);
                host.task_go_to_entity(ped, player, 3.0, 2.0);
                self.follow_reissue_at = now + K_FOLLOW_REISSUE_RUN_MS;
                let nm = self.display_name();
                let text = fmt_args(tr(self.lang(), "follow_failed_fmt"), &[&nm]);
                self.toast(host, &text);
                self.enter_lost(host, now, "stuck");
                self.st.stuck_count = 4;
            }
        }
    }

    fn tick_follow(&mut self, host: &mut dyn Host, now: u64) {
        if !self.cfg.real_follow {
            return;
        }
        if !self.alive(host)
            || self.st.carried
            || self.st.in_vehicle
            || self.st.veh_hitch
            || self.st.veh_escort
            || self.veh_leave_stage > 0
        {
            return;
        }
        match self.st.mode {
            Mode::Vehicle
            | Mode::EnteringVehicle
            | Mode::Carried
            | Mode::Spawning
            | Mode::Dismissed
            | Mode::Attacking
            | Mode::Roaming
            | Mode::Staying
            | Mode::Downed
            | Mode::Dead => return,
            _ => {}
        }
        if self.sniffing {
            return;
        }
        let player = host.player_ped();
        if !player.valid() || host.in_any_vehicle(player) {
            return;
        }
        let ped = self.st.ped;
        let pos = host.coords(ped);
        let ppos = host.coords(player);
        let d = dist3(ppos, pos);

        // Interiors: wait at the door unless allowed inside.
        if !self.cfg.allow_entering_interiors {
            let pi = host.interior_of(player);
            let ci = host.interior_of(ped);
            if pi != ci {
                self.wait_outside_interior(host, now);
                return;
            }
        }
        if self.st.follow_state == FollowState::WaitingInterior {
            self.resume_follow(host, now);
            return;
        }

        // Lost: wait for the player to come close, whistle (cmd_come) or move away after a stuck.
        if self.st.follow_state == FollowState::Lost || self.st.mode == Mode::Lost {
            let player_moved = self.st.stuck_count >= 4
                && dist3(ppos, self.stuck_player_at) > 1.0;
            if d <= self.cfg.follow_walk_distance || player_moved {
                self.resume_follow(host, now);
            } else {
                self.st.mode = Mode::Lost;
            }
            return;
        }

        let pv = host.entity_velocity(player);
        let player_speed = (pv.x * pv.x + pv.y * pv.y + pv.z * pv.z).sqrt();
        let stop = self.cfg.follow_stop_distance.max(0.5);
        let walk = self.cfg.follow_walk_distance.max(stop);
        let run = self.cfg.follow_run_distance.max(walk);
        let lose = self.cfg.follow_lose_distance.max(run);
        let cand: i32 = if d > lose || d > K_FOLLOW_MAX_CP {
            4
        } else if d <= stop {
            if player_speed < 0.5 {
                0
            } else {
                1
            }
        } else if d <= walk {
            1
        } else if d <= run {
            2
        } else {
            3
        };
        if self.follow_band < 0 {
            self.follow_band = cand;
            self.follow_cand = cand;
            self.follow_band_since = now;
            self.follow_reissue_at = 0;
        } else if cand != self.follow_cand {
            self.follow_cand = cand;
            self.follow_band_since = now;
        }
        if cand != self.follow_band {
            let hyst = if cand == 4 || self.follow_band == 4 { 0 } else { K_FOLLOW_HYSTERESIS_MS };
            if now.saturating_sub(self.follow_band_since) >= hyst {
                self.follow_band = cand;
                self.follow_reissue_at = 0;
            }
        }
        let reissue_due = self.follow_reissue_at == 0 || now >= self.follow_reissue_at;
        match self.follow_band {
            0 => {
                if self.st.follow_state != FollowState::Stand || reissue_due {
                    self.st.follow_state = FollowState::Stand;
                    self.st.mode = Mode::Following;
                    host.clear_tasks(ped, false);
                    host.task_stand(ped, 1500);
                    self.follow_reissue_at = now + 1500;
                }
            }
            1 => {
                if self.st.follow_state != FollowState::Following || reissue_due {
                    self.st.follow_state = FollowState::Following;
                    self.st.mode = Mode::Following;
                    self.st.status = tr(self.lang(), "status_following").to_string();
                    host.clear_tasks(ped, false);
                    host.task_follow(ped, player);
                    let rate = self.follow_rate(host, 1.05);
                    host.set_move_rate(ped, rate);
                    self.st.last_follow = now;
                    self.follow_reissue_at = now + K_FOLLOW_REISSUE_SLOW_MS;
                    self.st.stuck_count = 0;
                }
            }
            2 => {
                if self.st.follow_state != FollowState::Catching || reissue_due {
                    self.st.follow_state = FollowState::Catching;
                    self.st.mode = Mode::Following;
                    self.st.status = tr(self.lang(), "status_following").to_string();
                    host.clear_tasks(ped, false);
                    host.task_go_to_entity(ped, player, 3.0, 1.5);
                    let base = 1.0 + ((d - walk) / 10.0).clamp(0.0, 1.0) * 0.5;
                    let rate = self.follow_rate(host, base);
                    host.set_move_rate(ped, rate);
                    self.follow_reissue_at = now + K_FOLLOW_REISSUE_FAST_MS;
                }
            }
            3 => {
                if self.st.follow_state != FollowState::Catching || reissue_due {
                    self.st.follow_state = FollowState::Catching;
                    self.st.mode = Mode::Following;
                    self.st.status = tr(self.lang(), "status_following").to_string();
                    host.clear_tasks(ped, false);
                    host.task_go_to_entity(ped, player, 3.0, 3.0);
                    let base = 1.5 + ((d - run) / (lose - run).max(1.0)).clamp(0.0, 1.0) * 0.5;
                    let rate = self.follow_rate(host, base);
                    host.set_move_rate(ped, rate);
                    self.follow_reissue_at = now + K_FOLLOW_REISSUE_RUN_MS;
                }
            }
            _ => {
                self.enter_lost(host, now, "far");
                return;
            }
        }
        if matches!(self.follow_band, 1 | 2 | 3) && d > stop + 1.0 {
            self.tick_follow_stuck(host, now, d);
        } else {
            self.stuck_at = 0;
            self.st.stuck_count = 0;
            self.st.last_progress_ms = now;
            self.st.last_pos = host.coords(ped);
            self.stuck_player_at = host.coords(player);
        }
    }

    // -----------------------------------------------------------------------
    // Carry / spawn
    // -----------------------------------------------------------------------

    fn try_hold_anim(&mut self, host: &mut dyn Host) {
        if self.hold_dict_tried {
            return;
        }
        self.hold_dict_tried = true;
        let dict = "amb@code_human_wander_idles_fat@male@idle_a";
        self.hold_dict = host.joaat(dict) as i32;
        host.request_anim_dict(self.hold_dict);
        let loaded = host.has_anim_dict_loaded(self.hold_dict);
        logf!(
            "pet carry: REQUEST_ANIM_DICT hash=0x{:08X} loaded={} — playback skipped (no TASK_PLAY_ANIM)",
            self.hold_dict as u32,
            loaded as i32
        );
        if loaded {
            host.remove_anim_dict(self.hold_dict);
        }
    }

    fn start_carry(&mut self, host: &mut dyn Host) {
        if !self.alive(host) {
            return;
        }
        let breed = self.breed();
        if self.st.in_vehicle
            || self.st.mode == Mode::EnteringVehicle
            || self.st.veh_hitch
            || self.st.veh_escort
        {
            logf!("pet carry: blocked — in vehicle");
            return;
        }
        self.clear_attack_state(host);
        let player = host.player_ped();
        let mut bone = host.ped_bone_index(player, K_BONE_SPINE3);
        if bone <= 0 {
            bone = host.ped_bone_index(player, K_BONE_RHAND);
        }
        let mut sx = 0.15f32;
        let mut sy = 0.25f32;
        let mut sz = 0.15f32;
        if breed.species == Species::Alligator {
            sx = 0.42;
            sy = 0.55;
            sz = 0.28;
        } else if breed.size != PetSize::Small {
            sx = 0.28;
            sy = 0.40;
            sz = 0.22;
        }
        logf!(
            "pet carry: attach bone_index={} breed={} size={} offset=({:.2},{:.2},{:.2})",
            bone,
            breed.id,
            if breed.size == PetSize::Small { "small" } else { "large" },
            sx,
            sy,
            sz
        );
        let ped = self.st.ped;
        host.clear_tasks(ped, true);
        host.set_blocking(ped, true);
        host.set_can_ragdoll(ped, false);
        host.set_collision(ped, false, true);
        host.set_no_collision_entity(ped, player, false);
        host.attach_to_entity(
            ped,
            player,
            bone,
            Vector3::make(sx, sy, sz),
            Vector3::make(0.0, 90.0, 0.0),
            true,
            false,
            true,
        );
        host.freeze_position(ped, true);
        self.try_hold_anim(host);
        self.st.carried = true;
        self.st.mode = Mode::Carried;
        self.st.status = tr(self.lang(), "status_carried").to_string();
        self.status_toast(host);
        logf!("pet carry: ON attached={}", host.is_attached(self.st.ped) as i32);
    }

    fn finish_spawn_ok(&mut self, host: &mut dyn Host, ped: Ped) {
        self.reset_look_state();
        self.home_declined = false;
        self.home_roam = false;
        if self.st.ped.valid() && !same_entity(self.st.ped, ped) {
            logf!(
                "spawn: unexpected leftover a={:016X} b={:016X} while adopting a={:016X} b={:016X} — orphan",
                self.st.ped.a,
                self.st.ped.b,
                ped.a,
                ped.b
            );
            let old = self.st.ped;
            self.orphan_push(host, old);
            self.clear_pet_runtime_refs(host, "spawn leftover");
            self.st.ped = Ped::default();
        }
        if !ped.valid() {
            logf!("spawn: finish_spawn_ok refused — invalid ped handle");
            self.op = PetOp::Cooldown;
            self.cooldown_until = host.now_ms() + K_OP_COOLDOWN_MS;
            self.st.mode = Mode::Dismissed;
            self.set_wait_status();
            return;
        }
        if !host.does_exist(ped) {
            logf!(
                "spawn: finish_spawn_ok refused — DOES_ENTITY_EXIST=0 a={:016X} b={:016X}",
                ped.a,
                ped.b
            );
            self.op = PetOp::Cooldown;
            self.cooldown_until = host.now_ms() + K_OP_COOLDOWN_MS;
            self.st.mode = Mode::Dismissed;
            self.st.status = tr(self.lang(), "status_spawn_fail").to_string();
            return;
        }
        self.bind_active_ped(ped);
        self.arm_ready(host, ped);
    }

    /// Takes `ped` as the live companion and syncs the roster/bond state to the settings.
    fn bind_active_ped(&mut self, ped: Ped) {
        self.st.ped = ped;
        self.st.carried = false;
        self.st.in_vehicle = false;
        self.st.bond_level = self.settings.bond_level.clamp(0, 3) as u8;
        self.st.bond_xp = self.settings.bond_xp.max(0) as u8;
        self.st.adopted = self.settings.adopted;
        if self.roster.is_empty() {
            self.roster = Roster::from_legacy(&self.settings, self.cfg.max_bonded.max(1) as usize);
        }
        if self.st.uid.is_empty() {
            if let Some(active) = self.roster.active() {
                self.st.uid = active.uid.clone();
            }
        }
        if !self.st.uid.is_empty() {
            self.roster.set_active(&self.st.uid);
        }
        self.settings.active_uid = self.st.uid.clone();
    }

    /// Shared tail of a summon: marks the ped as the mission companion, befriends it, sets the
    /// Ready op and starts following.
    fn arm_ready(&mut self, host: &mut dyn Host, ped: Ped) {
        host.set_mission(ped);
        host.set_blocking(ped, true);
        self.befriend_owner(host, ped);
        self.restore_safe_combat_defaults(host, ped);
        if self.effective_invincible() {
            host.set_invincible(ped, true);
        }
        if self.settings.blip {
            self.st.blip = host.blip_add(ped);
        }
        self.st.mode = Mode::Following;
        self.op = PetOp::Ready;
        self.ready_at = host.now_ms();
        let text = if self.want_human {
            tr(self.lang(), "test_spawned").to_string()
        } else {
            let nm = self.name().to_string();
            fmt_args(tr(self.lang(), "summoned_fmt"), &[&nm])
        };
        self.st.status = text;
        let st = self.st.status.clone();
        self.toast(host, &st);
        self.want_human = false;
        self.fallback_idx = -1;
        self.apply_follow(host);
        self.sync_active_roster();
        self.ensure_companion_state();
        logf!(
            "pet op -> Ready (dismiss locked {} ms) a={:016X} b={:016X}",
            K_OP_COOLDOWN_MS,
            ped.a,
            ped.b
        );
    }

    fn queue_model(&mut self, host: &mut dyn Host, key: u64, label: &str, kind: SpawnKind) -> bool {
        logf!("pet spawn queue model=0x{:016X} label={} kind={}", key, label, kind as i32);
        host.spawn_request(key, self.spawn_pos, self.spawn_heading, kind, label)
    }

    fn try_next_fallback(&mut self, host: &mut dyn Host) -> bool {
        self.fallback_idx += 1;
        if self.fallback_idx < 0 {
            self.fallback_idx = 0;
        }
        if self.want_human {
            if self.fallback_idx == 0 {
                logf!("pet spawn trying human fallback ambient_femalebody");
                self.st.status = tr(self.lang(), "status_spawning").to_string();
                return self.queue_model(host, MODEL_AMBIENT_FEMALEBODY, "ambient_femalebody", SpawnKind::HumanTest);
            }
            return false;
        }
        while (self.fallback_idx as usize) < K_DOG_FALLBACKS.len() {
            let i = self.fallback_idx as usize;
            let key = K_DOG_FALLBACKS[i];
            let lab = K_DOG_FALLBACK_LABELS[i];
            let breed = self.breed();
            if key == breed.hash64 {
                self.fallback_idx += 1;
                continue;
            }
            logf!("pet spawn trying fallback[{}]={}", self.fallback_idx, lab);
            self.st.status = tr(self.lang(), "status_spawning").to_string();
            return self.queue_model(host, key, lab, SpawnKind::Pet);
        }
        false
    }
}

impl Pet {
    // -----------------------------------------------------------------------
    // Public state / init / settings
    // -----------------------------------------------------------------------

    /// `pet_set_data_dir`.
    pub fn set_data_dir(&mut self, dir: Option<PathBuf>) {
        let had = self.data_dir.is_some();
        self.data_dir = dir;
        if self.data_dir.is_some() && !had {
            self.load_bonding();
            self.ensure_companion_state();
        }
    }

    /// `pet_save_now`.
    pub fn save_now(&mut self) {
        let Some(dir) = self.data_dir.clone() else {
            self.dirty = true;
            logf!("settings save deferred — data dir not set");
            return;
        };
        let _ = settings_save_active_view(&dir, &self.settings);
        self.sync_active_roster();
        let file = BondingFile { tuning: self.bond_cfg, roster: self.roster.clone() };
        let path = crate::bonding::bonding_path(&dir);
        let rendered = crate::features::r#trait::preserve_traits(&path, &file.render());
        if !crate::persist::write_atomic(&path, &rendered) {
            logf!("bonding: save failed");
        }
        self.dirty = false;
        logf!(
            "settings saved immediately lang={} breed={}",
            self.settings.lang,
            self.settings.breed_id
        );
    }

    // -----------------------------------------------------------------------
    // Companion loop runtime wiring (§4 F1-F7, §5.4)
    // -----------------------------------------------------------------------

    /// Active archive entry overlaid with the live bond/needs state; `None` without a roster pet.
    fn companion_archive(&self) -> Option<crate::bonding::BondedPet> {
        let uid = if self.st.uid.is_empty() {
            self.roster.active_uid.as_str()
        } else {
            self.st.uid.as_str()
        };
        let mut pet = self.roster.find(uid).cloned()?;
        pet.bond_level = self.st.bond_level.min(3);
        pet.bond_xp = self.st.bond_xp;
        pet.hunger = self.settings.hunger;
        pet.affection = self.settings.affection;
        Some(pet)
    }

    /// Initialize / refresh the runtime companion profile from `bonding.dat` (F1 trait persistence).
    fn ensure_companion_state(&mut self) {
        let Some(archive) = self.companion_archive() else {
            return;
        };
        let same_uid = self.companion.as_ref().is_some_and(|c| c.uid == archive.uid);
        if same_uid {
            return;
        }
        let path = self.data_dir.as_ref().map(|d| crate::bonding::bonding_path(d));
        let state = crate::features::companion::CompanionState::from_pet_in(&archive, path.as_deref());
        logf!(
            "companion: profile ready uid={} trait={} mood={}",
            archive.uid,
            state.trait_type.key(),
            state.mood.key()
        );
        self.companion = Some(state);
    }

    /// F5: react to real world-state transitions under the capability matrix. Without a verified
    /// native playback receipt the reaction logs `anim_unverified` and never grants XP.
    fn tick_companion_scene(&mut self, host: &mut dyn Host) {
        let player = host.player_ped();
        if !player.valid() {
            return;
        }
        let in_vehicle = host.in_any_vehicle(player);
        let interior = host.interior_of(player);
        let scene = if in_vehicle && !self.companion_player_in_vehicle {
            Some(crate::features::companion::SceneEvent::EnterVehicle)
        } else if !in_vehicle && self.companion_player_in_vehicle {
            Some(crate::features::companion::SceneEvent::ExitVehicle)
        } else if interior != 0 && self.companion_interior == 0 {
            Some(crate::features::companion::SceneEvent::EnterInterior)
        } else {
            None
        };
        self.companion_player_in_vehicle = in_vehicle;
        self.companion_interior = interior;
        let Some(scene) = scene else { return };

        self.ensure_companion_state();
        let Some(archive) = self.companion_archive() else { return };
        let species = self.capability_species_key().to_owned();
        let Some(companion) = self.companion.as_mut() else { return };
        let caps = crate::state::active_capabilities();
        let catalog = crate::features::assets::AssetCatalog::load_embedded();
        let constraints = crate::features::r#trait::ManifestConstraints::from_embedded();
        let tuning = crate::features::r#trait::CompanionTuning::from_embedded();
        let reaction = crate::features::companion::react_to_scene(
            &caps,
            &catalog,
            &catalog,
            &constraints,
            &species,
            scene,
            companion.trait_type,
            companion.mood,
            &tuning,
            false,
        );
        for line in &reaction.logs {
            logf!("{line}");
        }
        let feedback = companion.on_scene_with_pet(&archive, &reaction);
        logf!("{}", feedback.log);
    }

    /// §5.4: enter a declarative `PlaySession` from an existing play / sit / chase trigger.
    fn begin_companion_play(&mut self, kind: crate::features::play::PlayKind) {
        let catalog = crate::features::assets::AssetCatalog::load_embedded();
        let constraints = crate::features::r#trait::ManifestConstraints::from_embedded();
        let play_catalog = crate::features::play::PlayCatalog::load(&catalog, &constraints);
        self.begin_companion_play_with(kind, &play_catalog);
    }

    fn begin_companion_play_with(
        &mut self,
        kind: crate::features::play::PlayKind,
        play_catalog: &crate::features::play::PlayCatalog,
    ) {
        self.ensure_companion_state();
        let Some(companion) = self.companion.as_ref() else { return };
        let caps = crate::state::active_capabilities();
        match crate::features::play::PlaySession::begin(
            self.capability_species_key(),
            kind,
            companion.trait_type,
            companion.mood,
            self.script_ms,
            &play_catalog,
            &caps,
        ) {
            Ok(session) => {
                for line in &session.logs {
                    logf!("{line}");
                }
                self.companion_play = Some(session);
                self.companion_play_at = 0;
            }
            Err(crate::features::play::PlayError::CapabilityDenied(line)) => logf!("{line}"),
            Err(crate::features::play::PlayError::NoAnim { kind }) => {
                logf!("play: begin refused reason=no_anim kind={kind}");
            }
            Err(err) => logf!("play: begin refused reason={err:?}"),
        }
    }

    /// §5.4: resolve the animation receipt and write back `bond_xp` / `affection` only on `ok=1`.
    fn tick_companion_play(&mut self, host: &mut dyn Host, now: u64) {
        let Some(mut session) = self.companion_play.clone() else { return };
        if self.companion_play_at == 0 {
            self.companion_play_at = now;
        }
        let duration = (session.option.duration_ms.max(0) as u64).min(u32::MAX as u64);
        if now.saturating_sub(self.companion_play_at) < duration {
            return;
        }
        self.companion_play = None;
        self.companion_play_at = 0;
        // Real receipt gate: signed manifest verification plus a fault-free native window.
        let ok = session.option.t3_verified
            && session.option.t4_verified
            && host.native_last_fault() == 0;
        let outcome = session.anim(ok);
        for line in &outcome.logs {
            logf!("{line}");
        }
        if outcome.fallback_follow {
            self.apply_follow(host);
        }
        if outcome.reward.is_none() {
            return;
        }

        self.ensure_companion_state();
        let Some(mut archive) = self.companion_archive() else { return };
        let tuning = crate::features::r#trait::CompanionTuning::from_embedded();
        let mut needs = self.companion.as_ref().map(|c| c.needs.clone())
            .unwrap_or_else(|| crate::features::mood::Needs::from_pet(&archive));
        let award = session.apply_reward(&mut archive, &mut needs, &tuning);
        self.st.bond_level = archive.bond_level.min(3);
        self.st.bond_xp = archive.bond_xp;
        self.settings.bond_level = self.st.bond_level as i32;
        self.settings.bond_xp = self.st.bond_xp as i32;
        self.settings.hunger = archive.hunger;
        self.settings.affection = archive.affection;
        let mut feedback_line = None;
        if let Some(companion) = self.companion.as_mut() {
            companion.mood = needs.mood(&tuning);
            companion.needs = needs;
            if let Some(award) = award {
                if let Some(fb) = companion.on_bond_award(&archive, &award) {
                    feedback_line = Some(fb.log);
                    if award.leveled_up {
                        logf!("{}", crate::features::companion::log_bond_up(
                            &archive.uid, &archive.name, award.level_after));
                    }
                }
            }
        }
        if let Some(line) = feedback_line {
            logf!("{line}");
        }
        if self.data_dir.is_some() {
            self.save_now();
        }
    }

    /// `pet_apply_config`.
    pub fn apply_config(&mut self, host: &mut dyn Host, cfg: &Config) {
        self.cfg = cfg.clone();
        self.roster.max = cfg.max_bonded.max(1) as usize;
        self.teleport_distance = cfg.teleport_distance;
        self.roam_radius = cfg.roam_radius;
        self.roam_wait_s = cfg.roam_wait_s;
        host.set_hud_enabled(cfg.show_hud && self.settings.hud);
        logf!(
            "pet config: TeleportDistance={:.1} ShowHud={} settings.hud={} AttackLethal={} AttackDps={:.1} VehSeatOffset=({:.2},{:.2},{:.2})",
            self.teleport_distance,
            cfg.show_hud as i32,
            self.settings.hud as i32,
            cfg.attack_lethal as i32,
            cfg.attack_dps,
            cfg.veh_seat_offset_x,
            cfg.veh_seat_offset_y,
            cfg.veh_seat_offset_z
        );
    }

    /// `pet_init`.
    pub fn init(&mut self, host: &mut dyn Host, st: PetState, s: Settings) {
        self.settings = s;
        self.st = st;
        let sp = self.settings.species_enum();
        let list = breeds_for(sp);
        for (i, b) in list.iter().enumerate() {
            if b.id == self.settings.breed_id {
                self.st.breed_idx = i;
            }
        }
        let names = name_presets(self.settings.lang_enum());
        for (i, n) in names.iter().enumerate() {
            if *n == self.settings.name {
                self.st.name_idx = i;
            }
        }
        logf!(
            "pet_init applied lang={} species={} breed={} name={}",
            self.settings.lang,
            self.settings.species,
            self.settings.breed_id,
            self.settings.name
        );
        if self.cfg.show_hud && !self.settings.hud {
            logf!("hud: enabling — ShowHud=1 overrides pets.json hud=false");
            self.settings.hud = true;
            self.dirty = true;
        }
        host.set_hud_enabled(self.cfg.show_hud && self.settings.hud);
        self.st.bond_level = self.settings.bond_level.clamp(0, 3) as u8;
        self.st.bond_xp = self.settings.bond_xp.max(0) as u8;
        self.st.adopted = self.settings.adopted;
        if self.st.uid.is_empty() {
            self.st.uid = self.settings.active_uid.clone();
        }
        self.load_bonding();
        self.sync_language_from_ini();
        if let Some(p) = self.roster.active().cloned() {
            if !p.name.is_empty() {
                self.settings.name = p.name;
            }
        }
        self.ensure_companion_state();
    }

    /// `pet_cycle_breed`.
    pub fn cycle_breed(&mut self, dir: i32) {
        if self.ops_locked() {
            logf!("breed change ignored — pet op locked (op={})", self.op as i32);
            self.set_wait_status();
            return;
        }
        let sp = self.settings.species_enum();
        if !breed_next_available(sp, &mut self.st.breed_idx, if dir == 0 { 1 } else { dir }) {
            return;
        }
        let list = breeds_for(sp);
        self.settings.breed_id = list[self.st.breed_idx].id.to_string();
    }

    /// `pet_cycle_name`.
    pub fn cycle_name(&mut self, dir: i32) {
        let names = name_presets(self.settings.lang_enum());
        let n = names.len() as i32;
        if n == 0 {
            return;
        }
        let mut i = self.st.name_idx as i32 + dir;
        if i < 0 {
            i = n - 1;
        }
        if i >= n {
            i = 0;
        }
        self.st.name_idx = i as usize;
        self.settings.name = names[self.st.name_idx].to_string();
    }

    /// `pet_toggle_species`.
    pub fn toggle_species(&mut self) {
        if self.ops_locked() {
            logf!("species change ignored — pet op locked (op={})", self.op as i32);
            self.set_wait_status();
            return;
        }
        let next = match self.settings.species_enum() {
            Species::Dog => Species::Cat,
            Species::Cat => Species::Alligator,
            Species::Alligator => Species::Wildlife,
            Species::Wildlife => Species::Dog,
        };
        self.settings.set_species(next);
        self.st.breed_idx = 0;
        let sp = self.settings.species_enum();
        breed_next_available(sp, &mut self.st.breed_idx, 0);
        let list = breeds_for(sp);
        self.settings.breed_id = list[self.st.breed_idx].id.to_string();
    }

    // -----------------------------------------------------------------------
    // Summon / dismiss / test human
    // -----------------------------------------------------------------------

    /// Boot-time auto-summon after a `Dismissed` state was restored from disk (D2 audit:
    /// cannot dismiss or release; the `summon_or_dismiss` call is guaranteed to take its
    /// summon branch because `op` is `Idle` and `mode` is `Dismissed`).
    pub fn boot_summon(&mut self, host: &mut dyn Host) {
        if self.op != PetOp::Idle || self.st.mode != Mode::Dismissed {
            return;
        }
        self.summon_or_dismiss(host);
    }

    /// `pet_summon_or_dismiss`.
    pub fn summon_or_dismiss(&mut self, host: &mut dyn Host) {
        let sb = host.spawn_busy();
        if self.ops_locked() || sb || self.op == PetOp::Spawning {
            logf!("key Num0 ignored — pet op locked (op={} spawn_busy={})", self.op as i32, sb as i32);
            self.set_wait_status();
            self.status_toast(host);
            return;
        }
        if self.op == PetOp::Ready && self.alive(host) {
            if !self.can_dismiss_now(host) {
                let now = host.now_ms();
                let left = (self.ready_at + K_OP_COOLDOWN_MS).saturating_sub(now);
                logf!("key Num0 dismiss ignored — post-spawn cooldown {} ms left", left);
                self.set_wait_status();
                self.status_toast(host);
                return;
            }
            let uid = if !self.st.uid.is_empty() {
                self.st.uid.clone()
            } else {
                self.roster.active_uid.clone()
            };
            let nm = self.display_name();
            if self.begin_release_op(host, &uid) {
                let text = fmt_args(tr(self.lang(), "dismissed_fmt"), &[&nm]);
                self.toast(host, &text);
            } else {
                logf!("key Num0: no eligible active roster entry uid={uid}; entity kept");
            }
            return;
        }
        if !self.can_summon_now(host) {
            logf!("key Num0 summon ignored — not Idle (op={})", self.op as i32);
            self.set_wait_status();
            self.status_toast(host);
            return;
        }
        if self.st.ped.valid() || self.dismiss_watch.valid() {
            logf!("summon: refused — leftover ped/watch still held; forcing dismiss wait");
            if self.st.ped.valid() {
                self.begin_dismiss_op(host, "summon clear leftover");
            } else {
                self.op = PetOp::Dismissing;
                self.dismiss_started = host.now_ms();
                self.set_wait_status();
            }
            return;
        }
        // First summon on a wild dog or cat: adopt the nearby candidate instead of spawning.
        let force = self.force_spawn;
        self.force_spawn = false;
        if self.stowed.valid() {
            let stowed = self.stowed;
            if host.does_exist(stowed)
                && !host.is_dead(stowed)
                && host.get_entity_model(stowed) == self.breed().hash64
            {
                self.recall_stowed(host);
                return;
            }
            self.drop_stowed(host, "recall: breed changed or ped gone");
        }
        if !force && host.player_ped().valid() {
            self.scan_adopt_candidate(host);
            if let Some(c) = self.candidate {
                let player = host.player_ped();
                if dist3(host.coords(player), host.coords(c.ped)) <= self.cfg.adopt_range {
                    self.try_adopt_current_candidate(host);
                    return;
                }
            }
        }
        host.spawn_cancel();
        let player = host.player_ped();
        if !player.valid() {
            logf!("summon: player ped invalid");
            self.st.status = tr(self.lang(), "status_spawn_fail").to_string();
            return;
        }
        self.orphan_cleanup(host);
        if !breed_model_available(self.breed()) {
            self.cycle_breed(1);
            self.dirty = true;
        }
        let player = host.player_ped();
        self.spawn_pos = host.offset_from(player, Vector3::make(0.0, 2.0, 0.0));
        self.spawn_heading = host.heading(player);
        self.want_human = false;
        self.fallback_idx = -1;
        let breed = self.breed();
        logf!("Num0 summon: breed={} model=0x{:016X}", breed.id, breed.hash64);
        if !self.queue_model(host, breed.hash64, breed.id, SpawnKind::Pet) {
            self.st.status = tr(self.lang(), "status_spawn_fail").to_string();
            self.status_toast(host);
            return;
        }
        self.op = PetOp::Spawning;
        self.st.mode = Mode::Spawning;
        self.st.status = tr(self.lang(), "status_spawning").to_string();
        self.status_toast(host);
    }

    /// `pet_test_spawn_human`.
    pub fn test_spawn_human(&mut self, host: &mut dyn Host) {
        if self.ops_locked() || !self.can_summon_now(host) {
            logf!("test human spawn ignored — pet op locked (op={})", self.op as i32);
            self.set_wait_status();
            self.status_toast(host);
            return;
        }
        if self.st.ped.valid() {
            self.begin_dismiss_op(host, "test human replace");
            return;
        }
        host.spawn_cancel();
        self.orphan_cleanup(host);
        let player = host.player_ped();
        if !player.valid() {
            return;
        }
        self.spawn_pos = host.offset_from(player, Vector3::make(0.0, 2.5, 0.0));
        self.spawn_heading = host.heading(player);
        self.want_human = true;
        self.fallback_idx = -1;
        if !self.queue_model(host, MODEL_AMBIENT_MALEBODY, "ambient_malebody", SpawnKind::HumanTest) {
            let t = tr(self.lang(), "status_spawn_fail").to_string();
            self.toast(host, &t);
            return;
        }
        self.op = PetOp::Spawning;
        self.st.mode = Mode::Spawning;
        self.st.status = tr(self.lang(), "status_spawning").to_string();
        let t = tr(self.lang(), "test_spawning").to_string();
        self.toast(host, &t);
    }

    /// `cmds_allowed`.
    fn cmds_allowed(&mut self, host: &mut dyn Host) -> bool {
        if self.ops_locked() || self.op != PetOp::Ready {
            self.set_wait_status();
            return false;
        }
        self.alive(host)
    }

    // -----------------------------------------------------------------------
    // Rise (getting up from a sitting pose)
    // -----------------------------------------------------------------------

    fn go_come(&mut self, host: &mut dyn Host) {
        let ped = self.st.ped;
        host.clear_tasks(ped, false);
        let player = host.player_ped();
        host.task_go_to(ped, player);
        self.st.mode = Mode::Coming;
        self.st.status = tr(self.lang(), "status_coming").to_string();
    }

    fn can_rise(&mut self, host: &mut dyn Host) -> bool {
        self.alive(host)
            && self.st.mode == Mode::Staying
            && !self.st.veh_hitch
            && host.is_task_active(self.st.ped, K_TASK_POSING)
    }

    fn begin_rise(&mut self, host: &mut dyn Host, then: Rise) {
        let pp = host.player_ped();
        let pc = host.coords(pp);
        let ok = host.leave_scenario_to(self.st.ped, pc);
        let ped = self.st.ped;
        host.clear_tasks(ped, false);
        logf!("rise: asked to get up -> {}", ok as i32);
        self.rise = then;
        self.rise_at = self.script_ms;
        self.sit_pose = -1;
        self.st.mode = if then == Rise::Come { Mode::Coming } else { Mode::Following };
        self.st.status = tr(
            self.lang(),
            if then == Rise::Come { "status_coming" } else { "status_following" },
        )
        .to_string();
        self.st.last_follow = host.now_ms();
    }

    fn tick_rise(&mut self, host: &mut dyn Host) {
        if self.rise == Rise::None {
            return;
        }
        let then = self.rise;
        let want_mode = if then == Rise::Come { Mode::Coming } else { Mode::Following };
        if !self.alive(host) || self.st.mode != want_mode {
            self.rise = Rise::None;
            return;
        }
        let t = self.script_ms - self.rise_at;
        let down = host.is_task_active(self.st.ped, K_TASK_IN_POSE);
        if down && t < K_RISE_MAX_MS {
            let pp = host.player_ped();
            let pc = host.coords(pp);
            host.leave_scenario_to(self.st.ped, pc);
            return;
        }
        logf!(
            "rise: {} after {:.2} s",
            if down { "put on its feet" } else { "up by itself" },
            t as f32 / 1000.0
        );
        if down {
            let ped = self.st.ped;
            host.clear_tasks(ped, true);
        }
        self.rise = Rise::None;
        if then == Rise::Come {
            self.go_come(host);
        } else {
            self.apply_follow(host);
        }
    }

    // -----------------------------------------------------------------------
    // Commands: follow, sit, come
    // -----------------------------------------------------------------------

    /// `pet_cmd_follow`.
    pub fn cmd_follow(&mut self, host: &mut dyn Host) {
        let spared = if self.st.mode == Mode::Attacking {
            self.st.attack_target
        } else {
            Entity::default()
        };
        self.player_called_off(host);
        self.auto_paused = false;
        if spared.valid() {
            self.auto_spare(spared);
        }
        let rise = self.can_rise(host);
        if !rise {
            self.stand_now(host);
        }
        if !self.cmds_allowed(host) {
            let al = self.alive(host);
            logf!("follow: refused — op={} alive={}", self.op as i32, al as i32);
            return;
        }
        if self.st.carried {
            self.drop_carry(host, "follow cmd");
        }
        if self.settings.hunger < 25.0 || self.settings.affection < 25.0 {
            self.st.status = tr(self.lang(), "status_obey_slow").to_string();
        }
        logf!("follow: command");
        if !self.st.veh_hitch && !self.st.in_vehicle {
            host.whistle(self.cfg.whistle_volume);
        }
        if rise {
            self.begin_rise(host, Rise::Follow);
        } else {
            self.apply_follow(host);
        }
    }

    fn ride_next_place(&mut self, host: &mut dyn Host) {
        self.ride_misses = 0;
        self.ride_total = 0;
        self.ride_sat_well = false;
        let veh = self.st.veh;
        let (class, open_bed) = self.resolve_vehicle_class(host, veh);
        let caps = crate::state::active_capabilities();
        let mut cap_logs = Vec::new();
        let can_bed = class.has_bed() && open_bed && self.cfg.allow_truck_bed
            && crate::vehicle::ride_zone(class, SeatKind::Bed).is_some_and(|zone| {
                clearance::check_ride(&caps, crate::breeds::species_key(self.species()), zone, &mut cap_logs)
            });
        clearance::emit_logs(&cap_logs);
        let auto = self.cfg.vehicle_seat_auto && self.settings.seat_auto;
        let all = seat_candidates(class, auto, self.settings.seat, open_bed, can_bed);
        if all.len() <= 1 {
            let text = tr(self.lang(), "seat_switch_one").to_string();
            self.toast(host, &text);
            return;
        }
        let cands = self.free_seat_candidates(host, veh, &all);
        logf!(
            "veh next seat: class={} all={:?} free={:?}",
            class.key(),
            all,
            cands
        );
        if cands.len() <= 1 {
            let text = tr(self.lang(), "seat_switch_one").to_string();
            self.toast(host, &text);
            return;
        }
        let current = if self.st.seat_kind != SeatKind::Auto {
            self.st.seat_kind
        } else if !auto {
            SeatKind::from_legacy(self.settings.seat)
        } else {
            SeatKind::Auto
        };
        let next = next_seat(&cands, current);
        if next == current {
            return;
        }
        let prev_seat = self.st.seat_kind;
        let prev_legacy = self.settings.seat;
        let prev_auto = self.settings.seat_auto;
        self.st.seat_kind = next;
        if let Some(l) = next.to_legacy() {
            self.settings.seat = l;
            self.settings.seat_auto = false;
        }
        self.dirty = true;
        if host.is_attached(self.st.ped) {
            host.detach_entity(self.st.ped, false, false);
        }
        self.st.veh_hitch = false;
        if !self.hitch_to_vehicle(host, veh) {
            logf!(
                "veh: could not attach seat={} — restoring {}",
                next.key(),
                prev_seat.key()
            );
            self.st.seat_kind = prev_seat;
            self.settings.seat = prev_legacy;
            self.settings.seat_auto = prev_auto;
            if host.is_attached(self.st.ped) {
                host.detach_entity(self.st.ped, false, false);
            }
            if !self.hitch_to_vehicle(host, veh) {
                self.st.veh_hitch = false;
                self.leave_vehicle(host);
            }
            return;
        }
        let key = match next {
            SeatKind::Front => "seat_front",
            SeatKind::Back => "seat_back",
            SeatKind::Bed => "seat_bed",
            SeatKind::Deck => "seat_deck",
            _ => "seat_auto",
        };
        let text = tr(self.lang(), key).to_string();
        self.toast(host, &text);
    }

    /// `pet_cmd_sit`.
    pub fn cmd_sit(&mut self, host: &mut dyn Host) {
        if self.st.veh_hitch && self.st.veh.valid() && self.cmds_allowed(host) {
            self.ride_next_place(host);
            return;
        }
        let sits = self.st.mode == Mode::Staying
            && self.alive(host)
            && host.is_task_active(self.st.ped, K_TASK_IN_POSE)
            && self.bed == Bed::None
            && !self.sniffing;
        self.player_called_off(host);
        if sits {
            return;
        }
        if !self.cmds_allowed(host)
            || self.st.carried
            || self.st.in_vehicle
            || self.st.veh_hitch
            || self.st.veh_escort
        {
            let al = self.alive(host);
            logf!(
                "sit: refused op={} alive={} carried={} veh={}",
                self.op as i32,
                al as i32,
                self.st.carried as i32,
                self.st.in_vehicle as i32
            );
            return;
        }
        self.clear_attack_state(host);
        let ped = self.st.ped;
        host.clear_tasks(ped, false);
        self.sit_down(host);
        self.st.mode = Mode::Staying;
        self.st.status = tr(self.lang(), "status_staying").to_string();
        self.begin_companion_play(crate::features::play::PlayKind::Sit);
    }

    /// `pet_cmd_come`.
    pub fn cmd_come(&mut self, host: &mut dyn Host) {
        self.player_called_off(host);
        let rise = self.can_rise(host);
        if !rise {
            self.stand_now(host);
        }
        if !self.cmds_allowed(host)
            || self.st.carried
            || self.st.in_vehicle
            || self.st.veh_hitch
            || self.st.veh_escort
            || self.veh_leave_stage > 0
        {
            logf!("come: refused op={}", self.op as i32);
            return;
        }
        if self.st.follow_state == FollowState::WaitingInterior {
            logf!("come: waiting at the door — whistle ignored");
            return;
        }
        self.clear_attack_state(host);
        let player = host.player_ped();
        let d = dist3(host.coords(player), host.coords(self.st.ped));
        let range = self.bond_cfg.whistling_range(self.st.bond_level) as f32;
        if d > range {
            let nm = self.display_name();
            let text = fmt_args(tr(self.lang(), "out_of_whistle_range_fmt"), &[&nm]);
            self.toast(host, &text);
            logf!("come: out of whistle range d={:.1} range={:.0}", d, range);
            return;
        }
        if self.st.follow_state == FollowState::Lost || self.st.mode == Mode::Lost {
            self.st.mode = Mode::Coming;
            self.st.follow_state = FollowState::Following;
            self.st.status = tr(self.lang(), "status_coming").to_string();
            self.follow_band = -1;
            self.follow_cand = -1;
            self.follow_reissue_at = 0;
            self.st.stuck_count = 0;
            let ped = self.st.ped;
            host.clear_tasks(ped, false);
            host.task_go_to_entity(ped, player, 3.0, 2.0);
            logf!("come: recalled from lost, d={:.1}", d);
            return;
        }
        if rise {
            self.begin_rise(host, Rise::Come);
        } else {
            self.go_come(host);
        }
        logf!("come: TASK_GO_TO_ENTITY player");
    }

    // -----------------------------------------------------------------------
    // Roam
    // -----------------------------------------------------------------------

    fn roam_radius_now(&self, home: bool) -> f32 {
        if home && self.home_inside != 0 {
            self.roam_radius.min(2.5f32.max(self.roam_radius * self.home_scale))
        } else {
            self.roam_radius
        }
    }

    fn issue_roam(&mut self, host: &mut dyn Host, why: &str) -> bool {
        self.st.last_roam_task = host.now_ms();
        if !host.native_exists(NATIVE_TASK_WANDER_IN_AREA) {
            logf!("roam: TASK_WANDER_IN_AREA not in this build's native table ({})", why);
            return false;
        }
        let radius = self.roam_radius_now(self.home_roam || why == "home");
        let min_len = 2.0f32.min(radius * 0.5);
        let ped = self.st.ped;
        host.clear_tasks(ped, false);
        host.task_wander_in_area(ped, self.st.roam_center, radius, min_len, self.roam_wait_s);
        let ok = host.native_last_fault() == 0;
        logf!(
            "roam: TASK_WANDER_IN_AREA ({}) center=({:.2},{:.2},{:.2}) radius={:.1} min={:.1} wait={:.1} ok={}",
            why,
            self.st.roam_center.x,
            self.st.roam_center.y,
            self.st.roam_center.z,
            radius,
            min_len,
            self.roam_wait_s,
            ok as i32
        );
        ok
    }

    fn roam_failed(&mut self, host: &mut dyn Host) {
        if self.home_roam {
            self.home_roam = false;
            self.home_declined = true;
            self.apply_follow(host);
            return;
        }
        logf!("roam: wander task failed — falling back to sit");
        self.cmd_sit(host);
        let t = tr(self.lang(), "roam_failed").to_string();
        self.toast(host, &t);
    }

    // -----------------------------------------------------------------------
    // Homes
    // -----------------------------------------------------------------------

    fn home_index(&self, at: Vector3, radius: f32) -> i32 {
        let h = &self.settings.homes;
        let bytes = h.as_bytes();
        let mut n = 0i32;
        let mut p = 0usize;
        while p < bytes.len() {
            let e = match h[p..].find(';') {
                Some(i) => p + i,
                None => bytes.len(),
            };
            let part = &h[p..e];
            let vals: Vec<&str> = part.split(',').collect();
            if vals.len() == 3 {
                if let (Ok(x), Ok(y), Ok(z)) = (
                    vals[0].trim().parse::<f32>(),
                    vals[1].trim().parse::<f32>(),
                    vals[2].trim().parse::<f32>(),
                ) {
                    let dx = at.x - x;
                    let dy = at.y - y;
                    if (dx * dx + dy * dy).sqrt() < radius && (at.z - z).abs() < K_HOME_FLOOR {
                        return n;
                    }
                }
            }
            n += 1;
            p = e + 1;
        }
        -1
    }

    fn keep_inside(&mut self, host: &mut dyn Host) {
        if self.home_inside == 0
            || self.st.mode != Mode::Roaming
            || self.bed != Bed::None
            || self.sniffing
            || self.play
            || self.rise != Rise::None
            || self.st.carried
        {
            return;
        }
        let ped = self.st.ped;
        let pos = host.coords(ped);
        let inside = host.interior_of(ped) == self.home_inside;
        if self.home_back_at != 0 {
            let there = dist3(pos, self.home_last_in) < 1.5;
            if !(inside || there) && self.script_ms - self.home_back_at < K_HOME_BACK_MAX_MS {
                return;
            }
            logf!(
                "home: back inside after {:.1} s ({})",
                (self.script_ms - self.home_back_at) as f32 / 1000.0,
                if inside {
                    "in"
                } else if there {
                    "at the spot"
                } else {
                    "gave up"
                }
            );
            self.home_back_at = 0;
            self.home_out_since = 0;
            self.home_scale = 0.35f32.max(self.home_scale * 0.7);
            if !self.issue_roam(host, "home again") {
                self.roam_failed(host);
            }
            return;
        }
        if inside {
            self.home_out_since = 0;
            self.home_last_in = pos;
            return;
        }
        if self.home_out_since == 0 {
            self.home_out_since = self.script_ms;
        }
        if self.script_ms - self.home_out_since < K_HOME_OUT_MS {
            return;
        }
        logf!(
            "home: went outside (interior {}), walking back in",
            host.interior_of(ped)
        );
        host.clear_tasks(ped, false);
        host.task_go_to_coord(ped, self.home_last_in, 1.0);
        self.home_back_at = self.script_ms;
    }

    fn tick_home(&mut self, host: &mut dyn Host) {
        if self.script_ms - self.home_last_check < 500 {
            return;
        }
        self.home_last_check = self.script_ms;
        if self.home_roam && self.st.mode != Mode::Roaming {
            self.home_roam = false;
        }
        let player = host.player_ped();
        if !self.alive(host) || self.settings.homes.is_empty() || !host.does_exist(player) {
            self.home_since = 0;
            return;
        }
        let pc = host.coords(player);
        let home = !host.in_any_vehicle(player)
            && self.home_index(pc, if self.home_roam { K_HOME_RADIUS + 6.0 } else { K_HOME_RADIUS }) >= 0;
        if !home {
            self.home_since = 0;
            self.home_declined = false;
            if self.home_roam {
                logf!("home: player left - follow");
                self.home_roam = false;
                self.apply_follow(host);
            }
            return;
        }
        if self.home_since == 0 {
            self.home_since = self.script_ms;
        }
        if self.home_roam {
            self.keep_inside(host);
            return;
        }
        if self.home_declined
            || self.st.mode != Mode::Following
            || self.op != PetOp::Ready
            || self.rise != Rise::None
        {
            return;
        }
        if self.script_ms - self.home_since < K_HOME_SETTLE_MS
            || self.st.carried
            || self.st.in_vehicle
            || self.st.veh_hitch
            || self.st.veh_escort
        {
            return;
        }
        if dist3(host.coords(self.st.ped), pc) > 10.0 {
            return;
        }
        let petc = host.coords(self.st.ped);
        self.st.roam_center = petc;
        self.home_inside = host.interior_of(player);
        let pet_in = host.interior_of(self.st.ped);
        self.home_last_in = if pet_in == self.home_inside {
            self.st.roam_center
        } else {
            pc
        };
        if pet_in != self.home_inside {
            self.st.roam_center = self.home_last_in;
        }
        self.home_scale = 1.0;
        self.home_out_since = 0;
        self.home_back_at = 0;
        logf!(
            "home: player in interior {}, pet in {}{}",
            self.home_inside,
            pet_in,
            if self.home_inside != 0 {
                " - keeps inside"
            } else {
                " - roams freely"
            }
        );
        if !self.issue_roam(host, "home") {
            self.home_declined = true;
            self.home_inside = 0;
            return;
        }
        self.st.mode = Mode::Roaming;
        self.st.far_since = 0;
        self.st.status = tr(self.lang(), "status_roaming").to_string();
        self.home_roam = true;
        logf!("home: roaming");
    }
}

impl Pet {
    // -----------------------------------------------------------------------
    // Bedtime
    // -----------------------------------------------------------------------

    fn tick_bed(&mut self, host: &mut dyn Host) {
        if self.script_ms - self.bed_last < 250 {
            return;
        }
        self.bed_last = self.script_ms;
        let player = host.player_ped();
        if !self.alive(host) || !host.does_exist(player) {
            self.bed = Bed::None;
            self.bed_since = 0;
            return;
        }
        let pos = host.coords(player);
        let posing = host.is_task_active(player, K_TASK_POSING)
            && !host.is_task_active(player, K_TASK_ON_FOOT)
            && !host.in_any_vehicle(player)
            && self.home_index(pos, K_HOME_RADIUS + 6.0) >= 0;
        if !posing {
            self.bed_since = 0;
            self.bed_declined = false;
            if !host.is_task_active(player, K_TASK_POSING) {
                self.bed_floor = pos;
            }
        } else if self.bed_since == 0 {
            self.bed_since = self.script_ms;
        }

        if self.bed != Bed::None {
            if self.st.mode != Mode::Staying || self.sit_pose >= 0 || self.sniffing {
                logf!("bed: another order");
                self.bed = Bed::None;
                self.bed_declined = posing && self.st.mode != Mode::Following;
                return;
            }
            let moved = posing && dist3(pos, self.bed_pos) > K_BED_LEFT;
            if !posing || moved {
                logf!(
                    "bed: {}",
                    if moved {
                        "the player moves about, that is no bed"
                    } else {
                        "the player is up"
                    }
                );
                if moved {
                    self.bed_declined = true;
                }
                let rise = self.bed == Bed::Asleep && self.can_rise(host);
                self.bed = Bed::None;
                if rise {
                    self.begin_rise(host, Rise::Follow);
                } else {
                    self.apply_follow(host);
                }
                return;
            }
        }
        if self.bed == Bed::None {
            let free = self.st.mode == Mode::Following || self.st.mode == Mode::Roaming;
            if !posing
                || self.bed_declined
                || self.script_ms - self.bed_since < K_BED_SETTLE_MS
                || !free
                || self.play
                || self.op != PetOp::Ready
                || self.st.carried
                || self.st.in_vehicle
                || self.st.veh_hitch
                || self.st.veh_escort
                || matches!(self.species(), Species::Alligator | Species::Wildlife)
            {
                return;
            }
            let dx = self.bed_floor.x - pos.x;
            let dy = self.bed_floor.y - pos.y;
            let d = (dx * dx + dy * dy).sqrt();
            if dist3(self.bed_floor, pos) < K_BED_STEP {
                logf!("bed: a pose on the spot ({:.2} m), no bed", dist3(self.bed_floor, pos));
                self.bed_declined = true;
                return;
            }
            self.bed_pos = pos;
            if d > 5.0 || (self.bed_floor.z - pos.z).abs() > 2.0 {
                self.bed_spot = pos;
            } else {
                let k = if d > 0.1 { 0.5 / d } else { 0.0 };
                self.bed_spot = Vector3::make(
                    self.bed_floor.x + dx * k,
                    self.bed_floor.y + dy * k,
                    self.bed_floor.z,
                );
            }
            let side = host.offset_from_world(player, self.bed_floor);
            logf!(
                "bed: player at ({:.2},{:.2},{:.2}) heading {:.0}, stood at ({:.2},{:.2},{:.2}) from there, pet {:.1} m away",
                pos.x,
                pos.y,
                pos.z,
                host.heading(player),
                side.x,
                side.y,
                side.z,
                dist3(host.coords(self.st.ped), self.bed_spot)
            );
            let ped = self.st.ped;
            host.clear_tasks(ped, false);
            host.task_go_to_coord(ped, self.bed_spot, 1.0);
            self.st.mode = Mode::Staying;
            self.st.status = tr(self.lang(), "status_staying").to_string();
            self.sit_pose = -1;
            self.bed = Bed::Going;
            self.bed_following = false;
            self.bed_at = self.script_ms;
            return;
        }
        if self.bed == Bed::Going {
            let d = dist3(host.coords(self.st.ped), self.bed_spot);
            if d > 1.4 {
                if self.script_ms - self.bed_at < K_BED_WALK_MS {
                    return;
                }
                let to_player = dist3(host.coords(self.st.ped), pos);
                if to_player > K_BED_NEAR {
                    if !self.bed_following {
                        logf!("bed: not there yet, {:.1} m from the player - follows", to_player);
                        let ped = self.st.ped;
                        host.clear_tasks(ped, false);
                        host.task_follow(ped, player);
                    }
                    self.bed_following = true;
                    return;
                }
            }
            let breed = self.breed();
            let pose = if breed.species == Species::Cat {
                "ANIMAL_CAT_SLEEP"
            } else if breed.size == PetSize::Small {
                "ANIMAL_DOG_SLEEP_SMALL"
            } else {
                "ANIMAL_DOG_SLEEP"
            };
            let ped = self.st.ped;
            host.clear_tasks(ped, false);
            let h = host.joaat(pose);
            host.start_scenario(ped, h);
            logf!(
                "bed: {}, {:.1} m from its spot after {:.1} s",
                pose,
                d,
                (self.script_ms - self.bed_at) as f32 / 1000.0
            );
            self.bed = Bed::Asleep;
            self.bed_at = self.script_ms;
            return;
        }
        if self.bed_at != 0 && self.script_ms - self.bed_at > 4000 {
            logf!("bed: in the pose={}", host.is_task_active(self.st.ped, K_TASK_POSING) as i32);
            self.bed_at = 0;
        }
    }

    // -----------------------------------------------------------------------
    // Play / fetch
    // -----------------------------------------------------------------------

    fn reset_hand(&mut self) {
        self.getup_at = 0;
        self.excited = false;
        self.excited_wish = 0;
        self.hand_last = 0;
        self.hand_sporty = false;
        self.hand_had = false;
        self.hand = Entity::default();
        self.toy = Entity::default();
        self.fetch = Fetch::None;
    }

    fn toy_in_mouth(&mut self, host: &mut dyn Host) -> bool {
        if !self.st.ped.valid() || !self.toy.valid() || !host.does_exist(self.toy) || !host.is_attached(self.toy) {
            return false;
        }
        let attached = host.call_entity_entity(NATIVE_GET_ENTITY_ATTACHED_TO, self.toy);
        same_entity(attached, self.st.ped)
    }

    fn brought_before(&self, e: Entity) -> bool {
        self.brought.iter().any(|&b| same_entity(b, e))
    }

    fn drop_toy(&mut self, host: &mut dyn Host) {
        if self.toy_in_mouth(host) {
            let toy = self.toy;
            let ped = self.st.ped;
            host.set_no_collision_entity(toy, ped, false);
            let pet = host.coords(ped);
            let f = host.forward_vector(ped);
            host.detach_entity(toy, true, true);
            let mut at = Vector3::make(pet.x + f.x * 0.9, pet.y + f.y * 0.9, pet.z);
            if let Some(ground) = host.get_ground_z(Vector3::make(at.x, at.y, at.z + 0.5)) {
                if (ground - pet.z).abs() < 2.0 {
                    at.z = ground + 0.05;
                }
            }
            host.set_coords_no_offset(toy, at);
            self.drop_at = self.script_ms;
            self.drop_calms = 0;
            let i = self.brought_n % 8;
            self.brought[i] = toy;
            self.brought_n += 1;
            logf!("fetch: toy dropped");
        }
        self.toy = Entity::default();
        self.fetch = Fetch::None;
    }

    fn end_play(&mut self, host: &mut dyn Host, why: &str) {
        if !self.play {
            return;
        }
        self.drop_toy(host);
        self.play = false;
        logf!("play: off ({})", why);
    }

    fn play_settle(&mut self, host: &mut dyn Host) {
        self.play_walking = false;
        self.getup_at = 0;
        self.sit_pose = -1;
        if host.is_task_active(self.st.ped, K_TASK_IN_POSE) {
            host.leave_scenario(self.st.ped);
        }
        let ped = self.st.ped;
        host.clear_tasks(ped, false);
        let player = host.player_ped();
        host.task_turn_to(ped, player, -1);
        self.getup_at = self.script_ms;
    }

    fn get_up(&mut self, host: &mut dyn Host) {
        host.leave_scenario(self.st.ped);
        let ped = self.st.ped;
        host.clear_tasks(ped, false);
        self.getup_at = self.script_ms;
    }

    fn tick_get_up(&mut self, host: &mut dyn Host) {
        if self.getup_at == 0 || self.script_ms - self.getup_at < K_GET_UP_MS {
            return;
        }
        self.getup_at = 0;
        if !host.is_task_active(self.st.ped, K_TASK_IN_POSE) {
            return;
        }
        logf!("play: still in its pose, put on its feet");
        let ped = self.st.ped;
        host.clear_tasks(ped, true);
        if self.fetch == Fetch::Chase {
            self.fetch_sent = false;
        } else if self.fetch == Fetch::Return || self.play_walking {
            let player = host.player_ped();
            host.task_follow(ped, player);
        } else {
            let player = host.player_ped();
            host.task_turn_to(ped, player, -1);
        }
    }

    fn fetch_return(&mut self, host: &mut dyn Host, why: &str) {
        logf!("fetch: back to the player ({})", why);
        self.fetch = Fetch::Return;
        self.fetch_at = self.script_ms;
        if host.is_task_active(self.st.ped, K_TASK_IN_POSE) {
            self.get_up(host);
        } else {
            let ped = self.st.ped;
            host.clear_tasks(ped, false);
        }
        let ped = self.st.ped;
        let player = host.player_ped();
        host.task_follow(ped, player);
    }

    fn take_toy(&mut self, host: &mut dyn Host) {
        let mut bone = -1;
        let mut name = "none";
        for n in K_MOUTH {
            let nh = host.joaat(n);
            bone = host.entity_bone_index_by_name(self.st.ped, nh);
            if bone >= 0 {
                name = n;
                break;
            }
        }
        let small = self.breed().size == PetSize::Small;
        let off = if bone >= 0 {
            Vector3::make(0.12, 0.06, 0.0)
        } else {
            Vector3::make(0.0, if small { 0.25 } else { 0.5 }, if small { 0.1 } else { 0.25 })
        };
        let toy = self.toy;
        let ped = self.st.ped;
        host.attach_to_entity(toy, ped, if bone >= 0 { bone } else { 0 }, off, Vector3::make(0.0, 0.0, 0.0), false, false, false);
        let in_mouth = self.toy_in_mouth(host);
        logf!(
            "fetch: took the toy, bone={} index={} in_mouth={} fault={}",
            name,
            bone,
            in_mouth as i32,
            host.native_last_fault()
        );
    }

    fn toy_thrown(&mut self, host: &mut dyn Host, player: Ped) -> bool {
        let held = host.held_weapon(player);
        if held != self.hand_last {
            self.hand_last = held;
            self.hand_sporty = held != 0 && host.weapon_group(held) == K_GROUP_SPORTS;
            logf!(
                "fetch: player holds {:08X}{}",
                held,
                if self.hand_sporty { ", a toy" } else { "" }
            );
        }
        let now_in_hand = if self.hand_sporty {
            host.held_weapon_entity(player)
        } else {
            Entity::default()
        };
        if now_in_hand.valid() && same_entity(now_in_hand, self.hand) {
            return false;
        }
        let left = self.hand;
        let had = self.hand_had;
        self.hand = now_in_hand;
        self.hand_had = self.hand_sporty;
        if self.hand.valid() && host.does_exist(self.hand) {
            self.toy_model = host.get_entity_model(self.hand);
        }
        if !had || (!left.valid() && held != 0) {
            return false;
        }
        let flew = left.valid()
            && host.does_exist(left)
            && !host.is_attached(left)
            && dist3(host.coords(left), host.coords(player)) > 1.5;
        let thrown = flew || (held == 0 && host.is_task_active(player, K_TASK_WEAPON_OUT));
        logf!(
            "fetch: the toy left the hand, {} (entity known={} flew={})",
            if thrown { "thrown" } else { "put away" },
            left.valid() as i32,
            flew as i32
        );
        if !thrown {
            return false;
        }
        self.drop_toy(host);
        self.toy = left;
        true
    }

    fn find_toy(&mut self, host: &mut dyn Host, player: Ped) -> Option<Vector3> {
        let loose = |host: &mut dyn Host, e: Entity| -> bool {
            e.valid()
                && host.does_exist(e)
                && !host.is_attached(e)
                && dist3(host.coords(e), host.coords(player)) > 1.0
        };
        if !loose(host, self.toy) && self.toy_model != 0 {
            let e = host.closest_object(self.fetch_guess, 45.0, self.toy_model);
            if !loose(host, e) || self.brought_before(e) {
                return None;
            }
            if !same_entity(e, self.toy) {
                logf!("fetch: found a toy of the same kind");
            }
            self.toy = e;
        }
        if !loose(host, self.toy) {
            return None;
        }
        Some(host.coords(self.toy))
    }

    fn tick_fetch(&mut self, host: &mut dyn Host, player: Ped) {
        let pet = host.coords(self.st.ped);
        let me = host.coords(player);
        let since = self.script_ms - self.fetch_at;
        if self.fetch == Fetch::Chase {
            if since > K_FETCH_MAX_MS {
                self.fetch_return(host, "took too long");
                return;
            }
            let found = self.find_toy(host, player);
            let mut goal;
            let seen;
            match found {
                Some(g) => {
                    seen = true;
                    goal = g;
                }
                None => {
                    seen = false;
                    goal = Vector3::default();
                }
            }
            if seen && dist3(pet, goal) < K_MOUTH_DIST {
                self.take_toy(host);
                let why = if self.toy_in_mouth(host) {
                    "with the toy"
                } else {
                    "could not pick it up"
                };
                self.fetch_return(host, why);
                return;
            }
            if !seen {
                if since < K_FETCH_LOOK_MS {
                    return;
                }
                goal = self.fetch_guess;
                if dist3(pet, goal) < 2.5 {
                    self.fetch_return(host, "found nothing");
                    return;
                }
            }
            if !self.fetch_sent || dist3(goal, self.fetch_goal) > 1.5 {
                let ped = self.st.ped;
                host.task_go_to_coord(ped, goal, 3.0);
                logf!(
                    "fetch: run to {} ({:.1},{:.1},{:.1}), {:.1} m fault={}",
                    if seen { "the toy" } else { "where it went" },
                    goal.x,
                    goal.y,
                    goal.z,
                    dist3(pet, goal),
                    host.native_last_fault()
                );
                self.fetch_goal = goal;
                self.fetch_sent = true;
            }
            return;
        }
        if dist3(pet, me) < 3.5 || since > K_FETCH_MAX_MS {
            let in_mouth = self.toy_in_mouth(host);
            logf!(
                "fetch: done, {:.1} m from the player, toy={}",
                dist3(pet, me),
                in_mouth as i32
            );
            self.drop_toy(host);
            self.play_settle(host);
        }
    }

    fn calm_down(&mut self) {
        self.excited = false;
        self.excited_wish = 0;
    }

    fn excited_start(&mut self, host: &mut dyn Host) {
        self.excited = true;
        self.excited_stage = 0;
        self.getup_at = 0;
        self.excited_at = self.script_ms;
        self.sit_pose = -1;
        self.play_walking = false;
        host.leave_scenario(self.st.ped);
        let ped = self.st.ped;
        host.clear_tasks(ped, false);
    }

    fn tick_excited(&mut self, host: &mut dyn Host, player: Ped) -> bool {
        if self.breed().species != Species::Dog {
            return false;
        }
        let idx = host.player_index();
        let winding = self.hand_sporty
            && ((host.game_foreground() && host.lmb_down()) || host.free_aiming(idx));
        if winding {
            self.excited_wish = self.script_ms;
        }
        let want = self.hand_sporty && self.excited_wish != 0 && self.script_ms < self.excited_wish + K_EXCITED_HOLD_MS;
        if !want {
            if self.excited {
                self.calm_down();
                self.play_settle(host);
            }
            return false;
        }
        if !self.excited {
            self.excited_start(host);
        }
        let since = self.script_ms - self.excited_at;
        if self.excited_stage == 0 {
            let posing = host.is_task_active(self.st.ped, K_TASK_IN_POSE);
            if posing && since < K_GET_UP_MS {
                return true;
            }
            if posing {
                let ped = self.st.ped;
                host.clear_tasks(ped, true);
            }
            logf!(
                "play: got up after {} ms{}",
                since,
                if posing { ", forced" } else { "" }
            );
            let ped = self.st.ped;
            host.task_turn_to(ped, player, K_TURN_MS as i32);
            self.excited_stage = 1;
            self.excited_at = self.script_ms;
        } else if self.excited_stage == 1 && since >= K_TURN_MS {
            self.excited_stage = 2;
            self.excited_at = self.script_ms;
            let ped = self.st.ped;
            host.task_bark(ped, player);
        } else if self.excited_stage == 2 && since >= K_BARK_EVERY_MS {
            self.excited_at = self.script_ms;
            let ped = self.st.ped;
            host.task_bark(ped, player);
        }
        true
    }

    fn tick_play(&mut self, host: &mut dyn Host) {
        if !self.play || self.script_ms - self.play_last < 100 {
            return;
        }
        self.play_last = self.script_ms;
        if !self.alive(host) || self.st.mode != Mode::Roaming {
            self.end_play(host, "other mode");
            return;
        }
        let player = host.player_ped();
        let me = host.coords(player);
        let driving = host.in_any_vehicle(player);
        let d = dist3(host.coords(self.st.ped), me);
        let leave = if self.fetch == Fetch::None {
            K_PLAY_LEAVE_DIST
        } else {
            K_FETCH_LEAVE_DIST
        };
        if driving || d > leave {
            self.end_play(host, if driving { "vehicle" } else { "player left" });
            self.apply_follow(host);
            return;
        }
        let thrown = self.toy_thrown(host, player);
        if host.native_last_fault() != 0 {
            self.end_play(host, "a toy native faulted");
            self.apply_follow(host);
            return;
        }
        if thrown {
            self.calm_down();
            let f = host.forward_vector(player);
            self.fetch_guess = Vector3::make(me.x + f.x * 15.0, me.y + f.y * 15.0, me.z);
            self.fetch = Fetch::Chase;
            self.get_up(host);
            self.fetch_at = self.script_ms;
            self.fetch_sent = false;
            self.play_walking = false;
            self.sit_pose = -1;
            return;
        }
        self.tick_get_up(host);
        if self.fetch != Fetch::None {
            self.tick_fetch(host, player);
            if host.native_last_fault() != 0 {
                self.end_play(host, "a fetch native faulted");
                self.apply_follow(host);
            }
            return;
        }
        if d < 12.0 && self.tick_excited(host, player) {
            return;
        }
        if d >= 12.0 && self.excited {
            self.calm_down();
        }
        if !self.play_walking && d > 12.0 {
            self.play_walking = true;
            self.sit_pose = -1;
            self.get_up(host);
            let ped = self.st.ped;
            host.task_follow(ped, player);
        } else if self.play_walking && d < 4.0 {
            self.play_settle(host);
        }
    }

    // -----------------------------------------------------------------------
    // Roam tick
    // -----------------------------------------------------------------------

    fn tick_roam(&mut self, host: &mut dyn Host, now: u64) {
        if self.st.mode != Mode::Roaming || !self.alive(host) || self.st.carried || self.play {
            return;
        }
        if self.home_roam && self.home_back_at != 0 {
            return;
        }
        let refresh = K_ROAM_REFRESH_MS + (self.roam_wait_s * 1000.0) as u64;
        if now - self.st.last_roam_task > refresh {
            if !self.issue_roam(host, "refresh") {
                self.roam_failed(host);
            }
            return;
        }
        let d = dist3(host.coords(self.st.ped), self.st.roam_center);
        if d > self.roam_radius_now(self.home_roam) * 2.5 && now - self.st.last_roam_task > K_ROAM_STRAY_RETRY_MS {
            logf!("roam: strayed {:.1}m from center", d);
            if !self.issue_roam(host, "stray") {
                self.roam_failed(host);
            }
        }
    }
}

impl Pet {
    // -----------------------------------------------------------------------
    // Target selection
    // -----------------------------------------------------------------------

    fn target_unusable(&mut self, host: &mut dyn Host, t: Entity, player: Ped) -> Option<&'static str> {
        if !t.valid() {
            return Some("invalid handle");
        }
        if !host.does_exist(t) {
            return Some("does not exist");
        }
        if host.is_dead(t) {
            return Some("dead");
        }
        if same_entity(t, player) {
            return Some("is player");
        }
        if same_entity(t, self.st.ped) {
            return Some("is self");
        }
        if host.in_any_vehicle(player) {
            let pv = host.vehicle_using(player);
            if pv.valid() && same_entity(t, pv) {
                return Some("is player vehicle");
            }
        }
        for i in 0..self.orphan_n {
            if same_entity(t, self.orphans[i]) {
                return Some("is our pet");
            }
        }
        if !host.is_entity_a_ped(t) {
            return Some("not a ped");
        }
        None
    }

    fn is_animal(&mut self, host: &mut dyn Host, e: Entity) -> bool {
        (host.call_entity_raw(NATIVE_GET_IS_ANIMAL, e) & 0xff) != 0
    }

    fn is_friend(&mut self, host: &mut dyn Host, e: Entity, player: Ped) -> bool {
        if self.friend_off {
            return true;
        }
        let mine = host.get_rel_group(player);
        if host.native_last_fault() != 0 {
            self.friend_off = true;
        }
        let theirs = host.get_rel_group(e);
        if host.native_last_fault() != 0 {
            self.friend_off = true;
        }
        if self.friend_off || (mine != 0 && theirs == mine) {
            return true;
        }
        let v = host.relationship(e, player);
        let pet = host.relationship(self.st.ped, player);
        self.friend_off = v.is_none() || pet.is_none();
        if self.friend_off {
            return true;
        }
        let v = v.unwrap_or(0);
        let pet = pet.unwrap_or(0);
        v != 0 && v == pet
    }

    fn closest_to_reticle(&mut self, host: &mut dyn Host, player: Ped, aiming: bool) -> Option<Entity> {
        let pc = host.coords(player);
        let mut best = 1e9f32;
        let mut best_off = 0.0f32;
        let mut best_d = 0.0f32;
        let mut out = Entity::default();
        let mut seen = 0;
        let nearby = host.nearby_peds(player);
        for e in nearby {
            if self.target_unusable(host, e, player).is_some() {
                continue;
            }
            let mut at = host.coords(e);
            let d = dist3(pc, at);
            if d > K_RETICLE_RANGE {
                continue;
            }
            at.z += 0.3;
            let Some((x, y)) = host.screen_pos(at) else {
                continue;
            };
            seen += 1;
            let dx = (x - 0.5) * (16.0 / 9.0);
            let dy = y - 0.5;
            let off = (dx * dx + dy * dy).sqrt();
            if off > (if aiming { 0.12 } else { 0.20 }) + 0.6 / d.max(2.0) || self.is_friend(host, e, player) {
                continue;
            }
            let score = off
                + d * 0.002
                + if self.is_animal(host, e) { 0.1 } else { 0.0 }
                + if self.out_of_fight(host, e) != 0 { 0.1 } else { 0.0 };
            if score >= best {
                continue;
            }
            best = score;
            best_off = off;
            best_d = d;
            out = e;
        }
        if out.valid() {
            logf!(
                "attack: near reticle, off={:.3} at {:.1} m, {} peds on screen",
                best_off,
                best_d,
                seen
            );
            Some(out)
        } else {
            None
        }
    }

    fn aim_memory_tick(&mut self, host: &mut dyn Host) {
        let now = host.now_ms();
        if now - self.aim_last < 50 {
            return;
        }
        self.aim_last = now;
        let idx = host.player_index();
        if !host.free_aiming(idx) {
            return;
        }
        let Some(t) = host.free_aim_target(idx) else {
            return;
        };
        if !host.is_entity_a_ped(t) {
            return;
        }
        self.last_aimed = t;
        self.last_aimed_at = now;
    }

    fn acquire_attack_target(
        &mut self,
        host: &mut dyn Host,
        aimed_only: bool,
    ) -> Option<(Entity, &'static str)> {
        let player = host.player_ped();
        let idx = host.player_index();
        if host.free_aiming(idx) {
            if let Some(t) = host.free_aim_target(idx) {
                if let Some(why) = self.target_unusable(host, t, player) {
                    logf!("attack: free_aim rejected ({})", why);
                } else {
                    return Some((t, "free_aim"));
                }
            }
        }
        if let Some(t) = host.player_target(idx) {
            if let Some(why) = self.target_unusable(host, t, player) {
                logf!("attack: player_target rejected ({})", why);
            } else {
                return Some((t, "player_target"));
            }
        }
        if self.last_aimed.valid()
            && host.now_ms() - self.last_aimed_at < K_AIM_MEMORY_MS
            && self.target_unusable(host, self.last_aimed, player).is_none()
        {
            return Some((self.last_aimed, "just_aimed"));
        }
        let aiming = host.free_aiming(idx);
        if let Some(e) = self.closest_to_reticle(host, player, aiming) {
            return Some((e, "near_reticle"));
        }
        if aimed_only {
            return None;
        }
        let at = host.coords(player);
        let mut best = K_ATTACK_ACQUIRE_RANGE;
        let mut out = Entity::default();
        let nearby = host.nearby_peds(player);
        for e in nearby {
            if self.target_unusable(host, e, player).is_some() || self.is_animal(host, e) {
                continue;
            }
            let d = dist3(at, host.coords(e));
            if d >= best || self.is_friend(host, e, player) || self.out_of_fight(host, e) != 0 {
                continue;
            }
            best = d;
            out = e;
        }
        if out.valid() {
            Some((out, "nearest"))
        } else {
            None
        }
    }

    // -----------------------------------------------------------------------
    // Attack
    // -----------------------------------------------------------------------

    fn arm_pet_for_lethal_combat(&mut self, host: &mut dyn Host) {
        if !self.attack_capability_decision().allowed {
            return;
        }
        if self.attack_armed {
            return;
        }
        self.attack_armed = true;
        let ped = self.st.ped;
        host.set_ped_combat_ability(ped, 2);
        host.set_ped_combat_attributes(ped, 5, true);
        host.set_ped_combat_attributes(ped, 46, true);
        host.set_can_ragdoll(ped, true);
        host.set_ai_melee_weapon_damage_modifier(3.5);
        logf!("attack: combat armed ability=2 always_fight=1 melee_mod=3.5");
    }

    fn issue_attack_tasks(&mut self, host: &mut dyn Host, t: Entity, initial: bool) {
        if !self.attack_capability_decision().allowed {
            return;
        }
        let pc = host.coords(self.st.ped);
        let tc = host.coords(t);
        let d = dist3(pc, tc);
        logf!(
            "attack: {} target a={:016X} b={:016X} at ({:.1},{:.1},{:.1}) dist={:.1}",
            if initial { "engage" } else { "reissue" },
            t.a,
            t.b,
            tc.x,
            tc.y,
            tc.z,
            d
        );
        self.arm_pet_for_lethal_combat(host);
        let ped = self.st.ped;
        host.clear_tasks(ped, false);
        host.set_blocking(ped, true);
        let charge = self.cfg.attack_charge && d > 3.0;
        logf!(
            "attack: {}",
            if charge {
                "TASK_COMBAT_ANIMAL_CHARGE_PED"
            } else {
                "TASK_COMBAT_PED"
            }
        );
        host.task_combat(ped, t, charge);
        if charge && host.native_last_fault() != 0 {
            logf!(
                "attack: charge task fault={} - falling back to TASK_COMBAT_PED",
                host.native_last_fault()
            );
            host.task_combat(ped, t, false);
        }
        self.st.last_attack_task = host.now_ms();
    }

    fn pet_engaged(&mut self, host: &mut dyn Host, t: Entity) -> bool {
        if !host.ped_simulated(self.st.ped) {
            return true;
        }
        let ped = self.st.ped;
        if (host.call_entity_raw(NATIVE_GET_PED_IS_GRAPPLING, ped) & 0xff) != 0 {
            return true;
        }
        same_entity(host.get_current_target_for_ped(ped), t)
            || same_entity(host.get_melee_target_for_ped(ped), t)
    }

    fn tick_attack(&mut self, host: &mut dyn Host) {
        if self.st.mode != Mode::Attacking || !self.alive(host) {
            return;
        }
        let now = host.now_ms();
        let t = self.st.attack_target;
        let player = host.player_ped();
        if let Some(why) = self.target_unusable(host, t, player) {
            logf!("attack: target lost ({}) — return to follow", why);
            self.clear_attack_state(host);
            self.last_attack_dps = 0;
            self.attack_armed = false;
            self.apply_follow(host);
            let text = tr(self.lang(), "status_following").to_string();
            self.toast(host, &text);
            return;
        }
        let limit_ms = if self.cfg.attack_hold {
            (self.cfg.hold_seconds * 1000.0) as u64
        } else {
            K_ATTACK_TIMEOUT_MS
        };
        if self.st.attack_since != 0 && now - self.st.attack_since > limit_ms {
            logf!("attack: timeout {} ms — return to follow", limit_ms);
            self.auto_not_before = self.script_ms + K_AUTO_BACKOFF_MS;
            self.clear_attack_state(host);
            self.last_attack_dps = 0;
            self.attack_armed = false;
            self.apply_follow(host);
            return;
        }
        let d = dist3(host.coords(self.st.ped), host.coords(t));
        let in_melee = d <= 1.5;

        if self.hold_active {
            let mut aimed;
            let idx = host.player_index();
            let mut aiming = false;
            if host.free_aiming(idx) {
                aiming = host.free_aiming_at(idx, t);
                if !aiming {
                    if let Some(a) = host.free_aim_target(idx) {
                        aimed = a;
                        aiming = same_entity(aimed, t);
                    }
                }
            }
            if !aiming {
                if let Some(a) = host.player_target(idx) {
                    aimed = a;
                    aiming = same_entity(aimed, t);
                }
            }
            if aiming {
                self.hold_not_aiming_since = 0;
            } else if self.hold_not_aiming_since == 0 {
                self.hold_not_aiming_since = now;
            } else if now - self.hold_not_aiming_since >= 500 {
                self.hold_aim_armed = true;
            }
            if aiming && self.hold_aim_armed && self.hold_pin_seen == 0 && self.cfg.hold_kill_below > 0 {
                self.hold_player_shoots = true;
            }
            if aiming && self.hold_aim_armed && self.hold_pin_seen != 0 && self.hold_protected {
                self.hold_spare = false;
                self.hold_drop_protection(host, t);
                if same_entity(self.hold_pending, t) {
                    self.hold_pending_due = 0;
                }
                logf!("hold: player aims at the pinned target - no longer protected");
                let text = tr(self.lang(), "target_released").to_string();
                host.toast(&text, ToastKind::Danger, 2800);
            } else {
                self.hold_protect_tick(host, t, d, self.script_ms);
                self.hold_force_tick(host, t, d, self.script_ms);
                self.pin_tick(host, t, d);
                if now - self.hold_last_log >= 3000 {
                    self.hold_last_log = now;
                    let hp = host.get_entity_health(t);
                    let rag = host.is_ragdoll(t);
                    logf!(
                        "hold: holding dist={:.2} health={} pinned={} ragdoll={}",
                        d,
                        hp,
                        self.pin_target.valid() as i32,
                        rag as i32
                    );
                }
            }
        }

        if self.cfg.attack_lethal && in_melee && !self.hold_attack {
            self.arm_pet_for_lethal_combat(host);
            if self.last_attack_dps == 0 {
                self.last_attack_dps = now;
            }
            let dt = (now - self.last_attack_dps) as f32 / 1000.0;
            if dt >= 0.05 {
                let dmg = self.cfg.attack_dps * dt;
                let before = host.get_entity_health(t);
                host.apply_damage_to_ped(t, dmg, true, self.st.ped);
                let mut after = host.get_entity_health(t);
                if after >= before && before > 0 {
                    let mut next = before - (dmg + 0.5) as i32;
                    if next < 0 {
                        next = 0;
                    }
                    host.set_entity_health(t, next);
                    after = next;
                }
                logf!(
                    "attack: lethal dps={:.1} dt={:.2} dmg={:.1} health {} -> {} dist={:.2}",
                    self.cfg.attack_dps,
                    dt,
                    dmg,
                    before,
                    after,
                    d
                );
                self.last_attack_dps = now;
            }
            if d > 2.2 && now - self.st.last_attack_task >= K_ATTACK_REISSUE_MS {
                self.issue_attack_tasks(host, t, false);
            }
        } else {
            self.last_attack_dps = 0;
            if d < 8.0 || d < self.chase_best - 1.0 {
                self.chase_best = d;
                self.chase_since = now;
            }
            let stuck = now - self.chase_since >= 5000;
            let forcing = self.hold_forcing(self.script_ms);
            let engaged = self.pet_engaged(host, t);
            if forcing || (engaged && !stuck) {
                self.st.last_attack_task = now;
            } else if (now - self.st.last_attack_task >= K_ATTACK_REISSUE_MS
                || stuck
                || (self.force_at != 0 && self.hold_pin_seen == 0))
                && host.ped_simulated(self.st.ped)
            {
                self.force_at = 0;
                if stuck {
                    logf!("attack: stuck {:.1} m away - restarting the task", d);
                }
                self.issue_attack_tasks(host, t, false);
                self.chase_best = d;
                self.chase_since = now;
            }
        }
    }

    fn start_attack(&mut self, host: &mut dyn Host, t: Entity, src: &str, automatic: bool) {
        if !self.attack_capability_decision().allowed {
            self.log_attack_capability_denied(host);
            return;
        }
        if self.rise != Rise::None {
            self.stand_now(host);
        }
        let tc = host.coords(t);
        let d = dist3(host.coords(self.st.ped), tc);
        logf!(
            "attack: acquired via {} a={:016X} b={:016X} coords=({:.1},{:.1},{:.1}) dist={:.1}",
            src,
            t.a,
            t.b,
            tc.x,
            tc.y,
            tc.z,
            d
        );
        self.clear_attack_state(host);
        self.st.attack_target = t;
        self.st.attack_since = host.now_ms();
        self.stand_now(host);
        self.st.mode = Mode::Attacking;
        self.last_attack_dps = 0;
        self.attack_armed = false;
        self.hold_begin(host, t);
        self.issue_attack_tasks(host, t, true);
        self.chase_best = d;
        self.chase_since = host.now_ms();
        let nm = self.name().to_string();
        let buf = fmt_args(tr(self.lang(), "engaging_fmt"), &[&nm]);
        self.st.status = buf.clone();
        self.toast(host, &buf);
        self.auto_attack = automatic;
        self.auto_fight_seen = self.script_ms;
        self.auto_started = self.script_ms;
        if !automatic {
            self.auto_paused = false;
        }
        let player = host.player_ped();
        let rel = host.relationship(t, player);
        let ok = rel.is_some();
        let relv = rel.unwrap_or(0);
        let rg = host.get_rel_group(t);
        let prg = host.get_rel_group(player);
        logf!(
            "attack: target relationship to player={} ok={} group={:08X}, player's group={:08X}",
            relv,
            ok as i32,
            rg,
            prg
        );
    }

    fn attack_acquire(&mut self, host: &mut dyn Host, aimed_only: bool) -> bool {
        let Some((t, src)) = self.acquire_attack_target(host, aimed_only) else {
            return false;
        };
        self.attack_wanted_until = 0;
        if self.st.mode == Mode::Attacking && same_entity(t, self.st.attack_target) {
            self.auto_attack = false;
            self.auto_paused = false;
            logf!("attack: already on that target");
            return true;
        }
        self.start_attack(host, t, src, false);
        true
    }

    /// `pet_cmd_attack`.
    pub fn cmd_attack(&mut self, host: &mut dyn Host, aimed_only: bool) {
        if !self.attack_capability_decision().allowed {
            self.attack_wanted_until = 0;
            self.log_attack_capability_denied(host);
            return;
        }
        if !self.cmds_allowed(host) {
            let al = self.alive(host);
            logf!("attack: refused — op={} alive={}", self.op as i32, al as i32);
            return;
        }
        if !self.settings.attack_enabled {
            logf!("attack: refused — attack_enabled=0");
            let text = tr(self.lang(), "status_no_target").to_string();
            self.toast(host, &text);
            return;
        }
        if self.st.carried || self.st.in_vehicle || self.st.veh_hitch || self.st.veh_escort {
            logf!("attack: refused — carried/in_vehicle/hitch/escort");
            return;
        }
        if self.attack_acquire(host, aimed_only) {
            return;
        }
        if aimed_only {
            self.attack_wanted_until = host.now_ms() + K_ATTACK_BUFFER_MS;
            return;
        }
        logf!("attack: no valid target — keep following");
        self.st.status = tr(self.lang(), "status_no_target").to_string();
        self.status_toast(host);
        self.attack_wanted_until = 0;
    }

    // -----------------------------------------------------------------------
    // Out-of-fight checks / auto defend
    // -----------------------------------------------------------------------

    fn head_height(&mut self, host: &mut dyn Host, e: Entity) -> f32 {
        let bone = host.ped_bone_index(e, K_BONE_HEAD);
        if bone <= 0 || host.native_last_fault() != 0 {
            return -9.0;
        }
        let h = host.world_pos_of_bone(e, bone);
        let c = host.coords(e);
        if host.native_last_fault() != 0 || dist3(h, c) > 1.5 {
            return -9.0;
        }
        h.z - c.z
    }

    fn out_bits(&mut self, host: &mut dyn Host, e: Entity) -> i32 {
        if !host.ped_simulated(e) {
            return 0;
        }
        let head = if self.is_animal(host, e) {
            -9.0
        } else {
            self.head_height(host, e)
        };
        let mut bits = 0;
        if (host.call_entity_raw(NATIVE_IS_PED_FATALLY_INJURED, e) & 0xff) != 0 {
            bits |= 1;
        }
        if (host.call_entity_raw(NATIVE_IS_PED_IN_WRITHE, e) & 0xff) != 0 {
            bits |= 2;
        }
        if (host.call_entity_raw(NATIVE_WAS_PED_KNOCKED_OUT, e) & 0xff) != 0 {
            bits |= 4;
        }
        if (host.call_entity_raw(NATIVE_IS_PED_CUFFED, e) & 0xff) != 0 {
            bits |= 8;
        }
        if head > -5.0 && head < 0.2 {
            bits |= 16;
        }
        bits
    }

    fn out_of_fight(&mut self, host: &mut dyn Host, e: Entity) -> i32 {
        self.out_bits(host, e) & !1
    }

    fn auto_skipped(&self, e: Entity, now: u64) -> bool {
        self.auto_skips
            .iter()
            .any(|k| now < k.until && same_entity(e, k.ped))
    }

    fn fights(&mut self, host: &mut dyn Host, e: Entity, who: Ped) -> bool {
        same_entity(host.get_current_target_for_ped(e), who)
            || same_entity(host.get_melee_target_for_ped(e), who)
    }

    fn auto_spare(&mut self, e: Entity) {
        let i = self.auto_skip_next;
        self.auto_skips[i] = AutoSkip {
            ped: e,
            until: self.script_ms + 20000,
        };
        self.auto_skip_next = (self.auto_skip_next + 1) % 6;
    }

    fn auto_defend_tick(&mut self, host: &mut dyn Host) {
        let now = self.script_ms;
        if self.auto_backoff {
            self.auto_backoff = false;
            self.auto_not_before = now + K_AUTO_BACKOFF_MS;
        }
        if !self.cfg.auto_defend
            || !self.settings.attack_enabled
            || !self.alive(host)
            || now - self.auto_last_scan < K_AUTO_SCAN_MS
        {
            return;
        }
        self.auto_last_scan = now;
        let player = host.player_ped();
        if !host.does_exist(player) || host.is_dead(player) {
            return;
        }
        if self.st.mode == Mode::Attacking {
            if !self.auto_attack {
                return;
            }
            let t = self.st.attack_target;
            if self.hold_pin_seen == 0 && host.does_exist(t) && host.ped_simulated(t) {
                let out = self.out_of_fight(host, t);
                if out == 0 || now - self.auto_started < 1000 {
                    self.auto_up_at = now;
                }
                let hopeless = self.force_tries >= K_AUTO_HOPELESS_TRIES && !self.hold_forcing(now);
                if hopeless || now - self.auto_up_at >= 1000 {
                    logf!(
                        "auto: leaving this target (out={}, {} tackle tries)",
                        out,
                        self.force_tries
                    );
                    if hopeless {
                        self.auto_spare(t);
                    }
                    self.apply_follow(host);
                    return;
                }
            }
            let fight_now = (self.hold_active && self.hold_pin_seen != 0)
                || (host.does_exist(t)
                    && (self.fights(host, t, player) || self.fights(host, t, self.st.ped)));
            if fight_now {
                self.auto_fight_seen = now;
            } else if now - self.auto_fight_seen > K_AUTO_GIVE_UP_MS {
                logf!("auto: target stopped fighting - back to follow");
                self.apply_follow(host);
            }
            return;
        }
        if (self.st.mode != Mode::Following && !self.home_roam && !self.sniffing)
            || self.attack_wanted_until != 0
        {
            return;
        }
        if self.op != PetOp::Ready
            || self.st.carried
            || self.st.in_vehicle
            || self.st.veh_hitch
            || self.st.veh_escort
        {
            return;
        }
        if host.in_any_vehicle(player) {
            return;
        }
        let at = host.coords(player);
        let mut close_by: Vec<(f32, Entity)> = Vec::new();
        for e in host.nearby_peds(player) {
            if !host.does_exist(e) {
                continue;
            }
            let d = dist3(at, host.coords(e));
            if d < K_AUTO_RANGE {
                close_by.push((d, e));
            }
        }
        close_by.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
        let mut enemy = Entity::default();
        let mut asked = 0;
        for &(_d, e) in &close_by {
            if self.target_unusable(host, e, player).is_some() || host.in_any_vehicle(e) {
                continue;
            }
            asked += 1;
            if asked > 24 {
                break;
            }
            if !self.fights(host, e, player) || self.is_friend(host, e, player) {
                continue;
            }
            if self.auto_skipped(e, now) || self.out_of_fight(host, e) != 0 {
                continue;
            }
            enemy = e;
            break;
        }
        if enemy.valid() {
            self.auto_enemy_seen = now;
        }
        if asked != 0 && now - self.auto_told > 5000 {
            self.auto_told = now;
            let mut combat = 0;
            let mut at_player = 0;
            let mut who = String::new();
            for &(d, e) in &close_by {
                if !host.does_exist(e) || !host.ped_simulated(e) {
                    continue;
                }
                if host.is_ped_in_combat(e, player) {
                    combat += 1;
                }
                if !self.fights(host, e, player) {
                    continue;
                }
                at_player += 1;
                if who.len() < 600 {
                    let hp = host.get_entity_health(e);
                    let ob = self.out_bits(host, e);
                    let hh = self.head_height(host, e);
                    let rag = host.is_ragdoll(e);
                    let dead = host.is_dead(e);
                    who.push_str(&format!(
                        " [{:.1}m hp={} out={} head={:.2} ragdoll={} dead={}]",
                        d,
                        hp,
                        ob,
                        hh,
                        rag as i32,
                        dead as i32
                    ));
                }
            }
            if combat != 0 || at_player != 0 {
                let hh = self.head_height(host, player);
                logf!("auto: player's own head height {:.2} (standing = reference)", hh);
                let wait = if now < self.auto_not_before {
                    self.auto_not_before - now
                } else {
                    0
                };
                logf!(
                    "auto: {} near, {} in combat, {} targeting the player, paused={} wait={} ms, picked={}{}",
                    close_by.len(),
                    combat,
                    at_player,
                    self.auto_paused as i32,
                    wait,
                    enemy.valid() as i32,
                    who
                );
            }
        }
        if self.auto_paused {
            if now - self.auto_enemy_seen > K_AUTO_CALM_MS {
                self.auto_paused = false;
            }
            return;
        }
        if enemy.valid() && now >= self.auto_not_before {
            self.start_attack(host, enemy, "auto_defend", true);
        }
    }

    // -----------------------------------------------------------------------
    // Order bookkeeping
    // -----------------------------------------------------------------------

    fn stand_now(&mut self, host: &mut dyn Host) {
        if !self.alive(host)
            || (self.st.mode != Mode::Staying && self.rise == Rise::None)
            || !host.is_task_active(self.st.ped, K_TASK_IN_POSE)
        {
            return;
        }
        self.rise = Rise::None;
        let ped = self.st.ped;
        host.clear_tasks(ped, true);
        self.sit_pose = -1;
    }

    fn player_called_off(&mut self, host: &mut dyn Host) {
        self.end_play(host, "order");
        self.attack_wanted_until = 0;
        self.auto_paused = true;
        self.home_declined = true;
        self.home_roam = false;
        self.auto_enemy_seen = self.script_ms;
    }

    fn attack_wanted_tick(&mut self, host: &mut dyn Host) {
        if self.attack_wanted_until == 0 {
            return;
        }
        if !self.attack_capability_decision().allowed {
            self.attack_wanted_until = 0;
            self.log_attack_capability_denied(host);
            return;
        }
        let now = host.now_ms();
        let allowed = self.cmds_allowed(host);
        if !allowed
            || self.st.carried
            || self.st.in_vehicle
            || self.st.veh_hitch
            || self.st.veh_escort
        {
            self.attack_wanted_until = 0;
        } else if now >= self.attack_wanted_until {
            self.attack_wanted_until = 0;
            logf!("attack: nobody near the reticle, ignored");
            let text = tr(self.lang(), "status_no_target").to_string();
            self.toast(host, &text);
        } else if now - self.attack_wanted_last >= 60 {
            self.attack_wanted_last = now;
            self.attack_acquire(host, true);
        }
    }

    /// `pet_lethal`.
    pub fn is_lethal(&self) -> bool {
        self.lethal
    }

    /// `pet_at_home`.
    pub fn at_home(&mut self, host: &mut dyn Host) -> bool {
        let p = host.player_ped();
        let at = host.coords(p);
        self.home_index(at, K_HOME_RADIUS) >= 0
    }

    /// `pet_toggle_home`.
    pub fn toggle_home(&mut self, host: &mut dyn Host) {
        let p = host.player_ped();
        let at = host.coords(p);
        if host.native_last_fault() != 0 {
            return;
        }
        let i = self.home_index(at, K_HOME_RADIUS);
        if i >= 0 {
            let mut pos = 0usize;
            for _ in 0..i {
                match self.settings.homes[pos..].find(';') {
                    Some(k) => pos = pos + k + 1,
                    None => {
                        pos = self.settings.homes.len();
                        break;
                    }
                }
            }
            let e = self.settings.homes[pos..].find(';').map(|k| pos + k);
            match e {
                Some(k) => {
                    self.settings.homes.replace_range(pos..k + 1, "");
                }
                None => {
                    self.settings.homes.truncate(pos);
                }
            }
            if self.settings.homes.ends_with(';') {
                self.settings.homes.pop();
            }
        } else {
            let b = format!("{:.1},{:.1},{:.1}", at.x, at.y, at.z);
            if !self.settings.homes.is_empty() {
                self.settings.homes.push(';');
            }
            self.settings.homes.push_str(&b);
            self.home_declined = false;
        }
        logf!(
            "home: {} at ({:.1},{:.1},{:.1}), homes=\"{}\"",
            if i >= 0 { "removed" } else { "added" },
            at.x,
            at.y,
            at.z,
            self.settings.homes
        );
        self.save_now();
        let key = if i >= 0 { "home_gone" } else { "home_set" };
        let text = tr(self.lang(), key).to_string();
        self.toast(host, &text);
    }

    /// `pet_cmd_play`.
    pub fn cmd_play(&mut self, host: &mut dyn Host) {
        let p = host.player_ped();
        if host.in_any_vehicle(p) {
            logf!("play: refused, player in a vehicle");
            return;
        }
        if !self.play {
            self.cmd_roam(host);
            if !self.alive(host) || self.st.mode != Mode::Roaming {
                return;
            }
            self.play = true;
            self.reset_hand();
            self.play_settle(host);
            logf!("play: on");
            self.begin_companion_play(crate::features::play::PlayKind::Chase);
        }
        let h = host.joaat("weapon_sports_flying_disc");
        let player = host.player_ped();
        let disc = host.give_weapon(player, h);
        let text = tr(self.lang(), if disc { "play_on" } else { "play_off" }).to_string();
        self.toast(host, &text);
    }

    /// `pet_toggle_lethal`.
    pub fn toggle_lethal(&mut self, host: &mut dyn Host) {
        self.lethal = !self.lethal;
        logf!("lethal: {}", if self.lethal { "ON" } else { "off" });
        let key = if self.lethal { "lethal_on" } else { "lethal_off" };
        let text = tr(self.lang(), key).to_string();
        host.toast(
            &text,
            if self.lethal {
                ToastKind::Danger
            } else {
                ToastKind::Normal
            },
            2800,
        );
    }

    // -----------------------------------------------------------------------
    // Health / quiet / feed / pet
    // -----------------------------------------------------------------------

    fn heal(&mut self, host: &mut dyn Host, part: f32, why: &str) {
        if !self.alive(host) {
            return;
        }
        let ped = self.st.ped;
        let max = host.get_entity_max_health(ped);
        let hp = host.get_entity_health(ped);
        if max <= 0 || hp >= max {
            return;
        }
        let to = max.min(hp + (max as f32 * part + 0.5) as i32);
        host.set_entity_health(ped, to);
        let after = host.get_entity_health(ped);
        logf!("health: {} -> {} of {} ({})", hp, after, max, why);
    }

    fn tick_health(&mut self, host: &mut dyn Host) {
        if self.script_ms - self.health_last < 1000 || !self.alive(host) {
            return;
        }
        self.health_last = self.script_ms;
        let invincible = self.effective_invincible();
        if invincible {
            host.set_invincible(self.st.ped, true);
        }
        let ped = self.st.ped;
        let hp = host.get_entity_health(ped);
        let max = host.get_entity_max_health(ped);
        if !same_entity(self.health_before_for, ped) {
            self.health_before = hp;
        }
        self.health_before_for = ped;
        if hp < self.health_before {
            self.hurt_at = self.script_ms;
            logf!("health: hurt, {} -> {} of {}", self.health_before, hp, max);
        }
        self.health_before = hp;
        if !invincible && self.st.mode != Mode::Downed {
            let writhing = host.is_ped_in_writhe(ped)
                || (host.call_entity_raw(NATIVE_IS_PED_IN_WRITHE, ped) & 0xff) != 0;
            let fatal = host.is_ped_fatally_injured(ped)
                || (host.call_entity_raw(NATIVE_IS_PED_FATALLY_INJURED, ped) & 0xff) != 0;
            if hp <= 0 || writhing || fatal {
                self.enter_downed(host);
                return;
            }
        }
        if max > 0
            && hp < max
            && self.st.mode != Mode::Attacking
            && self.st.mode != Mode::Downed
            && self.script_ms - self.hurt_at > 10000
        {
            host.set_entity_health(ped, max.min(hp + 1.max(max / 30)));
            self.health_before = host.get_entity_health(ped);
        }
    }

    fn tick_quiet(&mut self, host: &mut dyn Host) {
        if self.script_ms - self.quiet_last < 100 {
            return;
        }
        self.quiet_last = self.script_ms;
        if !self.alive(host) {
            if self.quiet_muted && host.does_exist(self.quiet_for) {
                host.stop_speaking(self.quiet_for, false);
            }
            self.quiet_muted = false;
            return;
        }
        if !same_entity(self.quiet_for, self.st.ped) {
            self.quiet_for = self.st.ped;
            self.quiet_muted = false;
            self.quiet_was_playing = false;
            self.quiet_barked = 0;
            self.quiet_refreshed = 0;
        }
        let every = self.cfg.idle_bark_s.max(0) as u64 * 1000;
        let free = every == 0
            || self.st.mode == Mode::Attacking
            || self.sniffing
            || self.excited;
        let playing = host.speech_playing(self.st.ped);
        if playing && !self.quiet_was_playing {
            let what = host.last_speech(self.st.ped);
            if free || self.quiet_barked == 0 || self.script_ms - self.quiet_barked >= every {
                if !free {
                    self.quiet_barked = self.script_ms;
                }
                logf!(
                    "quiet: bark {:08X} let through{}",
                    what,
                    if free { " (busy)" } else { "" }
                );
            } else {
                host.stop_speech(self.st.ped);
                logf!(
                    "quiet: bark {:08X} hushed, {} s since the last",
                    what,
                    (self.script_ms - self.quiet_barked) / 1000
                );
            }
        }
        self.quiet_was_playing = playing;
        let mute = !free && self.quiet_barked != 0 && self.script_ms - self.quiet_barked < every;
        if mute != self.quiet_muted || (self.quiet_muted && self.script_ms - self.quiet_refreshed > 2000) {
            host.stop_speaking(self.st.ped, mute);
            self.quiet_muted = mute;
            self.quiet_refreshed = self.script_ms;
        }
    }

    /// `pet_apply_invincible`.
    pub fn apply_invincible(&mut self, host: &mut dyn Host) {
        if self.alive(host) {
            host.set_invincible(self.st.ped, self.effective_invincible());
        }
    }

    /// `pet_hurt`.
    pub fn hurt(&mut self, host: &mut dyn Host) -> bool {
        if !self.alive(host) {
            return false;
        }
        let max = host.get_entity_max_health(self.st.ped);
        max > 0 && host.get_entity_health(self.st.ped) * 2 < max
    }

    /// `pet_cmd_feed`.
    pub fn cmd_feed(&mut self, host: &mut dyn Host) {
        if !self.cmds_allowed(host) || matches!(self.st.mode, Mode::Downed | Mode::Dead) {
            return;
        }
        let now = host.now_ms();
        if now - self.st.last_feed < 8000 {
            return;
        }
        self.st.last_feed = now;
        self.settings.hunger = 100.0f32.min(self.settings.hunger + 35.0);
        self.settings.affection = 100.0f32.min(self.settings.affection + 5.0);
        self.heal(host, 1.0, "fed");
        self.st.status = tr(self.lang(), "status_fed").to_string();
        self.status_toast(host);
        self.dirty = true;
    }

    /// `pet_cmd_pet`: Num7 praise. Keeps the affection / heal reward and counts as one bond hit.
    pub fn cmd_pet(&mut self, host: &mut dyn Host) {
        if !self.cmds_allowed(host)
            || self.st.carried
            || matches!(self.st.mode, Mode::Downed | Mode::Dead)
        {
            return;
        }
        let now = host.now_ms();
        let cooldown = K_BOND_COOLDOWN_CAP_MS.min(self.cfg.bond_cooldown_ms.max(1) as u64);
        if now - self.st.last_pet < cooldown {
            return;
        }
        let player = host.player_ped();
        let a = host.coords(player);
        let b = host.coords(self.st.ped);
        if dist3(a, b) > 3.5 {
            return;
        }
        self.st.last_pet = now;
        self.settings.affection = 100.0f32.min(self.settings.affection + 20.0);
        self.heal(host, 0.25, "petted");
        self.apply_bond_pat(host, "pet");
        self.st.status = tr(self.lang(), "status_petted").to_string();
        self.status_toast(host);
        self.dirty = true;
    }

    // -----------------------------------------------------------------------
    // Looks
    // -----------------------------------------------------------------------

    /// Forget the look state for the current ped: the next look tick re-asks the saved look
    /// and drops any pending confirmation from the previous ped.
    fn reset_look_state(&mut self) {
        self.look_for = Ped::default();
        self.look_asked = 0;
        self.look_pending = None;
        self.look_retry_look = 0;
        self.look_retry_at = 0;
    }

    fn tick_look(&mut self, host: &mut dyn Host) {
        host.look_tick();
        if !self.alive(host) || self.op != PetOp::Ready || host.look_busy() {
            return;
        }
        let breed = self.breed();
        let model = host.get_entity_model(self.st.ped);
        if model != breed.hash64 {
            return;
        }
        let all = looks::looks_of(breed.id);
        if all.is_empty() {
            return;
        }
        // A saved look the breed has no outfit for (none yet, or a stale id) falls back to the
        // first outfit, the same test the step/label use.
        let saved = looks::saved_look(&self.settings.looks, breed.id);
        if looks::look_index(all, saved).is_none() {
            looks::save_look(&mut self.settings.looks, breed.id, all[0]);
            self.dirty = true;
            logf!(
                "look: saved {:08X} is not in the {} table — using {:08X}",
                saved,
                breed.id,
                all[0]
            );
        }
        let want = looks::saved_look(&self.settings.looks, breed.id);
        let fresh = !same_entity(self.look_for, self.st.ped);
        if fresh && host.now_ms().saturating_sub(self.ready_at) < 700 {
            return;
        }
        // The request and the result are separate: `wear_look` accepts a request, and only the
        // host's applied outcome (`look_wear_result == Some(true)`) means the real ped now wears
        // the look, so `gets` is logged after `outfit: applied`, never on mere acceptance.
        if let Some((ped, look)) = self.look_pending {
            if same_entity(ped, self.st.ped) {
                match host.look_wear_result(ped, look) {
                    Some(true) => {
                        self.look_pending = None;
                        let idx = looks::look_index(all, look).map(|i| i as i32 + 1).unwrap_or(0);
                        logf!("look: {} gets {:08X} ({} of {})", breed.id, look, idx, all.len());
                    }
                    Some(false) => {
                        // The host already logged `outfit: refused ... reason=...` (or timeout).
                        self.look_pending = None;
                        if self.look_asked == look {
                            self.look_asked = 0;
                        }
                        self.look_retry_look = look;
                        self.look_retry_at = host.now_ms().saturating_add(K_LOOK_RETRY_MS);
                        logf!(
                            "look: {} refused {:08X} retry_after_ms={}",
                            breed.id,
                            look,
                            K_LOOK_RETRY_MS
                        );
                    }
                    None => return,
                }
            } else {
                self.look_pending = None;
            }
        }
        if !fresh && want == self.look_asked {
            return;
        }
        if !fresh && want == self.look_retry_look && host.now_ms() < self.look_retry_at {
            return;
        }
        // The outfit the game reports for a ped is an id of its own for every pet, so it is only
        // logged here; the saved look is asked for whenever it has not been asked for yet.
        let equipped = host.equipped_look(self.st.ped);
        let seen = (model, equipped, want, fresh);
        if self.look_log != seen {
            self.look_log = seen;
            logf!(
                "look: tick model=0x{:016X} equipped={:08X} want={:08X} fresh={}",
                model,
                equipped,
                want,
                fresh as i32
            );
        }
        self.look_for = self.st.ped;
        if host.wear_look(self.st.ped, want) {
            // Request accepted; `gets` waits for the host's applied outcome.
            self.look_asked = want;
            self.look_pending = Some((self.st.ped, want));
            self.look_retry_look = 0;
            self.look_retry_at = 0;
        } else {
            // Refused before any request handle existed; host logged the exact reason.
            self.look_asked = 0;
            self.look_retry_look = want;
            self.look_retry_at = host.now_ms().saturating_add(K_LOOK_RETRY_MS);
            logf!(
                "look: {} refused {:08X} retry_after_ms={}",
                breed.id,
                want,
                K_LOOK_RETRY_MS
            );
        }
    }

    /// `pet_look_step`.
    pub fn look_step(&mut self, dir: i32) {
        let breed = self.breed();
        let all = looks::looks_of(breed.id);
        if all.is_empty() {
            return;
        }
        let n = all.len() as i32;
        let i = looks::look_index(all, looks::saved_look(&self.settings.looks, breed.id))
            .map(|x| x as i32)
            .unwrap_or(-1);
        let look = all[if i < 0 { 0 } else { ((i + dir + n) % n) as usize }];
        looks::save_look(&mut self.settings.looks, breed.id, look);
        self.dirty = true;
        logf!("look: {} -> {:08X}", breed.id, look);
    }

    /// `pet_look_label`.
    pub fn look_label(&self) -> String {
        looks::look_label(&self.settings.looks, self.breed().id)
    }

    pub fn look_position(&self) -> (i32, i32) {
        let breed = self.breed();
        let all = looks::looks_of(breed.id);
        let idx = looks::look_index(all, looks::saved_look(&self.settings.looks, breed.id))
            .map(|i| i as i32)
            .unwrap_or(-1);
        (idx, all.len() as i32)
    }

    // -----------------------------------------------------------------------
    // Roam / carry commands, op machine
    // -----------------------------------------------------------------------

    /// `pet_cmd_roam`.
    pub fn cmd_roam(&mut self, host: &mut dyn Host) {
        self.player_called_off(host);
        self.stand_now(host);
        if !self.cmds_allowed(host) || self.st.in_vehicle || self.st.veh_hitch || self.st.veh_escort {
            let al = self.alive(host);
            logf!(
                "roam: refused op={} alive={} veh={}",
                self.op as i32,
                al as i32,
                self.st.in_vehicle as i32
            );
            return;
        }
        if self.st.carried {
            self.drop_carry(host, "roam cmd");
        }
        self.clear_attack_state(host);
        let ped = self.st.ped;
        self.restore_safe_combat_defaults(host, ped);
        self.st.veh_attempts = 0;
        self.st.veh = Vehicle::default();
        self.st.roam_center = host.coords(ped);
        if !self.issue_roam(host, "command") {
            self.roam_failed(host);
            return;
        }
        self.st.mode = Mode::Roaming;
        self.st.far_since = 0;
        self.st.status = tr(self.lang(), "status_roaming").to_string();
        self.status_toast(host);
        self.begin_companion_play(crate::features::play::PlayKind::Chase);
    }

    /// `pet_cmd_carry`.
    pub fn cmd_carry(&mut self, host: &mut dyn Host) {
        self.home_declined = true;
        if !self.cmds_allowed(host) {
            let al = self.alive(host);
            logf!("pet carry: refused op={} alive={}", self.op as i32, al as i32);
            return;
        }
        if self.st.carried || self.st.mode == Mode::Carried {
            self.drop_carry(host, "toggle");
            return;
        }
        self.start_carry(host);
    }

    fn tick_pet_op_machine(&mut self, host: &mut dyn Host) {
        let now = host.now_ms();
        if self.op == PetOp::Releasing {
            self.tick_release_op(host);
            return;
        }
        if self.op == PetOp::Dismissing {
            self.dismiss_frames += 1;
            self.set_wait_status();
            if !self.dismiss_deleted && self.dismiss_frames > K_DISMISS_DELETE_DELAY_FRAMES {
                let del = self.dismiss_watch;
                if host.spawn_live_pinned() {
                    logf!(
                        "pet dismiss: unpin live handle=0x{:08X} before delete",
                        host.spawn_live_pin_handle()
                    );
                    host.spawn_unpin_live();
                }
                if del.valid() {
                    logf!("pet dismiss: before DELETE_ENTITY a={:016X} b={:016X}", del.a, del.b);
                    host.delete_entity(del);
                }
                self.dismiss_deleted = true;
                self.dismiss_gone_streak = 0;
                logf!(
                    "pet dismiss: delete issued — waiting EXISTS=0 for {} frames",
                    K_DISMISS_GONE_CONFIRM_FRAMES
                );
            }
            let mut gone = !self.dismiss_watch.valid();
            if !gone {
                gone = !host.does_exist(self.dismiss_watch);
            }
            if self.dismiss_deleted {
                if gone {
                    self.dismiss_gone_streak += 1;
                } else {
                    self.dismiss_gone_streak = 0;
                }
            }
            let confirmed_gone =
                self.dismiss_deleted && self.dismiss_gone_streak >= K_DISMISS_GONE_CONFIRM_FRAMES;
            let timed_out = now - self.dismiss_started >= K_DISMISS_GONE_TIMEOUT_MS;
            if confirmed_gone || timed_out {
                logf!(
                    "pet dismiss settled gone_streak={} deleted={} waited={} ms — cooldown {} ms",
                    self.dismiss_gone_streak,
                    self.dismiss_deleted as i32,
                    now - self.dismiss_started,
                    K_OP_COOLDOWN_MS
                );
                host.spawn_unpin_live();
                self.dismiss_watch = Ped::default();
                self.dismiss_deleted = false;
                self.dismiss_gone_streak = 0;
                self.orphan_cleanup(host);
                self.op = PetOp::Cooldown;
                self.cooldown_until = now + K_OP_COOLDOWN_MS;
                self.st.mode = Mode::Dismissed;
                self.set_wait_status();
            }
            return;
        }
        if self.op == PetOp::Cooldown {
            self.set_wait_status();
            if now >= self.cooldown_until {
                logf!("pet op -> Idle (cooldown done)");
                self.op = PetOp::Idle;
                self.st.mode = Mode::Dismissed;
                self.st.status = tr(self.lang(), "status_dismissed").to_string();
            }
        }
    }
}

/// `pet_sniff_info` result.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct SniffInfo {
    /// 1 searching, 2 going/sniffing, 3 telling.
    pub phase: i32,
    pub metres: f32,
    pub dir: i32,
    pub drug: Option<&'static str>,
}

impl Pet {
    // -----------------------------------------------------------------------
    // Sniff / search
    // -----------------------------------------------------------------------

    fn remember_find(&mut self, at: Vector3, for_ms: u64) {
        let i = self.find_count % 32;
        self.finds[i] = Find {
            at,
            until: if for_ms != 0 { self.script_ms + for_ms } else { u64::MAX },
        };
        self.find_count += 1;
    }

    fn found_before(&self, at: Vector3) -> bool {
        for i in 0..self.find_count.min(32) {
            if self.script_ms < self.finds[i].until && dist3(self.finds[i].at, at) < K_SNIFF_SAME {
                return true;
            }
        }
        false
    }

    fn find_drug(
        &mut self,
        host: &mut dyn Host,
        me: Vector3,
        range: f32,
    ) -> Option<(usize, Vector3, Entity)> {
        let mut best: Option<usize> = None;
        let mut best_d = range;
        let part = range.min(10.0);
        let mut centres = Vec::with_capacity(5);
        centres.push(me);
        if range > part {
            centres.push(Vector3::make(me.x + part, me.y, me.z));
            centres.push(Vector3::make(me.x - part, me.y, me.z));
            centres.push(Vector3::make(me.x, me.y + part, me.z));
            centres.push(Vector3::make(me.x, me.y - part, me.z));
        }
        let mut at = Vector3::default();
        let mut what = Entity::default();
        for c in centres {
            let Some(objects) = host.objects_near(c, part) else {
                if !self.sniff_told_objects {
                    logf!("sniff: the game would not list objects");
                }
                self.sniff_told_objects = true;
                return None;
            };
            for e in objects {
                let model = host.get_entity_model(e);
                for (di, d) in K_DRUGS.iter().enumerate() {
                    if d.model != model || host.is_attached(e) {
                        continue;
                    }
                    let p = host.coords(e);
                    let away = dist3(p, me);
                    if away >= best_d || (p.z - me.z).abs() > 4.0 || self.found_before(p) {
                        continue;
                    }
                    best = Some(di);
                    best_d = away;
                    at = p;
                    what = e;
                }
            }
        }
        best.map(|di| (di, at, what))
    }

    fn search_point(&self, i: i32) -> Vector3 {
        let inner = i < K_SEARCH_INNER;
        let r = self.cfg.search_radius * if inner { 0.4 } else { 0.9 };
        let turn = if inner {
            i as f32 * 90.0
        } else {
            (i - K_SEARCH_INNER) as f32 * 45.0
        };
        let a = (self.search_heading + turn) * std::f32::consts::PI / 180.0;
        Vector3::make(
            self.search_at.x - a.sin() * r,
            self.search_at.y + a.cos() * r,
            self.search_at.z,
        )
    }

    fn search_go(&mut self, host: &mut dyn Host) {
        let ped = self.st.ped;
        host.clear_tasks(ped, false);
        let pt = self.search_point(self.search_point);
        host.task_go_to_coord(ped, pt, 3.0);
        self.search_since = self.script_ms;
        self.search_nearer = self.script_ms;
        self.search_closest = 1e9;
    }

    fn search_toast(&mut self, host: &mut dyn Host, en: &str, tur: &str, zh: &str) {
        let fmt = match self.lang() {
            Language::Tr => tur,
            Language::Zh => zh,
            Language::En => en,
        };
        let nm = self.name().to_string();
        let b = fmt_args(fmt, &[&nm]);
        host.toast(&b, ToastKind::Drugs, 4000);
    }

    /// `pet_cmd_search`.
    pub fn cmd_search(&mut self, host: &mut dyn Host) {
        if self.searching {
            logf!("search: called off");
            self.cmd_follow(host);
            return;
        }
        if !self.cmds_allowed(host)
            || self.st.carried
            || self.st.in_vehicle
            || self.st.veh_hitch
            || self.st.veh_escort
            || self.species() != Species::Dog
        {
            let al = self.alive(host);
            logf!("search: refused op={} alive={}", self.op as i32, al as i32);
            return;
        }
        self.player_called_off(host);
        self.auto_paused = false;
        self.stand_now(host);
        let player = host.player_ped();
        self.clear_attack_state(host);
        self.search_at = host.coords(player);
        self.search_heading = host.heading(player);
        self.search_point = 0;
        self.find_count = 0;
        self.searching = true;
        self.sniffing = true;
        self.sniff = Sniff::Searching;
        self.sit_pose = -1;
        self.st.mode = Mode::Staying;
        self.st.status = tr(self.lang(), "status_staying").to_string();
        logf!(
            "search: {:.0} m around ({:.2},{:.2},{:.2})",
            self.cfg.search_radius,
            self.search_at.x,
            self.search_at.y,
            self.search_at.z
        );
        self.search_toast(host, "%s is searching", "%s arıyor", "%s 正在搜寻");
        self.search_go(host);
    }

    fn sniff_end(&mut self, host: &mut dyn Host, why: &str, follow: bool) {
        logf!("sniff: {}", why);
        if self.sniff == Sniff::Going || self.sniff == Sniff::Sniffing {
            let spot = self.sniff_spot;
            self.remember_find(spot, K_SNIFF_AGAIN_MS);
        }
        if self.searching && follow && (self.sniff == Sniff::Going || self.sniff == Sniff::Sniffing) {
            self.sniff = Sniff::Searching;
            let ped = self.st.ped;
            host.clear_tasks(ped, true);
            self.search_go(host);
            return;
        }
        self.sniff = Sniff::None;
        self.sniffing = false;
        self.searching = false;
        if follow && self.can_rise(host) {
            self.begin_rise(host, Rise::Follow);
        } else if follow {
            let ped = self.st.ped;
            host.clear_tasks(ped, true);
            self.apply_follow(host);
        }
    }

    fn sniff_start(&mut self, host: &mut dyn Host) {
        let drug_name = self.sniff_drug.map(|i| K_DRUGS[i].name).unwrap_or("");
        let petc = host.coords(self.st.ped);
        logf!(
            "sniff: {} at ({:.2},{:.2},{:.2}), {:.1} m from the pet",
            drug_name,
            self.sniff_spot.x,
            self.sniff_spot.y,
            self.sniff_spot.z,
            dist3(petc, self.sniff_spot)
        );
        self.sniff_walk_to = self.sniff_spot;
        let safe = host.get_safe_coord(self.sniff_spot, true, 16);
        let on_ground = safe.is_some();
        if let Some(s) = safe {
            if dist3(s, self.sniff_spot) < 4.0 {
                self.sniff_walk_to = s;
            }
        }
        logf!(
            "sniff: walks to ({:.2},{:.2},{:.2}), {:.1} m from the drugs{}",
            self.sniff_walk_to.x,
            self.sniff_walk_to.y,
            self.sniff_walk_to.z,
            dist3(self.sniff_walk_to, self.sniff_spot),
            if on_ground { "" } else { " (no walkable point found)" }
        );
        let ped = self.st.ped;
        host.clear_tasks(ped, false);
        let drug_at = self.sniff_drug_at;
        if drug_at.valid() && host.does_exist(drug_at) && !host.is_attached(drug_at) {
            host.task_go_to_entity(ped, drug_at, 1.0, 2.0);
        } else {
            host.task_go_to_coord(ped, self.sniff_walk_to, 2.0);
        }
        self.st.mode = Mode::Staying;
        self.st.status = tr(self.lang(), "status_staying").to_string();
        self.sit_pose = -1;
        self.sniff = Sniff::Going;
        self.sniffing = true;
        self.sniff_since = self.script_ms;
        self.sniff_nearer_at = self.script_ms;
        self.sniff_closest = 1e9;
        self.sniff_moved_from = host.coords(ped);
        self.sniff_retried = false;
        self.sniff_outside = false;
    }

    fn tick_sniff(&mut self, host: &mut dyn Host) {
        let busy = self.sniff != Sniff::None;
        if self.script_ms - self.sniff_last < if busy { 200 } else { 1500 } {
            return;
        }
        self.sniff_last = self.script_ms;
        let player = host.player_ped();
        if !self.alive(host) || !host.does_exist(player) {
            if busy {
                self.sniff_end(host, "no pet or player", false);
            }
            return;
        }
        if !busy {
            if !self.settings.sniff
                || self.st.mode != Mode::Following
                || self.op != PetOp::Ready
                || self.play
                || self.st.carried
                || self.st.in_vehicle
                || self.st.veh_hitch
                || self.st.veh_escort
                || self.attack_wanted_until != 0
                || self.species() != Species::Dog
                || host.in_any_vehicle(player)
                || dist3(host.coords(self.st.ped), host.coords(player)) > 25.0
            {
                return;
            }
            let pc = host.coords(player);
            if let Some((di, at, what)) = self.find_drug(host, pc, K_SNIFF_RANGE) {
                self.sniff_drug = Some(di);
                self.sniff_spot = at;
                self.sniff_drug_at = what;
                self.sniff_start(host);
            }
            return;
        }
        if self.st.mode != Mode::Staying || self.sit_pose >= 0 {
            self.sniff_end(host, "another order or a fight", false);
            return;
        }
        let pc = host.coords(player);
        let at_ref = if self.searching { self.search_at } else { self.sniff_spot };
        let max_d = if self.searching {
            self.cfg.search_radius + 30.0
        } else {
            35.0
        };
        if host.in_any_vehicle(player) || dist3(pc, at_ref) > max_d {
            self.searching = false;
            self.sniff_end(host, "the player left", true);
            return;
        }
        if self.sniff == Sniff::Searching {
            let is = host.coords(self.st.ped);
            let to = self.search_point(self.search_point);
            if self.script_ms - self.sniff_smelled >= 500 {
                self.sniff_smelled = self.script_ms;
                if let Some((di, at, what)) = self.find_drug(host, is, K_SEARCH_SMELL) {
                    self.sniff_drug = Some(di);
                    self.sniff_spot = at;
                    self.sniff_drug_at = what;
                    self.sniff_start(host);
                    return;
                }
            }
            let d = ((is.x - to.x).powi(2) + (is.y - to.y).powi(2)).sqrt();
            if d < self.search_closest - 0.3 {
                self.search_closest = d;
                self.search_nearer = self.script_ms;
            }
            if d > 2.0
                && self.script_ms - self.search_nearer < 2000
                && self.script_ms - self.search_since < K_SEARCH_POINT_MS
            {
                return;
            }
            logf!(
                "search: point {} of {}, {:.1} m from it",
                self.search_point + 1,
                K_SEARCH_POINTS,
                d
            );
            self.search_point += 1;
            if self.search_point < K_SEARCH_POINTS {
                self.search_go(host);
                return;
            }
            self.search_toast(host, "%s found nothing", "%s bir şey bulamadı", "%s 什么也没找到");
            self.sniff_end(host, "search over, nothing found", true);
            return;
        }
        let t = self.script_ms - self.sniff_since;
        if self.sniff == Sniff::Going {
            let is = host.coords(self.st.ped);
            let d = ((is.x - self.sniff_spot.x).powi(2) + (is.y - self.sniff_spot.y).powi(2)).sqrt();
            let to_walk = ((is.x - self.sniff_walk_to.x).powi(2)
                + (is.y - self.sniff_walk_to.y).powi(2))
            .sqrt();
            if to_walk < self.sniff_closest - 0.3 {
                self.sniff_closest = to_walk;
                self.sniff_nearer_at = self.script_ms;
            }
            if dist3(is, self.sniff_moved_from) > 0.5 {
                self.sniff_moved_from = is;
                self.sniff_nearer_at = self.script_ms;
            }
            let stuck = t > K_SNIFF_START_MS && self.script_ms - self.sniff_nearer_at > 2500;
            if d > 1.6 && to_walk > 1.0 && !stuck && t < K_SNIFF_WALK_MS {
                return;
            }
            if stuck && !self.sniff_retried && d > 1.6 && t < K_SNIFF_WALK_MS {
                self.sniff_retried = true;
                self.sniff_nearer_at = self.script_ms;
                logf!("sniff: stood still {:.1} m from it, sent again", d);
                let ped = self.st.ped;
                host.clear_tasks(ped, false);
                let drug_at = self.sniff_drug_at;
                if drug_at.valid() && host.does_exist(drug_at) && !host.is_attached(drug_at) {
                    host.task_go_to_entity(ped, drug_at, 1.0, 2.0);
                } else {
                    host.task_go_to_coord(ped, self.sniff_walk_to, 2.0);
                }
                return;
            }
            if d > 9.0 {
                self.sniff_end(host, "cannot get there", true);
                return;
            }
            self.sniff_outside = d > 3.0 && to_walk > 1.5;
            let small = self.breed().size == PetSize::Small;
            let ped = self.st.ped;
            host.clear_tasks(ped, false);
            let sc = host.joaat(if small {
                "ANIMAL_DOG_SNIFF_GROUND_SMALL"
            } else {
                "ANIMAL_DOG_SNIFF_GROUND"
            });
            host.start_scenario(ped, sc);
            logf!(
                "sniff: {}, {:.1} m from it after {:.1} s",
                if self.sniff_outside {
                    "something is in the way"
                } else {
                    "there"
                },
                d,
                t as f32 / 1000.0
            );
            self.sniff = Sniff::Sniffing;
            self.sniff_since = self.script_ms;
        } else if self.sniff == Sniff::Sniffing {
            if t < K_SNIFF_MS {
                return;
            }
            let posing = host.is_task_active(self.st.ped, K_TASK_POSING);
            logf!("sniff: in the pose={}, now tells the player", posing as i32);
            let ped = self.st.ped;
            host.clear_tasks(ped, true);
            self.tell_step = -1;
            self.tell_seen = false;
            let nm = self.name().to_string();
            let drug_name = self.sniff_drug.map(|i| K_DRUGS[i].name).unwrap_or("");
            let dd = drug_display(drug_name, self.lang() == Language::Zh);
            let key = if self.sniff_outside {
                "sniff_outside_fmt"
            } else {
                "sniff_found_fmt"
            };
            let b = fmt_args(tr(self.lang(), key), &[&nm, dd]);
            host.toast(&b, ToastKind::Drugs, 6000);
            let spot = self.sniff_spot;
            self.remember_find(
                spot,
                if self.sniff_outside {
                    K_DOOR_AGAIN_MS
                } else {
                    0
                },
            );
            self.sniff = Sniff::Telling;
            self.sniff_since = self.script_ms;
        } else {
            let posing = host.is_task_active(self.st.ped, K_TASK_POSING);
            if self.tell_step < 0 {
                if t < 500 {
                    return;
                }
            } else if self.tell_step < 2 {
                if posing && !self.tell_seen {
                    self.tell_seen = true;
                    self.sniff_since = self.script_ms;
                    logf!("sniff: {} works", K_TELL_POSES[self.tell_step as usize]);
                    return;
                }
                if self.tell_seen {
                    let here =
                        dist3(host.coords(player), host.coords(self.st.ped)) < K_TELL_NEAR;
                    if !posing {
                        self.sniff_end(host, "done, the pose ended by itself", true);
                    } else if t >= K_TELL_MS && here {
                        self.sniff_end(host, "done, the player has come", true);
                    } else if t >= K_TELL_MAX_MS {
                        self.sniff_end(host, "done, the player did not come", true);
                    }
                    return;
                }
                if t < 2500 {
                    return;
                }
                let ip = host.is_task_active(self.st.ped, K_TASK_IN_POSE);
                logf!(
                    "sniff: {} did not start, scenario task={}",
                    K_TELL_POSES[self.tell_step as usize],
                    ip as i32
                );
                let ped = self.st.ped;
                host.clear_tasks(ped, false);
            } else {
                if t >= 2500 {
                    self.sniff_end(host, "done", true);
                }
                return;
            }
            self.tell_step += 1;
            self.sniff_since = self.script_ms;
            if self.tell_step < 2 {
                let ped = self.st.ped;
                let h = host.joaat(K_TELL_POSES[self.tell_step as usize]);
                host.start_scenario(ped, h);
            } else {
                let ped = self.st.ped;
                host.task_bark(ped, player);
            }
        }
    }

    fn sniff_where(&mut self, host: &mut dyn Host) -> (f32, i32) {
        let player = host.player_ped();
        let me = host.coords(player);
        let it = host.coords(self.st.ped);
        let dx = it.x - me.x;
        let dy = it.y - me.y;
        let d = (dx * dx + dy * dy).sqrt();
        let a = host.camera_heading() * std::f32::consts::PI / 180.0;
        let fx = -a.sin();
        let fy = a.cos();
        let ahead = dx * fx + dy * fy;
        let right = dx * fy - dy * fx;
        let dir = if ahead.abs() >= right.abs() {
            if ahead > 0.0 {
                0
            } else {
                1
            }
        } else if right > 0.0 {
            3
        } else {
            2
        };
        (d, dir)
    }

    /// `pet_sniff_label`.
    pub fn sniff_label(&mut self, host: &mut dyn Host) -> String {
        if self.sniff == Sniff::None || !self.alive(host) {
            return String::new();
        }
        let lang = self.lang();
        let what = if self.sniff == Sniff::Telling {
            tr(lang, "hud_found")
        } else if self.sniff == Sniff::Searching {
            tr(lang, "hud_searching")
        } else {
            tr(lang, "hud_scent")
        };
        let (d, dir) = self.sniff_where(host);
        let dir = (dir & 3) as usize;
        let where_word = match lang {
            Language::Zh => ["前方", "后方", "左侧", "右侧"][dir],
            Language::Tr => ["önde", "arkada", "solda", "sağda"][dir],
            Language::En => ["ahead", "behind", "left", "right"][dir],
        };
        format!("{}: {:.0} m, {}", what, d, where_word)
    }

    /// `pet_sniff_info`.
    pub fn sniff_info(&mut self, host: &mut dyn Host) -> Option<SniffInfo> {
        if self.sniff == Sniff::None || !self.alive(host) {
            return None;
        }
        let phase = if self.sniff == Sniff::Searching {
            1
        } else if self.sniff == Sniff::Telling {
            3
        } else {
            2
        };
        let (metres, dir) = self.sniff_where(host);
        let drug = if phase >= 2 {
            self.sniff_drug.map(|i| K_DRUGS[i].name)
        } else {
            None
        };
        Some(SniffInfo {
            phase,
            metres,
            dir,
            drug,
        })
    }

    // -----------------------------------------------------------------------
    // HUD views
    // -----------------------------------------------------------------------

    /// `pet_defend_state`: 0 defending, 1 passive, 2 attacks off.
    pub fn defend_state(&self) -> i32 {
        if !self.settings.attack_enabled {
            return 2;
        }
        if !self.cfg.auto_defend || self.auto_paused {
            return 1;
        }
        0
    }

    /// `pet_health_fraction`.
    pub fn health_fraction(&mut self, host: &mut dyn Host) -> f32 {
        if !self.alive(host) {
            return 1.0;
        }
        let max = host.get_entity_max_health(self.st.ped);
        if max <= 0 {
            return 1.0;
        }
        let f = host.get_entity_health(self.st.ped) as f32 / max as f32;
        if f < 0.0 {
            0.0
        } else if f > 1.0 {
            1.0
        } else {
            f
        }
    }

    /// The HUD snapshot `menu.cpp` builds from the pet state each frame.
    pub fn hud_state(&mut self, host: &mut dyn Host) -> HudState {
        let mut hud = HudState::new();
        if self.st.mode == Mode::Dismissed {
            return hud;
        }
        let lang = self.lang();
        hud.present = true;
        hud.species_icon = match self.species() {
            Species::Cat => OVERLAY_ICON_CAT,
            Species::Alligator => OVERLAY_ICON_ALLIGATOR,
            Species::Wildlife => OVERLAY_ICON_WILDLIFE,
            Species::Dog => OVERLAY_ICON_DOG,
        };
        let nm = self.name().to_string();
        hud.name = if nm.is_empty() {
            tr(lang, "hud_default_name").to_string()
        } else {
            nm
        };
        let (mode, mode_key) = match self.st.mode {
            Mode::Staying => (HudMode::Staying, "hud_staying"),
            Mode::Coming => (HudMode::Coming, "hud_coming"),
            Mode::Roaming => (HudMode::Roaming, "hud_roaming"),
            Mode::Attacking => (HudMode::Attacking, "hud_attacking"),
            Mode::Vehicle => (HudMode::Vehicle, "hud_vehicle"),
            Mode::EnteringVehicle => (HudMode::EnteringVehicle, "hud_entering"),
            Mode::Carried => (HudMode::Carried, "hud_carried"),
            Mode::Spawning => (HudMode::Spawning, "hud_spawning"),
            _ => (HudMode::Following, "hud_following"),
        };
        hud.mode = mode;
        hud.mode_label = tr(lang, mode_key).to_string();
        hud.status_label = match self.st.mode {
            Mode::Downed => {
                if self.st.status == tr(lang, "status_reviving") {
                    tr(lang, "status_reviving").to_string()
                } else {
                    tr(lang, "status_downed").to_string()
                }
            }
            Mode::Bonding => tr(lang, "status_bonding").to_string(),
            Mode::Lost => tr(lang, "status_lost").to_string(),
            Mode::Waiting => {
                if self.st.follow_state == FollowState::WaitingInterior {
                    tr(lang, "status_waiting_door").to_string()
                } else {
                    tr(lang, "status_vehicle_wait").to_string()
                }
            }
            _ => String::new(),
        };
        let stance = self.defend_state();
        hud.stance = if stance == 2 {
            HudStance::AttacksOff
        } else if stance == 1 {
            HudStance::Passive
        } else {
            HudStance::Defending
        };
        hud.stance_label = tr(
            lang,
            if stance == 2 {
                "hud_attacks_off"
            } else if stance == 1 {
                "hud_passive"
            } else {
                "hud_defending"
            },
        )
        .to_string();
        hud.lethal = self.lethal;
        hud.tackle_label = tr(lang, if hud.lethal { "hud_lethal" } else { "hud_hold" }).to_string();
        hud.hurt = self.hurt(host);
        hud.hurt_label = tr(lang, "hud_hurt").to_string();
        hud.health = self.health_fraction(host);
        if let Some(info) = self.sniff_info(host) {
            if info.phase > 0 {
                hud.sniff = if info.phase == 1 {
                    HudSniff::Searching
                } else if info.phase == 3 {
                    HudSniff::Found
                } else {
                    HudSniff::Going
                };
                hud.sniff_label = tr(
                    lang,
                    if info.phase == 1 {
                        "hud_searching"
                    } else if info.phase == 3 {
                        "hud_found"
                    } else {
                        "hud_scent"
                    },
                )
                .to_string();
                hud.sniff_m = info.metres;
                hud.sniff_dir = match info.dir {
                    1 => HudDir::Behind,
                    2 => HudDir::Left,
                    3 => HudDir::Right,
                    _ => HudDir::Ahead,
                };
                if let Some(drug) = info.drug {
                    hud.drug = drug_display(drug, lang == Language::Zh).to_string();
                }
            }
        }
        if let Some(feedback) = self.companion.as_ref().and_then(|c| c.feedback.as_ref()) {
            crate::hud::hud_apply_companion_feedback(&mut hud, &feedback.hud_label(lang), false);
        }
        hud
    }

    // -----------------------------------------------------------------------
    // Boot / tick
    // -----------------------------------------------------------------------

    fn tick_boot(&mut self, host: &mut dyn Host) {
        if self.boot_done {
            return;
        }
        if !self.settings.spawn_on_boot {
            self.boot_since = 0;
            return;
        }
        let player = host.player_ped();
        if !player.valid()
            || !host.does_exist(player)
            || host.is_dead(player)
            || !host.in_game()
            || host.in_any_vehicle(player)
            || !breed_model_available(self.breed())
        {
            self.boot_since = 0;
            return;
        }
        let at = host.coords(player);
        if self.boot_since == 0 {
            self.boot_since = self.script_ms;
            self.boot_from = at;
        }
        let d = dist3(at, self.boot_from);
        if d > 30.0 {
            self.boot_since = 0;
        }
        if self.boot_since == 0 || self.script_ms - self.boot_since < 3000 || d < 0.5 {
            return;
        }
        self.boot_done = true;
        logf!("boot: summoning the pet");
        self.summon_or_dismiss(host);
    }

    /// `pet_tick`: one tick of the whole companion state machine.
    pub fn tick(&mut self, host: &mut dyn Host) {
        if !host.in_game() {
            self.set_prompt_clear(host);
        }
        host.give_weapon_tick();
        self.tick_look(host);
        let tick = host.now_ms();
        if self.last_tick != 0 {
            self.script_ms += (tick - self.last_tick).min(250);
        } else {
            self.script_ms = 1;
        }
        self.last_tick = tick;
        host.watch_tick();
        if self.op != PetOp::Idle {
            self.boot_done = true;
        }
        self.tick_pet_op_machine(host);
        self.hold_retry_pending(host, false);
        self.pin_retry_pending(host);
        self.aim_memory_tick(host);
        self.attack_wanted_tick(host);
        self.auto_defend_tick(host);
        let now0 = host.now_ms();

        if self.op == PetOp::Dismissing || self.op == PetOp::Cooldown {
            self.set_prompt_clear(host);
            return;
        }

        if self.op == PetOp::Spawning || self.st.mode == Mode::Spawning || host.spawn_busy() {
            self.set_prompt_clear(host);
            if self.op != PetOp::Spawning {
                self.op = PetOp::Spawning;
            }
            match host.spawn_tick() {
                SpawnTick::Done(out) => self.finish_spawn_ok(host, out),
                SpawnTick::Error => {
                    if !self.try_next_fallback(host) {
                        host.spawn_cancel();
                        self.op = PetOp::Cooldown;
                        self.cooldown_until = host.now_ms() + K_OP_COOLDOWN_MS;
                        self.st.mode = Mode::Dismissed;
                        self.st.status = tr(self.lang(), "status_spawn_fail").to_string();
                        self.status_toast(host);
                        self.want_human = false;
                        self.fallback_idx = -1;
                    }
                }
                SpawnTick::Pending => {}
            }
            return;
        }

        if self.op == PetOp::Ready {
            if self.st.ped.valid() && !self.alive(host) {
                self.set_prompt_clear(host);
                if host.does_exist(self.st.ped) {
                    self.die(host, "dead tick");
                } else if self.cfg.real_follow {
                    self.ped_lost(host, "despawned");
                } else {
                    logf!("pet: handle invalid/dead — begin release (entity kept)");
                    self.release_active(host);
                }
                return;
            }
        } else if self.op == PetOp::Idle {
            self.tick_boot(host);
            self.flush_pending_roster(host);
            if self.op == PetOp::Idle {
                self.tick_adopt(host, now0);
                self.tick_prompt(host, now0);
            }
            return;
        }

        let now = host.now_ms();
        if self.st.last_need == 0 {
            self.st.last_need = now;
        }
        let dt = (now - self.st.last_need) as f32 / 1000.0;
        if dt >= 1.0 {
            self.st.last_need = now;
            if self.st.mode != Mode::Dismissed {
                self.settings.hunger = 0.0f32.max(self.settings.hunger - dt / 12.0);
                self.settings.affection = 0.0f32.max(self.settings.affection - dt / 20.0);
                if let Some(companion) = self.companion.as_mut() {
                    let tuning = crate::features::r#trait::CompanionTuning::from_embedded();
                    companion.tick(dt, &tuning);
                }
            }
        }

        if !self.alive(host) {
            self.set_prompt_clear(host);
            return;
        }

        self.ensure_companion_state();
        self.tick_companion_scene(host);

        if self.st.carried {
            let player = host.player_ped();
            if player.valid() && host.in_any_vehicle(player) {
                logf!("pet carry: auto-drop — player entered vehicle");
                self.drop_carry(host, "player vehicle");
                if self.settings.vehicle_passenger {
                    let veh = host.vehicle_using(player);
                    if veh.valid() {
                        self.try_enter_vehicle(host, veh);
                    }
                }
            }
        }

        self.guard_owner_safety(host);
        if self.alive(host) && now - self.last_befriend > 4000 {
            let ped = self.st.ped;
            self.befriend_owner(host, ped);
        }

        self.tick_adopt(host, now);
        self.tick_attack(host);
        self.tick_vehicle(host);
        if self.cfg.real_follow {
            self.tick_follow(host, now);
        } else {
            self.tick_teleport(host);
        }
        self.tick_sit(host);
        self.tick_ride(host);
        self.tick_health(host);
        self.tick_downed(host, now);
        self.tick_quiet(host);
        self.tick_rise(host);
        self.tick_bed(host);
        self.tick_sniff(host);
        self.tick_home(host);
        self.tick_play(host);
        self.tick_roam(host, now);
        self.tick_companion_play(host, now);
        self.tick_prompt(host, now);

        if !self.cfg.real_follow
            && self.st.mode == Mode::Following
            && self.alive(host)
            && !self.st.in_vehicle
            && !self.st.carried
            && !self.st.veh_hitch
            && !self.st.veh_escort
            && now - self.st.last_follow > 8000
        {
            self.apply_follow(host);
        }
    }
}

// ---------------------------------------------------------------------------
#[cfg(test)]
mod tests {
    use super::*;
    use crate::breeds::breed_default_dog;
    use crate::ports_assets::Json;
    use std::collections::{HashMap, HashSet};
    use std::path::{Path, PathBuf};

    type Key = (u64, u64);

    fn key(e: Entity) -> Key {
        (e.a, e.b)
    }

    thread_local! {
        static THREAD_LOGS: std::cell::RefCell<Vec<String>> =
            const { std::cell::RefCell::new(Vec::new()) };
    }

    fn capture_test_log(line: &str) {
        THREAD_LOGS.with(|logs| logs.borrow_mut().push(line.to_owned()));
    }

    fn take_test_logs() -> Vec<String> {
        THREAD_LOGS.with(|logs| std::mem::take(&mut *logs.borrow_mut()))
    }

    /// Isolate the global log sink from unrelated parallel tests that install their own sink.
    fn capture_logs_around(mut f: impl FnMut()) -> Vec<String> {
        for _ in 0..8 {
            let _ = take_test_logs();
            crate::set_logger(capture_test_log);
            f();
            let logs = take_test_logs();
            if !logs.is_empty() {
                return logs;
            }
            std::thread::yield_now();
        }
        Vec::new()
    }

    #[derive(Default)]
    struct FakeHost {
        now: u64,
        player: Ped,
        calls: Vec<String>,
        toasts: Vec<(String, ToastKind, i32)>,
        whistles: Vec<i32>,
        wear_refuse: bool,
        /// Host-reported outcome of an accepted `wear_look` request (applied = true).
        wear_outcome: Option<(Ped, u32, bool)>,
        /// Model "request accepted, later apply/load fails": `wear_look` still accepts.
        wear_fail_later: bool,
        exists: HashSet<Key>,
        dead: HashSet<Key>,
        peds: HashSet<Key>,
        health: HashMap<Key, (i32, i32)>,
        coords: HashMap<Key, Vector3>,
        heading_of: HashMap<Key, f32>,
        models: HashMap<Key, u64>,
        equipped: HashMap<Key, u32>,
        nearby: Vec<Entity>,
        objects: Option<Vec<Entity>>,
        spawn_result: Option<SpawnTick>,
        spawn_busy: bool,
        in_vehicle: HashSet<Key>,
        vehicle_of: HashMap<Key, Vehicle>,
        attached: HashSet<Key>,
        task_active: HashSet<(Key, i32)>,
        scenarios: HashMap<Key, u32>,
        scenario_points: HashMap<Key, (Vector3, u32)>,
        next_scenario_point: u64,
        being_grappled: HashSet<Key>,
        grappling: HashMap<Key, Ped>,
        free_aim: bool,
        free_aim_target: Option<Entity>,
        player_target: Option<Entity>,
        rel: HashMap<(Key, Key), u32>,
        bone_index: HashMap<(Key, u32), i32>,
        ped_bones: HashMap<(Key, i32), i32>,
        camera_heading: f32,
        absent_natives: HashSet<u64>,
        attach_offsets: HashMap<Key, (Key, Vector3, Vector3, i32)>,
        ground_z: Option<f32>,
        ragdoll_peds: HashSet<Key>,
        writhe: HashSet<Key>,
        fatally_injured: HashSet<Key>,
        in_combat: HashSet<Key>,
        ped_target: HashMap<Key, Ped>,
        melee_target: HashMap<Key, Ped>,
        interact_held: u64,
        last_prompt: Option<PromptSpec>,
        prompt_shown: bool,
        prompt_calls: usize,
        interior: HashMap<Key, i32>,
        ped_in_vehicle: HashSet<(Key, Key)>,
        veh_classes: HashMap<Key, (VehicleClass, bool)>,
        seats_occupied: HashSet<(Key, i32)>,
        bone_local: HashMap<(Key, i32), Vector3>,
        attach_fail: bool,
        velocity: HashMap<Key, Vector3>,
        not_in_game: bool,
    }

    impl FakeHost {
        fn new() -> Self {
            let mut h = FakeHost::default();
            h.player = Ped::new(0x1000, 0x2000);
            h.add_ped(h.player, Vector3::make(0.0, 0.0, 0.0));
            h.objects = Some(Vec::new());
            h
        }

        fn add_ped(&mut self, p: Ped, at: Vector3) {
            self.exists.insert(key(p));
            self.peds.insert(key(p));
            self.coords.insert(key(p), at);
        }

        fn add_target(&mut self, p: Ped, at: Vector3, hp: i32, max: i32) {
            self.add_ped(p, at);
            self.health.insert(key(p), (hp, max));
        }

        fn has_call(&self, s: &str) -> bool {
            self.calls.iter().any(|c| c.contains(s))
        }

        fn calls_like(&self, s: &str) -> usize {
            self.calls.iter().filter(|c| c.contains(s)).count()
        }

        fn last_toast(&self) -> (String, ToastKind, i32) {
            self.toasts.last().cloned().unwrap_or_default()
        }
    }

    impl Host for FakeHost {
        fn now_ms(&mut self) -> u64 {
            self.now
        }
        fn in_game(&mut self) -> bool {
            !self.not_in_game
        }
        fn joaat(&mut self, s: &str) -> u32 {
            joaat(s)
        }
        fn native_exists(&mut self, id: u64) -> bool {
            !self.absent_natives.contains(&id)
        }
        fn spawn_request(&mut self, model: u64, _pos: Vector3, _heading: f32, _kind: SpawnKind, label: &str) -> bool {
            self.calls.push(format!("spawn_request({label},0x{model:016X})"));
            true
        }
        fn spawn_tick(&mut self) -> SpawnTick {
            self.spawn_result.clone().unwrap_or(SpawnTick::Pending)
        }
        fn spawn_busy(&mut self) -> bool {
            self.spawn_busy
        }
        fn spawn_cancel(&mut self) {
            self.calls.push("spawn_cancel".to_string());
        }
        fn spawn_unpin_live(&mut self) {
            self.calls.push("spawn_unpin_live".to_string());
        }
        fn toast(&mut self, text: &str, kind: ToastKind, ms: i32) {
            self.toasts.push((text.to_string(), kind, ms));
        }
        fn set_hud_enabled(&mut self, on: bool) {
            self.calls.push(format!("hud_enabled({on})"));
        }
        fn whistle(&mut self, volume: i32) {
            self.whistles.push(volume);
        }
        fn wear_look(&mut self, ped: Ped, look: u32) -> bool {
            self.calls.push(format!("wear_look({:X},{:08X})", ped.a, look));
            if self.wear_refuse {
                return false;
            }
            // Accepted request: the applied/refused outcome arrives on a later tick.
            self.wear_outcome = Some((ped, look, !self.wear_fail_later));
            true
        }
        fn look_wear_result(&mut self, ped: Ped, look: u32) -> Option<bool> {
            match self.wear_outcome {
                Some((p, l, applied)) if same_entity(p, ped) && l == look => {
                    self.wear_outcome = None;
                    Some(applied)
                }
                _ => None,
            }
        }
        fn equipped_look(&mut self, ped: Ped) -> u32 {
            self.calls.push(format!("equipped_look({:X})", ped.a));
            self.equipped.get(&key(ped)).copied().unwrap_or(0)
        }
        fn player_ped(&mut self) -> Ped {
            self.player
        }
        fn player_index(&mut self) -> i32 {
            0
        }
        fn does_exist(&mut self, e: Entity) -> bool {
            self.exists.contains(&key(e))
        }
        fn is_dead(&mut self, e: Entity) -> bool {
            self.dead.contains(&key(e))
        }
        fn coords(&mut self, e: Entity) -> Vector3 {
            self.coords.get(&key(e)).copied().unwrap_or_default()
        }
        fn heading(&mut self, e: Entity) -> f32 {
            self.heading_of.get(&key(e)).copied().unwrap_or(0.0)
        }
        fn offset_from(&mut self, e: Entity, off: Vector3) -> Vector3 {
            let c = self.coords(e);
            Vector3::make(c.x + off.x, c.y + off.y, c.z + off.z)
        }
        fn set_mission(&mut self, e: Entity) {
            self.calls.push(format!("set_mission({:X})", e.a));
        }
        fn set_invincible(&mut self, e: Entity, on: bool) {
            self.calls.push(format!("set_invincible({:X},{on})", e.a));
        }
        fn delete_entity(&mut self, e: Entity) {
            self.calls.push(format!("delete_entity({:X})", e.a));
            self.exists.remove(&key(e));
        }
        fn restore_wild_ai(&mut self, p: Ped) {
            self.calls.push(format!("restore_wild_ai({:X})", p.a));
        }
        fn in_any_vehicle(&mut self, p: Ped) -> bool {
            self.in_vehicle.contains(&key(p))
        }
        fn vehicle_using(&mut self, p: Ped) -> Vehicle {
            self.vehicle_of.get(&key(p)).copied().unwrap_or_default()
        }
        fn set_blocking(&mut self, p: Ped, on: bool) {
            self.calls.push(format!("blocking({:X},{on})", p.a));
        }
        fn set_rel_group(&mut self, p: Ped, g: u32) {
            self.calls.push(format!("rel_group({:X},{g:08X})", p.a));
        }
        fn set_rel_group_default(&mut self, p: Ped, g: u32) {
            self.calls.push(format!("rel_group_default({:X},{g:08X})", p.a));
        }
        fn set_rel_between(&mut self, rel: i32, a: u32, b: u32) {
            self.calls.push(format!("rel_between({rel},{a:08X},{b:08X})"));
        }
        fn set_move_rate(&mut self, p: Ped, r: f32) {
            self.calls.push(format!("move_rate({:X},{r:.2})", p.a));
        }
        fn clear_tasks(&mut self, p: Ped, immediate: bool) {
            self.calls.push(format!("clear_tasks({:X},{immediate})", p.a));
            let k = key(p);
            self.task_active.retain(|x| x.0 != k);
        }
        fn task_follow(&mut self, p: Ped, t: Entity) {
            self.calls.push(format!("task_follow({:X}->{:X})", p.a, t.a));
        }
        fn task_go_to(&mut self, p: Ped, t: Entity) {
            self.calls.push(format!("task_go_to({:X}->{:X})", p.a, t.a));
        }
        fn task_go_to_entity(&mut self, p: Ped, t: Entity, stop_at: f32, speed: f32) {
            self.calls.push(format!("go_entity({:X}->{:X},{stop_at:.1},{speed:.1})", p.a, t.a));
        }
        fn task_go_to_coord(&mut self, p: Ped, at: Vector3, speed: f32) {
            self.calls.push(format!("go_coord({:X},{:.2},{:.2},{:.2},{speed:.1})", p.a, at.x, at.y, at.z));
        }
        fn task_stand(&mut self, p: Ped, ms: i32) {
            self.calls.push(format!("task_stand({:X},{ms})", p.a));
        }
        fn task_wander_in_area(&mut self, p: Ped, c: Vector3, radius: f32, min_len: f32, wait_s: f32) {
            self.calls.push(format!(
                "wander({:X},{:.2},{:.2},{:.2},{radius:.1},{min_len:.1},{wait_s:.1})",
                p.a, c.x, c.y, c.z
            ));
        }
        fn task_combat(&mut self, p: Ped, t: Entity, animal: bool) {
            self.calls.push(format!("task_combat({:X}->{:X},{animal})", p.a, t.a));
        }
        fn task_leave_any(&mut self, p: Ped) {
            self.calls.push(format!("task_leave_any({:X})", p.a));
        }
        fn is_entity_a_ped(&mut self, e: Entity) -> bool {
            self.peds.contains(&key(e))
        }
        fn entity_bone_index_by_name(&mut self, e: Entity, hash: u32) -> i32 {
            self.bone_index.get(&(key(e), hash)).copied().unwrap_or(-1)
        }
        fn ped_bone_index(&mut self, p: Ped, bone: i32) -> i32 {
            self.ped_bones.get(&(key(p), bone)).copied().unwrap_or(-1)
        }
        fn attach_to_entity(
            &mut self,
            child: Entity,
            parent: Entity,
            bone: i32,
            offset: Vector3,
            rot: Vector3,
            _soft: bool,
            _collision: bool,
            _is_ped: bool,
        ) {
            self.calls.push(format!("attach({:X}->{:X},bone={bone})", child.a, parent.a));
            if self.attach_fail {
                return;
            }
            self.attached.insert(key(child));
            self.attach_offsets.insert(key(child), (key(parent), offset, rot, bone));
        }
        fn detach_entity(&mut self, e: Entity, dynamic: bool, collision: bool) {
            self.calls.push(format!("detach({:X},{dynamic},{collision})", e.a));
            self.attached.remove(&key(e));
            self.attach_offsets.remove(&key(e));
        }
        fn is_attached(&mut self, e: Entity) -> bool {
            self.attached.contains(&key(e))
        }
        fn freeze_position(&mut self, e: Entity, on: bool) {
            self.calls.push(format!("freeze({:X},{on})", e.a));
        }
        fn set_collision(&mut self, e: Entity, enabled: bool, keep: bool) {
            self.calls.push(format!("collision({:X},{enabled},{keep})", e.a));
        }
        fn set_coords(&mut self, e: Entity, pos: Vector3, _clear: bool) {
            self.calls.push(format!("set_coords({:X},{:.2},{:.2},{:.2})", e.a, pos.x, pos.y, pos.z));
            self.coords.insert(key(e), pos);
        }
        fn set_heading(&mut self, e: Entity, h: f32) {
            self.calls.push(format!("set_heading({:X},{h:.2})", e.a));
            self.heading_of.insert(key(e), h);
        }
        fn set_can_ragdoll(&mut self, p: Ped, on: bool) {
            self.calls.push(format!("ragdoll({:X},{on})", p.a));
        }
        fn world_pos_of_bone(&mut self, e: Entity, bone: i32) -> Vector3 {
            if let Some((parent, off, _rot, _b)) = self.attach_offsets.get(&key(e)).copied() {
                let c = self.coords.get(&parent).copied().unwrap_or_default();
                let l = self.bone_local.get(&(key(e), bone)).copied().unwrap_or_default();
                return Vector3::make(c.x + off.x + l.x, c.y + off.y + l.y, c.z + off.z + l.z);
            }
            let c = self.coords.get(&key(e)).copied().unwrap_or_default();
            self.bone_world_lookup(key(e), bone, c)
        }
        fn offset_from_world(&mut self, e: Entity, world: Vector3) -> Vector3 {
            let c = self.coords.get(&key(e)).copied().unwrap_or_default();
            Vector3::make(world.x - c.x, world.y - c.y, world.z - c.z)
        }
        fn set_no_collision_entity(&mut self, a: Entity, b: Entity, _this_frame_only: bool) {
            self.calls.push(format!("no_collision({:X},{:X})", a.a, b.a));
        }
        fn remove_all_no_collision_entities(&mut self, e: Entity) {
            self.calls.push(format!("no_collision_clear({:X})", e.a));
        }
        fn get_ground_z(&mut self, _coords: Vector3) -> Option<f32> {
            self.ground_z
        }
        fn set_ped_combat_ability(&mut self, p: Ped, ability: i32) {
            self.calls.push(format!("ability({:X},{ability})", p.a));
        }
        fn set_ped_combat_attributes(&mut self, p: Ped, attr: i32, on: bool) {
            self.calls.push(format!("attr({:X},{attr},{on})", p.a));
        }
        fn get_entity_health(&mut self, e: Entity) -> i32 {
            self.health.get(&key(e)).map(|v| v.0).unwrap_or(0)
        }
        fn get_entity_max_health(&mut self, e: Entity) -> i32 {
            self.health.get(&key(e)).map(|v| v.1).unwrap_or(0)
        }
        fn set_entity_health(&mut self, e: Entity, h: i32) {
            self.calls.push(format!("set_health({:X},{h})", e.a));
            if let Some(v) = self.health.get_mut(&key(e)) {
                v.0 = h;
            }
        }
        fn set_ai_melee_weapon_damage_modifier(&mut self, m: f32) {
            self.calls.push(format!("melee_mod({m:.1})"));
        }
        fn free_aiming(&mut self, _player: i32) -> bool {
            self.free_aim
        }
        fn free_aiming_at(&mut self, _player: i32, e: Entity) -> bool {
            self.free_aim && self.free_aim_target.map_or(false, |t| same_entity(t, e))
        }
        fn free_aim_target(&mut self, _player: i32) -> Option<Entity> {
            self.free_aim_target
        }
        fn player_target(&mut self, _player: i32) -> Option<Entity> {
            self.player_target
        }
        fn task_knocked_out(&mut self, p: Ped, permanent: bool) {
            self.calls.push(format!("knocked_out({:X},{permanent})", p.a));
        }
        fn call_entity_raw(&mut self, native: u64, e: Entity) -> u64 {
            match native {
                NATIVE_GET_PED_IS_BEING_GRAPPLED => self.being_grappled.contains(&key(e)) as u64,
                NATIVE_GET_PED_IS_GRAPPLING => {
                    self.grappling.values().any(|g| same_entity(*g, e)) as u64
                }
                _ => 0,
            }
        }
        fn call_entity_entity(&mut self, native: u64, e: Entity) -> Entity {
            if native == NATIVE_GET_PED_GRAPPLER {
                self.grappling.get(&key(e)).copied().unwrap_or_default()
            } else {
                Entity::default()
            }
        }
        fn is_task_active(&mut self, p: Ped, task: i32) -> bool {
            self.task_active.contains(&(key(p), task))
        }
        fn task_grapple(&mut self, p: Ped, t: Ped) -> bool {
            self.calls.push(format!("task_grapple({:X}->{:X})", p.a, t.a));
            true
        }
        fn nearby_peds(&mut self, _p: Ped) -> Vec<Entity> {
            self.nearby.clone()
        }
        fn relationship(&mut self, a: Ped, b: Ped) -> Option<u32> {
            self.rel.get(&(key(a), key(b))).copied()
        }
        fn start_scenario(&mut self, p: Ped, scenario: u32) {
            self.calls.push(format!("scenario({:X},{scenario:08X})", p.a));
            self.scenarios.insert(key(p), scenario);
        }
        fn using_scenario(&mut self, p: Ped, scenario: u32) -> bool {
            self.scenarios.get(&key(p)) == Some(&scenario)
        }
        fn create_scenario_point_on(&mut self, on: Entity, scenario: u32, at: Vector3, _heading: f32) -> Entity {
            self.next_scenario_point += 1;
            let point = Entity::new(0x7A00 + self.next_scenario_point, 0x7B00);
            let c = self.coords.get(&key(on)).copied().unwrap_or_default();
            self.scenario_points
                .insert(key(point), (Vector3::make(c.x + at.x, c.y + at.y, c.z + at.z), scenario));
            self.calls.push(format!("scenario_point({:X},{scenario:08X})", point.a));
            point
        }
        fn scenario_point_exists(&mut self, point: Entity) -> bool {
            self.scenario_points.contains_key(&key(point))
        }
        fn scenario_point_coords(&mut self, point: Entity) -> Vector3 {
            self.scenario_points.get(&key(point)).map(|x| x.0).unwrap_or_default()
        }
        fn delete_scenario_point(&mut self, point: Entity) {
            self.calls.push(format!("delete_scenario_point({:X})", point.a));
            self.scenario_points.remove(&key(point));
        }
        fn use_scenario_point(&mut self, p: Ped, point: Entity) {
            self.calls.push(format!("use_scenario_point({:X},{:X})", p.a, point.a));
            if let Some((_, scenario)) = self.scenario_points.get(&key(point)).copied() {
                self.scenarios.insert(key(p), scenario);
            }
        }
        fn set_leg_ik(&mut self, p: Ped, mode: i32) {
            self.calls.push(format!("leg_ik({:X},{mode})", p.a));
        }
        fn leave_scenario_to(&mut self, p: Ped, towards: Vector3) -> bool {
            self.calls.push(format!("leave_scenario_to({:X},{:.1},{:.1})", p.a, towards.x, towards.y));
            true
        }
        fn leave_scenario(&mut self, p: Ped) {
            self.calls.push(format!("leave_scenario({:X})", p.a));
        }
        fn camera_heading(&mut self) -> f32 {
            self.camera_heading
        }
        fn task_bark(&mut self, p: Ped, at: Entity) {
            self.calls.push(format!("bark({:X}->{:X})", p.a, at.a));
        }
        fn task_turn_to(&mut self, p: Ped, at: Entity, ms: i32) {
            self.calls.push(format!("turn_to({:X}->{:X},{ms})", p.a, at.a));
        }
        fn forward_vector(&mut self, _e: Entity) -> Vector3 {
            Vector3::make(0.0, 1.0, 0.0)
        }
        fn blip_add(&mut self, e: Entity) -> i32 {
            self.calls.push(format!("blip_add({:X})", e.a));
            7
        }
        fn blip_remove(&mut self, blip: i32) {
            self.calls.push(format!("blip_remove({blip})"));
        }
        fn get_entity_model(&mut self, e: Entity) -> u64 {
            self.models.get(&key(e)).copied().unwrap_or(0)
        }
        fn set_entity_visible(&mut self, e: Entity, on: bool) {
            self.calls.push(format!("visible({:X},{on})", e.a));
        }
        fn reset_entity_alpha(&mut self, e: Entity) {
            self.calls.push(format!("reset_alpha({:X})", e.a));
        }
        fn objects_near(&mut self, _at: Vector3, _radius: f32) -> Option<Vec<Entity>> {
            self.objects.clone()
        }
        fn is_ragdoll(&mut self, p: Ped) -> bool {
            self.ragdoll_peds.contains(&key(p))
        }
        fn interior_of(&mut self, e: Entity) -> i32 {
            self.interior.get(&key(e)).copied().unwrap_or(0)
        }
        fn interact_held_ms(&mut self) -> u64 {
            self.interact_held
        }
        fn set_prompt(&mut self, prompt: Option<&PromptSpec>) {
            self.prompt_calls += 1;
            self.prompt_shown = prompt.is_some();
            self.last_prompt = prompt.cloned();
        }
        fn is_ped_in_writhe(&mut self, p: Ped) -> bool {
            self.writhe.contains(&key(p))
        }
        fn is_ped_fatally_injured(&mut self, p: Ped) -> bool {
            self.fatally_injured.contains(&key(p))
        }
        fn is_ped_in_combat(&mut self, p: Ped, target: Ped) -> bool {
            self.in_combat.contains(&key(p)) && same_entity(target, self.player)
        }
        fn get_current_target_for_ped(&mut self, p: Ped) -> Entity {
            self.ped_target.get(&key(p)).copied().unwrap_or_default()
        }
        fn get_melee_target_for_ped(&mut self, p: Ped) -> Ped {
            self.melee_target.get(&key(p)).copied().unwrap_or_default()
        }
        fn is_ped_in_vehicle(&mut self, p: Ped, v: Vehicle, _at_get_in: bool) -> bool {
            self.ped_in_vehicle.contains(&(key(p), key(v)))
                || (self.in_vehicle.contains(&key(p))
                    && self
                        .vehicle_of
                        .get(&key(p))
                        .map_or(false, |x| same_entity(*x, v)))
        }
        fn task_enter_veh(&mut self, p: Ped, v: Vehicle, seat: i32, timeout_ms: i32) {
            self.calls.push(format!("task_enter_veh({:X},{:X},{seat},{timeout_ms})", p.a, v.a));
        }
        fn task_leave_veh(&mut self, p: Ped, v: Vehicle, flags: i32) {
            self.calls.push(format!("task_leave_veh({:X},{:X},{flags})", p.a, v.a));
        }
        fn set_ped_into_vehicle(&mut self, p: Ped, v: Vehicle, seat: i32) {
            self.calls.push(format!("into_veh({:X},{:X},{seat})", p.a, v.a));
            self.ped_in_vehicle.insert((key(p), key(v)));
            self.in_vehicle.insert(key(p));
            self.vehicle_of.insert(key(p), v);
        }
        fn entity_velocity(&mut self, e: Entity) -> Vector3 {
            self.velocity.get(&key(e)).copied().unwrap_or_default()
        }
        fn vehicle_class(&mut self, v: Vehicle) -> Option<VehicleClass> {
            self.veh_classes.get(&key(v)).map(|x| x.0)
        }
        fn seat_free(&mut self, v: Vehicle, seat: i32) -> bool {
            !self.seats_occupied.contains(&(key(v), seat))
        }
        fn is_boat(&mut self, v: Vehicle) -> bool {
            self.veh_classes
                .get(&key(v))
                .map_or(false, |x| x.0 == VehicleClass::Boat)
        }
    }

    impl FakeHost {
        fn bone_world_lookup(&self, k: Key, bone: i32, fallback: Vector3) -> Vector3 {
            match self.bone_local.get(&(k, bone)) {
                Some(l) => Vector3::make(fallback.x + l.x, fallback.y + l.y, fallback.z + l.z),
                None => fallback,
            }
        }

        fn set_bone(&mut self, e: Entity, name: &str, index: i32, local: Vector3) {
            self.bone_index.insert((key(e), joaat(name)), index);
            self.bone_local.insert((key(e), index), local);
        }
    }

    fn fresh_pet() -> Pet {
        let mut p = Pet::default();
        let list = breeds_for(p.settings.species_enum());
        if let Some(i) = list.iter().position(|b| b.id == p.settings.breed_id) {
            p.st.breed_idx = i;
        }
        p
    }

    fn ready_pair() -> (Pet, FakeHost, Ped) {
        let mut h = FakeHost::new();
        h.now = 5000;
        let mut p = fresh_pet();
        let ped = Ped::new(0x1001, 0x2002);
        p.op = PetOp::Ready;
        p.st.ped = ped;
        p.st.mode = Mode::Following;
        p.script_ms = 1000;
        p.ready_at = 0;
        h.add_target(ped, Vector3::make(0.0, -1.0, 0.0), 100, 100);
        (p, h, ped)
    }

    fn set_breed(p: &mut Pet, id: &str) {
        let list = breeds_for(p.settings.species_enum());
        let i = list.iter().position(|b| b.id == id).expect("breed id");
        p.st.breed_idx = i;
        p.settings.breed_id = id.to_string();
    }

    #[test]
    fn defaults_match_cpp() {
        let p = Pet::default();
        assert_eq!(p.op, PetOp::Idle);
        assert_eq!(p.st.mode, Mode::Dismissed);
        assert_eq!(p.sit_pose, -1);
        assert_eq!(p.hold_floor, K_HOLD_FLOOR);
        assert_eq!(p.hold_floor, 50);
        assert!(p.hold_spare);
        assert!(!p.lethal);
        assert!(!p.is_lethal());
        assert!(!p.sniffing);
        assert_eq!(p.sniff, Sniff::None);
        assert_eq!(p.teleport_distance, 50.0);
        assert_eq!(p.roam_radius, 8.0);
        assert_eq!(p.roam_wait_s, 8.0);
        assert!(p.cfg.attack_hold);
        assert!(p.cfg.attack_lethal);
        assert_eq!(p.cfg.whistle_volume, 50);
        assert_eq!(p.settings.lang, "en");
        assert_eq!(p.settings.species, "dog");
        assert_eq!(p.settings.name, "Chop");
        assert_eq!(p.settings.hunger, 80.0);
        assert_eq!(p.settings.affection, 80.0);
        assert!(p.settings.sniff);
        assert!(p.settings.invincible);
        assert!(p.settings.blip);
        assert!(p.settings.hud);
        assert!(p.settings.vehicle_passenger);
        assert!(p.settings.attack_enabled);
        assert!(p.settings.never_attack_player);
        assert_eq!(p.settings.breed_id, crate::breeds::breed_default_dog().id);
        assert_eq!(p.name(), "Chop");
        assert_eq!(p.breed().id, breeds_for(Species::Dog)[0].id);
        assert!(!p.ops_locked());
        assert!(!p.ops_ready());
        assert!(!p.dirty);
        assert_eq!(p.defend_state(), 0);
    }

    #[test]
    fn global_wrappers_read_defaults() {
        assert_eq!(pet_name(), "Chop");
        assert_eq!(pet_breed().id, breeds_for(Species::Dog)[0].id);
        assert!(!pet_ops_locked());
        assert!(!pet_ops_ready());
        assert!(!pet_lethal());
        assert_eq!(pet_defend_state(), 0);
        assert_eq!(pet_state().mode, Mode::Dismissed);
        assert_eq!(pet_settings().lang, "en");
        assert!(!pet_dirty());
        assert_eq!(pet_look_label(), "- / 2");
    }

    #[test]
    fn summon_spawns_then_follows() {
        let mut h = FakeHost::new();
        h.now = 1000;
        let mut p = fresh_pet();
        assert_eq!(p.op, PetOp::Idle);
        p.summon_or_dismiss(&mut h);
        assert_eq!(p.op, PetOp::Spawning);
        assert_eq!(p.st.mode, Mode::Spawning);
        assert_eq!(p.st.status, "Spawning…");
        assert!(h.has_call(&format!("spawn_request({}", p.breed().id)));
        assert_eq!(h.last_toast(), ("Spawning…".to_string(), ToastKind::Normal, 2800));

        let spawned = Ped::new(0x2001, 0x3002);
        h.add_target(spawned, Vector3::make(0.0, 2.0, 0.0), 100, 100);
        h.spawn_result = Some(SpawnTick::Done(spawned));
        h.now = 1100;
        p.tick(&mut h);
        assert_eq!(p.op, PetOp::Ready);
        assert_eq!(p.st.mode, Mode::Following);
        assert_eq!(p.st.ped, spawned);
        assert_eq!(p.st.status, "Following");
        assert_eq!(p.ready_at, 1100);
        assert!(h.has_call("task_follow(2001->1000"));
        assert!(h.has_call("blip_add(2001"));
        assert!(h.has_call("set_invincible(2001,true"));
        assert!(h.toasts.iter().any(|t| t.0 == "Chop summoned"));
    }

    #[test]
    fn summon_without_player_fails() {
        let mut h = FakeHost::new();
        h.player = Ped::default();
        let mut p = fresh_pet();
        p.summon_or_dismiss(&mut h);
        assert_eq!(p.op, PetOp::Idle);
        assert_eq!(p.st.mode, Mode::Dismissed);
        assert_eq!(p.st.status, "Spawn failed");
        assert!(!h.has_call("spawn_request("));
        assert!(h.toasts.is_empty());
    }

    #[test]
    fn num0_dismiss_releases_entity_and_cooldown_to_idle() {
        let dir = release_test_dir("num0");
        let (mut p, mut h, ped) = ready_release_pair(&dir);
        h.now = 5000;
        p.summon_or_dismiss(&mut h);
        assert_eq!(p.op, PetOp::Releasing);
        assert_eq!(p.release.phase, ReleasePhase::Farewell);
        assert_eq!(p.st.mode, Mode::Following);
        assert_eq!(h.calls_like("delete_entity("), 0);

        // first frame: farewell window continues, no delete
        p.tick_pet_op_machine(&mut h);
        assert_eq!(p.op, PetOp::Releasing);
        assert_eq!(h.calls_like("delete_entity("), 0);

        // second frame: wild AI restored, archive Released, ped still in the world
        h.now += 16;
        p.tick_pet_op_machine(&mut h);
        assert_eq!(p.op, PetOp::Cooldown);
        assert_eq!(p.release.phase, ReleasePhase::Persisted);
        assert_eq!(h.calls_like("delete_entity("), 0);
        assert!(h.exists.contains(&key(ped)), "released ped must stay in the world");
        assert!(h.has_call(&format!("restore_wild_ai({:X})", ped.a)));
        assert_eq!(p.roster.find("rel-1").unwrap().state, RosterState::Released);
        assert_eq!(p.cooldown_until, h.now + K_OP_COOLDOWN_MS);

        // cooldown done -> Idle
        h.now += K_OP_COOLDOWN_MS;
        p.tick_pet_op_machine(&mut h);
        assert_eq!(p.op, PetOp::Idle);
        assert_eq!(p.st.mode, Mode::Dismissed);
        assert_eq!(p.st.status, "Dismissed");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn dismiss_blocked_by_post_spawn_cooldown() {
        let dir = release_test_dir("cooldown");
        let (mut p, mut h, ped) = ready_release_pair(&dir);
        p.ready_at = 5000;
        h.now = 5500;
        p.summon_or_dismiss(&mut h);
        assert_eq!(p.op, PetOp::Ready);
        assert_eq!(p.st.ped, ped);
        assert_eq!(p.st.mode, Mode::Following);
        assert_eq!(p.st.status, "Please wait");
        assert!(!h.has_call("clear_tasks("));

        // after the 1.5 s window the same key releases (never deletes)
        h.now = 5000 + K_OP_COOLDOWN_MS;
        p.summon_or_dismiss(&mut h);
        assert_eq!(p.op, PetOp::Releasing);
        assert_eq!(h.calls_like("delete_entity("), 0);
        assert!(h.exists.contains(&key(ped)));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn sit_come_follow_commands() {
        let (mut p, mut h, ped) = ready_pair();
        h.now = 5000;

        p.cmd_sit(&mut h);
        assert_eq!(p.st.mode, Mode::Staying);
        assert_eq!(p.st.status, "Staying");
        assert_eq!(p.sit_pose, 1);
        assert_eq!(K_SIT_POSES[p.sit_pose as usize].name, "ANIMAL_DOG_SIT");
        assert!(h.has_call(&format!("scenario({:X},{:08X})", ped.a, joaat("ANIMAL_DOG_SIT"))));

        p.cmd_come(&mut h);
        assert_eq!(p.st.mode, Mode::Coming);
        assert_eq!(p.st.status, "Coming");
        assert!(h.has_call(&format!("task_go_to({:X}->{:X})", ped.a, h.player.a)));

        p.cmd_follow(&mut h);
        assert_eq!(p.st.mode, Mode::Following);
        assert_eq!(p.st.status, "Following");
        assert!(h.has_call(&format!("task_follow({:X}->{:X})", ped.a, h.player.a)));
        assert_eq!(h.whistles, vec![50]);
        assert!(p.st.last_follow == 5000);
    }

    #[test]
    fn sit_then_follow_rises_first() {
        let (mut p, mut h, ped) = ready_pair();
        p.st.mode = Mode::Staying;
        p.sit_pose = 1;
        h.task_active.insert((key(ped), K_TASK_POSING));
        p.cmd_follow(&mut h);
        assert_eq!(p.rise, Rise::Follow);
        assert_eq!(p.st.mode, Mode::Following);
        assert_eq!(p.sit_pose, -1);
        assert_eq!(p.st.status, "Following");
        assert_eq!(p.rise_at, p.script_ms);
        assert!(h.has_call("leave_scenario_to("));
        assert_eq!(h.whistles, vec![50]);
        assert!(!h.has_call("task_follow("));

        // still lying down: waits while the pose task is active
        h.task_active.insert((key(ped), K_TASK_IN_POSE));
        h.task_active.insert((key(ped), K_TASK_POSING));
        p.script_ms += 500;
        p.tick_rise(&mut h);
        assert_eq!(p.rise, Rise::Follow);
        assert!(!h.has_call("task_follow("));
        assert_eq!(h.calls_like("leave_scenario_to("), 2);

        // K_RISE_MAX_MS elapsed: clear the pose and follow
        p.script_ms = p.rise_at + K_RISE_MAX_MS + 1;
        p.tick_rise(&mut h);
        assert_eq!(p.rise, Rise::None);
        assert_eq!(p.st.mode, Mode::Following);
        assert!(h.has_call("clear_tasks(1001,true"));
        assert!(h.has_call("task_follow("));
    }

    #[test]
    fn feed_and_pet_restore_hunger_affection_health() {
        let (mut p, mut h, ped) = ready_pair();
        h.now = 20000;
        h.health.insert(key(ped), (50, 100));
        p.settings.hunger = 20.0;
        p.settings.affection = 20.0;

        p.cmd_feed(&mut h);
        assert!((p.settings.hunger - 55.0).abs() < 1e-4);
        assert!((p.settings.affection - 25.0).abs() < 1e-4);
        assert_eq!(h.health.get(&key(ped)).unwrap().0, 100);
        assert!(h.has_call("set_health(1001,100"));
        assert_eq!(p.st.status, "Fed");
        assert!(p.dirty);

        // second feed inside 8 s does nothing
        h.now += 1000;
        p.settings.hunger = 10.0;
        p.cmd_feed(&mut h);
        assert!((p.settings.hunger - 10.0).abs() < 1e-4);

        // petting in reach: +20 affection and a quarter of the health back
        h.health.insert(key(ped), (50, 100));
        h.coords.insert(key(ped), Vector3::make(2.0, 0.0, 0.0));
        p.settings.affection = 20.0;
        h.now = 30000;
        p.cmd_pet(&mut h);
        assert!((p.settings.affection - 40.0).abs() < 1e-4);
        assert_eq!(h.health.get(&key(ped)).unwrap().0, 75);
        assert_eq!(p.st.status, "Petted");
        assert!(p.dirty);

        // out of reach: nothing
        h.now = 40000;
        h.coords.insert(key(ped), Vector3::make(9.0, 0.0, 0.0));
        p.cmd_pet(&mut h);
        assert_eq!(h.health.get(&key(ped)).unwrap().0, 75);
        assert!((p.settings.affection - 40.0).abs() < 1e-4);
    }

    #[test]
    fn bed_where_the_player_sleeps() {
        let (mut p, mut h, ped) = ready_pair();
        let player = h.player;
        h.coords.insert(key(player), Vector3::make(0.0, 0.0, 0.0));
        p.settings.homes = "0.0,0.0,0.0".to_string();
        p.bed_floor = Vector3::make(0.0, 3.0, 0.0);
        p.script_ms = 1000;
        h.task_active.insert((key(player), K_TASK_POSING));

        // the player has not held the pose long enough yet
        p.tick_bed(&mut h);
        assert_eq!(p.bed, Bed::None);

        // K_BED_SETTLE_MS later: goes to the spot near where the player stood
        p.script_ms = 3000;
        p.tick_bed(&mut h);
        assert_eq!(p.bed, Bed::Going);
        assert_eq!(p.st.mode, Mode::Staying);
        assert_eq!(p.st.status, "Staying");
        assert_eq!(p.sit_pose, -1);
        assert!(h.has_call("go_coord("));
        assert_eq!(p.bed_spot, Vector3::make(0.0, 3.5, 0.0));

        // arrives and lies down
        let spot = p.bed_spot;
        h.coords.insert(key(ped), spot);
        p.script_ms = 3500;
        p.tick_bed(&mut h);
        assert_eq!(p.bed, Bed::Asleep);
        assert!(h.has_call(&format!("scenario({:X},{:08X})", ped.a, joaat("ANIMAL_DOG_SLEEP"))));

        // player gets up: back to follow
        h.task_active.remove(&(key(player), K_TASK_POSING));
        p.script_ms = 4000;
        p.tick_bed(&mut h);
        assert_eq!(p.bed, Bed::None);
        assert_eq!(p.st.mode, Mode::Following);
        assert_eq!(p.st.status, "Following");
        assert!(h.has_call("task_follow("));
    }

    #[test]
    fn attack_pin_takedown_and_release() {
        let (mut p, mut h, ped) = ready_pair();
        let player = h.player;
        let t = Ped::new(0x9001, 0x9002);
        h.add_target(t, Vector3::make(3.0, 0.0, 0.0), 100, 100);
        h.coords.insert(key(ped), Vector3::make(2.0, 0.0, 0.0));
        h.rel.insert((key(t), key(player)), 1);
        h.rel.insert((key(ped), key(player)), 2);
        h.free_aim = true;
        h.free_aim_target = Some(t);
        h.now = 1000;
        p.script_ms = 1000;
        p.cfg.hold_takedown = true;

        p.cmd_attack(&mut h, false);
        assert_eq!(p.st.mode, Mode::Attacking);
        assert_eq!(p.st.attack_target, t);
        assert_eq!(p.hold_target, t);
        assert!(p.hold_active);
        assert!(p.hold_attack);
        assert_eq!(p.hold_floor, 50);
        assert_eq!(p.st.status, "Chop engaging target");
        assert!(h.has_call(&format!("task_combat({:X}->{:X},false)", ped.a, t.a)));
        assert!(h.has_call("ability(1001,2)"));
        assert!(h.has_call("attr(1001,5,true)"));
        assert!(h.has_call("attr(1001,46,true)"));
        assert!(h.toasts.iter().any(|x| x.0 == "Chop engaging target"));

        // the pet gets the grab: softened health, pin protection, takedown
        h.being_grappled.insert(key(t));
        h.grappling.insert(key(t), ped);
        h.free_aim = false;
        h.now = 1100;
        p.script_ms = 1100;
        p.tick_attack(&mut h);
        assert_eq!(p.hold_pins, 1);
        assert!(p.hold_softened);
        assert!(p.hold_protected);
        assert_ne!(p.hold_pin_seen, 0);
        assert_eq!(h.health.get(&key(t)).unwrap().0, 60);
        assert!(h.has_call(&format!("set_invincible({:X},true", t.a)));
        assert_eq!(p.pin_target, t);
        assert!(h.has_call(&format!("knocked_out({:X},true)", t.a)));

        // the target is dragged off the pin spot: pin released
        h.coords.insert(key(t), Vector3::make(6.0, 0.0, 0.0));
        h.now = 1200;
        p.script_ms = 1200;
        p.tick_attack(&mut h);
        assert!(!p.pin_target.valid());
        assert!(h.has_call(&format!("clear_tasks({:X},true)", t.a)));
    }

    #[test]
    fn attack_times_out_back_to_follow() {
        let (mut p, mut h, ped) = ready_pair();
        let player = h.player;
        let t = Ped::new(0x9001, 0x9002);
        h.add_target(t, Vector3::make(3.0, 0.0, 0.0), 100, 100);
        h.rel.insert((key(t), key(player)), 1);
        h.rel.insert((key(ped), key(player)), 2);
        p.st.mode = Mode::Attacking;
        p.st.attack_target = t;
        p.st.attack_since = 1000;
        p.hold_active = false;
        p.script_ms = 5000;
        // cfg.attack_hold: the limit is hold_seconds * 1000
        h.now = 1000 + (p.cfg.hold_seconds * 1000.0) as u64 + 1;
        p.tick_attack(&mut h);
        assert_eq!(p.st.mode, Mode::Following);
        assert!(!p.st.attack_target.valid());
        assert_eq!(p.auto_not_before, 5000 + K_AUTO_BACKOFF_MS);
        assert_eq!(p.st.status, "Following");
        assert!(h.has_call("task_follow("));
    }

    #[test]
    fn attack_target_lost_returns_to_follow() {
        let (mut p, mut h, _ped) = ready_pair();
        let t = Ped::new(0x9001, 0x9002);
        h.add_target(t, Vector3::make(3.0, 0.0, 0.0), 100, 100);
        p.st.mode = Mode::Attacking;
        p.st.attack_target = t;
        p.st.attack_since = 4000;
        p.script_ms = 4000;
        h.now = 4100;
        h.exists.remove(&key(t));
        p.tick_attack(&mut h);
        assert_eq!(p.st.mode, Mode::Following);
        assert!(!p.st.attack_target.valid());
        assert_eq!(p.st.status, "Following");
        assert!(h.toasts.iter().any(|x| x.0 == "Following" && x.1 == ToastKind::Normal));
        assert!(h.has_call("task_follow("));
    }

    #[test]
    fn lethal_toggle_and_hold_release() {
        let (mut p, mut h, ped) = ready_pair();
        let player = h.player;
        let t = Ped::new(0x9001, 0x9002);
        h.add_target(t, Vector3::make(2.0, 0.0, 0.0), 100, 100);
        h.coords.insert(key(ped), Vector3::make(1.0, 0.0, 0.0));
        h.rel.insert((key(t), key(player)), 1);
        h.rel.insert((key(ped), key(player)), 2);

        assert!(!p.is_lethal());
        p.toggle_lethal(&mut h);
        assert!(p.is_lethal());
        assert_eq!(h.last_toast(), ("Lethal tackles: ON".to_string(), ToastKind::Danger, 2800));
        p.toggle_lethal(&mut h);
        assert!(!p.is_lethal());
        assert_eq!(h.last_toast().0, "Lethal tackles: off");
        p.toggle_lethal(&mut h);
        assert!(p.is_lethal());

        // the player aims at the pinned target: spare mode and protection end
        p.st.mode = Mode::Attacking;
        p.st.attack_target = t;
        p.st.attack_since = 5000;
        p.hold_target = t;
        p.hold_active = true;
        p.hold_attack = true;
        p.hold_protected = true;
        p.hold_spare = true;
        p.hold_pin_seen = 5000;
        p.hold_aim_armed = true;
        p.script_ms = 5000;
        h.now = 5000;
        h.free_aim = true;
        h.free_aim_target = Some(t);
        assert!(!p.hold_spares());
        p.tick_attack(&mut h);
        assert!(!p.hold_spare);
        assert!(!p.hold_protected);
        assert!(h.has_call(&format!("set_invincible({:X},false", t.a)));
        assert!(h.toasts.iter().any(|x| x.0 == "Target released - finish it" && x.1 == ToastKind::Danger));
    }

    #[test]
    fn sniff_finds_drugs_and_tells_the_player() {
        let (mut p, mut h, ped) = ready_pair();
        let player = h.player;
        h.coords.insert(key(player), Vector3::make(0.0, 0.0, 0.0));
        h.coords.insert(key(ped), Vector3::make(1.0, 0.0, 0.0));
        h.camera_heading = 0.0;
        let drug = Entity::new(0xD1, 0xD2);
        h.exists.insert(key(drug));
        h.models.insert(key(drug), K_DRUGS[2].model);
        h.coords.insert(key(drug), Vector3::make(10.0, 0.0, 0.0));
        h.objects = Some(vec![drug]);
        p.script_ms = 10000;
        p.sniff_last = 0;

        // picks up the scent on the follow tick
        p.tick_sniff(&mut h);
        assert!(p.sniffing);
        assert_eq!(p.sniff, Sniff::Going);
        assert_eq!(p.sniff_drug, Some(2));
        assert_eq!(p.sniff_drug_at, drug);
        assert_eq!(p.st.mode, Mode::Staying);
        assert_eq!(p.st.status, "Staying");
        assert!(h.has_call(&format!("go_entity({:X}->{:X}", ped.a, drug.a)));

        // close enough to the drugs: starts the sniff pose
        h.coords.insert(key(ped), Vector3::make(9.0, 0.0, 0.0));
        p.script_ms += 200;
        p.tick_sniff(&mut h);
        assert_eq!(p.sniff, Sniff::Sniffing);
        assert!(h.has_call(&format!("scenario({:X},{:08X})", ped.a, joaat("ANIMAL_DOG_SNIFF_GROUND"))));

        // K_SNIFF_MS later it tells the player
        p.script_ms += K_SNIFF_MS;
        p.tick_sniff(&mut h);
        assert_eq!(p.sniff, Sniff::Telling);
        assert!(h.toasts.iter().any(|x| x.0 == "Chop found drugs: weed" && x.1 == ToastKind::Drugs));

        // first tell pose: bark up
        p.script_ms += 500;
        p.tick_sniff(&mut h);
        assert_eq!(p.tell_step, 0);
        assert!(h.has_call(&format!("scenario({:X},{:08X})", ped.a, joaat("ANIMAL_DOG_BARK_UP"))));

        // takes the pose; the player walks over
        h.task_active.insert((key(ped), K_TASK_POSING));
        p.script_ms += 200;
        p.tick_sniff(&mut h);
        assert!(p.tell_seen);
        h.coords.insert(key(ped), Vector3::make(2.0, 0.0, 0.0));
        p.script_ms += K_TELL_MS;
        p.tick_sniff(&mut h);
        assert_eq!(p.sniff, Sniff::None);
        assert!(!p.sniffing);
        assert!(!p.searching);
        assert_eq!(p.st.mode, Mode::Following);
        assert_eq!(p.st.status, "Following");
        // it was lying in the pose, so it gets up first
        assert_eq!(p.rise, Rise::Follow);
        assert!(h.has_call("leave_scenario_to("));

        h.task_active.clear();
        p.tick_rise(&mut h);
        assert_eq!(p.rise, Rise::None);
        assert_eq!(p.st.mode, Mode::Following);
        assert!(h.has_call("task_follow("));
    }

    #[test]
    fn search_points_and_gives_up() {
        let (mut p, mut h, ped) = ready_pair();
        let player = h.player;
        h.coords.insert(key(player), Vector3::make(0.0, 0.0, 0.0));
        h.coords.insert(key(ped), Vector3::make(0.0, 0.0, 0.0));
        h.heading_of.insert(key(player), 0.0);
        h.objects = Some(Vec::new());
        p.script_ms = 10000;
        p.sniff_last = 0;

        p.cmd_search(&mut h);
        assert!(p.searching);
        assert!(p.sniffing);
        assert_eq!(p.sniff, Sniff::Searching);
        assert_eq!(p.st.mode, Mode::Staying);
        assert_eq!(p.st.status, "Staying");
        assert_eq!(p.sit_pose, -1);
        assert!(h.toasts.iter().any(|x| x.0 == "Chop is searching" && x.1 == ToastKind::Drugs));
        assert_eq!(h.calls_like("go_coord("), 1);
        assert_eq!(p.search_point, 0);

        // stands on every point in turn: nothing found
        for _ in 0..K_SEARCH_POINTS {
            let at = p.search_point(p.search_point);
            h.coords.insert(key(ped), at);
            p.script_ms += 400;
            p.tick_sniff(&mut h);
        }
        assert!(!p.searching);
        assert!(!p.sniffing);
        assert_eq!(p.sniff, Sniff::None);
        assert_eq!(p.st.mode, Mode::Following);
        assert_eq!(p.st.status, "Following");
        assert!(h.toasts.iter().any(|x| x.0 == "Chop found nothing" && x.1 == ToastKind::Drugs));
        assert!(h.has_call("task_follow("));
    }

    #[test]
    fn vehicle_hitch_and_leave() {
        let (mut p, mut h, ped) = ready_pair();
        let player = h.player;
        let veh = Vehicle::new(0x500, 0x600);
        h.in_vehicle.insert(key(player));
        h.vehicle_of.insert(key(player), veh);
        h.coords.insert(key(veh), Vector3::make(0.0, 0.0, 0.0));
        p.st.seat_kind = SeatKind::Auto;

        // first the game is asked for the real front seat
        p.tick_vehicle(&mut h);
        assert_eq!(p.st.mode, Mode::EnteringVehicle);
        assert!(!p.st.veh_hitch);
        assert!(h.has_call(&format!(
            "task_enter_veh({:X},{:X},0,{})",
            ped.a, veh.a, K_REAL_SEAT_WAIT_MS
        )));
        assert!(!h.has_call("attach("));

        // the animal never sits: after the wait it hitches visibly
        h.now += K_REAL_SEAT_WAIT_MS;
        p.script_ms += K_REAL_SEAT_WAIT_MS;
        p.tick_vehicle(&mut h);
        assert!(p.st.veh_hitch);
        assert_eq!(p.st.mode, Mode::Vehicle);
        assert_eq!(p.st.veh, veh);
        assert_eq!(p.st.status, "In vehicle");
        assert!(h.attached.contains(&key(ped)));
        assert!(h.has_call(&format!("attach({:X}->{:X}", ped.a, veh.a)));
        assert_eq!(h.last_toast().0, "In vehicle");
        assert!(!h.has_call(&format!("visible({:X},false", ped.a)));

        // still aboard: no re-hitch noise
        h.now += 100;
        p.tick_vehicle(&mut h);
        assert_eq!(p.st.mode, Mode::Vehicle);
        assert_eq!(h.calls_like("attach("), 1);

        // player leaves the car: detaches and follows again
        h.in_vehicle.clear();
        h.now += 100;
        p.tick_vehicle(&mut h);
        assert_eq!(p.st.mode, Mode::Following);
        assert!(!p.st.veh_hitch);
        assert!(!p.st.veh.valid());
        assert!(!h.attached.contains(&key(ped)));
        assert!(h.has_call(&format!("detach({:X}", ped.a)));
        assert!(h.has_call("task_follow("));
        assert_eq!(p.st.status, "Following");
        // set down on the ground behind the player (upstream: 1.8 m) and no longer a ghost to the car
        assert!(h.has_call(&format!("set_coords({:X},0.00,-1.80,0.00)", ped.a)));
        assert!(h.has_call(&format!("set_heading({:X},0.00)", ped.a)));
        assert_eq!(h.calls_like("set_coords("), 1);
        assert!(h.has_call(&format!("no_collision_clear({:X})", ped.a)));
    }

    #[test]
    fn ride_next_place_cycles_seats() {
        let (mut p, mut h, ped) = ready_pair();
        let veh = Vehicle::new(0x500, 0x600);
        p.st.veh_hitch = true;
        p.st.veh = veh;
        p.st.mode = Mode::Vehicle;
        p.st.seat_kind = SeatKind::Front;
        h.attached.insert(key(ped));
        h.veh_classes.insert(key(veh), (VehicleClass::Sedan, false));

        // sedan, auto: front -> back
        p.cmd_sit(&mut h);
        assert_eq!(p.st.seat_kind, SeatKind::Back);
        assert_eq!(p.settings.seat, 1);
        assert!(!p.settings.seat_auto);
        assert!(p.dirty);
        assert_eq!(h.last_toast().0, "Back seat");
        assert!(h.attached.contains(&key(ped)));
        assert!(h.has_call(&format!("detach({:X},false,false)", ped.a)));
        assert_eq!(h.calls_like("attach("), 1);

        // back -> front
        p.cmd_sit(&mut h);
        assert_eq!(p.st.seat_kind, SeatKind::Front);
        assert_eq!(p.settings.seat, 0);
        assert_eq!(h.last_toast().0, "Front seat");
        assert_eq!(h.calls_like("attach("), 2);

        // front -> back again
        p.cmd_sit(&mut h);
        assert_eq!(p.st.seat_kind, SeatKind::Back);
        assert_eq!(h.last_toast().0, "Back seat");
        assert_eq!(h.calls_like("attach("), 3);
        assert_eq!(p.seat_key(), "seat_back");

        // a vehicle with a single candidate (boat deck) cannot switch
        h.veh_classes.insert(key(veh), (VehicleClass::Boat, false));
        p.cmd_sit(&mut h);
        assert_eq!(p.st.seat_kind, SeatKind::Back);
        assert_eq!(h.last_toast().0, "Only one seat on this vehicle.");
        assert_eq!(h.calls_like("attach("), 3);
    }

    #[test]
    fn carry_then_put_down() {
        let (mut p, mut h, ped) = ready_pair();
        let player = h.player;
        p.cmd_carry(&mut h);
        assert!(p.st.carried);
        assert_eq!(p.st.mode, Mode::Carried);
        assert_eq!(p.st.status, "Carried");
        assert!(h.attached.contains(&key(ped)));
        assert!(h.has_call(&format!("attach({:X}->{:X}", ped.a, player.a)));
        assert!(h.toasts.iter().any(|x| x.0 == "Carried"));

        p.cmd_carry(&mut h);
        assert!(!p.st.carried);
        assert_eq!(p.st.mode, Mode::Following);
        assert_eq!(p.st.status, "Following");
        assert!(!h.attached.contains(&key(ped)));
        assert!(h.has_call(&format!("detach({:X}", ped.a)));
        assert!(h.has_call("set_coords("));
        assert!(h.has_call("task_follow("));
        assert!(h.toasts.iter().any(|x| x.0 == "Put down"));
        // the carry pair with the player is dropped with the carry, or the pet walks through them
        assert!(h.has_call(&format!("no_collision_clear({:X})", ped.a)));
    }

    #[test]
    fn carry_drop_when_player_enters_vehicle_places_beside_car() {
        let (mut p, mut h, ped) = ready_pair();
        let owner = h.player;
        seat_vehicle(&mut h, VehicleClass::Sedan);
        h.ground_z = Some(19.45);
        p.cmd_carry(&mut h);
        assert!(p.st.carried);
        assert!(h.has_call(&format!("no_collision({:X},{:X})", ped.a, owner.a)));

        // The player sat down still carrying: drop beside the car, not on the seat.
        p.drop_carry(&mut h, "player entered vehicle");
        assert!(!p.st.carried);
        assert_eq!(p.st.mode, Mode::Following);
        assert!(h.has_call(&format!("set_coords({:X},8.20,20.00,19.50)", ped.a)));
        assert!(h.has_call(&format!("set_heading({:X},0.00)", ped.a)));
        assert!(h.has_call(&format!("no_collision_clear({:X})", ped.a)));
        assert!(!h.attached.contains(&key(ped)));
        assert!(h.has_call("task_follow("));
    }

    #[test]
    fn roam_command_refresh_and_failure() {
        let (mut p, mut h, ped) = ready_pair();
        h.now = 1000;
        h.coords.insert(key(ped), Vector3::make(1.0, 2.0, 0.0));
        p.cmd_roam(&mut h);
        assert_eq!(p.st.mode, Mode::Roaming);
        assert_eq!(p.st.status, "Roaming");
        assert_eq!(p.st.roam_center, Vector3::make(1.0, 2.0, 0.0));
        assert_eq!(h.calls_like("wander("), 1);
        assert!(h.has_call("wander(1001,1.00,2.00,0.00,8.0,2.0,8.0)"));

        // refresh after K_ROAM_REFRESH_MS + roam_wait_s
        let later = 1000 + K_ROAM_REFRESH_MS + 8000 + 1;
        h.now = later;
        p.tick_roam(&mut h, later);
        assert_eq!(h.calls_like("wander("), 2);
        assert_eq!(p.st.mode, Mode::Roaming);

        // native missing: falls back to sitting and says so
        let (mut p2, mut h2, _ped2) = ready_pair();
        h2.absent_natives.insert(NATIVE_TASK_WANDER_IN_AREA);
        p2.cmd_roam(&mut h2);
        assert_eq!(p2.st.mode, Mode::Staying);
        assert_eq!(p2.st.status, "Staying");
        assert!(h2.has_call("scenario("));
        assert!(h2.toasts.iter().any(|x| x.0 == "Roam failed - staying instead"));
    }

    #[test]
    fn home_toggle_add_and_remove() {
        let (mut p, mut h, _ped) = ready_pair();
        h.coords.insert(key(h.player), Vector3::make(1.234, 5.678, 9.0));
        assert!(!p.at_home(&mut h));
        p.toggle_home(&mut h);
        assert_eq!(p.settings.homes, "1.2,5.7,9.0");
        assert!(p.dirty);
        assert_eq!(h.last_toast().0, "Home saved - the pet roams here by itself");
        assert!(p.at_home(&mut h));
        p.toggle_home(&mut h);
        assert_eq!(p.settings.homes, "");
        assert_eq!(h.last_toast().0, "Home removed");
        assert!(!p.at_home(&mut h));
    }

    #[test]
    fn hud_state_and_health_readouts() {
        let (mut p, mut h, ped) = ready_pair();
        p.st.mode = Mode::Staying;
        h.health.insert(key(ped), (40, 100));
        let hud = p.hud_state(&mut h);
        assert!(hud.present);
        assert_eq!(hud.species_icon, OVERLAY_ICON_DOG);
        assert_eq!(hud.mode, HudMode::Staying);
        assert_eq!(hud.mode_label, "STAYING");
        assert_eq!(hud.stance, HudStance::Defending);
        assert_eq!(hud.stance_label, "DEFENDING");
        assert!(!hud.lethal);
        assert_eq!(hud.tackle_label, "HOLD");
        assert!(hud.hurt);
        assert_eq!(hud.hurt_label, "HURT");
        assert!((hud.health - 0.4).abs() < 1e-6);
        assert_eq!(hud.name, "Chop");
        assert_eq!(hud.sniff, HudSniff::None);
        assert!((p.health_fraction(&mut h) - 0.4).abs() < 1e-6);
        assert!(p.hurt(&mut h));
        assert_eq!(p.defend_state(), 0);

        // attacking + lethal + attacks off
        p.st.mode = Mode::Attacking;
        p.lethal = true;
        p.settings.attack_enabled = false;
        let hud = p.hud_state(&mut h);
        assert_eq!(hud.mode, HudMode::Attacking);
        assert_eq!(hud.mode_label, "ATTACKING");
        assert_eq!(hud.stance, HudStance::AttacksOff);
        assert_eq!(hud.stance_label, "ATTACKS OFF");
        assert!(hud.lethal);
        assert_eq!(hud.tackle_label, "LETHAL");
        assert_eq!(p.defend_state(), 2);

        // passive: auto defend paused
        p.settings.attack_enabled = true;
        p.auto_paused = true;
        assert_eq!(p.defend_state(), 1);
        let hud = p.hud_state(&mut h);
        assert_eq!(hud.stance, HudStance::Passive);
        assert_eq!(hud.stance_label, "PASSIVE");

        // species icons
        p.settings.set_species(Species::Cat);
        p.st.breed_idx = 0;
        assert_eq!(p.hud_state(&mut h).species_icon, OVERLAY_ICON_CAT);
        p.settings.set_species(Species::Alligator);
        p.st.breed_idx = 0;
        assert_eq!(p.hud_state(&mut h).species_icon, OVERLAY_ICON_ALLIGATOR);
        p.settings.set_species(Species::Wildlife);
        p.st.breed_idx = 0;
        assert_eq!(p.hud_state(&mut h).species_icon, OVERLAY_ICON_WILDLIFE);

        // sniff part of the card
        p.settings.set_species(Species::Dog);
        p.st.breed_idx = 0;
        p.st.mode = Mode::Following;
        p.sniff = Sniff::Going;
        p.sniff_drug = Some(2);
        p.sniff_spot = Vector3::make(0.0, 10.0, 0.0);
        h.coords.insert(key(ped), Vector3::make(0.0, 10.0, 0.0));
        let hud = p.hud_state(&mut h);
        assert_eq!(hud.sniff, HudSniff::Going);
        assert_eq!(hud.sniff_label, "ON A SCENT");
        assert!((hud.sniff_m - 10.0).abs() < 1e-3);
        assert_eq!(hud.sniff_dir, HudDir::Ahead);
        assert_eq!(hud.drug, "weed");
        assert!(p.sniff_info(&mut h).is_some());

        // dismissed: the card is not shown
        p.st.mode = Mode::Dismissed;
        let hud = p.hud_state(&mut h);
        assert!(!hud.present);
        assert!(hud.name.is_empty());
        assert_eq!(hud, HudState::new());
    }

    #[test]
    fn sniff_direction_and_label() {
        let (mut p, mut h, ped) = ready_pair();
        p.sniff = Sniff::Going;
        p.sniff_drug = Some(2);
        p.script_ms = 5000;
        for (at, dir, word) in [
            (Vector3::make(0.0, 5.0, 0.0), 0, "ahead"),
            (Vector3::make(0.0, -5.0, 0.0), 1, "behind"),
            (Vector3::make(-5.0, 0.0, 0.0), 2, "left"),
            (Vector3::make(5.0, 0.0, 0.0), 3, "right"),
        ] {
            h.coords.insert(key(ped), at);
            let info = p.sniff_info(&mut h).expect("sniffing");
            assert_eq!(info.phase, 2);
            assert_eq!(info.dir, dir);
            assert_eq!(info.drug, Some("weed"));
            assert!((info.metres - 5.0).abs() < 1e-3);
            assert_eq!(p.sniff_label(&mut h), format!("ON A SCENT: 5 m, {word}"));
        }
        p.sniff = Sniff::Telling;
        assert_eq!(p.sniff_info(&mut h).unwrap().phase, 3);
        assert_eq!(p.sniff_label(&mut h), "FOUND IT: 5 m, right");
        p.sniff = Sniff::Searching;
        let info = p.sniff_info(&mut h).unwrap();
        assert_eq!(info.phase, 1);
        assert_eq!(info.drug, None);
        assert_eq!(p.sniff_label(&mut h), "SEARCHING: 5 m, right");
        p.sniff = Sniff::None;
        assert!(p.sniff_info(&mut h).is_none());
        assert_eq!(p.sniff_label(&mut h), "");

        // Chinese label
        p.settings.lang = "zh".to_string();
        p.sniff = Sniff::Going;
        assert_eq!(p.sniff_info(&mut h).unwrap().phase, 2);
        assert_eq!(p.sniff_label(&mut h), "嗅到气味: 5 m, 右侧");
        h.coords.insert(key(ped), Vector3::make(0.0, 5.0, 0.0));
        assert_eq!(p.sniff_label(&mut h), "嗅到气味: 5 m, 前方");
    }

    #[test]
    fn ops_locked_guards_commands() {
        let (mut p, mut h, _ped) = ready_pair();
        p.op = PetOp::Spawning;
        assert!(p.ops_locked());
        assert!(p.ops_locked_public());
        assert!(!p.ops_ready());

        p.cmd_sit(&mut h);
        assert_eq!(p.st.status, "Please wait");
        assert!(!h.has_call("scenario("));

        p.cmd_attack(&mut h, false);
        assert_eq!(p.st.status, "Please wait");
        assert!(!h.has_call("task_combat("));

        p.cmd_feed(&mut h);
        assert_eq!(p.st.status, "Please wait");

        p.cmd_carry(&mut h);
        assert_eq!(p.st.status, "Please wait");
        assert!(!p.st.carried);

        p.cmd_follow(&mut h);
        assert_eq!(p.st.status, "Please wait");
        assert!(!h.has_call("task_follow("));
        assert!(h.whistles.is_empty());

        p.cmd_come(&mut h);
        assert_eq!(p.st.status, "Please wait");

        p.cmd_roam(&mut h);
        assert_eq!(p.st.status, "Please wait");

        p.cmd_search(&mut h);
        assert_eq!(p.st.status, "Please wait");
        assert!(!p.searching);

        p.cmd_pet(&mut h);
        assert_eq!(p.st.status, "Please wait");
        assert_eq!(p.op, PetOp::Spawning);
    }

    #[test]
    fn look_step_and_label() {
        let mut p = fresh_pet();
        p.st.breed_idx = 0; // crm_dog_boxer_f_00: two looks
        let id = p.breed().id;
        assert_eq!(id, "crm_dog_boxer_f_00");
        assert_eq!(looks::looks_of(id).len(), 2);
        let first = looks::looks_of(id)[0];
        let second = looks::looks_of(id)[1];
        assert_eq!(p.look_label(), "- / 2");
        p.look_step(1);
        assert!(p.dirty);
        assert_eq!(looks::saved_look(&p.settings.looks, id), first);
        assert_eq!(p.look_label(), "1 / 2");
        p.look_step(1);
        assert_eq!(looks::saved_look(&p.settings.looks, id), second);
        assert_eq!(p.look_label(), "2 / 2");
        p.look_step(1);
        assert_eq!(looks::saved_look(&p.settings.looks, id), first);
        p.look_step(-1);
        assert_eq!(looks::saved_look(&p.settings.looks, id), second);
        assert_eq!(p.look_label(), "2 / 2");
    }

    #[test]
    fn adopt_saves_the_first_look_and_respawn_puts_it_back() {
        let mut p = fresh_pet();
        let mut h = FakeHost::new();
        h.now = 5000;
        p.boot_done = true;
        p.op = PetOp::Idle;
        let gsd = breed_by_id("crm_dog_shepherdgerman_m_00");
        let all = looks::looks_of(gsd.id);
        let stray = wild(&mut h, 0x3001, Vector3::make(0.0, -2.0, 0.0), gsd.hash64);
        h.equipped.insert(key(stray), 0xE09B7111); // the outfit the street ped happens to wear
        h.nearby = vec![stray];
        p.last_adopt_scan = 0;
        p.scan_adopt_candidate(&mut h);
        assert!(p.try_adopt_current_candidate(&mut h));
        // Adopting does not save the street outfit the game reports.
        assert_eq!(looks::saved_look(&p.settings.looks, gsd.id), 0);

        // The look tick saves the breed's first look and asks for it, even though the ped wears
        // an outfit the game names differently.
        h.now += 1000;
        p.tick_look(&mut h);
        assert_eq!(looks::saved_look(&p.settings.looks, gsd.id), all[0]);
        assert_eq!(p.look_label(), "1 / 10");
        assert!(h.has_call(&format!("wear_look({:X},{:08X})", stray.a, all[0])));
        assert_eq!(h.calls_like("wear_look("), 1);
        assert_eq!(p.look_for, stray);
        assert_eq!(p.look_asked, all[0]);
        p.tick_look(&mut h);
        assert_eq!(h.calls_like("wear_look("), 1);

        // A respawn of the same breed comes back with a different outfit: the saved one goes back on.
        let respawn = wild(&mut h, 0x5001, Vector3::make(0.0, -1.0, 0.0), gsd.hash64);
        h.equipped.insert(key(respawn), 0x14A6042A);
        p.finish_spawn_ok(&mut h, respawn);
        h.now += 1000;
        p.tick_look(&mut h);
        assert!(h.has_call(&format!("wear_look({:X},{:08X})", respawn.a, all[0])));
        assert_eq!(h.calls_like("wear_look("), 2);
        p.tick_look(&mut h);
        assert_eq!(h.calls_like("wear_look("), 2);
        assert_eq!(looks::saved_look(&p.settings.looks, gsd.id), all[0]);
    }

    #[test]
    fn look_tick_defaults_to_first_look_when_none_or_a_stale_id_is_saved() {
        let (mut p, mut h, ped) = ready_pair();
        let id = p.breed().id;
        let all = looks::looks_of(id);
        let model = p.breed().hash64;
        h.models.insert(key(ped), model);
        assert_eq!(looks::saved_look(&p.settings.looks, id), 0);
        p.tick_look(&mut h);
        assert_eq!(looks::saved_look(&p.settings.looks, id), all[0]);
        assert!(h.has_call(&format!("wear_look({:X},{:08X})", ped.a, all[0])));
        assert_eq!(h.calls_like("wear_look("), 1);

        // A saved look in the table is asked for as is; the id the game reports for the ped is
        // never compared with it.
        let (mut p, mut h, ped) = ready_pair();
        let id = p.breed().id;
        let all = looks::looks_of(id);
        let model = p.breed().hash64;
        h.models.insert(key(ped), model);
        h.equipped.insert(key(ped), all[1]);
        p.settings.looks = format!("{id}={:08X}", all[1]);
        p.tick_look(&mut h);
        assert_eq!(looks::saved_look(&p.settings.looks, id), all[1]);
        assert!(h.has_call(&format!("wear_look({:X},{:08X})", ped.a, all[1])));
        assert_eq!(h.calls_like("wear_look("), 1);

        // A saved look outside the table (an old street outfit id) is replaced by the first.
        let (mut p, mut h, ped) = ready_pair();
        let id = p.breed().id;
        let all = looks::looks_of(id);
        let model = p.breed().hash64;
        h.models.insert(key(ped), model);
        p.settings.looks = format!("{id}=DEADBEEF");
        p.tick_look(&mut h);
        assert_eq!(looks::saved_look(&p.settings.looks, id), all[0]);
        assert!(h.has_call(&format!("wear_look({:X},{:08X})", ped.a, all[0])));
        p.tick_look(&mut h);
        assert_eq!(h.calls_like("wear_look("), 1);
    }

    #[test]
    fn look_step_wears_the_new_look_on_the_next_tick() {
        let (mut p, mut h, ped) = ready_pair();
        let id = p.breed().id;
        let all = looks::looks_of(id);
        let model = p.breed().hash64;
        h.models.insert(key(ped), model);
        p.look_for = ped;
        p.look_asked = all[0];
        p.settings.looks = format!("{id}={:08X}", all[0]);
        p.tick_look(&mut h);
        assert!(!h.has_call("wear_look("));

        p.look_step(1);
        assert_eq!(looks::saved_look(&p.settings.looks, id), all[1]);
        p.tick_look(&mut h);
        assert!(h.has_call(&format!("wear_look({:X},{:08X})", ped.a, all[1])));
        p.tick_look(&mut h);
        assert_eq!(h.calls_like("wear_look("), 1);
    }

    #[test]
    fn look_tick_asks_once_per_ped_and_look() {
        let (mut p, mut h, ped) = ready_pair();
        let id = p.breed().id.to_string();
        let all = looks::looks_of(&id);
        let model = p.breed().hash64;
        h.models.insert(key(ped), model);
        p.settings.looks = format!("{id}={:08X}", all[0]);
        h.wear_refuse = true;
        p.look_for = Ped::default();

        // A refused swap logs the refusal and allows a retry after the cooldown (never stuck
        // for good, never retried on every tick).
        p.tick_look(&mut h);
        assert_eq!(h.calls_like("wear_look("), 1);
        assert!(h.has_call(&format!("equipped_look({:X})", ped.a)));
        assert_eq!(p.look_for, ped);
        assert_eq!(p.look_asked, 0, "a refusal re-arms the ask");
        assert_eq!(p.look_retry_at, h.now + K_LOOK_RETRY_MS);
        p.tick_look(&mut h);
        assert_eq!(h.calls_like("wear_look("), 1, "not retried before the cooldown");
        h.now += 5000;
        p.tick_look(&mut h);
        assert_eq!(h.calls_like("wear_look("), 2, "retried after the cooldown");

        // Stepping to another look asks again, once, and the `gets` line waits for applied.
        h.wear_refuse = false;
        p.look_step(1);
        p.tick_look(&mut h);
        assert_eq!(h.calls_like("wear_look("), 3);
        assert!(h.has_call(&format!("wear_look({:X},{:08X})", ped.a, all[1])));
        assert_eq!(p.look_for, ped);
        assert_eq!(p.look_asked, all[1]);
        assert_eq!(p.look_pending, Some((ped, all[1])), "accepted, not yet applied");
        let logs = capture_logs_around(|| p.tick_look(&mut h));
        assert!(logs.iter().any(|l| l.contains("gets") && l.contains(&format!("{:08X}", all[1]))));
        assert_eq!(p.look_pending, None);
        assert_eq!(h.calls_like("wear_look("), 3);
        p.tick_look(&mut h);
        assert_eq!(h.calls_like("wear_look("), 3);

        // A fresh ped waits out the ready delay, then is asked for the saved look again.
        p.settings.looks = format!("{id}={:08X}", all[0]);
        let fresh = wild(&mut h, 0x6001, Vector3::make(0.0, -1.0, 0.0), model);
        p.st.ped = fresh;
        p.ready_at = h.now;
        p.tick_look(&mut h);
        assert_eq!(h.calls_like("wear_look("), 3);
        h.now += 700;
        p.tick_look(&mut h);
        assert_eq!(h.calls_like("wear_look("), 4);
        assert!(h.has_call(&format!("wear_look({:X},{:08X})", fresh.a, all[0])));
        assert_eq!(p.look_for, fresh);
        assert_eq!(p.look_asked, all[0]);
        assert_eq!(p.look_pending, Some((fresh, all[0])));
    }

    #[test]
    fn accepted_look_request_that_later_fails_never_logs_gets_and_retries() {
        // Request accepted, but the host later reports the apply/load failed: `gets` must not
        // appear (only the applied outcome may claim the real pet wears the look).
        let (mut p, mut h, ped) = ready_pair();
        let id = p.breed().id.to_string();
        let all = looks::looks_of(&id);
        let model = p.breed().hash64;
        h.models.insert(key(ped), model);
        p.settings.looks = format!("{id}={:08X}", all[0]);
        h.wear_fail_later = true;

        let logs = capture_logs_around(|| p.tick_look(&mut h));
        assert_eq!(h.calls_like("wear_look("), 1);
        assert_eq!(p.look_pending, Some((ped, all[0])), "request accepted");
        assert!(!logs.iter().any(|l| l.contains("gets")), "acceptance is not success");
        // The host reports the refusal on a later frame.
        let logs = capture_logs_around(|| p.tick_look(&mut h));
        assert!(!logs.iter().any(|l| l.contains("gets")), "failed apply never logs gets");
        assert!(logs.iter().any(|l| l.contains("refused") && l.contains("retry_after_ms")));
        assert_eq!(p.look_pending, None);
        assert_eq!(p.look_asked, 0, "a failed apply re-arms the ask");
        assert_eq!(p.look_retry_at, h.now + K_LOOK_RETRY_MS);

        // Retry after the cooldown succeeds and only then logs `gets`.
        h.wear_fail_later = false;
        h.now += K_LOOK_RETRY_MS;
        let logs = capture_logs_around(|| p.tick_look(&mut h));
        assert_eq!(h.calls_like("wear_look("), 2);
        assert!(!logs.iter().any(|l| l.contains("gets")));
        let logs = capture_logs_around(|| p.tick_look(&mut h));
        assert!(logs.iter().any(|l| l.contains("gets") && l.contains(&format!("{:08X}", all[0]))));
        assert_eq!(p.look_asked, all[0]);
        p.tick_look(&mut h);
        assert_eq!(h.calls_like("wear_look("), 2);
    }

    /// D2: Num0 is release, so stow/recall is exercised through an internal roster swap.
    fn stow_active_via_swap(p: &mut Pet, h: &mut FakeHost, ped: Ped) {
        p.st.uid = "swap-1".to_string();
        p.settings.active_uid = "swap-1".to_string();
        p.roster = Roster::new(3);
        p.roster
            .add(
                BondedPet::new_world_adopt(
                    "swap-1".into(),
                    "Chop".into(),
                    Species::Dog,
                    "crm_dog_boxer_f_00".into(),
                    0,
                    0,
                    1,
                ),
                false,
            )
            .unwrap();
        p.roster
            .add(
                BondedPet::new_world_adopt(
                    "swap-2".into(),
                    "Rex".into(),
                    Species::Cat,
                    "crm_cat_feral_m_00".into(),
                    0,
                    0,
                    2,
                ),
                false,
            )
            .unwrap();
        p.roster.set_active("swap-1");
        p.roster_sel = 1;
        h.models.insert(key(ped), p.breed().hash64);
        p.roster_activate(h);
        assert_eq!(p.op, PetOp::Cooldown);
        assert_eq!(p.stowed, ped);
        p.pending_roster = None; // isolate stow/recall from the queued spawn
    }

    #[test]
    fn dismiss_stows_the_pet_and_recall_reuses_it() {
        let (mut p, mut h, ped) = ready_pair();
        let id = p.breed().id.to_string();
        let _model = p.breed().hash64;
        let look = looks::looks_of(&id)[0];
        h.equipped.insert(key(ped), look);
        p.settings.looks = format!("{id}={look:08X}");
        p.look_for = ped;
        p.look_asked = look;

        // Roster swap: the ped is stowed (hidden, frozen, no collision), not deleted.
        stow_active_via_swap(&mut p, &mut h, ped);
        assert_eq!(p.stowed, ped);
        assert!(!p.st.ped.valid());
        assert!(!p.dismiss_watch.valid());
        assert_eq!(h.calls_like("delete_entity("), 0);
        assert!(h.exists.contains(&key(ped)));
        assert!(h.has_call(&format!("visible({:X},false)", ped.a)));
        assert!(h.has_call(&format!("freeze({:X},true)", ped.a)));
        assert!(h.has_call(&format!("collision({:X},false,false)", ped.a)));
        assert_eq!(p.roster.find("swap-1").unwrap().state, RosterState::Stabled);

        // The hidden stow is not offered as a stray to adopt while it waits.
        h.nearby = vec![ped];
        assert!(p.scan_adopt_candidate(&mut h).is_none());
        h.nearby.clear();

        // Cooldown done -> Idle; the next summon reuses the same ped, no spawn request.
        h.now += K_OP_COOLDOWN_MS;
        p.tick_pet_op_machine(&mut h);
        assert_eq!(p.op, PetOp::Idle);
        let spawns = h.calls_like("spawn_request(");
        p.summon_or_dismiss(&mut h);
        assert_eq!(p.op, PetOp::Ready);
        assert_eq!(p.st.ped, ped);
        assert!(!p.stowed.valid());
        assert_eq!(h.calls_like("spawn_request("), spawns);
        assert_eq!(h.calls_like("delete_entity("), 0);
        assert!(h.has_call(&format!("visible({:X},true)", ped.a)));
        assert!(h.has_call(&format!("set_coords({:X},", ped.a)));
        assert!(h.has_call(&format!("set_heading({:X},", ped.a)));
        assert!(h.has_call(&format!("freeze({:X},false)", ped.a)));
        assert!(h.has_call(&format!("task_follow({:X}->", ped.a)));
        assert_eq!(p.look_for, Ped::default());
        assert_eq!(p.ready_at, h.now);

        // The recall resets the look state: the saved look is asked for once on the next tick.
        let wears = h.calls_like("wear_look(");
        h.now += 1000;
        p.tick_look(&mut h);
        assert_eq!(h.calls_like("wear_look("), wears + 1);
        assert!(h.has_call(&format!("wear_look({:X},{look:08X})", ped.a)));
        assert_eq!(p.look_for, ped);
        assert_eq!(p.look_asked, look);
        p.tick_look(&mut h);
        assert_eq!(h.calls_like("wear_look("), wears + 1);
    }

    #[test]
    fn recall_falls_back_to_spawn_when_stowed_is_gone_or_wrong_breed() {
        // Stowed ped gone: a fresh ped is spawned and the stow is simply forgotten.
        let (mut p, mut h, ped) = ready_pair();
        stow_active_via_swap(&mut p, &mut h, ped);
        assert_eq!(p.stowed, ped);
        h.exists.remove(&key(ped));
        h.now += K_OP_COOLDOWN_MS;
        p.tick_pet_op_machine(&mut h);
        p.summon_or_dismiss(&mut h);
        assert_eq!(p.op, PetOp::Spawning);
        assert!(!p.stowed.valid());
        assert!(h.has_call("spawn_request("));
        assert_eq!(h.calls_like("delete_entity("), 0);

        // Breed changed while the pet is stowed: the stowed ped is deleted and a new model spawns.
        let (mut p, mut h, ped) = ready_pair();
        stow_active_via_swap(&mut p, &mut h, ped);
        h.now += K_OP_COOLDOWN_MS;
        p.tick_pet_op_machine(&mut h);
        p.settings.set_species(Species::Cat);
        set_breed(&mut p, "crm_cat_feral_m_00");
        p.summon_or_dismiss(&mut h);
        assert_eq!(p.op, PetOp::Spawning);
        assert!(!p.stowed.valid());
        assert!(h.has_call(&format!("delete_entity({:X})", ped.a)));
        assert!(h.has_call("spawn_request(crm_cat_feral_m_00"));
    }


    fn breed_by_id(id: &str) -> &'static crate::breeds::Breed {
        for sp in crate::breeds::ALL_SPECIES {
            if let Some(b) = breeds_for(sp).iter().find(|b| b.id == id) {
                return b;
            }
        }
        panic!("unknown breed {id}");
    }

    fn wild(h: &mut FakeHost, a: u64, at: Vector3, model: u64) -> Ped {
        let p = Ped::new(a, a + 1);
        h.add_ped(p, at);
        h.models.insert(key(p), model);
        p
    }

    #[test]
    fn adopt_candidate_filters_and_nearest() {
        let mut p = fresh_pet();
        let mut h = FakeHost::new();
        h.now = 5000;
        p.op = PetOp::Idle;
        let dog_model = breed_by_id("crm_dog_chihuahua_f_00").hash64;
        let cat_model = breed_by_id("crm_cat_feral_m_00").hash64;
        let gator_model = breed_by_id("a_c_alligator_01").hash64;

        let dead = wild(&mut h, 0x3001, Vector3::make(0.0, 0.5, 0.0), dog_model);
        h.dead.insert(key(dead));
        let riding = wild(&mut h, 0x3003, Vector3::make(0.0, 0.6, 0.0), dog_model);
        h.in_vehicle.insert(key(riding));
        let attached = wild(&mut h, 0x3005, Vector3::make(0.0, 0.7, 0.0), dog_model);
        h.attached.insert(key(attached));
        let limp = wild(&mut h, 0x3007, Vector3::make(0.0, 0.8, 0.0), dog_model);
        h.ragdoll_peds.insert(key(limp));
        let gator = wild(&mut h, 0x3009, Vector3::make(0.0, 0.9, 0.0), gator_model);
        let human = wild(&mut h, 0x3011, Vector3::make(0.0, 0.4, 0.0), 0x1234_5678);
        let far = wild(&mut h, 0x3013, Vector3::make(0.0, 9.0, 0.0), cat_model);
        let near = wild(&mut h, 0x3101, Vector3::make(0.0, 1.5, 0.0), dog_model);
        let second = wild(&mut h, 0x3103, Vector3::make(0.0, 2.5, 0.0), cat_model);
        // the player's own ped wearing a dog model must be ignored
        h.models.insert(key(h.player), dog_model);
        h.nearby = vec![
            h.player, dead, riding, attached, limp, gator, human, far, second, near,
        ];

        let c = p.scan_adopt_candidate(&mut h).expect("candidate");
        assert_eq!(c.ped, near);
        assert_eq!(c.breed_id, "crm_dog_chihuahua_f_00");
        assert_eq!(c.species, Species::Dog);
        assert_eq!(c.model, dog_model);
        assert_eq!(c.first_seen_ms, 5000);
        assert_eq!(c.last_seen_ms, 5000);
        assert!(p.candidate.is_some());

        // rescans keep the first-seen stamp and refresh last-seen
        h.now = 5600;
        let c2 = p.scan_adopt_candidate(&mut h).unwrap();
        assert_eq!(c2.ped, near);
        assert_eq!(c2.first_seen_ms, 5000);
        assert_eq!(c2.last_seen_ms, 5600);

        // the nearest dog disappears: the cat is picked next
        h.exists.remove(&key(near));
        h.now = 6000;
        let c3 = p.scan_adopt_candidate(&mut h).unwrap();
        assert_eq!(c3.ped, second);
        assert_eq!(c3.breed_id, "crm_cat_feral_m_00");
        assert_eq!(c3.species, Species::Cat);
        assert_eq!(c3.first_seen_ms, 6000);

        // nothing valid nearby: no candidate
        h.nearby = vec![dead, riding, attached, limp, gator, human, far];
        assert!(p.scan_adopt_candidate(&mut h).is_none());
        assert!(p.candidate.is_none());

        // tick_adopt revalidates the cached candidate every 500 ms
        h.nearby = vec![near];
        h.exists.insert(key(near));
        h.now = 7000;
        p.last_adopt_scan = 0;
        p.tick_adopt(&mut h, 7000);
        assert!(p.candidate.is_some());
        h.dead.insert(key(near));
        p.tick_adopt(&mut h, 7100);
        assert!(p.candidate.is_none());
    }

    #[test]
    fn adopt_from_world_without_spawn() {
        let mut p = fresh_pet();
        let mut h = FakeHost::new();
        h.now = 5000;
        p.boot_done = true;
        p.op = PetOp::Idle;
        let boss = breed_by_id("crm_dog_boxer_f_00");
        let stray = wild(&mut h, 0x3001, Vector3::make(0.0, -2.0, 0.0), boss.hash64);
        h.nearby = vec![stray];

        // scan + prompt without holding
        p.tick(&mut h);
        assert_eq!(p.op, PetOp::Idle);
        assert!(p.candidate.is_some());
        let pr = h.last_prompt.clone().expect("bond prompt");
        assert_eq!(pr.key, "prompt_bond_hold");
        assert_eq!(pr.text, "Hold E / X to bond");
        assert_eq!(pr.progress_0_1000, 0);
        assert_eq!(pr.hold_ms, p.cfg.bond_hold_ms);

        // partial hold: no adoption yet, progress advances
        h.interact_held = 300;
        p.tick(&mut h);
        assert_eq!(p.op, PetOp::Idle);
        assert_eq!(h.last_prompt.as_ref().unwrap().progress_0_1000, 500);
        assert!(!h.has_call("spawn_request("));

        // full hold adopts the very same handle
        h.interact_held = p.cfg.bond_hold_ms as u64;
        p.tick(&mut h);
        assert_eq!(p.op, PetOp::Ready);
        assert_eq!(p.st.ped, stray);
        assert_eq!(p.st.mode, Mode::Following);
        assert_eq!(p.st.status, "Following");
        assert_eq!(p.st.bond_level, 0);
        assert_eq!(p.st.bond_xp, 0);
        assert!(p.st.adopted);
        assert_eq!(p.st.uid, "world-1");
        assert_eq!(p.roster.len(), 1);
        assert_eq!(p.roster.active().unwrap().uid, "world-1");
        assert!(p.settings.adopted);
        assert_eq!(p.settings.bond_level, 0);
        assert_eq!(p.settings.active_uid, "world-1");
        assert_eq!(p.settings.breed_id, "crm_dog_boxer_f_00");
        assert_eq!(p.settings.tut_flags, "1");
        assert!(!h.has_call("spawn_request("));
        assert!(h.has_call(&format!("set_mission({:X})", stray.a)));
        assert!(h.has_call(&format!("blip_add({:X})", stray.a)));
        assert!(h.toasts.iter().any(|t| t.0 == "Chop is now your companion."));
        assert!(h.toasts.iter().any(|t| t.0 == "Pat this dog to start bonding with it."));
        assert!(p.dirty);
        assert_eq!(p.bond_state(), Some((0, 0)));
        assert_eq!(h.last_prompt, None);
        assert!(p.candidate.is_none());
    }

    #[test]
    fn wild_candidate_allows_ragdoll_and_needs_calming() {
        let mut p = fresh_pet();
        let mut h = FakeHost::new();
        h.now = 5000;
        p.boot_done = true;
        p.op = PetOp::Idle;
        let bear = breed_by_id("crm_bear_blackamerican_m_00");
        let dog_model = breed_by_id("crm_dog_chihuahua_f_00").hash64;
        let bear_ped = wild(&mut h, 0x3001, Vector3::make(0.0, -2.0, 0.0), bear.hash64);
        h.health.insert(key(bear_ped), (100, 100));
        let limp_dog = wild(&mut h, 0x3003, Vector3::make(0.0, -1.0, 0.0), dog_model);
        h.ragdoll_peds.insert(key(limp_dog));
        h.ragdoll_peds.insert(key(bear_ped));
        h.nearby = vec![limp_dog, bear_ped];

        // A ragdolled wild animal is a valid candidate; a ragdolled dog still is not.
        let c = p.scan_adopt_candidate(&mut h).expect("bear candidate");
        assert_eq!(c.ped, bear_ped);
        assert_eq!(c.species, Species::Wildlife);
        assert_eq!(c.breed_id, "crm_bear_blackamerican_m_00");
        assert_eq!(c.model, bear.hash64);

        // Bypassing the calm flow cannot adopt it.
        assert!(!p.try_adopt_current_candidate(&mut h));
        assert!(p.candidate.is_some());
        assert_eq!(p.op, PetOp::Idle);
        assert_eq!(p.roster.len(), 0);
        assert!(!p.settings.adopted);
        assert!(h.toasts.is_empty());
        assert!(!h.has_call("spawn_request("));

        // Partial progress does not count either.
        p.wild_tame = wildlife::TameState { ped: bear_ped, hits: 1, last_hit_at: 0 };
        assert!(!p.try_adopt_current_candidate(&mut h));

        // Progress recorded for another ped does not count.
        p.wild_tame = wildlife::TameState { ped: Ped::new(0x9999, 0x999A), hits: 3, last_hit_at: 0 };
        assert!(!p.try_adopt_current_candidate(&mut h));
        assert_eq!(p.roster.len(), 0);
    }

    #[test]
    fn wild_hostile_hint_then_calm_holds_adopt() {
        let mut p = fresh_pet();
        let mut h = FakeHost::new();
        h.now = 5000;
        p.boot_done = true;
        p.op = PetOp::Idle;
        let bear = breed_by_id("crm_bear_blackamerican_m_00");
        let bear_ped = wild(&mut h, 0x3001, Vector3::make(0.0, -2.0, 0.0), bear.hash64);
        h.health.insert(key(bear_ped), (100, 100));
        h.in_combat.insert(key(bear_ped));
        h.nearby = vec![bear_ped];

        // Stage 1: still fighting, so only the weaken hint shows and holding does nothing.
        h.interact_held = 2000;
        p.tick(&mut h);
        assert!(p.candidate.is_some());
        let pr = h.last_prompt.clone().expect("weaken hint");
        assert_eq!(pr.key, "prompt_wild_weaken");
        assert_eq!(pr.text, "Wild animal — weaken or knock it down first");
        assert_eq!(pr.progress_0_1000, 0);
        assert_eq!(pr.hold_ms, 0);
        assert_eq!(p.wild_tame.hits, 0);
        assert_eq!(p.op, PetOp::Idle);

        // Knocked down: the calm prompt appears with zero progress.
        h.in_combat.remove(&key(bear_ped));
        h.ragdoll_peds.insert(key(bear_ped));
        h.interact_held = 0;
        p.tick(&mut h);
        let pr = h.last_prompt.clone().expect("calm prompt");
        assert_eq!(pr.key, "prompt_wild_tame");
        assert_eq!(pr.text, "Hold E / X to calm it (0 / 3)");
        assert_eq!(pr.progress_0_1000, 0);
        assert_eq!(pr.hold_ms, p.cfg.wild_tame_hold_ms);
        assert!(!p.interact_latch);

        // Partial hold: progress only.
        h.interact_held = 300;
        p.tick(&mut h);
        assert_eq!(h.last_prompt.as_ref().unwrap().progress_0_1000, 333);
        assert_eq!(p.wild_tame.hits, 0);

        // Hold 1.
        h.interact_held = p.cfg.wild_tame_hold_ms as u64;
        p.tick(&mut h);
        assert_eq!(p.wild_tame.hits, 1);
        assert!(p.interact_latch);
        assert_eq!(p.op, PetOp::Idle);
        assert_eq!(h.last_toast().0, "Calming (1 / 3)");
        assert_eq!(h.last_prompt.as_ref().unwrap().text, "Hold E / X to calm it (1 / 3)");
        assert!(!h.has_call("spawn_request("));

        // Still holding through the latch and cooldown does not count again.
        h.now += 100;
        p.tick(&mut h);
        assert_eq!(p.wild_tame.hits, 1);
        assert_eq!(h.last_prompt.as_ref().unwrap().progress_0_1000, 0);

        // Release, wait out the cooldown, then hold 2.
        h.interact_held = 0;
        p.tick(&mut h);
        assert!(!p.interact_latch);
        h.now += p.cfg.wild_tame_cooldown_ms as u64 + 10;
        h.interact_held = p.cfg.wild_tame_hold_ms as u64;
        p.tick(&mut h);
        assert_eq!(p.wild_tame.hits, 2);
        assert_eq!(h.last_toast().0, "Calming (2 / 3)");

        // Release, wait, hold 3: the same ped is adopted without spawning.
        h.interact_held = 0;
        p.tick(&mut h);
        h.now += p.cfg.wild_tame_cooldown_ms as u64 + 10;
        h.interact_held = p.cfg.wild_tame_hold_ms as u64;
        p.tick(&mut h);
        assert_eq!(p.op, PetOp::Ready);
        assert_eq!(p.st.ped, bear_ped);
        assert_eq!(p.st.mode, Mode::Following);
        assert!(p.st.adopted);
        assert_eq!(p.st.uid, "world-1");
        assert_eq!(p.roster.len(), 1);
        assert_eq!(p.settings.species, "wildlife");
        assert_eq!(p.settings.breed_id, "crm_bear_blackamerican_m_00");
        assert_eq!(p.settings.active_uid, "world-1");
        assert!(p.settings.adopted);
        assert!(!h.has_call("spawn_request("));
        assert!(h.toasts.iter().any(|t| t.0 == "Chop is now your companion."));
        assert_eq!(h.last_prompt, None);
        assert!(p.candidate.is_none());
        assert_eq!(p.wild_tame, wildlife::TameState::default());
        assert_eq!(p.hud_state(&mut h).species_icon, OVERLAY_ICON_WILDLIFE);
        // No outfits exist for wildlife: the look tick never asks the game to wear one.
        assert!(!h.has_call("wear_look("));
    }

    #[test]
    fn wild_calm_interrupted_and_resumed() {
        let mut p = fresh_pet();
        let mut h = FakeHost::new();
        h.now = 5000;
        p.boot_done = true;
        p.op = PetOp::Idle;
        let bear = breed_by_id("crm_bear_blackamerican_m_00");
        let bear_ped = wild(&mut h, 0x3001, Vector3::make(0.0, -2.0, 0.0), bear.hash64);
        h.health.insert(key(bear_ped), (30, 100));
        h.nearby = vec![bear_ped];

        // Low health alone (no ragdoll, not hostile) counts as subdued.
        h.interact_held = p.cfg.wild_tame_hold_ms as u64;
        p.tick(&mut h);
        assert_eq!(p.wild_tame.hits, 1);
        assert_eq!(h.last_prompt.as_ref().unwrap().key, "prompt_wild_tame");

        // The animal fights again: hits reset and the hint returns.
        h.interact_held = 0;
        h.now += 1000;
        p.tick(&mut h);
        h.in_combat.insert(key(bear_ped));
        h.interact_held = p.cfg.wild_tame_hold_ms as u64;
        p.tick(&mut h);
        assert_eq!(p.wild_tame.hits, 0);
        assert_eq!(h.last_prompt.as_ref().unwrap().key, "prompt_wild_weaken");
        assert_eq!(p.op, PetOp::Idle);

        // Calmed again: one hold counted.
        h.in_combat.remove(&key(bear_ped));
        h.now += 1000;
        p.tick(&mut h);
        assert_eq!(p.wild_tame.hits, 1);
        assert_eq!(h.last_prompt.as_ref().unwrap().key, "prompt_wild_tame");

        // Stepping out of hold range hides the prompt but keeps the hit count.
        h.interact_held = 0;
        h.coords.insert(key(bear_ped), Vector3::make(0.0, -3.5, 0.0));
        h.now += 1000;
        p.tick(&mut h);
        assert_eq!(p.wild_tame.hits, 1);
        assert_eq!(h.last_prompt, None);
        assert!(!h.prompt_shown);

        // Back in range after the cooldown: the next hold counts.
        h.coords.insert(key(bear_ped), Vector3::make(0.0, -2.0, 0.0));
        h.interact_held = p.cfg.wild_tame_hold_ms as u64;
        p.tick(&mut h);
        assert_eq!(p.wild_tame.hits, 2);

        // A closer wild animal takes over: progress restarts on the new ped.
        let bear2 = wild(&mut h, 0x3005, Vector3::make(0.0, -1.0, 0.0), bear.hash64);
        h.health.insert(key(bear2), (100, 100));
        h.ragdoll_peds.insert(key(bear2));
        h.nearby = vec![bear_ped, bear2];
        h.interact_held = 0;
        h.now += 1000;
        p.tick(&mut h);
        assert_eq!(p.candidate.unwrap().ped, bear2);
        assert_eq!(p.wild_tame.ped, bear2);
        assert_eq!(p.wild_tame.hits, 0);
        assert_eq!(h.last_prompt.as_ref().unwrap().text, "Hold E / X to calm it (0 / 3)");
    }

    #[test]
    fn apply_roster_entry_parses_wildlife_species() {
        let mut p = fresh_pet();
        let entry = BondedPet::new_world_adopt(
            "world-9".into(),
            "Bear".into(),
            Species::Wildlife,
            "crm_bear_blackamerican_m_00".into(),
            0x77DC_3510_037D_CE9B,
            0,
            1,
        );
        p.apply_roster_entry(&entry);
        assert_eq!(p.settings.species, "wildlife");
        assert_eq!(p.settings.species_enum(), Species::Wildlife);
        assert_eq!(p.breed().id, "crm_bear_blackamerican_m_00");
        assert_eq!(p.st.uid, "world-9");
    }

    #[test]
    fn roster_full_blocks_adopt_and_released_frees_slot() {
        let (mut p, mut h, _ped) = ready_pair();
        p.roster = Roster::new(3);
        for i in 0..3 {
            let e = BondedPet::new_world_adopt(
                format!("u{i}"),
                format!("N{i}"),
                Species::Dog,
                "crm_dog_chihuahua_f_00".to_string(),
                0,
                0,
                i as u64 + 1,
            );
            p.roster.add(e, false).unwrap();
        }
        assert_eq!(p.roster_info(), (3, 3));
        p.op = PetOp::Idle;
        p.st.ped = Ped::default();
        let stray = wild(
            &mut h,
            0x3001,
            Vector3::make(0.0, -2.0, 0.0),
            breed_by_id("crm_dog_chihuahua_f_00").hash64,
        );
        h.nearby = vec![stray];
        h.now = 5000;
        p.last_adopt_scan = 0;
        p.scan_adopt_candidate(&mut h);
        assert!(p.candidate.is_some());

        // three live/active entries: nothing replaceable
        assert!(!p.try_adopt_current_candidate(&mut h));
        assert_eq!(p.op, PetOp::Idle);
        assert_eq!(h.last_toast().0, "Companion roster is full (3/3).");
        assert_eq!(p.roster.len(), 3);
        assert!(p.candidate.is_some());
        assert!(!h.has_call("spawn_request("));
        assert_eq!(p.roster_info(), (3, 3));

        // a released entry frees its slot without deleting its archive (design §2.2)
        p.roster.find_mut("u1").unwrap().state = RosterState::Released;
        assert!(!p.roster.is_full());
        assert!(p.try_adopt_current_candidate(&mut h));
        assert_eq!(p.op, PetOp::Ready);
        assert_eq!(p.st.ped, stray);
        assert_eq!(p.roster.len(), 4, "released history is retained");
        assert!(p.roster.find("u1").is_some());
        assert_eq!(p.roster.active_or_stabled_count(), 3);
        assert_eq!(p.st.uid, p.roster.active().unwrap().uid);
        assert_eq!(p.roster.active().unwrap().state, RosterState::Active);
        assert!(h.toasts.iter().any(|t| t.0.contains("is now your companion.")));
    }

    #[test]
    fn bond_pats_cooldown_levels_and_health() {
        let (mut p, mut h, ped) = ready_pair();
        p.st.bond_level = 0;
        p.st.bond_xp = 0;
        p.settings.bond_xp = 0;
        h.health.insert(key(ped), (100, 1000));

        h.now = 5000;
        p.apply_bond_pat(&mut h, "test");
        assert_eq!(p.st.bond_xp, 1);
        assert_eq!(p.st.bond_level, 0);
        assert_eq!(p.settings.bond_xp, 1);
        assert_eq!(p.bond_state(), Some((0, 1)));

        // inside the cooldown window nothing happens
        h.now = 6000;
        p.apply_bond_pat(&mut h, "test");
        assert_eq!(p.st.bond_xp, 1);

        h.now = 6500;
        p.apply_bond_pat(&mut h, "test");
        assert_eq!(p.st.bond_xp, 2);

        // third pat: level 1, health target 400 capped by 1000, tutorial 2
        h.now = 8000;
        p.apply_bond_pat(&mut h, "test");
        assert_eq!(p.st.bond_level, 1);
        assert_eq!(p.st.bond_xp, 0);
        assert_eq!(p.settings.bond_level, 1);
        assert!(h.toasts.iter().any(|t| t.0 == "Bond raised to Lv1: New Friend"));
        assert!(h.toasts.iter().any(|t| t.0 == "You can now bond with it faster by holding the interact key."));
        assert_eq!(p.settings.tut_flags, "2");
        assert_eq!(h.health.get(&key(ped)).unwrap().0, 400);

        // level 2 (480 hp) then level 3 (560 hp) + tutorial 3
        for _ in 0..3 {
            h.now += 1500;
            p.apply_bond_pat(&mut h, "test");
        }
        assert_eq!(p.st.bond_level, 2);
        assert!(h.toasts.iter().any(|t| t.0 == "Bond raised to Lv2: Companion"));
        assert_eq!(h.health.get(&key(ped)).unwrap().0, 480);
        for _ in 0..3 {
            h.now += 1500;
            p.apply_bond_pat(&mut h, "test");
        }
        assert_eq!(p.st.bond_level, 3);
        assert!(h.toasts.iter().any(|t| t.0 == "Bond raised to Lv3: Best Friend"));
        assert!(h.toasts.iter().any(|t| t.0 == "You have a dog companion. It follows, hunts and protects you."));
        assert_eq!(p.settings.tut_flags, "6");
        assert_eq!(h.health.get(&key(ped)).unwrap().0, 560);

        // maxed: one toast and nothing else
        h.now += 5000;
        let n = h.toasts.len();
        p.apply_bond_pat(&mut h, "test");
        assert_eq!(h.toasts.len(), n + 1);
        assert_eq!(h.last_toast().0, "Bond maxed.");
        assert_eq!(p.st.bond_level, 3);
        assert_eq!(p.st.bond_xp, 0);
    }

    #[test]
    fn bond_hold_on_active_companion_is_silent() {
        let (mut p, mut h, ped) = ready_pair();
        p.st.bond_level = 0;
        p.st.bond_xp = 0;
        p.settings.bond_level = 0;
        h.now = 5000;

        // once adopted the hold prompt never comes back
        h.interact_held = 300;
        p.tick_prompt(&mut h, 5000);
        assert!(!h.prompt_shown);
        assert_eq!(h.last_prompt, None);
        assert_eq!(p.st.bond_xp, 0);

        h.interact_held = p.cfg.bond_hold_ms as u64;
        p.tick_prompt(&mut h, 5000);
        assert_eq!(p.st.bond_xp, 1);
        assert_eq!(p.bond_cooldown_until, 5000 + p.cfg.bond_cooldown_ms as u64);
        assert!(!h.prompt_shown);
        assert_eq!(h.last_prompt, None);

        // released then held again during cooldown: no bond, no prompt
        h.interact_held = 0;
        p.tick_prompt(&mut h, 5100);
        assert!(!p.interact_latch);
        h.interact_held = p.cfg.bond_hold_ms as u64;
        p.tick_prompt(&mut h, 5100);
        assert!(!h.prompt_shown);
        assert_eq!(p.st.bond_xp, 1);

        // after cooldown but out of reach: no bond, no prompt
        h.now = 5000 + p.cfg.bond_cooldown_ms as u64;
        h.interact_held = p.cfg.bond_hold_ms as u64;
        h.coords.insert(key(ped), Vector3::make(5.0, 0.0, 0.0));
        let now = h.now;
        p.tick_prompt(&mut h, now);
        assert!(!h.prompt_shown);
        assert_eq!(p.st.bond_xp, 1);

        // back in reach after cooldown: hold bonds again, still no prompt
        h.coords.insert(key(ped), Vector3::make(0.0, -1.0, 0.0));
        h.now = now + 100;
        let now = h.now;
        p.tick_prompt(&mut h, now);
        assert_eq!(p.st.bond_xp, 2);
        assert!(!h.prompt_shown);

        // aiming (free aim) still allows holding, nothing appears on screen
        h.free_aim = true;
        h.now = now + p.cfg.bond_cooldown_ms as u64 + 200;
        let now = h.now;
        p.tick_prompt(&mut h, now);
        assert!(!h.prompt_shown);
        assert_eq!(p.st.bond_xp, 2);
    }

    #[test]
    fn prompt_cleared_outside_gameplay() {
        let (mut p, mut h, _ped) = ready_pair();
        h.not_in_game = true;
        p.publish_prompt(
            &mut h,
            PromptSpec {
                key: "prompt_bond_hold",
                text: "Hold E / X to bond".to_string(),
                progress_0_1000: 0,
                hold_ms: 600,
            },
        );
        assert!(h.prompt_shown);
        p.tick_prompt(&mut h, 5000);
        assert!(!h.prompt_shown);
        assert_eq!(h.last_prompt, None);
        h.not_in_game = false;
    }

    #[test]
    fn downed_when_mortal_immune_when_invincible() {
        let (mut p, mut h, ped) = ready_pair();
        p.settings.invincible = false;
        h.health.insert(key(ped), (0, 100));
        p.script_ms = 1000;
        p.tick_health(&mut h);
        assert_eq!(p.st.mode, Mode::Downed);
        assert_eq!(p.st.status, "Bleeding out");
        assert_eq!(p.st.downed_until, 5000 + p.cfg.bleedout_ms as u64);
        assert!(h.toasts.iter().any(|t| t.0 == "Chop is bleeding out — revive it soon."));
        assert!(h.has_call(&format!("task_stand({:X},-1)", ped.a)));
        assert_eq!(p.hud_state(&mut h).status_label, "Bleeding out");

        // invincible: hp 0 never downs
        let (mut p2, mut h2, ped2) = ready_pair();
        assert!(p2.settings.invincible);
        h2.health.insert(key(ped2), (0, 100));
        p2.script_ms = 1000;
        p2.tick_health(&mut h2);
        assert_eq!(p2.st.mode, Mode::Following);
        assert_eq!(p2.st.downed_until, 0);

        // writhe also counts, even with positive health
        let (mut p3, mut h3, ped3) = ready_pair();
        p3.settings.invincible = false;
        h3.writhe.insert(key(ped3));
        p3.script_ms = 1000;
        p3.tick_health(&mut h3);
        assert_eq!(p3.st.mode, Mode::Downed);
    }

    #[test]
    fn downed_revive_prompt_and_hold() {
        let (mut p, mut h, ped) = ready_pair();
        p.settings.invincible = false;
        h.health.insert(key(ped), (0, 100));
        p.tick_health(&mut h);
        assert_eq!(p.st.mode, Mode::Downed);

        // holding: prompt + reviving status
        h.interact_held = 600;
        let now = h.now;
        p.tick_prompt(&mut h, now);
        let pr = h.last_prompt.clone().expect("revive prompt");
        assert_eq!(pr.key, "prompt_revive_hold");
        assert_eq!(pr.text, "Hold E / X to revive Chop");
        assert_eq!(pr.progress_0_1000, 500);
        assert_eq!(p.st.status, "Reviving…");
        assert_eq!(p.hud_state(&mut h).status_label, "Reviving…");

        // released: back to downed, prompt cleared
        h.interact_held = 0;
        let now = h.now;
        p.tick_prompt(&mut h, now);
        assert_eq!(p.st.status, "Bleeding out");
        assert!(!h.prompt_shown);
        assert_eq!(h.last_prompt, None);

        // full hold revives at 30 % health and returns to following
        h.interact_held = p.cfg.revive_hold_ms as u64;
        let now = h.now;
        p.tick_prompt(&mut h, now);
        assert_eq!(p.st.mode, Mode::Following);
        assert_eq!(p.st.status, "Following");
        assert_eq!(h.health.get(&key(ped)).unwrap().0, 30);
        assert_eq!(p.st.downed_until, 0);
        assert!(h.toasts.iter().any(|t| t.0 == "Chop is back on its feet."));
        assert!(h.has_call(&format!("set_health({:X},30)", ped.a)));
        assert!(!h.prompt_shown);

        // a downed companion ignores feed / pet
        let (mut p2, mut h2, ped2) = ready_pair();
        p2.settings.invincible = false;
        p2.st.mode = Mode::Downed;
        p2.st.status = "Bleeding out".to_string();
        h2.health.insert(key(ped2), (0, 100));
        p2.cmd_pet(&mut h2);
        p2.cmd_feed(&mut h2);
        assert_eq!(p2.st.mode, Mode::Downed);
        assert_eq!(h2.health.get(&key(ped2)).unwrap().0, 0);
    }

    #[test]
    fn bleedout_expires_and_dead_ped_dismisses_to_fallen() {
        let (mut p, mut h, ped) = ready_pair();
        p.settings.invincible = false;
        p.st.uid = "world-1".to_string();
        p.roster = Roster::new(3);
        p.roster
            .add(
                BondedPet::new_world_adopt(
                    "world-1".into(),
                    "Chop".into(),
                    Species::Dog,
                    "crm_dog_boxer_f_00".into(),
                    0,
                    0,
                    1,
                ),
                false,
            )
            .unwrap();
        h.health.insert(key(ped), (0, 100));
        p.tick_health(&mut h);
        assert_eq!(p.st.mode, Mode::Downed);
        let until = p.st.downed_until;
        p.tick_downed(&mut h, until + 1);
        assert!(h.toasts.iter().any(|t| t.0 == "Chop has died. You can bond with other dogs and cats."));
        assert_eq!(p.st.mode, Mode::Dead);
        assert_eq!(p.op, PetOp::Dismissing);
        assert_eq!(p.roster.find("world-1").unwrap().state, RosterState::Fallen);
        assert_eq!(p.roster.replaceable(), None, "Fallen is retained history, not replaced");
        assert!(!p.roster.is_full(), "Fallen does not occupy a companion slot");
        assert_eq!(p.roster.len(), 1);
        assert!(!h.has_call(&format!("visible({:X},false", ped.a)));

        // a ped that just reports dead is also a death, not a silent dismiss
        let (mut p2, mut h2, ped2) = ready_pair();
        p2.settings.name = "Rex".to_string();
        p2.st.uid = "world-9".to_string();
        p2.roster = Roster::new(3);
        p2.roster
            .add(
                BondedPet::new_world_adopt(
                    "world-9".into(),
                    "Rex".into(),
                    Species::Dog,
                    "crm_dog_boxer_f_00".into(),
                    0,
                    0,
                    1,
                ),
                false,
            )
            .unwrap();
        h2.dead.insert(key(ped2));
        p2.tick(&mut h2);
        assert_eq!(p2.st.mode, Mode::Dead);
        assert_eq!(p2.op, PetOp::Dismissing);
        assert_eq!(p2.roster.find("world-9").unwrap().state, RosterState::Fallen);
        assert!(h2.toasts.iter().any(|t| t.0 == "Rex has died. You can bond with other dogs and cats."));
    }

    #[test]
    fn despawned_companion_goes_lost_and_keeps_roster() {
        let (mut p, mut h, ped) = ready_pair();
        p.st.uid = "world-1".into();
        p.roster = Roster::new(3);
        p.roster
            .add(
                BondedPet::new_world_adopt(
                    "world-1".into(),
                    "Chop".into(),
                    Species::Dog,
                    "crm_dog_boxer_f_00".into(),
                    0,
                    0,
                    1,
                ),
                false,
            )
            .unwrap();
        h.exists.remove(&key(ped));
        p.tick(&mut h);
        assert_eq!(p.op, PetOp::Idle);
        assert_eq!(p.st.mode, Mode::Lost);
        assert_eq!(p.st.follow_state, FollowState::Lost);
        assert!(!p.st.ped.valid());
        assert_eq!(p.roster.len(), 1);
        assert_eq!(p.roster.find("world-1").unwrap().state, RosterState::Active);
        assert!(h.toasts.iter().any(|t| t.0 == "Chop is lost — press Num3 to whistle it back."));
        assert!(!h.has_call("delete_entity("));
        assert!(!h.has_call("spawn_request("));
        assert!(!h.has_call("set_coords("));
    }

    #[test]
    fn interior_wait_then_resume() {
        let (mut p, mut h, ped) = ready_pair();
        let owner = h.player;
        h.interior.insert(key(owner), 1);
        p.tick_follow(&mut h, 5000);
        assert_eq!(p.st.follow_state, FollowState::WaitingInterior);
        assert_eq!(p.st.mode, Mode::Waiting);
        assert_eq!(p.st.status, "Waiting at the door");
        assert!(h.toasts.iter().any(|t| t.0 == "Chop won't follow you inside or answer Num3 whistles."));
        assert!(h.has_call(&format!("task_stand({:X},-1)", ped.a)));
        assert!(!h.has_call("task_follow("));
        assert_eq!(p.hud_state(&mut h).status_label, "Waiting at the door");

        // whistles are ignored at the door and nothing is reissued
        p.cmd_come(&mut h);
        assert_eq!(p.st.mode, Mode::Waiting);
        assert_eq!(p.st.follow_state, FollowState::WaitingInterior);
        assert!(!h.has_call("task_go_to("));

        // still inside on the next tick: no duplicate toast, still waiting
        p.tick_follow(&mut h, 5300);
        assert_eq!(p.st.follow_state, FollowState::WaitingInterior);
        assert_eq!(p.st.mode, Mode::Waiting);
        assert_eq!(
            h.toasts
                .iter()
                .filter(|t| t.0 == "Chop won't follow you inside or answer Num3 whistles.")
                .count(),
            1
        );

        // the player steps back outside: following resumes
        h.interior.insert(key(owner), 0);
        p.tick_follow(&mut h, 5600);
        assert_eq!(p.st.follow_state, FollowState::Following);
        assert_eq!(p.st.mode, Mode::Following);
        assert_eq!(p.st.status, "Following");
        assert!(h.has_call(&format!("task_follow({:X}->{:X})", ped.a, owner.a)));
        assert!(!h.has_call("set_coords("));
        assert!(!h.has_call("set_heading("));
    }

    #[test]
    fn lost_far_and_whistle_recall() {
        let (mut p, mut h, ped) = ready_pair();
        let owner = h.player;
        p.st.bond_level = 0;
        h.coords.insert(key(ped), Vector3::make(0.0, 60.0, 0.0));
        p.tick_follow(&mut h, 5000);
        assert_eq!(p.st.follow_state, FollowState::Lost);
        assert_eq!(p.st.mode, Mode::Lost);
        assert_eq!(p.st.status, "Lost");
        assert!(h.toasts.iter().any(|t| t.0 == "Chop is lost — press Num3 to whistle it back."));
        assert!(h.has_call(&format!("task_stand({:X},-1)", ped.a)));
        assert!(!h.has_call("task_follow("));
        assert!(!h.has_call("set_coords("));
        assert_eq!(p.hud_state(&mut h).status_label, "Lost");

        // far away whistle: out of range, stays lost
        h.coords.insert(key(ped), Vector3::make(300.0, 0.0, 0.0));
        p.cmd_come(&mut h);
        assert_eq!(p.st.mode, Mode::Lost);
        assert!(h.toasts.iter().any(|t| t.0 == "Chop is out of whistling range. Get closer and press Num3 to try again."));
        assert!(!h.has_call("set_coords("));

        // in range whistle: catches up toward the player
        h.coords.insert(key(ped), Vector3::make(0.0, 40.0, 0.0));
        h.now = 6000;
        p.cmd_come(&mut h);
        assert_eq!(p.st.mode, Mode::Coming);
        assert_eq!(p.st.follow_state, FollowState::Following);
        assert!(h.has_call(&format!("go_entity({:X}->{:X},3.0,2.0)", ped.a, owner.a)));
        // the follow controller takes over on the next tick: band 3 chase at 40 m
        p.tick_follow(&mut h, 6000);
        assert_eq!(p.st.mode, Mode::Following);
        assert_eq!(p.st.follow_state, FollowState::Catching);
        assert!(h.has_call(&format!("go_entity({:X}->{:X},3.0,3.0)", ped.a, owner.a)));
        assert!(!h.has_call("set_coords("));
        assert!(!h.has_call("set_heading("));
    }

    #[test]
    fn stuck_recovery_ladder_ends_lost_then_player_moves() {
        let (mut p, mut h, ped) = ready_pair();
        let owner = h.player;
        h.coords.insert(key(ped), Vector3::make(0.0, 10.0, 0.0));
        p.tick_follow(&mut h, 5000);
        assert_eq!(p.st.follow_state, FollowState::Catching);
        for t in [5500u64, 6000, 6500, 7000] {
            p.tick_follow(&mut h, t);
        }
        assert_eq!(p.st.stuck_count, 1);
        for t in [7500u64, 8000, 8500, 9000] {
            p.tick_follow(&mut h, t);
        }
        assert_eq!(p.st.stuck_count, 2);
        assert!(h.has_call(&format!("go_coord({:X},", ped.a)));
        for t in [9500u64, 10000, 10500, 11000] {
            p.tick_follow(&mut h, t);
        }
        assert_eq!(p.st.stuck_count, 4);
        assert_eq!(p.st.follow_state, FollowState::Lost);
        assert_eq!(p.st.mode, Mode::Lost);
        assert!(h.toasts.iter().any(|t| t.0 == "Chop can't reach you. Call it or move closer."));
        assert!(h.toasts.iter().any(|t| t.0 == "Chop is lost — press Num3 to whistle it back."));
        assert!(!h.has_call("set_coords("));
        assert!(!h.has_call("set_heading("));

        // stands still while the player stays put
        p.tick_follow(&mut h, 11500);
        assert_eq!(p.st.follow_state, FollowState::Lost);
        // player moves away > 1 m: follow resumes with a fresh task
        h.coords.insert(key(owner), Vector3::make(5.0, 0.0, 0.0));
        p.tick_follow(&mut h, 12000);
        assert_eq!(p.st.follow_state, FollowState::Following);
        assert_eq!(p.st.mode, Mode::Following);
        assert_eq!(p.st.stuck_count, 0);
        assert!(h.has_call(&format!("task_follow({:X}->{:X})", ped.a, owner.a)));
    }

    #[test]
    fn real_follow_bands_hysteresis_and_no_teleport() {
        let (mut p, mut h, ped) = ready_pair();
        let owner = h.player;

        // d = 1 and player still: Stand
        p.tick_follow(&mut h, 5000);
        assert_eq!(p.st.follow_state, FollowState::Stand);
        assert_eq!(p.st.mode, Mode::Following);
        assert!(h.has_call(&format!("task_stand({:X},1500)", ped.a)));

        // player starts moving: band change waits for the 500 ms hysteresis
        h.velocity.insert(key(owner), Vector3::make(0.0, 1.0, 0.0));
        p.tick_follow(&mut h, 5300);
        assert_eq!(p.st.follow_state, FollowState::Stand);
        p.tick_follow(&mut h, 5800);
        assert_eq!(p.st.follow_state, FollowState::Following);
        assert!(h.has_call(&format!("task_follow({:X}->{:X})", ped.a, owner.a)));

        // d = 12: band 2 catch-up (1.5 speed)
        h.coords.insert(key(ped), Vector3::make(0.0, 12.0, 0.0));
        p.tick_follow(&mut h, 5900);
        assert_eq!(p.st.follow_state, FollowState::Following);
        p.tick_follow(&mut h, 6400);
        assert_eq!(p.st.follow_state, FollowState::Catching);
        assert!(h.has_call(&format!("go_entity({:X}->{:X},3.0,1.5)", ped.a, owner.a)));

        // d = 25: band 3 sprint (3.0 speed)
        h.coords.insert(key(ped), Vector3::make(0.0, 25.0, 0.0));
        p.tick_follow(&mut h, 6500);
        p.tick_follow(&mut h, 7000);
        assert!(h.has_call(&format!("go_entity({:X}->{:X},3.0,3.0)", ped.a, owner.a)));

        // back to d = 10 -> band 2 again only after hysteresis
        h.coords.insert(key(ped), Vector3::make(0.0, 10.0, 0.0));
        p.tick_follow(&mut h, 7100);
        p.tick_follow(&mut h, 7600);
        assert_eq!(p.follow_band, 2);
        assert!(!h.has_call("set_coords("));
        assert!(!h.has_call("set_heading("));
    }

    #[test]
    fn truck_bed_small_dog_uses_bed_anchor() {
        let (mut p, mut h, ped) = ready_pair();
        set_breed(&mut p, "crm_dog_chihuahua_f_00");
        let owner = h.player;
        let veh = Vehicle::new(0x500, 0x600);
        h.in_vehicle.insert(key(owner));
        h.vehicle_of.insert(key(owner), veh);
        h.coords.insert(key(veh), Vector3::make(10.0, 20.0, 0.0));
        h.veh_classes.insert(key(veh), (VehicleClass::Truck, true));

        p.tick_vehicle(&mut h);
        assert!(p.st.veh_hitch);
        assert_eq!(p.st.mode, Mode::Vehicle);
        assert_eq!(p.st.seat_kind, SeatKind::Bed);
        assert_eq!(p.st.veh_class, VehicleClass::Truck);
        assert!(p.st.veh_open_bed);
        assert_eq!(p.st.status, "In vehicle");
        assert!(h.attached.contains(&key(ped)));
        assert_eq!(h.calls_like("task_enter_veh("), 0);
        assert!(h.has_call(&format!("attach({:X}->{:X},bone=0)", ped.a, veh.a)));
        assert!(h.has_call(&format!("leg_ik({:X},2)", ped.a)));
        let expect = bed_anchor(
            &WheelAnchors {
                wheel_l: None,
                wheel_r: None,
                chassis: [0.0, 0.0, 0.0],
            },
            &BedShape::default(),
            PetSize::Small,
            &SeatOffsets {
                x: p.cfg.veh_seat_offset_x,
                y: p.cfg.veh_seat_offset_y,
                z: p.cfg.veh_seat_offset_z,
            },
        );
        let (_parent, off, _rot, _bone) = h.attach_offsets.get(&key(ped)).copied().unwrap();
        assert!((off.x - expect.offset[0]).abs() < 1e-4);
        assert!((off.y - expect.offset[1]).abs() < 1e-4);
        assert!((off.z - expect.offset[2]).abs() < 1e-3);
        assert_eq!(p.ride_check, 0);
        assert_eq!(h.last_toast().0, "In vehicle");
        assert!(!h.has_call(&format!("visible({:X},false", ped.a)));

        // cargo seats skip the ride floor check
        p.script_ms += 1000;
        p.ride_check = 1;
        p.ride_check_at = 0;
        p.tick_ride(&mut h);
        assert_eq!(p.ride_check, 0);
        assert!(!h.has_call("go_coord("));
    }

    #[test]
    fn truck_bed_disabled_for_large_dog_falls_back_to_cabin() {
        let (mut p, mut h, ped) = ready_pair();
        let owner = h.player;
        let veh = Vehicle::new(0x500, 0x600);
        h.in_vehicle.insert(key(owner));
        h.vehicle_of.insert(key(owner), veh);
        h.coords.insert(key(veh), Vector3::make(0.0, 0.0, 0.0));
        h.veh_classes.insert(key(veh), (VehicleClass::Truck, true));
        p.cfg.allow_truck_bed = false;

        p.tick_vehicle(&mut h);
        assert_eq!(p.st.mode, Mode::EnteringVehicle);
        assert_eq!(p.st.seat_kind, SeatKind::Back);
        assert!(h.has_call(&format!(
            "task_enter_veh({:X},{:X},{},{} )",
            ped.a, veh.a, K_SEAT_INDEX_BACK, K_REAL_SEAT_WAIT_MS
        ).replace(" )", ")")));

        // the real seat never happens: after the wait the dog hitches visibly in the back seat
        h.now += K_REAL_SEAT_WAIT_MS;
        p.script_ms += K_REAL_SEAT_WAIT_MS;
        p.tick_vehicle(&mut h);
        assert!(p.st.veh_hitch);
        assert_eq!(p.st.seat_kind, SeatKind::Back);
        assert!(!h.has_call(&format!("visible({:X},false", ped.a)));
        assert!(!p.st.veh_escort);
    }

    #[test]
    fn truck_bed_carries_large_dog_when_enabled() {
        let (mut p, mut h, ped) = ready_pair();
        let owner = h.player;
        let veh = Vehicle::new(0x500, 0x600);
        h.in_vehicle.insert(key(owner));
        h.vehicle_of.insert(key(owner), veh);
        h.coords.insert(key(veh), Vector3::make(0.0, 0.0, 0.0));
        h.veh_classes.insert(key(veh), (VehicleClass::Truck, true));
        // The default companion is a large dog.
        assert_eq!(p.breed().size, PetSize::Large);

        p.tick_vehicle(&mut h);
        assert!(p.st.veh_hitch);
        assert_eq!(p.st.mode, Mode::Vehicle);
        assert_eq!(p.st.seat_kind, SeatKind::Bed);
        assert_eq!(p.st.veh_seat, 2);
        assert_eq!(h.calls_like("task_enter_veh("), 0);
        assert!(h.attached.contains(&key(ped)));
        assert!(h.has_call(&format!("leg_ik({:X},2)", ped.a)));
        assert!(!h.has_call(&format!("visible({:X},false", ped.a)));
    }

    #[test]
    fn helicopter_waits_outside_without_hiding() {
        let (mut p, mut h, ped) = ready_pair();
        let owner = h.player;
        let veh = Vehicle::new(0x500, 0x600);
        h.in_vehicle.insert(key(owner));
        h.vehicle_of.insert(key(owner), veh);
        h.coords.insert(key(veh), Vector3::make(0.0, 0.0, 0.0));
        h.veh_classes.insert(key(veh), (VehicleClass::Helicopter, false));

        p.tick_vehicle(&mut h);
        assert_eq!(p.st.mode, Mode::Waiting);
        assert_eq!(p.st.follow_state, FollowState::WaitingNoSeat);
        assert_eq!(p.st.status, "Waiting by the vehicle");
        assert!(h.toasts.iter().any(|t| t.0 == "No room for Chop — it waits outside."));
        assert!(!p.st.veh_hitch);
        assert!(!p.st.veh_escort);
        assert!(!h.has_call("attach("));
        assert!(!h.has_call("visible("));
        assert!(h.has_call(&format!("task_stand({:X},-1)", ped.a)));
        assert_eq!(p.hud_state(&mut h).status_label, "Waiting by the vehicle");

        // stays waiting (silently) while the player is aboard
        h.now += 1000;
        p.tick_vehicle(&mut h);
        assert_eq!(p.st.mode, Mode::Waiting);
        assert_eq!(
            h.toasts
                .iter()
                .filter(|t| t.0 == "No room for Chop — it waits outside.")
                .count(),
            1
        );

        // player gets out: back to following
        h.in_vehicle.clear();
        h.now += 100;
        p.tick_vehicle(&mut h);
        assert_eq!(p.st.mode, Mode::Following);
        assert_eq!(p.st.follow_state, FollowState::Following);
        assert!(!p.veh_waiting);
        assert!(h.has_call("task_follow("));
        assert!(!h.has_call("set_coords("));
    }

    #[test]
    fn sedan_real_seat_success_then_leaves_without_teleport() {
        let (mut p, mut h, ped) = ready_pair();
        let owner = h.player;
        let veh = Vehicle::new(0x500, 0x600);
        h.in_vehicle.insert(key(owner));
        h.vehicle_of.insert(key(owner), veh);
        h.coords.insert(key(veh), Vector3::make(0.0, 0.0, 0.0));
        h.veh_classes.insert(key(veh), (VehicleClass::Sedan, false));

        p.tick_vehicle(&mut h);
        assert_eq!(p.st.mode, Mode::EnteringVehicle);
        assert!(h.has_call(&format!(
            "task_enter_veh({:X},{:X},{},{} )",
            ped.a, veh.a, K_SEAT_INDEX_FRONT, K_REAL_SEAT_WAIT_MS
        ).replace(" )", ")")));

        // the game seats the dog for real: no hitch, no attachment
        h.set_ped_into_vehicle(ped, veh, 0);
        h.now += 100;
        p.tick_vehicle(&mut h);
        assert_eq!(p.st.mode, Mode::Vehicle);
        assert!(p.st.in_vehicle);
        assert!(!p.st.veh_hitch);
        assert!(!h.has_call("attach("));
        assert_eq!(p.st.status, "In vehicle");

        // player leaves: the dog is told to leave the seat, no teleport
        h.in_vehicle.remove(&key(owner));
        h.now += 100;
        p.tick_vehicle(&mut h);
        assert_eq!(p.veh_leave_stage, 1);
        assert_eq!(p.st.mode, Mode::Vehicle);
        assert!(h.has_call(&format!("task_leave_veh({:X},{:X},0)", ped.a, veh.a)));
        assert_eq!(h.calls_like("task_leave_veh("), 1);
        assert_eq!(h.calls_like("task_leave_any("), 0);
        assert!(!h.has_call("set_coords("));
        assert!(!h.has_call("set_heading("));
        assert!(!h.has_call("task_follow("));

        // the game releases the seat: the pet follows again
        h.in_vehicle.remove(&key(ped));
        h.ped_in_vehicle.remove(&(key(ped), key(veh)));
        h.now += 100;
        p.tick_vehicle(&mut h);
        assert_eq!(p.st.mode, Mode::Following);
        assert!(!p.st.in_vehicle);
        assert_eq!(p.veh_leave_stage, 0);
        assert!(!h.has_call("set_coords("));
        assert!(!h.has_call("set_heading("));
        assert!(h.has_call("task_follow("));
    }

    #[test]
    fn lost_attach_rehitches_like_upstream() {
        let (mut p, mut h, ped) = ready_pair();
        let owner = h.player;
        let veh = Vehicle::new(0x500, 0x600);
        h.in_vehicle.insert(key(owner));
        h.vehicle_of.insert(key(owner), veh);
        h.coords.insert(key(veh), Vector3::make(0.0, 0.0, 0.0));
        h.veh_classes.insert(key(veh), (VehicleClass::Sedan, false));
        h.exists.insert(key(veh));
        p.tick_vehicle(&mut h);
        h.now += K_REAL_SEAT_WAIT_MS;
        p.script_ms += K_REAL_SEAT_WAIT_MS;
        p.tick_vehicle(&mut h);
        assert!(p.st.veh_hitch);
        assert_eq!(h.calls_like("attach("), 1);
        assert_eq!(p.sit_pose, -1);

        // the game drops the attach while the player is still aboard: re-hitch once, no toast
        h.attached.remove(&key(ped));
        h.attach_offsets.remove(&key(ped));
        h.now += 100;
        p.tick_vehicle(&mut h);
        assert!(p.st.veh_hitch);
        assert_eq!(p.st.mode, Mode::Vehicle);
        assert!(h.attached.contains(&key(ped)));
        assert_eq!(h.calls_like("attach("), 2);
        assert_eq!(p.ride_misses, 1);
        assert_eq!(p.ride_total, 1);
        assert!(!p.veh_waiting);
        assert!(!h.toasts.iter().any(|t| t.0 == "No room for Chop — it waits outside."));
        assert_eq!(h.calls_like("set_coords("), 0);
    }

    #[test]
    fn lost_attach_with_failed_rehitch_waits_outside_beside_vehicle() {
        let (mut p, mut h, ped) = ready_pair();
        seat_vehicle(&mut h, VehicleClass::Sedan);
        p.tick_vehicle(&mut h);
        h.now += K_REAL_SEAT_WAIT_MS;
        p.script_ms += K_REAL_SEAT_WAIT_MS;
        p.tick_vehicle(&mut h);
        assert!(p.st.veh_hitch);
        assert_eq!(h.calls_like("attach("), 1);

        // the attach is gone and the re-hitch fails: the pet is set down beside the car and waits
        h.attach_fail = true;
        h.attached.remove(&key(ped));
        h.attach_offsets.remove(&key(ped));
        h.now += 100;
        p.tick_vehicle(&mut h);
        assert_eq!(h.calls_like("attach("), 2);
        assert!(!p.st.veh_hitch);
        assert!(!p.st.in_vehicle);
        assert_eq!(p.st.mode, Mode::Waiting);
        assert_eq!(p.st.follow_state, FollowState::WaitingNoSeat);
        assert!(h.toasts.iter().any(|t| t.0 == "No room for Chop — it waits outside."));
        assert_eq!(p.ride_misses, 1);
        assert_eq!(p.ride_total, 1);
        assert!(h.has_call(&format!("collision({:X},true,true)", ped.a)));
        assert!(h.has_call(&format!("no_collision_clear({:X})", ped.a)));
        // player still in the car at (10, 20, 0): left flank, VehExitOffset=1.8
        assert!(h.has_call(&format!("set_coords({:X},8.20,20.00,0.00)", ped.a)));
        assert!(h.has_call(&format!("set_heading({:X},0.00)", ped.a)));
        assert_eq!(h.calls_like("set_coords("), 1);
        assert_eq!(h.coords[&key(ped)], Vector3::make(8.2, 20.0, 0.0));
        assert!(h.has_call(&format!("task_stand({:X},-1)", ped.a)));
        assert!(!h.has_call(&format!("visible({:X},false", ped.a)));
        assert!(!h.attached.contains(&key(ped)));
    }

    #[test]
    fn standing_after_pose_never_rebuilds_or_waits_outside() {
        // 0.8.34 log 161.76-163.02: the pose gave up (sit_pose -1, pet standing on the seat) and
        // the old root-bone drift check rebuilt the attach every 500 ms until it waited outside.
        let (mut p, mut h, ped) = ready_pair();
        let veh = seat_vehicle(&mut h, VehicleClass::Sedan);
        p.tick_vehicle(&mut h);
        h.now += K_REAL_SEAT_WAIT_MS;
        p.script_ms += K_REAL_SEAT_WAIT_MS;
        p.tick_vehicle(&mut h);
        assert!(p.st.veh_hitch);
        assert_eq!(p.sit_pose, -1);
        assert!(h.attached.contains(&key(ped)));

        for _ in 0..10 {
            h.now += 500;
            p.script_ms += 500;
            p.tick_vehicle(&mut h);
            assert!(p.st.veh_hitch);
            assert_eq!(p.st.mode, Mode::Vehicle);
        }
        assert_eq!(h.calls_like("attach("), 1);
        assert_eq!(h.calls_like("set_coords("), 0);
        assert_eq!(h.calls_like("no_collision_clear("), 0);
        assert!(!h.toasts.iter().any(|t| t.0 == "No room for Chop — it waits outside."));
        assert_eq!(p.st.veh, veh);
    }

    #[test]
    fn class_change_while_hitched_waits_outside_beside_vehicle() {
        let (mut p, mut h, ped) = ready_pair();
        let veh = seat_vehicle(&mut h, VehicleClass::Sedan);
        p.tick_vehicle(&mut h);
        h.now += K_REAL_SEAT_WAIT_MS;
        p.script_ms += K_REAL_SEAT_WAIT_MS;
        p.tick_vehicle(&mut h);
        assert!(p.st.veh_hitch);
        assert_eq!(p.st.veh_class, VehicleClass::Sedan);

        // the game now reports the car as a truck: re-check after CLASS_RECHECK_MS gives up
        h.veh_classes.insert(key(veh), (VehicleClass::Truck, true));
        h.now += CLASS_RECHECK_MS as u64;
        p.tick_vehicle(&mut h);
        assert_eq!(p.st.veh_class, VehicleClass::Truck);
        assert!(!p.st.veh_hitch);
        assert_eq!(p.st.mode, Mode::Waiting);
        assert_eq!(p.st.follow_state, FollowState::WaitingNoSeat);
        assert!(h.toasts.iter().any(|t| t.0 == "No room for Chop — it waits outside."));
        assert!(h.has_call(&format!("set_coords({:X},8.20,20.00,0.00)", ped.a)));
        assert!(h.has_call(&format!("no_collision_clear({:X})", ped.a)));
        assert_eq!(h.calls_like("attach("), 1);
    }

    #[test]
    fn sit_pose_lift_is_left_to_the_ride_check_not_rebuilt() {
        let (mut p, mut h, ped) = ready_pair();
        p.settings.set_species(Species::Cat);
        set_breed(&mut p, "crm_cat_feral_m_00");
        let owner = h.player;
        let veh = Vehicle::new(0x500, 0x600);
        let veh_model = 0xDEAD_0001u64;
        h.in_vehicle.insert(key(owner));
        h.vehicle_of.insert(key(owner), veh);
        h.coords.insert(key(veh), Vector3::make(0.0, 0.0, 0.0));
        h.exists.insert(key(veh));
        h.models.insert(key(veh), veh_model);
        h.veh_classes.insert(key(veh), (VehicleClass::Sedan, false));
        // One paw bone: while attached, the fake reports every bone at the attach offset.
        h.set_bone(ped, K_PAWS[0], 10, Vector3::make(0.0, 0.0, 0.0));

        // Real seat times out -> visible hitch.
        p.tick_vehicle(&mut h);
        h.now += K_REAL_SEAT_WAIT_MS;
        p.script_ms += K_REAL_SEAT_WAIT_MS;
        p.tick_vehicle(&mut h);
        assert!(p.st.veh_hitch);
        assert_eq!(p.ride_check, 1);
        assert_eq!(h.calls_like("attach("), 1);

        // Ride check 1: floor at the attach height, then the cat sits on a point in the car.
        h.now += 500;
        p.script_ms += 500;
        p.tick_ride(&mut h);
        assert_eq!(p.sit_pose, 4, "ANIMAL_CAT_SIT");
        assert_eq!(p.ride_check, 0);
        assert!(p.ride_spot.valid());
        assert!(h.scenarios.contains_key(&key(ped)));
        assert_eq!(p.ride_floor, p.ride_at.z);

        // The pose lifts the paw 0.78 m into the roof, owner task is active. The tick must
        // leave this alone: rebuilding here would restart the sit attempt forever.
        h.bone_local.insert((key(ped), 10), Vector3::make(0.0, 0.0, 0.78));
        h.task_active.insert((key(ped), K_TASK_POSING));
        h.now += 500;
        p.script_ms += 500;
        p.tick_vehicle(&mut h);
        assert!(p.st.veh_hitch);
        assert_eq!(h.calls_like("attach("), 1);
        assert_eq!(p.sit_pose, 4);

        // The sit check sees the pose took and schedules the ride check, as upstream.
        h.now += K_SIT_CHECK_MS;
        p.script_ms += K_SIT_CHECK_MS;
        p.tick_sit(&mut h);
        assert_eq!(p.sit_pose, 4);
        assert_eq!(p.ride_check, 2);

        // Ride check 2: paws 0.78 m above the floor -> this vehicle model never sits again,
        // the pet is re-attached once and told to stand instead of the pose.
        h.now += 1500;
        p.script_ms += 1500;
        p.tick_ride(&mut h);
        assert!(p.no_sit_models.contains(&veh_model));
        assert!(h.has_call(&format!("task_stand({:X},600000)", ped.a)));
        assert_eq!(h.calls_like("attach("), 2);
        assert_eq!(p.sit_pose, -1);
        assert_eq!(p.ride_check, 0);
        assert!(!p.ride_spot.valid());
        assert!(h.scenario_points.is_empty());
        assert!(h.has_call("delete_scenario_point("));

        // Standing instead of the pose: the attach is healthy, so the tick leaves it alone.
        h.now += 500;
        p.script_ms += 500;
        p.tick_vehicle(&mut h);
        assert!(p.st.veh_hitch);
        assert_eq!(p.st.mode, Mode::Vehicle);
        assert_eq!(h.calls_like("attach("), 2);
        assert!(!h.toasts.iter().any(|t| t.0 == "No room for Chop — it waits outside."));
    }

    #[test]
    fn seat_key_and_step_cycle() {
        let mut p = fresh_pet();
        assert_eq!(p.seat_key(), "seat_auto");
        p.seat_step(1);
        assert_eq!(p.seat_key(), "seat_front");
        assert_eq!(p.settings.seat, 0);
        assert!(!p.settings.seat_auto);
        assert_eq!(p.st.seat_kind, SeatKind::Front);
        p.seat_step(1);
        assert_eq!(p.seat_key(), "seat_back");
        assert_eq!(p.settings.seat, 1);
        p.seat_step(1);
        assert_eq!(p.seat_key(), "seat_bed");
        assert_eq!(p.settings.seat, 2);
        p.seat_step(1);
        assert_eq!(p.seat_key(), "seat_auto");
        assert!(p.settings.seat_auto);
        assert_eq!(p.st.seat_kind, SeatKind::Auto);
        p.seat_step(-1);
        assert_eq!(p.seat_key(), "seat_bed");
        assert_eq!(p.st.seat_kind, SeatKind::Bed);
        assert!(p.dirty);
    }

    #[test]
    fn seat_labels_cover_deck_and_none_and_boat_step_keeps_deck() {
        let mut p = fresh_pet();
        p.st.seat_kind = SeatKind::Deck;
        assert_eq!(p.seat_key(), "seat_deck");
        p.st.seat_kind = SeatKind::None;
        assert_eq!(p.seat_key(), "seat_none");
        assert_eq!(tr(p.lang(), p.seat_key()), "No seat");

        // Riding a boat deck: cycling the preference saves it but keeps the live seat on Deck.
        p.st.seat_kind = SeatKind::Deck;
        p.st.veh_hitch = true;
        p.seat_step(1);
        assert_eq!(p.st.seat_kind, SeatKind::Deck);
        assert_eq!(p.seat_key(), "seat_deck");
        assert!(!p.settings.seat_auto);
        assert_eq!(p.settings.seat, 0);
        assert!(p.dirty);

        // Off the vehicle the same step drives the seat kind again.
        p.st.veh_hitch = false;
        p.st.seat_kind = SeatKind::Auto;
        p.settings.seat_auto = true;
        p.seat_step(1);
        assert_eq!(p.st.seat_kind, SeatKind::Front);
        assert_eq!(p.seat_key(), "seat_front");
    }

    fn add_pickup_bones(h: &mut FakeHost, veh: Vehicle) {
        h.set_bone(veh, "seat_pside_f", 1, Vector3::make(0.35, 0.6, 0.5));
        h.set_bone(veh, "seat_pside_r", 2, Vector3::make(0.35, -0.5, 0.5));
        h.set_bone(veh, "wheel_lr", 3, Vector3::make(-0.9, -2.5, 0.35));
        h.set_bone(veh, "wheel_rr", 4, Vector3::make(0.9, -2.5, 0.35));
        h.set_bone(veh, "chassis", 5, Vector3::make(0.0, 0.0, 0.5));
    }

    fn seat_vehicle(h: &mut FakeHost, class: VehicleClass) -> Vehicle {
        let owner = h.player;
        let veh = Vehicle::new(0x500, 0x600);
        h.in_vehicle.insert(key(owner));
        h.vehicle_of.insert(key(owner), veh);
        h.coords.insert(key(veh), Vector3::make(10.0, 20.0, 0.0));
        h.exists.insert(key(veh));
        h.veh_classes.insert(key(veh), (class, class.has_bed()));
        veh
    }

    #[test]
    fn pickup_bone_probe_beats_host_guess_and_uses_bed_anchor() {
        let (mut p, mut h, ped) = ready_pair();
        let veh = seat_vehicle(&mut h, VehicleClass::Sedan);
        // The production host's bone heuristic calls any seated car a sedan; the probe knows better.
        add_pickup_bones(&mut h, veh);

        p.tick_vehicle(&mut h);
        assert!(p.st.veh_hitch);
        assert_eq!(p.st.mode, Mode::Vehicle);
        assert_eq!(p.st.veh_class, VehicleClass::Pickup);
        assert!(p.st.veh_open_bed);
        assert_eq!(p.st.seat_kind, SeatKind::Bed);
        assert_eq!(p.st.veh_seat, 2);
        assert_eq!(h.calls_like("task_enter_veh("), 0);
        assert!(h.has_call(&format!("attach({:X}->{:X},bone=5)", ped.a, veh.a)));
        assert!(h.has_call(&format!("leg_ik({:X},2)", ped.a)));
        let expect = bed_anchor(
            &WheelAnchors {
                wheel_l: Some([-0.9, -2.5, 0.35]),
                wheel_r: Some([0.9, -2.5, 0.35]),
                chassis: [0.0, 0.0, 0.5],
            },
            &BedShape::default(),
            p.breed().size,
            &SeatOffsets::default(),
        );
        let (parent, off, rot, bone) = h.attach_offsets.get(&key(ped)).copied().unwrap();
        assert_eq!(parent, key(veh));
        assert_eq!(bone, 5);
        assert_eq!(rot, Vector3::make(0.0, 0.0, 0.0));
        assert!(off.x.abs() < 1e-4);
        assert!((off.y - (-4.1)).abs() < 1e-4);
        assert!((off.z - 1.25).abs() < 1e-3);
        assert!((off.x - expect.offset[0]).abs() < 1e-4);
        assert!((off.y - expect.offset[1]).abs() < 1e-4);
        assert!((off.z - expect.offset[2]).abs() < 1e-3);
        assert!(!h.has_call(&format!("visible({:X},false", ped.a)));
    }

    #[test]
    fn regular_cab_truck_probe_beats_host_motorcycle_guess() {
        let (mut p, mut h, ped) = ready_pair();
        let veh = seat_vehicle(&mut h, VehicleClass::Motorcycle);
        h.set_bone(veh, "seat_pside_f", 1, Vector3::make(0.0, 0.4, 0.5));
        h.set_bone(veh, "wheel_lr", 3, Vector3::make(-0.9, -2.5, 0.35));
        h.set_bone(veh, "wheel_rr", 4, Vector3::make(0.9, -2.5, 0.35));
        h.set_bone(veh, "chassis", 5, Vector3::make(0.0, 0.0, 0.5));

        p.tick_vehicle(&mut h);
        assert!(p.st.veh_hitch);
        assert_eq!(p.st.veh_class, VehicleClass::Truck);
        assert!(p.st.veh_open_bed);
        assert_eq!(p.st.seat_kind, SeatKind::Bed);
        assert!(h.has_call(&format!("attach({:X}->{:X},bone=5)", ped.a, veh.a)));
        assert_eq!(h.calls_like("task_enter_veh("), 0);
    }

    #[test]
    fn two_seat_sports_car_probe_stays_in_cabin() {
        let (mut p, mut h, _ped) = ready_pair();
        let veh = seat_vehicle(&mut h, VehicleClass::Motorcycle);
        h.set_bone(veh, "seat_pside_f", 1, Vector3::make(0.35, 0.3, 0.5));
        h.set_bone(veh, "wheel_lr", 3, Vector3::make(-0.9, -1.2, 0.35));
        h.set_bone(veh, "wheel_rr", 4, Vector3::make(0.9, -1.2, 0.35));
        h.set_bone(veh, "chassis", 5, Vector3::make(0.0, 0.0, 0.5));

        p.tick_vehicle(&mut h);
        assert_eq!(p.st.veh_class, VehicleClass::Motorcycle);
        assert!(!p.st.veh_open_bed);
        assert_eq!(p.st.seat_kind, SeatKind::Back);
        assert_eq!(p.st.mode, Mode::EnteringVehicle);
        assert!(!p.st.veh_hitch);
        assert_eq!(h.calls_like("task_enter_veh("), 1);
        assert!(!h.has_call("attach("));
        let ped = p.st.ped;
        assert!(h
            .has_call(&format!(
                "task_enter_veh({:X},{:X},{},{} )",
                ped.a, veh.a, K_SEAT_INDEX_BACK, K_REAL_SEAT_WAIT_MS
            )
            .replace(" )", ")")));
    }

    #[test]
    fn host_pickup_truck_van_use_bed_and_boat_plane_seats() {
        for class in [VehicleClass::Pickup, VehicleClass::Truck, VehicleClass::Van] {
            let (mut p, mut h, ped) = ready_pair();
            let veh = seat_vehicle(&mut h, class);
            p.tick_vehicle(&mut h);
            assert!(p.st.veh_hitch, "{}", class.key());
            assert_eq!(p.st.mode, Mode::Vehicle);
            assert_eq!(p.st.veh_class, class);
            assert!(p.st.veh_open_bed);
            assert_eq!(p.st.seat_kind, SeatKind::Bed);
            assert_eq!(p.st.veh_seat, 2);
            assert!(h.attached.contains(&key(ped)));
            assert_eq!(h.calls_like("task_enter_veh("), 0);
            assert!(h.has_call(&format!("attach({:X}->{:X},bone=0)", ped.a, veh.a)));
        }

        // Boat: deck only, attached to the hull with no cabin checking.
        let (mut p, mut h, ped) = ready_pair();
        let veh = seat_vehicle(&mut h, VehicleClass::Boat);
        p.tick_vehicle(&mut h);
        assert!(p.st.veh_hitch);
        assert_eq!(p.st.veh_class, VehicleClass::Boat);
        assert_eq!(p.st.seat_kind, SeatKind::Deck);
        assert_eq!(p.st.veh_seat, -1);
        assert!(h.has_call(&format!("leg_ik({:X},2)", ped.a)));
        assert!(h.has_call(&format!("attach({:X}->{:X},bone=0)", ped.a, veh.a)));

        // Plane: no seat candidates -> waits outside, never hidden.
        let (mut p, mut h, ped) = ready_pair();
        seat_vehicle(&mut h, VehicleClass::Plane);
        p.tick_vehicle(&mut h);
        assert_eq!(p.st.mode, Mode::Waiting);
        assert_eq!(p.st.follow_state, FollowState::WaitingNoSeat);
        assert!(!p.st.veh_hitch);
        assert!(!p.st.veh_escort);
        assert!(!h.has_call("attach("));
        assert!(!h.has_call(&format!("visible({:X},false", ped.a)));
        assert!(h.toasts.iter().any(|t| t.0 == "No room for Chop — it waits outside."));
    }

    #[test]
    fn occupied_front_seat_falls_back_to_back_then_waits() {
        let (mut p, mut h, ped) = ready_pair();
        let veh = seat_vehicle(&mut h, VehicleClass::Sedan);
        h.seats_occupied.insert((key(veh), K_SEAT_INDEX_FRONT));

        p.tick_vehicle(&mut h);
        assert_eq!(p.st.mode, Mode::EnteringVehicle);
        assert_eq!(p.st.seat_kind, SeatKind::Back);
        assert_eq!(h.calls_like("task_enter_veh("), 1);
        assert!(h
            .has_call(&format!(
                "task_enter_veh({:X},{:X},{},{} )",
                ped.a, veh.a, K_SEAT_INDEX_BACK, K_REAL_SEAT_WAIT_MS
            )
            .replace(" )", ")")));
        assert!(!h.has_call("attach("));

        // Both seats taken: waits outside instead of squeezing in on top of the player.
        let (mut p2, mut h2, _ped2) = ready_pair();
        let veh2 = seat_vehicle(&mut h2, VehicleClass::Sedan);
        h2.seats_occupied.insert((key(veh2), K_SEAT_INDEX_FRONT));
        h2.seats_occupied.insert((key(veh2), K_SEAT_INDEX_BACK));
        p2.tick_vehicle(&mut h2);
        assert_eq!(p2.st.mode, Mode::Waiting);
        assert_eq!(p2.st.follow_state, FollowState::WaitingNoSeat);
        assert_eq!(p2.st.status, "Waiting by the vehicle");
        assert_eq!(h2.calls_like("task_enter_veh("), 0);
        assert!(!h2.has_call("attach("));
        assert!(h2.toasts.iter().any(|t| t.0 == "No room for Chop — it waits outside."));
        h2.now += 1000;
        p2.tick_vehicle(&mut h2);
        assert_eq!(h2.calls_like("task_enter_veh("), 0);
        assert!(!h2.has_call("attach("));
        assert_eq!(
            h2.toasts
                .iter()
                .filter(|t| t.0 == "No room for Chop — it waits outside.")
                .count(),
            1
        );
    }

    #[test]
    fn vehicle_passenger_off_leaves_and_never_boards() {
        // Off from the start: the pet stays on foot while the player drives.
        let (mut p, mut h, _ped) = ready_pair();
        seat_vehicle(&mut h, VehicleClass::Sedan);
        p.settings.vehicle_passenger = false;
        p.tick_vehicle(&mut h);
        assert_eq!(p.st.mode, Mode::Following);
        assert!(!p.st.veh_hitch && !p.st.in_vehicle);
        assert_eq!(h.calls_like("task_enter_veh("), 0);
        assert!(!h.has_call("attach("));

        // Already hitched in a bed: turning the option off detaches and follows again.
        let (mut p2, mut h2, ped2) = ready_pair();
        seat_vehicle(&mut h2, VehicleClass::Truck);
        p2.tick_vehicle(&mut h2);
        assert!(p2.st.veh_hitch);
        assert_eq!(p2.st.seat_kind, SeatKind::Bed);
        p2.settings.vehicle_passenger = false;
        h2.now += 100;
        p2.tick_vehicle(&mut h2);
        assert!(!p2.st.veh_hitch);
        assert_eq!(p2.st.mode, Mode::Following);
        assert_eq!(p2.st.follow_state, FollowState::Following);
        assert!(!h2.attached.contains(&key(ped2)));
        assert!(h2.has_call(&format!("detach({:X}", ped2.a)));
        assert!(h2.has_call("task_follow("));
        assert_eq!(h2.calls_like("attach("), 1);
        // player still aboard the truck at (10, 20, 0): set down on its left flank, not in the bed
        assert!(h2.has_call(&format!("set_coords({:X},8.20,20.00,0.00)", ped2.a)));
        assert!(h2.has_call(&format!("set_heading({:X},0.00)", ped2.a)));
        assert_eq!(h2.calls_like("set_coords("), 1);
        assert!(h2.has_call(&format!("no_collision_clear({:X})", ped2.a)));
    }

    #[test]
    fn real_seat_lost_falls_back_to_visible_hitch() {
        let (mut p, mut h, ped) = ready_pair();
        let veh = seat_vehicle(&mut h, VehicleClass::Sedan);

        p.tick_vehicle(&mut h);
        assert_eq!(p.st.mode, Mode::EnteringVehicle);
        assert_eq!(h.calls_like("task_enter_veh("), 1);
        h.set_ped_into_vehicle(ped, veh, K_SEAT_INDEX_FRONT);
        h.now += 100;
        p.tick_vehicle(&mut h);
        assert!(p.st.in_vehicle);
        assert!(p.veh_real_seat_done);
        assert!(h.has_call("into_veh("));

        // Bounced out of the seat while the player is still driving: hitch visibly instead.
        h.in_vehicle.remove(&key(ped));
        h.ped_in_vehicle.remove(&(key(ped), key(veh)));
        h.now += 100;
        p.tick_vehicle(&mut h);
        assert!(p.st.veh_hitch);
        assert!(!p.st.in_vehicle);
        assert_eq!(p.st.mode, Mode::Vehicle);
        assert_eq!(p.st.seat_kind, SeatKind::Front);
        assert_eq!(h.calls_like("task_enter_veh("), 1);
        assert_eq!(h.calls_like("attach("), 1);
        assert!(h.attached.contains(&key(ped)));
        assert!(!h.has_call("set_coords("));
    }

    #[test]
    fn enter_timeout_and_attach_failure_wait_outside_once() {
        let (mut p, mut h, ped) = ready_pair();
        seat_vehicle(&mut h, VehicleClass::Sedan);
        h.attach_fail = true;

        p.tick_vehicle(&mut h);
        assert_eq!(p.st.mode, Mode::EnteringVehicle);
        assert_eq!(h.calls_like("task_enter_veh("), 1);

        h.now += K_REAL_SEAT_WAIT_MS;
        p.script_ms += K_REAL_SEAT_WAIT_MS;
        p.tick_vehicle(&mut h);
        assert_eq!(h.calls_like("task_enter_veh("), 1);
        assert_eq!(h.calls_like("attach("), 1);
        assert!(!p.st.veh_hitch);
        assert_eq!(p.st.mode, Mode::Waiting);
        assert_eq!(p.st.follow_state, FollowState::WaitingNoSeat);
        assert!(!h.attached.contains(&key(ped)));
        assert!(h.toasts.iter().any(|t| t.0 == "No room for Chop — it waits outside."));
        assert!(!h.has_call(&format!("visible({:X},false", ped.a)));

        for _ in 0..10 {
            h.now += 1000;
            p.tick_vehicle(&mut h);
        }
        assert_eq!(h.calls_like("task_enter_veh("), 1);
        assert_eq!(h.calls_like("attach("), 1);
        assert_eq!(
            h.toasts
                .iter()
                .filter(|t| t.0 == "No room for Chop — it waits outside.")
                .count(),
            1
        );
        assert!(!h.has_call("set_coords("));
        assert!(!h.has_call("set_heading("));
    }

    #[test]
    fn leave_timeout_uses_fallback_once_then_waits_outside() {
        let (mut p, mut h, ped) = ready_pair();
        let owner = h.player;
        let veh = seat_vehicle(&mut h, VehicleClass::Sedan);

        p.tick_vehicle(&mut h);
        h.set_ped_into_vehicle(ped, veh, K_SEAT_INDEX_FRONT);
        h.now += 100;
        p.tick_vehicle(&mut h);
        assert!(p.st.in_vehicle);

        // Player leaves; the pet is still in the seat.
        h.in_vehicle.remove(&key(owner));
        h.now += 100;
        p.tick_vehicle(&mut h);
        assert_eq!(p.veh_leave_stage, 1);
        assert_eq!(p.veh_leaving, veh);
        assert_eq!(h.calls_like("task_leave_veh("), 1);
        assert_eq!(h.calls_like("task_leave_any("), 0);
        assert!(!p.st.in_vehicle && !p.st.veh_hitch);

        // 3 s: the seat task did not take -> one fallback task.
        h.now += K_VEH_LEAVE_WAIT_MS;
        p.tick_vehicle(&mut h);
        assert_eq!(p.veh_leave_stage, 2);
        assert_eq!(h.calls_like("task_leave_any("), 1);
        assert_eq!(h.calls_like("task_leave_veh("), 1);

        // Inside the retry window: nothing else is sent.
        h.now += K_VEH_LEAVE_RETRY_MS - 1;
        p.tick_vehicle(&mut h);
        assert_eq!(p.veh_leave_stage, 2);
        assert_eq!(h.calls_like("task_leave_any("), 1);
        assert_eq!(h.calls_like("task_leave_veh("), 1);

        // Retry elapsed: gives up and waits outside, once. The pet is still in the seat, so it
        // is taken out and set down beside the player (on foot at 0, 0, 0 -> 1.8 m behind).
        h.now += 1;
        p.tick_vehicle(&mut h);
        assert_eq!(p.veh_leave_stage, 3);
        assert_eq!(p.st.mode, Mode::Waiting);
        assert_eq!(p.st.follow_state, FollowState::WaitingNoSeat);
        assert_eq!(
            h.toasts
                .iter()
                .filter(|t| t.0 == "No room for Chop — it waits outside.")
                .count(),
            1
        );
        assert!(h.has_call(&format!("set_coords({:X},0.00,-1.80,0.00)", ped.a)));
        assert!(h.has_call(&format!("set_heading({:X},0.00)", ped.a)));
        assert!(h.has_call(&format!("no_collision_clear({:X})", ped.a)));
        assert!(h.has_call(&format!("collision({:X},true,true)", ped.a)));
        assert!(h.has_call(&format!("task_stand({:X},-1)", ped.a)));
        assert_eq!(h.calls_like("set_coords("), 1);
        assert_eq!(h.calls_like("set_heading("), 1);

        for _ in 0..10 {
            h.now += 1000;
            p.tick_vehicle(&mut h);
        }
        assert_eq!(p.veh_leave_stage, 3);
        assert_eq!(h.calls_like("task_leave_veh("), 1);
        assert_eq!(h.calls_like("task_leave_any("), 1);
        assert_eq!(
            h.toasts
                .iter()
                .filter(|t| t.0 == "No room for Chop — it waits outside.")
                .count(),
            1
        );
        assert_eq!(h.calls_like("set_coords("), 1);
        assert_eq!(h.calls_like("set_heading("), 1);

        // The game finally releases the seat: follows again, no second warp.
        h.in_vehicle.remove(&key(ped));
        h.ped_in_vehicle.remove(&(key(ped), key(veh)));
        h.now += 100;
        p.tick_vehicle(&mut h);
        assert_eq!(p.veh_leave_stage, 0);
        assert!(!p.veh_leaving.valid());
        assert_eq!(p.st.mode, Mode::Following);
        assert_eq!(p.st.follow_state, FollowState::Following);
        assert!(h.has_call("task_follow("));
        assert_eq!(h.calls_like("set_coords("), 1);
        assert_eq!(h.calls_like("set_heading("), 1);
    }

    #[test]
    fn changing_vehicles_while_entering_restarts_on_the_new_one() {
        let (mut p, mut h, ped) = ready_pair();
        let owner = h.player;
        let a = seat_vehicle(&mut h, VehicleClass::Sedan);
        let b = Vehicle::new(0x700, 0x800);
        h.coords.insert(key(b), Vector3::make(5.0, 0.0, 0.0));
        h.veh_classes.insert(key(b), (VehicleClass::Sedan, false));

        p.tick_vehicle(&mut h);
        assert_eq!(p.st.mode, Mode::EnteringVehicle);
        assert_eq!(p.st.veh, a);
        assert_eq!(h.calls_like("task_enter_veh("), 1);

        // The player hops into another car before the pet finished entering.
        h.vehicle_of.insert(key(owner), b);
        h.now += 100;
        p.tick_vehicle(&mut h);
        assert!(!p.st.veh_hitch);
        assert!(!p.st.in_vehicle);
        assert_eq!(p.st.mode, Mode::Following);
        assert!(h.has_call("task_follow("));

        h.now += 100;
        p.tick_vehicle(&mut h);
        assert_eq!(p.st.mode, Mode::EnteringVehicle);
        assert_eq!(p.st.veh, b);
        assert_eq!(h.calls_like("task_enter_veh("), 2);
        assert!(h
            .has_call(&format!(
                "task_enter_veh({:X},{:X},{},{} )",
                ped.a, b.a, K_SEAT_INDEX_FRONT, K_REAL_SEAT_WAIT_MS
            )
            .replace(" )", ")")));
        assert!(!h.has_call("set_coords("));
    }

    #[test]
    fn follow_reissues_catch_up_without_teleporting() {
        let (mut p, mut h, ped) = ready_pair();
        let owner = h.player;
        h.coords.insert(key(ped), Vector3::make(0.0, 25.0, 0.0));
        p.cfg.stuck_ms = 10_000;
        let want = format!("go_entity({:X}->{:X},3.0,3.0)", ped.a, owner.a);
        p.tick_follow(&mut h, 5000);
        assert_eq!(h.calls_like(&want), 1);
        p.tick_follow(&mut h, 6000);
        assert_eq!(h.calls_like(&want), 1, "not due yet");
        p.tick_follow(&mut h, 7000);
        assert_eq!(h.calls_like(&want), 2, "reissued after run cadence");
        assert!(!h.has_call("set_coords("));
        assert!(!h.has_call("set_heading("));
        assert!(!h.has_call("into_veh("));
    }

    #[test]
    fn real_follow_end_to_end_never_sets_coords_when_far() {
        let (mut p, mut h, ped) = ready_pair();
        let owner = h.player;
        h.coords.insert(key(ped), Vector3::make(0.0, 100.0, 0.0));
        p.last_tick = h.now;
        let mut saw_valid_status = false;
        for _ in 0..40 {
            h.now += 250;
            p.tick(&mut h);
            if matches!(p.st.mode, Mode::Lost | Mode::Waiting | Mode::Following) {
                saw_valid_status = true;
            }
        }
        assert!(saw_valid_status);
        assert!(!h.has_call("set_coords("));
        assert!(!h.has_call("set_heading("));
        assert!(!h.has_call("into_veh("));
        assert!(!h.has_call("warp"));
        assert_eq!(p.st.follow_state, FollowState::Lost);
        assert_eq!(p.st.mode, Mode::Lost);
        assert!(h.toasts.iter().any(|t| t.0 == "Chop is lost — press Num3 to whistle it back."));
        assert!(h.has_call("task_stand("));

        // A whistle recalls it towards the player with a normal task, never a warp.
        h.coords.insert(key(ped), Vector3::make(0.0, 20.0, 0.0));
        p.st.bond_level = 3;
        p.cmd_come(&mut h);
        assert_eq!(p.st.mode, Mode::Coming);
        assert!(h.has_call(&format!("go_entity({:X}->{:X}", ped.a, owner.a)));
        assert!(!h.has_call("set_coords("));
        assert!(!h.has_call("set_heading("));
        assert!(!h.has_call("into_veh("));
    }


    #[test]
    fn hud_shows_new_status_labels() {
        let (mut p, mut h, _ped) = ready_pair();
        p.st.mode = Mode::Bonding;
        let hud = p.hud_state(&mut h);
        assert_eq!(hud.status_label, "Bonding");
        assert_eq!(hud.mode, HudMode::Following);
        assert!(hud.present);
        p.st.mode = Mode::Downed;
        p.st.status = "Bleeding out".to_string();
        assert_eq!(p.hud_state(&mut h).status_label, "Bleeding out");
        p.st.status = "Reviving…".to_string();
        assert_eq!(p.hud_state(&mut h).status_label, "Reviving…");
        p.st.mode = Mode::Lost;
        assert_eq!(p.hud_state(&mut h).status_label, "Lost");
        p.st.mode = Mode::Waiting;
        p.st.follow_state = FollowState::WaitingInterior;
        assert_eq!(p.hud_state(&mut h).status_label, "Waiting at the door");
        p.st.follow_state = FollowState::WaitingNoSeat;
        assert_eq!(p.hud_state(&mut h).status_label, "Waiting by the vehicle");
        p.st.mode = Mode::Following;
        assert_eq!(p.hud_state(&mut h).status_label, "");
    }

    #[test]
    fn roster_menu_swap_and_force_spawn() {
        let (mut p, mut h, _ped) = ready_pair();
        p.st.uid = "world-1".to_string();
        p.roster = Roster::new(3);
        p.roster
            .add(
                BondedPet::new_world_adopt(
                    "world-1".into(),
                    "Chop".into(),
                    Species::Dog,
                    "crm_dog_boxer_f_00".into(),
                    0,
                    0,
                    1,
                ),
                false,
            )
            .unwrap();
        p.roster
            .add(
                BondedPet::new_world_adopt(
                    "world-2".into(),
                    "Rex".into(),
                    Species::Cat,
                    "crm_cat_feral_m_00".into(),
                    0,
                    0,
                    2,
                ),
                false,
            )
            .unwrap();
        p.roster.set_active("world-1");
        assert_eq!(p.roster_info(), (2, 3));
        assert_eq!(p.bond_state(), Some((3, 0)));
        assert_eq!(p.roster.active().unwrap().uid, "world-1");

        // selecting the active companion releases it (D2: entity kept, archive Released)
        p.roster_sel = 0;
        p.roster_activate(&mut h);
        assert_eq!(p.op, PetOp::Releasing);
        assert_eq!(p.release.phase, ReleasePhase::Farewell);
        assert!(h.toasts.iter().any(|t| t.0 == "Chop dismissed — you can bond with another dog or cat."));
        assert_eq!(h.calls_like("delete_entity("), 0);

        // run the release op machine to Idle
        for _ in 0..8 {
            h.now += 16;
            p.tick_pet_op_machine(&mut h);
        }
        assert_eq!(p.op, PetOp::Cooldown);
        assert_eq!(p.roster.find("world-1").unwrap().state, RosterState::Released);
        assert_eq!(h.calls_like("delete_entity("), 0);
        h.now += K_OP_COOLDOWN_MS + 1;
        p.tick_pet_op_machine(&mut h);
        assert_eq!(p.op, PetOp::Idle);

        // selecting the cat now force-spawns it with its own species/breed
        p.roster_sel = 1;
        p.roster_activate(&mut h);
        assert_eq!(p.op, PetOp::Spawning);
        assert_eq!(p.settings.species, "cat");
        assert_eq!(p.settings.breed_id, "crm_cat_feral_m_00");
        assert_eq!(p.settings.name, "Rex");
        assert_eq!(p.settings.active_uid, "world-2");
        assert_eq!(p.roster.active().unwrap().uid, "world-2");
        assert_eq!(p.roster.find("world-1").unwrap().state, RosterState::Released);
        assert_eq!(h.calls_like("delete_entity("), 0);
        assert!(h.has_call("spawn_request(crm_cat_feral_m_00"));
        assert!(h.toasts.iter().any(|t| t.0 == "Rex is now your active companion."));
    }

    #[test]
    fn roster_swap_while_active_waits_then_spawns() {
        let (mut p, mut h, _ped) = ready_pair();
        p.st.uid = "world-1".to_string();
        p.roster = Roster::new(3);
        p.roster
            .add(
                BondedPet::new_world_adopt(
                    "world-1".into(),
                    "Chop".into(),
                    Species::Dog,
                    "crm_dog_boxer_f_00".into(),
                    0,
                    0,
                    1,
                ),
                false,
            )
            .unwrap();
        p.roster
            .add(
                BondedPet::new_world_adopt(
                    "world-2".into(),
                    "Rex".into(),
                    Species::Cat,
                    "crm_cat_feral_m_00".into(),
                    0,
                    0,
                    2,
                ),
                false,
            )
            .unwrap();
        p.roster.set_active("world-1");
        p.roster_sel = 1;
        p.roster_activate(&mut h);
        // swap: dismiss first, remember the target
        assert_eq!(p.op, PetOp::Dismissing);
        assert_eq!(p.pending_roster.as_deref(), Some("world-2"));
        assert!(!h.has_call("spawn_request("));

        // frames until the op machine settles, then cooldown, then Idle flushes the pending spawn
        for _ in 0..8 {
            p.tick(&mut h);
            h.now += 16;
        }
        h.now += K_OP_COOLDOWN_MS + 100;
        p.tick(&mut h); // Cooldown -> Idle, then flush_pending_roster activates world-2
        assert_eq!(p.pending_roster, None);
        assert_eq!(p.op, PetOp::Spawning);
        assert_eq!(p.st.uid, "world-2");
        assert!(h.has_call("spawn_request(crm_cat_feral_m_00"));
        assert!(h.toasts.iter().any(|t| t.0 == "Rex is now your active companion."));
    }

    #[test]
    fn apply_config_updates_roster_cap() {
        let (mut p, mut h, _ped) = ready_pair();
        let mut cfg = Config::default();
        cfg.max_bonded = 5;
        p.apply_config(&mut h, &cfg);
        assert_eq!(p.roster.max, 5);
        cfg.max_bonded = 0;
        p.apply_config(&mut h, &cfg);
        assert_eq!(p.roster.max, 1);
    }

    #[test]
    fn bonding_roundtrip_through_data_dir() {
        let dir = std::env::temp_dir().join(format!("pets-k9-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let mut h = FakeHost::new();
        h.now = 5000;
        let mut p = fresh_pet();
        p.boot_done = true;
        p.settings.spawn_on_boot = false;
        p.op = PetOp::Idle;
        p.set_data_dir(Some(dir.clone()));
        // legacy companion becomes the first roster entry at bond level 3
        assert_eq!(p.roster.len(), 1);
        assert_eq!(p.st.bond_level, 3);
        assert_eq!(p.st.uid, "legacy-1");

        // adopt a wild cat and bond it up one level
        let cat = wild(
            &mut h,
            0x3001,
            Vector3::make(0.0, -2.0, 0.0),
            breed_by_id("crm_cat_feral_m_00").hash64,
        );
        h.nearby = vec![cat];
        p.last_adopt_scan = 0;
        p.scan_adopt_candidate(&mut h);
        assert!(p.try_adopt_current_candidate(&mut h));
        assert_eq!(p.st.uid, "world-1");
        assert_eq!(p.roster.len(), 2);
        assert_eq!(p.roster.find("legacy-1").unwrap().state, RosterState::Stabled);
        for _ in 0..3 {
            h.now += 1500;
            p.apply_bond_pat(&mut h, "test");
        }
        assert_eq!(p.st.bond_level, 1);
        p.save_now();
        assert!(!p.dirty);
        assert!(crate::bonding::bonding_path(&dir).exists());

        // a fresh pet loads the same roster and active companion
        let mut p2 = fresh_pet();
        p2.set_data_dir(Some(dir.clone()));
        assert_eq!(p2.roster.len(), 2);
        assert_eq!(p2.st.uid, p.st.uid);
        assert_eq!(p2.st.bond_level, 1);
        assert_eq!(p2.st.bond_xp, 0);
        assert_eq!(p2.settings.active_uid, "world-1");
        let active = p2.roster.active().unwrap();
        assert_eq!(active.uid, "world-1");
        assert_eq!(active.species, "cat");
        assert_eq!(active.breed_id, "crm_cat_feral_m_00");
        assert_eq!(active.bond_level, 1);
        p2.op = PetOp::Ready;
        assert_eq!(p2.bond_state(), Some((1, 0)));

        let _ = std::fs::remove_dir_all(&dir);
    }

 // --- : truth sources, capacity, release transaction (design §2.2-2.4) ---

    fn release_test_dir(tag: &str) -> std::path::PathBuf {
        static SEQ: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let n = SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "gta-vi-pets-r003-{tag}-{}-{n}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn ready_release_pair(dir: &std::path::Path) -> (Pet, FakeHost, Ped) {
        let (mut p, mut h, ped) = ready_pair();
        p.set_data_dir(Some(dir.to_path_buf()));
        p.settings.name = "小白".to_string();
        p.settings.active_uid = "rel-1".to_string();
        p.roster = Roster::new(3);
        let mut entry = BondedPet::new_world_adopt(
            "rel-1".into(),
            "小白".into(),
            Species::Dog,
            p.settings.breed_id.clone(),
            0,
            0,
            100,
        );
        entry.last_seen = (1.0, 2.0, 3.0);
        p.roster.add(entry, false).unwrap();
        p.roster.set_active("rel-1");
        p.st.uid = "rel-1".to_string();
        let mut other = BondedPet::new_world_adopt(
            "rel-2".into(),
            "Stabled".into(),
            Species::Cat,
            "crm_cat_feral_m_00".into(),
            0,
            0,
            200,
        );
        other.state = RosterState::Stabled;
        p.roster.add(other, false).unwrap();
        h.coords.insert(key(ped), Vector3::make(10.0, 20.0, 30.0));
        h.models.insert(key(ped), p.breed().hash64);
        p.st.blip = 7;
        (p, h, ped)
    }

    #[test]
    fn release_active_four_phases_keeps_entity_and_persists() {
        let dir = release_test_dir("release");
        let (mut p, mut h, ped) = ready_release_pair(&dir);
        assert!(p.release_active(&mut h));
        assert_eq!(p.op, PetOp::Releasing);
        assert_eq!(p.release.phase, ReleasePhase::Farewell);
        assert!(h.has_call(&format!("task_stand({:X},", ped.a)));

        // Phase 1: farewell window, no delete.
        p.tick_release_op(&mut h);
        assert_eq!(p.op, PetOp::Releasing);
        assert_eq!(h.calls_like("delete_entity("), 0);
        h.now += 16;
        p.tick_pet_op_machine(&mut h);
        assert_eq!(p.release.phase, ReleasePhase::Persisted);
        assert_eq!(p.op, PetOp::Cooldown);

        // Animal entity is kept in the world: never deleted, frozen or hidden.
        assert!(h.exists.contains(&key(ped)), "released ped must stay alive");
        assert_eq!(h.calls_like("delete_entity("), 0, "release never calls delete_entity");
        assert!(!h.has_call(&format!("freeze({:X},true)", ped.a)));
        assert!(!h.has_call(&format!("visible({:X},false)", ped.a)));
        assert!(h.has_call(&format!("restore_wild_ai({:X})", ped.a)));
        assert!(h.has_call("blip_remove(7)"));
        assert!(!p.st.ped.valid());
        assert!(!p.stowed.valid());
        assert!(!p.dismiss_watch.valid());

        // Archive becomes Released with timestamp/position; active_uid cleared and no promotion.
        let entry = p.roster.find("rel-1").unwrap();
        assert_eq!(entry.state, RosterState::Released);
        assert_eq!(entry.released_at_ms, h.now);
        assert_eq!(entry.release_pos, Some((10.0, 20.0, 30.0)));
        assert_eq!(entry.name, "小白");
        assert!(p.roster.active_uid.is_empty());
        assert!(p.roster.active().is_none());
        assert_eq!(p.roster.find("rel-2").unwrap().state, RosterState::Stabled);
        assert_eq!(p.roster.active_or_stabled_count(), 1);
        assert_eq!(p.roster.len(), 2);

        // Both truth files persisted atomically (active view has no "lang").
        let bond = std::fs::read_to_string(crate::bonding::bonding_path(&dir)).unwrap();
        assert!(bond.contains("state=released"));
        assert!(bond.contains("released_at_ms="));
        assert!(bond.contains("release_pos=10.000,20.000,30.000"));
        let view = std::fs::read_to_string(crate::persist::pets_path(&dir)).unwrap();
        assert!(!view.contains("\"lang\":"));
        assert!(view.contains("\"active_uid\": \"\""));

        let lines = &p.release.logs;
        assert_eq!(lines.len(), 4, "exactly four roster release lines");
        assert_eq!(lines[0], "roster: release begin uid=rel-1 name=小白 ent=4097,8194");
        assert_eq!(lines[1], "roster: release anim done uid=rel-1 frames=2");
        assert_eq!(lines[2], "roster: released uid=rel-1 name=小白 ent=4097,8194 pet_flags=cleared entity_kept=1");
        assert_eq!(lines[3], "roster: persisted uid=rel-1 state=released");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn release_stabled_entry_keeps_history_and_active_uid() {
        let dir = release_test_dir("stabled");
        let (mut p, mut h, _ped) = ready_release_pair(&dir);
        assert!(p.begin_release_op(&mut h, "rel-2"));
        assert_eq!(p.release.phase, ReleasePhase::Persisted);
        assert_eq!(p.op, PetOp::Cooldown);
        assert_eq!(p.roster.find("rel-2").unwrap().state, RosterState::Released);
        assert_eq!(p.roster.active_uid, "rel-1");
        assert_eq!(p.st.uid, "rel-1");
        assert_eq!(p.roster.active_or_stabled_count(), 1);
        assert_eq!(h.calls_like("delete_entity("), 0);
        assert!(p.release.logs.iter().any(|l| l == "roster: persisted uid=rel-2 state=released"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn set_active_uid_flushes_live_state_before_switch() {
        let dir = release_test_dir("flush");
        let (mut p, mut h, _ped) = ready_release_pair(&dir);
        assert!(p.set_pet_name("改名后"));
        p.st.bond_xp = 2;
        assert!(p.set_active_uid("rel-2"));
        assert_eq!(p.roster.find("rel-1").unwrap().name, "改名后");
        assert_eq!(p.roster.find("rel-1").unwrap().bond_xp, 2);
        assert_eq!(p.roster.find("rel-1").unwrap().state, RosterState::Stabled);
        assert_eq!(p.roster.active_uid, "rel-2");
        assert!(p.set_active_uid("rel-1"), "switching back to a stabled entry works");
        assert_eq!(p.roster.active_uid, "rel-1");
        assert!(!p.begin_release_op(&mut h, "missing-uid"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn display_name_truth_is_bonded_pet_name() {
        let (mut p, _h, _ped) = ready_pair();
        p.settings.name = "cache".into();
        let mut e = BondedPet::new_world_adopt(
            "n-1".into(), "豆包".into(), Species::Dog, "b".into(), 0, 0, 1,
        );
        p.roster.add(e.clone(), false).unwrap();
        assert_eq!(p.name(), "豆包");
        assert_eq!(p.display_name(), "豆包");
        e.name = "旺财".into();
        *p.roster.find_mut("n-1").unwrap() = e;
        assert_eq!(p.display_name(), "旺财", "BondedPet.name is the single display truth");
    }

    #[test]
    fn language_single_truth_migrates_legacy_pets_json_once() {
        let dir = release_test_dir("lang");
        let mut s = Settings::default();
        s.lang = "zh".to_string();
        assert!(crate::persist::settings_save(&dir, &s));
        let cfg = crate::config::Config { language: "en".to_string(), ..Config::default() };
        let mut p = fresh_pet();
        p.cfg = cfg;
        p.set_data_dir(Some(dir.clone()));
        p.sync_language_from_ini();
        assert_eq!(p.cfg.language, "zh");
        assert_eq!(p.settings.lang, "zh");
        let ini = std::fs::read_to_string(dir.join("GTA-VI-PETs.ini")).unwrap();
        assert!(ini.contains("[pets]\n") && ini.contains("language=zh"));

        p.save_now();
        let view = std::fs::read_to_string(crate::persist::pets_path(&dir)).unwrap();
        assert!(!view.contains("\"lang\":"), "pets.json is no longer a language source");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn language_migration_preserves_custom_keys_in_ini() {
        let dir = release_test_dir("langkeys");
        let ini_path = dir.join(crate::config::INI_FILE_NAME);
        std::fs::write(
            &ini_path,
            "[pets]\nenabled=1\nlanguage=en\nBootDelay=42\n\n[keys]\ninteract_menu=77\nbond_revive=88\n",
        )
        .unwrap();
        let mut s = Settings::default();
        s.lang = "zh".to_string();
        assert!(crate::persist::settings_save(&dir, &s));
        let cfg = crate::config::Config { language: "en".to_string(), ..Config::default() };
        let mut p = fresh_pet();
        p.cfg = cfg;
        p.set_data_dir(Some(dir.clone()));
        p.sync_language_from_ini();
        assert_eq!(p.cfg.language, "zh");
        let ini = std::fs::read_to_string(&ini_path).unwrap();
        assert!(ini.contains("language=zh"));
        assert!(ini.contains("BootDelay=42"), "unrelated [pets] settings survive");
        assert!(ini.contains("[keys]\ninteract_menu=77\nbond_revive=88\n"), "custom keys survive");
        let back = crate::config::config_load(&dir);
        assert_eq!(back.language, "zh");
        assert_eq!(back.boot_delay_s, 42);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn roster_activate_active_entry_releases_without_delete() {
        let dir = release_test_dir("rosterrelease");
        let (mut p, mut h, ped) = ready_release_pair(&dir);
        p.roster_sel = 0;
        p.roster_activate(&mut h);
        assert_eq!(p.op, PetOp::Releasing);
        assert_eq!(h.calls_like("delete_entity("), 0);
        h.now += 16;
        p.tick_pet_op_machine(&mut h);
        h.now += 16;
        p.tick_pet_op_machine(&mut h);
        assert_eq!(p.op, PetOp::Cooldown);
        assert_eq!(p.release.phase, ReleasePhase::Persisted);
        assert_eq!(h.calls_like("delete_entity("), 0);
        assert!(h.exists.contains(&key(ped)), "released ped stays in the world");
        assert_eq!(p.roster.find("rel-1").unwrap().state, RosterState::Released);
        assert!(p.roster.active_uid.is_empty());
        assert_eq!(p.release.logs.len(), 4);
        assert_eq!(p.release.logs[0], "roster: release begin uid=rel-1 name=小白 ent=4097,8194");
        assert_eq!(p.release.logs[3], "roster: persisted uid=rel-1 state=released");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn kill_switch_tick_keeps_roster_and_entity() {
        let dir = release_test_dir("disabled");
        let (mut p, mut h, ped) = ready_release_pair(&dir);
        p.st.blip = 7;
        for _ in 0..4 {
            p.tick_kill_switch(&mut h);
        }
        assert_eq!(h.calls_like("delete_entity("), 0);
        assert!(h.exists.contains(&key(ped)), "enabled=0 never deletes the entity");
        assert!(h.has_call("blip_remove(7)"));
        assert_eq!(p.st.blip, 0);
        assert_eq!(p.op, PetOp::Ready, "enabled=0 does not hijack the op machine");
        assert_eq!(p.st.ped, ped);
        assert_eq!(p.roster.find("rel-1").unwrap().state, RosterState::Active);
        assert_eq!(p.roster.active_uid, "rel-1");
        assert_eq!(p.roster.find("rel-2").unwrap().state, RosterState::Stabled);
        assert!(p.release.logs.is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn begin_release_op_refuses_locked_ops() {
        let dir = release_test_dir("releasegate");
        let (mut p, mut h, ped) = ready_release_pair(&dir);
        for locked in [PetOp::Spawning, PetOp::Dismissing, PetOp::Releasing, PetOp::Cooldown] {
            p.op = locked;
            assert!(!p.begin_release_op(&mut h, "rel-1"), "refuses op={locked:?}");
            assert_eq!(p.op, locked, "never overwrites an in-flight op");
            assert_eq!(p.roster.find("rel-1").unwrap().state, RosterState::Active);
            assert_eq!(h.calls_like("delete_entity("), 0);
        }
        p.op = PetOp::Ready;
        assert!(p.begin_release_op(&mut h, "rel-1"));
        assert_eq!(p.op, PetOp::Releasing);
        assert_eq!(h.calls_like("delete_entity("), 0);
        assert!(h.exists.contains(&key(ped)));
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn companion_test_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "pets-companion-{}-{}-{}",
            tag,
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or_default()
        ));
        std::fs::create_dir_all(&dir).expect("create temp data dir");
        dir
    }

    fn companion_archive_file(dir: &Path) -> PathBuf {
        crate::bonding::bonding_path(dir)
    }

    fn write_companion_archive(dir: &Path) -> BondedPet {
        let pet = BondedPet::new_world_adopt(
            "companion-1".to_owned(),
            "Buddy".to_owned(),
            Species::Dog,
            breed_default_dog().id.to_owned(),
            0,
            0,
            0,
        );
        let file = BondingFile {
            tuning: BondTuning::default(),
            roster: Roster {
                pets: vec![pet.clone()],
                active_uid: pet.uid.clone(),
                max: 3,
            },
        };
        assert!(bonding_save(dir, &file));
        pet
    }

    #[test]
    fn horse_attack_is_hard_denied_in_cmd_and_wanted_tick_without_combat_natives() {
        let _guard = crate::state::tests::CAP_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        crate::state::set_active_capabilities(crate::features::capability::CapabilityTable::embedded());
        let denial = "capability: denied species=horse action=attack reason=no_attack";
        let (mut p, mut h, ped) = ready_pair();
        p.settings.species = "horse".to_owned();
        let t = Ped::new(0x9001, 0x9002);
        h.add_target(t, Vector3::make(3.0, 0.0, 0.0), 100, 100);
        h.coords.insert(key(ped), Vector3::make(2.0, 0.0, 0.0));
        h.free_aim = true;
        h.free_aim_target = Some(t);
        h.now = 1000;
        p.script_ms = 1000;
        let logs = capture_logs_around(|| p.cmd_attack(&mut h, false));
        assert_eq!(p.st.mode, Mode::Following);
        assert_eq!(p.attack_wanted_until, 0);
        assert!(!h.calls.iter().any(|c| c.contains("task_combat(")));
        assert!(logs.iter().any(|l| l == denial), "{logs:?}");
        assert!(!h.toasts.is_empty());

        p.attack_wanted_until = h.now + 500;
        p.attack_wanted_last = 0;
        let logs = capture_logs_around(|| p.attack_wanted_tick(&mut h));
        assert_eq!(p.attack_wanted_until, 0);
        assert!(!h.calls.iter().any(|c| c.contains("task_combat(")));
        assert!(logs.iter().any(|l| l == denial), "{logs:?}");

        // dog still attacks under the same matrix
        let (mut dog, mut dh, dped) = ready_pair();
        let dt = Ped::new(0xA001, 0xA002);
        dh.add_target(dt, Vector3::make(3.0, 0.0, 0.0), 100, 100);
        dh.coords.insert(key(dped), Vector3::make(2.0, 0.0, 0.0));
        dh.rel.insert((key(dt), key(dh.player)), 1);
        dh.rel.insert((key(dped), key(dh.player)), 2);
        dh.free_aim = true;
        dh.free_aim_target = Some(dt);
        dh.now = 1000;
        dog.script_ms = 1000;
        dog.cmd_attack(&mut dh, false);
        assert_eq!(dog.st.mode, Mode::Attacking);
        assert!(dh.calls.iter().any(|c| c.contains("task_combat(")));

        // cat with can_attack=true in the capability matrix attacks normally (data-driven, no branch)
        let mut caps = crate::features::capability::CapabilityTable::embedded();
        caps.species.get_mut("cat").unwrap().can_attack = true;
        crate::state::set_active_capabilities(caps);
        let (mut cat, mut ch, cped) = ready_pair();
        cat.settings.species = "cat".to_owned();
        let ct = Ped::new(0xB001, 0xB002);
        ch.add_target(ct, Vector3::make(3.0, 0.0, 0.0), 100, 100);
        ch.coords.insert(key(cped), Vector3::make(2.0, 0.0, 0.0));
        ch.rel.insert((key(ct), key(ch.player)), 1);
        ch.rel.insert((key(cped), key(ch.player)), 2);
        ch.free_aim = true;
        ch.free_aim_target = Some(ct);
        ch.now = 1000;
        cat.script_ms = 1000;
        cat.cmd_attack(&mut ch, false);
        assert_eq!(cat.st.mode, Mode::Attacking);
        assert!(ch.calls.iter().any(|c| c.contains("task_combat(")));

        crate::state::set_active_capabilities(crate::features::capability::CapabilityTable::embedded());
    }

    #[test]
    fn companion_trait_is_assigned_on_init_and_preserved_through_save() {
        let dir = companion_test_dir("trait");
        let _ = write_companion_archive(&dir);
        let mut p = Pet::default();
        p.st.uid = "companion-1".to_owned();
        p.set_data_dir(Some(dir.clone()));
        let trait_type = p.companion.as_ref().expect("runtime companion state wired").trait_type;
        assert_eq!(p.companion.as_ref().unwrap().uid, "companion-1");
        let text = std::fs::read_to_string(companion_archive_file(&dir)).unwrap();
        let traits = crate::features::r#trait::load_traits(&text, "trait");
        assert_eq!(traits.get("companion-1"), Some(&trait_type));

        p.st.bond_xp = 17;
        p.st.bond_level = 1;
        p.save_now();
        let after = std::fs::read_to_string(companion_archive_file(&dir)).unwrap();
        assert_eq!(crate::features::r#trait::load_traits(&after, "trait").get("companion-1"),
            Some(&trait_type));
        assert!(after.contains("bond_xp=17\n"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn tick_scene_reaction_wires_react_to_scene_without_fabricating_xp() {
        let _guard = crate::state::tests::CAP_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        crate::state::set_active_capabilities(crate::features::capability::CapabilityTable::embedded());
        let dir = companion_test_dir("scene");
        let _ = write_companion_archive(&dir);
        let (mut p, mut h, _) = ready_pair();
        p.st.uid = "companion-1".to_owned();
        p.set_data_dir(Some(dir.clone()));
        p.st.bond_xp = 11;
        h.now = 6000;
        p.last_tick = 5000;
        p.script_ms = 1000;
        h.in_vehicle.insert(key(h.player));
        let logs = capture_logs_around(|| p.tick(&mut h));
        assert!(logs.iter().any(|l| l.starts_with("companion: scene event=enter_vehicle ")
            && l.contains("ok=0 reason=anim_unverified")),
            "expected unverified scene reaction log, got {logs:?}");
        assert!(logs.iter().any(|l| l.starts_with("companion: feedback pet=Buddy ")));
        assert_eq!(p.st.bond_xp, 11, "unverified scene never grants XP");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn play_session_wires_from_command_and_persists_verified_reward() {
        let _guard = crate::state::tests::CAP_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        crate::state::set_active_capabilities(crate::features::capability::CapabilityTable::embedded());
        let dir = companion_test_dir("play");
        let _ = write_companion_archive(&dir);
        let (mut p, mut h, _) = ready_pair();
        p.st.uid = "companion-1".to_owned();
        p.st.bond_xp = 3;
        p.set_data_dir(Some(dir.clone()));
        h.now = 6000;
        p.last_tick = 5000;
        p.script_ms = 1000;

        // Verified declarative catalog (T3/T4 flags come from the signed manifest, never code).
        let mut by_id = crate::features::r#trait::ManifestConstraints::from_embedded().by_id;
        let Json::Obj(ref mut set) = by_id.get_mut("pets.anim.play.set").unwrap() else { panic!("set") };
        let Json::Obj(ref mut actions) = set.get_mut("actions").unwrap() else { panic!("actions") };
        for (_, value) in actions.iter_mut() {
            if let Json::Obj(ref mut row) = value {
                row.insert("t3_verified".to_owned(), Json::Bool(true));
                row.insert("t4_verified".to_owned(), Json::Bool(true));
            }
        }
        let Json::Obj(ref mut chase) = actions.get_mut("pets.anim.play.chase").unwrap() else { panic!("chase") };
        chase.insert("duration_ms".to_owned(), Json::Num(0));
        let constraints = crate::features::r#trait::ManifestConstraints { by_id };
        let catalog = crate::features::assets::AssetCatalog::load_embedded();
        let play_catalog = crate::features::play::PlayCatalog::load(&catalog, &constraints);
        let begin_logs = capture_logs_around(|| {
            p.begin_companion_play_with(crate::features::play::PlayKind::Chase, &play_catalog);
        });
        assert!(begin_logs.iter().any(|l| l.starts_with("play: begin kind=chase trait=")), "{begin_logs:?}");
        assert!(p.companion_play.is_some());
        let logs = capture_logs_around(|| p.tick_companion_play(&mut h, 7000));
        assert!(logs.iter().any(|l| l.starts_with("play: anim ") && l.contains("ok=1")), "{logs:?}");
        assert!(logs.iter().any(|l| l.starts_with("play: reward bond_xp=")), "{logs:?}");
        assert!(p.st.bond_xp > 3, "verified reward grows bond_xp");
        let disk = std::fs::read_to_string(companion_archive_file(&dir)).unwrap();
        assert!(disk.contains(&format!("bond_xp={}\n", p.st.bond_xp)), "reward written to bonding.dat");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
