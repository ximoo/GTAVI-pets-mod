//! K9 domain types (§12.5 S2 equivalent extraction from `pet.rs`).
//! Pure data structures and enums; no native calls and no `unsafe`.

use crate::api::legacy::breeds::Species;
use crate::api::legacy::vehicle::{SeatKind, VehicleClass};

// Types
// ---------------------------------------------------------------------------

/// `Entity` (`cp_types.h`): a packed game handle, valid when either half is set.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub struct Entity {
    pub a: u64,
    pub b: u64,
}

impl Entity {
    pub const fn new(a: u64, b: u64) -> Self {
        Self { a, b }
    }
    pub fn valid(&self) -> bool {
        self.a != 0 || self.b != 0
    }
}

pub type Ped = Entity;
pub type Vehicle = Entity;

/// `Vector3` (`cp_types.h`).
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct Vector3 {
    pub x: f32,
    pub y: f32,
    pub z: f32,
}

impl Vector3 {
    pub const fn make(x: f32, y: f32, z: f32) -> Self {
        Self { x, y, z }
    }
}

/// `dist3`.
pub fn dist3(a: Vector3, b: Vector3) -> f32 {
    let dx = a.x - b.x;
    let dy = a.y - b.y;
    let dz = a.z - b.z;
    (dx * dx + dy * dy + dz * dz).sqrt()
}

pub(crate) fn same_entity(a: Entity, b: Entity) -> bool {
    a.valid() && b.valid() && a.a == b.a && a.b == b.b
}

/// `cp::Mode`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Mode {
    #[default]
    Dismissed,
    Following,
    Staying,
    Coming,
    Attacking,
    Vehicle,
    Spawning,
    Carried,
    EnteringVehicle,
    /// wanders around roam_center (Num9); no follow / teleport / vehicle
    Roaming,
    /// freshly adopted; bond prompt is up
    Bonding,
    /// bleeding out, waiting for a revive hold
    Downed,
    /// dead: the entity is being dismissed
    Dead,
    /// too far away / despawned; waits for a whistle or the player coming closer
    Lost,
    /// waiting outside an interior or beside a full vehicle
    Waiting,
}

/// Real-follow sub-state (`FollowState`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum FollowState {
    #[default]
    Idle,
    Following,
    Stand,
    Catching,
    Lost,
    WaitingInterior,
    WaitingNoSeat,
}

/// A wild ped that can be adopted (design 2.1).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AdoptCandidate {
    pub ped: Ped,
    pub breed_id: &'static str,
    pub model: u64,
    pub species: Species,
    pub first_seen_ms: u64,
    pub last_seen_ms: u64,
}

/// Prompt shown while holding the interact key (design 2.2).
#[derive(Clone, Debug, PartialEq)]
pub struct PromptSpec {
    pub key: &'static str,
    pub text: String,
    pub progress_0_1000: u16,
    pub hold_ms: u32,
}

/// `cp::PetState`.
#[derive(Clone, Debug, PartialEq)]
pub struct PetState {
    pub ped: Ped,
    pub blip: i32,
    pub mode: Mode,
    pub breed_idx: usize,
    pub name_idx: usize,
    pub last_feed: u64,
    pub last_pet: u64,
    pub last_need: u64,
    pub last_follow: u64,
    pub last_veh_try: u64,
    pub last_teleport: u64,
    pub far_since: u64,
    pub attack_since: u64,
    pub last_attack_task: u64,
    pub in_vehicle: bool,
    pub carried: bool,
    /// attached to vehicle (seat warp failed)
    pub veh_hitch: bool,
    /// hidden; reappear when player exits
    pub veh_escort: bool,
    pub veh_seat: i32,
    pub veh_attempts: i32,
    pub veh: Vehicle,
    pub attack_target: Entity,
    pub roam_center: Vector3,
    pub last_roam_task: u64,
    pub status: String,
    /// Bond level 0..=3 (mirrors `settings.bond_level`).
    pub bond_level: u8,
    /// Bond progress toward the next level.
    pub bond_xp: u8,
    /// Bonded from the world (not the legacy spawned default).
    pub adopted: bool,
    /// Roster uid of the active companion; empty for the legacy companion.
    pub uid: String,
    /// Bleed-out deadline while `Mode::Downed`.
    pub downed_until: u64,
    pub follow_state: FollowState,
    /// Last time the follower measurably closed on the player.
    pub last_progress_ms: u64,
    pub stuck_count: u8,
    pub last_pos: Vector3,
    pub veh_class: VehicleClass,
    pub veh_open_bed: bool,
    pub seat_kind: SeatKind,
    pub prompt: Option<PromptSpec>,
}

impl Default for PetState {
    fn default() -> Self {
        Self {
            ped: Ped::default(),
            blip: 0,
            mode: Mode::Dismissed,
            breed_idx: 0,
            name_idx: 0,
            last_feed: 0,
            last_pet: 0,
            last_need: 0,
            last_follow: 0,
            last_veh_try: 0,
            last_teleport: 0,
            far_since: 0,
            attack_since: 0,
            last_attack_task: 0,
            in_vehicle: false,
            carried: false,
            veh_hitch: false,
            veh_escort: false,
            veh_seat: -1,
            veh_attempts: 0,
            veh: Vehicle::default(),
            attack_target: Entity::default(),
            roam_center: Vector3::default(),
            last_roam_task: 0,
            status: String::new(),
            bond_level: 3,
            bond_xp: 0,
            adopted: false,
            uid: String::new(),
            downed_until: 0,
            follow_state: FollowState::Idle,
            last_progress_ms: 0,
            stuck_count: 0,
            last_pos: Vector3::default(),
            veh_class: VehicleClass::Other,
            veh_open_bed: false,
            seat_kind: SeatKind::Auto,
            prompt: None,
        }
    }
}

/// Global pet operation lock (`PetOp`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum PetOp {
    #[default]
    Idle,
    Spawning,
    Ready,
    Dismissing,
    /// Release transaction (design §2.3): farewell anim -> clear pet flags -> keep entity -> persist.
    Releasing,
    Cooldown,
}

/// `cp::SpawnKind`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SpawnKind {
    Pet,
    HumanTest,
}

/// `spawn_tick()` result.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SpawnTick {
    Error,
    Pending,
    Done(Ped),
}

/// `cp::Sniff`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Sniff {
    #[default]
    None,
    Searching,
    Going,
    Sniffing,
    Telling,
}

/// `cp::Bed`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Bed {
    #[default]
    None,
    Going,
    Asleep,
}

/// `cp::Fetch`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Fetch {
    #[default]
    None,
    Chase,
    Return,
}

/// `cp::Rise`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Rise {
    #[default]
    None,
    Follow,
    Come,
}

