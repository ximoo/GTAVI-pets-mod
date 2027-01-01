//! `natives.cpp` / `cp_natives.h`: typed wrappers around the game's script natives.
//!
//! The raw bridge (`nativeInit` / `nativePush64` / `nativeCall`) sits behind [`Host`], whose
//! methods default to quiet safe values so tests can drive every wrapper from a recording fake.
//! Natives that take an out-pointer are host hooks instead: the game writes through that pointer,
//! and a safe host owns the storage
//! for `get_ground_z_and_normal` and `remove_blip`).

use std::sync::atomic::{AtomicBool, Ordering};

use crate::pet::{Entity, Ped, Vector3, Vehicle};

// ---------------------------------------------------------------------------
// Native hashes (`cp_natives.h`)
// ---------------------------------------------------------------------------

pub const PLAYER_PED_ID: u64 = 0x6471F11FF69D8A77;
pub const GET_PLAYER_INDEX: u64 = 0x26A8372BB81C7A4F;
pub const GET_FRAME_COUNT: u64 = 0x030EFF3E882056A7;
pub const IS_PLAYER_FREE_AIMING: u64 = 0xB41E31626C906982;
pub const IS_PLAYER_FREE_AIMING_AT_ENTITY: u64 = 0x978EC2DA73983EE3;
pub const TASK_KNOCKED_OUT: u64 = 0xF5B6A5D706FBD80F;
pub const IS_PED_RAGDOLL: u64 = 0xA7E3A4AAB81B1688;
pub const GET_ENTITY_PLAYER_IS_FREE_AIMING_AT: u64 = 0xF47CF152597E83EE;
pub const GET_PLAYER_TARGET_ENTITY: u64 = 0x6637598F5199C222;
pub const DOES_ENTITY_EXIST: u64 = 0xD1F0E9882BD42914;
pub const GET_ENTITY_COORDS: u64 = 0x6C660BB25792A0F9;
pub const GET_ENTITY_HEADING: u64 = 0x91D0AAF83DCF226A;
pub const SET_ENTITY_AS_MISSION_ENTITY: u64 = 0xF7D1A79123E63D77;
pub const SET_ENTITY_INVINCIBLE: u64 = 0x3BD903475A3C78C9;
pub const DELETE_ENTITY: u64 = 0x42E65B68B32C7387;
pub const IS_ENTITY_DEAD: u64 = 0x18AFB44582A4E077;
pub const GET_OFFSET_FROM_ENTITY_IN_WORLD_COORDS: u64 = 0x4F1ED7B7E7660CD7;
pub const IS_PED_IN_ANY_VEHICLE: u64 = 0xE2DA35F466854298;
pub const GET_VEHICLE_PED_IS_USING: u64 = 0xE5D157829F6B52FE;
pub const SET_BLOCKING_OF_NON_TEMPORARY_EVENTS: u64 = 0x9268240B607556B2;
pub const SET_PED_RELATIONSHIP_GROUP_HASH: u64 = 0x7D62226D37F58B53;
pub const SET_PED_RELATIONSHIP_GROUP_DEFAULT_HASH: u64 = 0xAE786617524C0DF9;
pub const SET_RELATIONSHIP_BETWEEN_GROUPS: u64 = 0xC8A5C85240DA1476;
pub const GET_PED_RELATIONSHIP_GROUP_HASH: u64 = 0x9D26A0FB82422FB7;
pub const GET_PLAYER_GROUP: u64 = 0xCF9B81F4F8A39054;
pub const SET_PED_AS_GROUP_MEMBER: u64 = 0x9A24CE4A60CB7F01;
pub const REMOVE_PED_FROM_GROUP: u64 = 0x04EB943D128BFF80;
pub const SET_CAN_ATTACK_FRIENDLY: u64 = 0x600638A24C4E34CB;
pub const SET_PED_CAN_BE_TARGETTED_BY_PLAYER: u64 = 0x1F7C9589994A848D;
pub const SET_PED_CAN_BE_TARGETTED: u64 = 0x7FAEC5529C0A7083;
pub const IS_PED_IN_COMBAT: u64 = 0x9959D871B7A60E03;
pub const GET_CURRENT_TARGET_FOR_PED: u64 = 0x6BFF5F4A3299015D;
pub const GET_MELEE_TARGET_FOR_PED: u64 = 0xED6802C6E75C1611;
pub const IS_PED_RESPONDING_TO_THREAT: u64 = 0xBCC0D32988ADA440;
pub const SET_PED_OWNS_ANIMAL: u64 = 0xACC25696A15377DC;
pub const _CLEAR_PED_COMBAT_GROUP: u64 = 0x879D40B162C2AFA6;
pub const SET_PED_MOVE_RATE_OVERRIDE: u64 = 0x5AF5C62EF7A407F0;
pub const CLEAR_PED_TASKS: u64 = 0xE9500D321E10C3ED;
pub const CLEAR_PED_TASKS_IMMEDIATELY: u64 = 0x834CDF67555CB075;
pub const TASK_FOLLOW_TO_OFFSET_OF_ENTITY: u64 = 0xCA847381CFB51BD1;
pub const TASK_GO_TO_ENTITY: u64 = 0x14F2E77D95F8EDBA;
pub const TASK_STAND_STILL: u64 = 0x126CE6A66E641EC1;
pub const TASK_WANDER_IN_AREA: u64 = 0x5C5F0CEA1FABCB93;
pub const TASK_COMBAT_PED: u64 = 0xF8453B7B0E991B7B;
pub const TASK_COMBAT_ANIMAL_CHARGE_PED: u64 = 0x30660C9711C55BEB;
pub const TASK_ENTER_VEHICLE: u64 = 0xB92F63573DF1AF55;
pub const TASK_LEAVE_ANY_VEHICLE: u64 = 0xC090DDB8AFB2AB20;
pub const TASK_LEAVE_VEHICLE: u64 = 0x5B6F41FD2C24319E;
pub const SET_PED_INTO_VEHICLE: u64 = 0x61E3F9C208A4F29D;
pub const IS_VEHICLE_SEAT_FREE: u64 = 0x355B131B1FAD3E4E;
pub const IS_PED_IN_VEHICLE: u64 = 0xD86446245C11B5F8;
pub const GET_CLOSEST_PED: u64 = 0x58807E9B3CC54789;
pub const IS_ENTITY_A_PED: u64 = 0xD225B15A307E896E;
pub const GET_ENTITY_BONE_INDEX_BY_NAME: u64 = 0x3893EDB145357016;
pub const ATTACH_ENTITY_TO_ENTITY: u64 = 0x54F86920946442C7;
pub const DETACH_ENTITY: u64 = 0x4071352C9B321629;
pub const IS_ENTITY_ATTACHED: u64 = 0x40A63F48119529C5;
pub const FREEZE_ENTITY_POSITION: u64 = 0x294E68AB82610485;
pub const SET_ENTITY_COLLISION: u64 = 0xF6BAC47309907DF6;
pub const SET_ENTITY_COORDS: u64 = 0xF9F5FD94F97BC258;
pub const SET_ENTITY_COORDS_NO_OFFSET: u64 = 0x53E25C7ADC65CCAE;
pub const SET_ENTITY_HEADING: u64 = 0xBA3B9AE430D463F9;
pub const GET_PED_BONE_INDEX: u64 = 0x41A551CEC0BD72F7;
pub const GET_GROUND_Z_AND_NORMAL_FOR_3D_COORD: u64 = 0x9CE61954D5D63565;
pub const GET_SAFE_COORD_FOR_PED: u64 = 0x75BE663549E37178;
pub const REQUEST_ANIM_DICT: u64 = 0xCDE06B4B579D5D52;
pub const HAS_ANIM_DICT_LOADED: u64 = 0xFF64BF35D8009017;
pub const REMOVE_ANIM_DICT: u64 = 0xAC5CC2B9B89CEBAF;
pub const GET_HASH_KEY: u64 = 0x36D40BF6D8EA1B16;
pub const SET_PED_CAN_RAGDOLL: u64 = 0xA95AB1D54ED7C88F;
pub const GET_WORLD_POSITION_OF_ENTITY_BONE: u64 = 0xCB97E35A7D305AF1;
pub const GET_OFFSET_FROM_ENTITY_GIVEN_WORLD_COORDS: u64 = 0xD3651963B68394E5;
pub const SET_ENTITY_NO_COLLISION_ENTITY: u64 = 0x7DDC3C721FC840F9;
/// `ENTITY::_REMOVE_ALL_NO_COLLISION_ENTITIES` (build 1.0.2.1, VISE profile `0x03C10990`,
/// `profiles/natives.1.0.2.1.json`): clears the persistent pairs that
/// `set_no_collision_entity(.., false)` leaves on an entity.
pub const REMOVE_ALL_NO_COLLISION_ENTITIES: u64 = 0xFB9CDD3093F62E7C;
pub const APPLY_DAMAGE_TO_PED: u64 = 0x29C0E72B968EA831;
pub const SET_PED_COMBAT_ABILITY: u64 = 0xC94D0257389DD3F2;
pub const SET_PED_COMBAT_ATTRIBUTES: u64 = 0xF86A1FE660886B8C;
pub const GET_ENTITY_HEALTH: u64 = 0x158C3F087DC97878;
pub const SET_ENTITY_HEALTH: u64 = 0x742054EA53D89812;
pub const SET_AI_MELEE_WEAPON_DAMAGE_MODIFIER: u64 = 0x22BE8DAB99B9F212;
pub const BLIP_ADD_FOR_ENTITY: u64 = 0x2591839EDC08B3D0;
pub const REMOVE_BLIP: u64 = 0xB8555AB50D3C3625;
pub const VI_CREATE_PED_ASYNC: u64 = 0x84FAC91ED5FE7B56;
pub const VI_CREATE_PED_ASYNC_V2: u64 = 0x0565F19B487129C6;
pub const IS_MODEL_VALID: u64 = 0xF848F103C6D37271;
pub const IS_MODEL_IN_CDIMAGE: u64 = 0x8E930071290C4928;
pub const HAS_MODEL_LOADED: u64 = 0x622A2E49ED7C4747;
pub const REQUEST_MODEL: u64 = 0x9DB903CF05D701C5;
pub const SET_MODEL_AS_NO_LONGER_NEEDED: u64 = 0xD742B065B5269106;
pub const SET_ENTITY_VISIBLE: u64 = 0x37B27ED0E86B4B03;
pub const IS_ENTITY_VISIBLE: u64 = 0x805BFB3500369134;
pub const IS_ENTITY_VISIBLE_TO_SCRIPT: u64 = 0x1880CDE50DEC38DB;
pub const IS_ENTITY_ON_SCREEN: u64 = 0x272487E09EC3EA2A;
pub const GET_ENTITY_ALPHA: u64 = 0xB050D415E44AFE9D;
pub const RESET_ENTITY_ALPHA: u64 = 0xB88626548BB4610B;
pub const SET_ENTITY_ALPHA: u64 = 0xE2618458F20896D4;
pub const GET_ENTITY_MODEL: u64 = 0x6DEF2C9A2589560C;
pub const IS_PED_READY_TO_RENDER: u64 = 0x273014C35F437051;
pub const GET_NUMBER_OF_STREAMING_REQUESTS: u64 = 0x5E5F5D677AF55278;
pub const REQUEST_COLLISION_AT_COORD: u64 = 0x9D5FCC36F5C8DF0E;
pub const SET_PED_RANDOM_COMPONENT_VARIATION: u64 = 0x55B556B1A49A69CE;
pub const SET_PED_DEFAULT_COMPONENT_VARIATION: u64 = 0x2D1DB6A23A7663B3;
pub const REL_COMPANION: u32 = 0x880E50D5;
pub const REL_PLAYER: u32 = 0x6F0783F5;
pub const GET_ID_OF_THIS_THREAD: u64 = 0x9410969FAAADA3CB;
pub const MODEL_PLAYER_STORY000_00: u64 = 0x6B13B6B43F959856;
pub const MODEL_AMBIENT_MALEBODY: u64 = 0x64C136F030398043;
pub const MODEL_AMBIENT_FEMALEBODY: u64 = 0xC9888B65009B33B7;
pub const MODEL_CMP_CHOP_M_00: u64 = 0x61DC03E7FFBA9BC1;
pub const SET_ENTITY_CAN_BE_DAMAGED_BY_RELATIONSHIP_GROUP: u64 = 0x79B61FEAF10E504E;
pub const HAS_ENTITY_BEEN_DAMAGED_BY_ENTITY: u64 = 0xEEBC537984918413;
pub const IS_SCREEN_FADED_IN: u64 = 0x0430B50DC8065BD9;
pub const GET_IS_LOADING_SCREEN_ACTIVE: u64 = 0x6F9A64F38E2B40A7;
pub const GET_ENTITY_MAX_HEALTH: u64 = 0x92E8F3C3EA28A89F;
pub const TASK_GRAPPLE: u64 = 0x310515848865D005;
pub const GET_PED_COMBAT_ATTRIBUTE: u64 = 0x91D61B1C33D4DFA6;
pub const GET_PED_CONFIG_FLAG: u64 = 0x376D4AEC811ACEE7;
pub const GET_PED_COMBAT_MOVEMENT: u64 = 0x03514C0A2156DBED;
pub const GET_PED_COMBAT_RANGE: u64 = 0x2471D05F0626080D;
pub const GET_PED_INTERACTION_PERSONALITY: u64 = 0x4507736D2852C381;
pub const GET_RELATIONSHIP_BETWEEN_PEDS: u64 = 0xF1508EDE145A52C5;
pub const TASK_START_SCENARIO_IN_PLACE_HASH: u64 = 0xEDD6EAB0ADB4ABC9;
pub const IS_PED_USING_SCENARIO_HASH: u64 = 0xA837DD93CB2953EE;
pub const GET_EQUIPPED_OUTFIT_FOR_PED: u64 = 0xC876053467457493;
pub const REQUEST_OUTFIT_FROM_PED: u64 = 0x0D705C30D6E46F42;
/// `INVENTORY::_APPLY_INVENTORY_ITEM_TO_PED(ped, outfit request, false)`.
pub const APPLY_INVENTORY_ITEM_TO_PED: u64 = 0x33E80177B03DA5B6;
/// `MISC::_RELEASE_OUTFIT_REQUEST(request)`.
pub const RELEASE_OUTFIT: u64 = 0x73D9CF64D8561193;
/// `VISE::_REQUEST_MODEL_OUTFIT` ("VISEMOR1"), a VISE native: (model, outfit) -> the 12-byte
/// outfit request as a 16-byte "h" value in two cells, both zero when refused.
pub const VISE_REQUEST_MODEL_OUTFIT: u64 = 0x564953454D4F5231;
/// `MISC::_HAS_OUTFIT_REQUEST_LOADED(request)`.
pub const HAS_OUTFIT_REQUEST_LOADED: u64 = 0xFCB8DFE9665755DB;
pub const IS_WEAPON_VALID: u64 = 0xA30CCB4C6C838EE9;
pub const HAS_PED_GOT_WEAPON: u64 = 0x770BD74372134FD0;
pub const SET_CURRENT_PED_WEAPON: u64 = 0xAB6883F352096D4D;
pub const VI_GIVE_ITEM_TO_PED_ASYNC: u64 = 0xF6B90B9A3B4F8493;
pub const SET_PED_LEG_IK_MODE: u64 = 0x900601423C690A47;
pub const CREATE_SCENARIO_POINT_HASH_ATTACHED_TO_ENTITY: u64 = 0x658BF9B286B54EC8;
pub const DOES_SCENARIO_POINT_EXIST: u64 = 0x69186B2E7BEB8A53;
pub const GET_SCENARIO_POINT_COORDS: u64 = 0xDE9F8FD657BAD22C;
pub const DELETE_SCENARIO_POINT: u64 = 0xB0A5FD7C7E6B7201;
pub const TASK_USE_SCENARIO_POINT: u64 = 0xB4957DE3332519CD;
pub const SET_PED_SHOULD_PLAY_QUICK_SCENARIO_EXIT: u64 = 0x6D68EE83B9C7FCBD;
pub const SET_PED_SHOULD_PLAY_NORMAL_SCENARIO_EXIT: u64 = 0xB0D524675C56D663;
pub const GET_GAMEPLAY_CAM_ROT: u64 = 0xA7D6A859FDAD2D4A;
pub const TASK_BARK: u64 = 0xC94D0C0D7C403E07;
pub const TASK_TURN_PED_TO_FACE_ENTITY: u64 = 0xEEACAC53A52DC2BF;
pub const GET_PED_CURRENT_HELD_WEAPON: u64 = 0xA8FED2547BDA3A0F;
pub const GET_CURRENT_PED_WEAPON_ENTITY_INDEX: u64 = 0x650F4A03C4C6F56C;
pub const GET_WEAPONTYPE_GROUP: u64 = 0xAE6600DA1235EB35;
pub const GET_CLOSEST_OBJECT_OF_TYPE: u64 = 0xB6C9BC961EBC05DD;
pub const GET_ENTITY_FORWARD_VECTOR: u64 = 0xA44F6468DBED263F;
pub const TASK_GO_TO_COORD_ANY_MEANS: u64 = 0x8705C177A43BB734;
pub const IS_THIS_MODEL_A_BOAT: u64 = 0xA48BC4EA86630383;
pub const IS_PED_ON_VEHICLE: u64 = 0x8671A054988DD514;
pub const IS_PED_FATALLY_INJURED: u64 = 0xA912A57F27C6BAF8;
pub const IS_PED_IN_WRITHE: u64 = 0xD91829BF21492ADE;
pub const WAS_PED_KNOCKED_OUT: u64 = 0x153112DE9E89808C;
pub const IS_PED_CUFFED: u64 = 0x436EF97A8B1AA64C;
pub const GET_SCREEN_COORD_FROM_WORLD_COORD: u64 = 0x3374F13934AF2850;
pub const GET_PED_NEARBY_PEDS: u64 = 0x8173B594DC070A03;
pub const GET_IS_ANIMAL: u64 = 0x0BAB99D665EFF0E3;
pub const IS_PED_IN_MELEE_COMBAT: u64 = 0xE152AEA6B1DF64D3;
pub const GET_PED_IS_GRAPPLING: u64 = 0xEE449C98F1661C40;
pub const GET_PED_IS_BEING_GRAPPLED: u64 = 0x4A74FBEAC42030DA;
pub const GET_PED_GRAPPLE_STATE: u64 = 0x68E5597FDCEE0EA2;
pub const GET_PED_GRAPPLE_STYLE: u64 = 0xF0290C1C8AC4EA52;
pub const GET_PED_GRAPPLER: u64 = 0x9DD62CE82F48514A;
pub const GET_IS_TASK_ACTIVE: u64 = 0x3855BEAA4F89FCCE;

// Native ids `natives.cpp` used inline (comments name them in the C++).
const CREATE_VOLUME_BY_HASH: u64 = 0xE5062379AFDFDD05;
const CREATE_ITEMSET: u64 = 0xCCDFF9A55E50E9F7;
const GET_ENTITIES_IN_VOLUME: u64 = 0xD0BFF476779E8E5E;
const GET_INDEXED_ITEM_IN_ITEMSET: u64 = 0xF05489EDD8A5D1D3;
const GET_ENTITY_FROM_ITEM: u64 = 0x2B1050F111FB3F50;
const DESTROY_ITEMSET: u64 = 0xEFAB646D8ED43960;
const DELETE_VOLUME: u64 = 0xA3B9C5ACBC079810;
const STOP_PED_SPEAKING: u64 = 0xAADF1C2C629B28BF;
const IS_ANY_SPEECH_PLAYING: u64 = 0xA05C61368D6F8DCA;
const STOP_CURRENT_PLAYING_SPEECH: u64 = 0x907E26F2862D0F19;
const STOP_CURRENT_PLAYING_AMBIENT_SPEECH: u64 = 0x90F124F047413F35;
const GET_LAST_PLAYED_SPEECH_FOR_PED: u64 = 0x897996699400483D;
const GET_INTERIOR_FROM_ENTITY: u64 = 0xA89B909E4BE89767;

// ---------------------------------------------------------------------------
// Raw bridge and helpers
// ---------------------------------------------------------------------------

/// Result cells of one `nativeCall()` (16 bytes: `r[0]`, `r[1]`; `g_ret` in `cp_platform.cpp`).
pub type NativeRet = [u64; 2];

/// The raw native bridge. Every method has a no-op / safe default.
pub trait Host {
    /// `nativeInit(id)`.
    fn native_init(&mut self, _id: u64) {}
    /// `nativePush64(cell)`.
    fn native_push64(&mut self, _cell: u64) {}
    /// `nativeCall()`: the two result cells (zeroed by default).
    fn native_call(&mut self) -> NativeRet {
        [0; 2]
    }
    /// `nativeExists(id) != 0`.
    fn native_exists(&mut self, _id: u64) -> bool {
        true
    }
    /// `native_last_fault()`: 0 = the last call ran cleanly.
    fn native_last_fault(&mut self) -> u32 {
        0
    }

    // --- out-pointer natives: the host owns the storage the game writes through ---------------

    /// `DELETE_ENTITY(&e)`.
    fn delete_entity_handle(&mut self, _e: &mut Entity) {}
    /// `REMOVE_BLIP(&blip)`.
    fn remove_blip(&mut self, _blip: &mut i32) {}
    /// `DELETE_SCENARIO_POINT(&point)`.
    fn delete_scenario_point_handle(&mut self, _point: &mut Entity) {}
    /// `TASK_GRAPPLE(block)`: true when the call ran cleanly.
    fn task_grapple_block(&mut self, _block: &mut [u8; K_GRAPPLE_BLOCK]) -> bool {
        false
    }
    /// `GET_GROUND_Z_AND_NORMAL_FOR_3D_COORD(pos, &z, &normal)`.
    fn get_ground_z_and_normal(&mut self, _pos: Vector3) -> (bool, f32, Vector3) {
        (false, 0.0, Vector3::default())
    }
    /// `GET_SAFE_COORD_FOR_PED(coords, on_ground, &pos, flags)`.
    fn get_safe_coord_for_ped(&mut self, _coords: Vector3, _on_ground: bool, _flags: i32) -> (bool, Vector3) {
        (false, Vector3::default())
    }
    /// `GET_ENTITY_PLAYER_IS_FREE_AIMING_AT(player, &out)`.
    fn get_entity_player_is_free_aiming_at(&mut self, _player: i32) -> (bool, Entity) {
        (false, Entity::default())
    }
    /// `GET_PLAYER_TARGET_ENTITY(player, &out)`.
    fn get_player_target_entity(&mut self, _player: i32) -> (bool, Entity) {
        (false, Entity::default())
    }
    /// `GET_SCREEN_COORD_FROM_WORLD_COORD(at, &x, &y)`.
    fn get_screen_coord_from_world_coord(&mut self, _at: Vector3) -> (bool, f32, f32) {
        (false, 0.0, 0.0)
    }
    /// `GET_PED_NEARBY_PEDS`: the list object bytes, or None when there is no list / it faulted.
    fn get_ped_nearby_peds(&mut self, _p: Ped) -> Option<Vec<u8>> {
        None
    }
    /// `GET_CLOSEST_PED(pos, radius, true, true, &out, 0, 0, 0, 0)`.
    fn get_closest_ped(&mut self, _pos: Vector3, _radius: f32) -> (bool, Ped) {
        (false, Ped::default())
    }
}

pub fn push_entity(c: &mut Vec<u64>, e: Entity) {
    c.push(e.a);
    c.push(e.b);
}

pub fn push_vec3(c: &mut Vec<u64>, v: Vector3) {
    let lo = v.x.to_bits() as u64 | ((v.y.to_bits() as u64) << 32);
    let hi = v.z.to_bits() as u64;
    c.push(lo);
    c.push(hi);
}

pub fn push_bool(c: &mut Vec<u64>, v: bool) {
    c.push(if v { 1 } else { 0 });
}

pub fn push_i32(c: &mut Vec<u64>, v: i32) {
    c.push(v as u32 as u64);
}

pub fn push_u32(c: &mut Vec<u64>, v: u32) {
    c.push(v as u64);
}

pub fn push_f32(c: &mut Vec<u64>, v: f32) {
    c.push(v.to_bits() as u64);
}

pub fn push_ptr(c: &mut Vec<u64>, p: *const std::ffi::c_void) {
    c.push(p as usize as u64);
}

pub fn ret_entity(r: NativeRet) -> Entity {
    Entity::new(r[0], r[1])
}

pub fn ret_vec3(r: NativeRet) -> Vector3 {
    Vector3::make(
        f32::from_bits(r[0] as u32),
        f32::from_bits((r[0] >> 32) as u32),
        f32::from_bits(r[1] as u32),
    )
}

pub fn ret_bool(r: NativeRet) -> bool {
    (r[0] & 0xFF) != 0
}

pub fn ret_f32(r: NativeRet) -> f32 {
    f32::from_bits(r[0] as u32)
}

pub fn ret_i32(r: NativeRet) -> i32 {
    r[0] as u32 as i32
}

/// `nativeInit(id)` → every cell → `nativeCall()` (the C++ `buf` push loop).
fn invoke(host: &mut dyn Host, id: u64, cells: &[u64]) -> NativeRet {
    host.native_init(id);
    for &c in cells {
        host.native_push64(c);
    }
    host.native_call()
}

fn invoke1(host: &mut dyn Host, id: u64, a: u64) -> NativeRet {
    invoke(host, id, &[a])
}

fn invoke2(host: &mut dyn Host, id: u64, a: u64, b: u64) -> NativeRet {
    invoke(host, id, &[a, b])
}

// ---------------------------------------------------------------------------
// Player / entity / world queries
// ---------------------------------------------------------------------------

pub fn player_ped(host: &mut dyn Host) -> Ped {
    ret_entity(invoke(host, PLAYER_PED_ID, &[]))
}

pub fn player_index(host: &mut dyn Host) -> i32 {
    ret_i32(invoke(host, GET_PLAYER_INDEX, &[]))
}

pub fn in_game(host: &mut dyn Host) -> bool {
    if ret_bool(invoke(host, GET_IS_LOADING_SCREEN_ACTIVE, &[])) {
        return false;
    }
    ret_bool(invoke(host, IS_SCREEN_FADED_IN, &[]))
}

pub fn set_damage_from_group(host: &mut dyn Host, e: Entity, can: bool, group: u32) {
    let mut c = Vec::new();
    push_entity(&mut c, e);
    push_bool(&mut c, can);
    push_u32(&mut c, group);
    invoke(host, SET_ENTITY_CAN_BE_DAMAGED_BY_RELATIONSHIP_GROUP, &c);
}

pub fn damaged_by(host: &mut dyn Host, e: Entity, by: Entity) -> bool {
    let mut c = Vec::new();
    push_entity(&mut c, e);
    push_entity(&mut c, by);
    push_bool(&mut c, true);
    push_bool(&mut c, true);
    ret_bool(invoke(host, HAS_ENTITY_BEEN_DAMAGED_BY_ENTITY, &c))
}

/// Objects within `radius` of `at` (at most 256), through a sphere volume and an item set, both
/// freed again. None when the game would not make the volume.
pub fn objects_near(host: &mut dyn Host, at: Vector3, radius: f32) -> Option<Vec<Entity>> {
    let mut c = Vec::new();
    push_u32(&mut c, 0xE63A0D71); // joaat("volsphere")
    push_vec3(&mut c, at);
    push_vec3(&mut c, Vector3::make(0.0, 0.0, 0.0));
    push_vec3(&mut c, Vector3::make(radius, radius, radius));
    let vol = invoke(host, CREATE_VOLUME_BY_HASH, &c)[0] as u32 as u64;
    if host.native_last_fault() != 0 || vol == 0 || vol == 0xFFFF_FFFF {
        return None;
    }
    let set = invoke1(host, CREATE_ITEMSET, 1)[0] as u32 as u64;
    let mut out = Vec::new();
    if set != 0 {
        host.native_init(GET_ENTITIES_IN_VOLUME);
        for v in [vol, set, 3] {
            host.native_push64(v);
        }
        let n = if host.native_last_fault() != 0 { 0 } else { ret_i32(host.native_call()) };
        let limit = n.min(256);
        for i in 0..limit {
            if host.native_last_fault() != 0 {
                break;
            }
            let item = invoke2(host, GET_INDEXED_ITEM_IN_ITEMSET, i as u64, set)[0] as u32 as u64;
            if item == 0 {
                continue;
            }
            let e = ret_entity(invoke1(host, GET_ENTITY_FROM_ITEM, item));
            if e.valid() {
                out.push(e);
            }
        }
        invoke1(host, DESTROY_ITEMSET, set);
    }
    invoke1(host, DELETE_VOLUME, vol);
    Some(out)
}

pub fn does_exist(host: &mut dyn Host, e: Entity) -> bool {
    ret_bool(invoke2(host, DOES_ENTITY_EXIST, e.a, e.b))
}

pub fn is_dead(host: &mut dyn Host, e: Entity) -> bool {
    ret_bool(invoke2(host, IS_ENTITY_DEAD, e.a, e.b))
}

pub fn coords(host: &mut dyn Host, e: Entity) -> Vector3 {
    let mut c = Vec::new();
    push_entity(&mut c, e);
    push_bool(&mut c, true);
    ret_vec3(invoke(host, GET_ENTITY_COORDS, &c))
}

pub fn heading(host: &mut dyn Host, e: Entity) -> f32 {
    ret_f32(invoke2(host, GET_ENTITY_HEADING, e.a, e.b))
}

pub fn offset_from(host: &mut dyn Host, e: Entity, off: Vector3) -> Vector3 {
    let mut c = Vec::new();
    push_entity(&mut c, e);
    push_vec3(&mut c, off);
    ret_vec3(invoke(host, GET_OFFSET_FROM_ENTITY_IN_WORLD_COORDS, &c))
}

pub fn set_mission(host: &mut dyn Host, e: Entity) {
    let mut c = Vec::new();
    push_entity(&mut c, e);
    push_bool(&mut c, true);
    push_bool(&mut c, true);
    invoke(host, SET_ENTITY_AS_MISSION_ENTITY, &c);
}

pub fn set_invincible(host: &mut dyn Host, e: Entity, on: bool) {
    let mut c = Vec::new();
    push_entity(&mut c, e);
    push_bool(&mut c, on);
    invoke(host, SET_ENTITY_INVINCIBLE, &c);
}

pub fn delete_entity(host: &mut dyn Host, e: &mut Entity) {
    if !e.valid() {
        return;
    }
    host.delete_entity_handle(e);
    *e = Entity::default();
}

pub fn delete_ped(host: &mut dyn Host, e: &mut Entity) {
    if !e.valid() {
        return;
    }
    set_mission(host, *e);
    delete_entity(host, e);
}

pub fn in_any_vehicle(host: &mut dyn Host, p: Ped) -> bool {
    let mut c = Vec::new();
    push_entity(&mut c, p);
    push_bool(&mut c, false);
    push_bool(&mut c, false);
    push_bool(&mut c, false);
    ret_bool(invoke(host, IS_PED_IN_ANY_VEHICLE, &c))
}

pub fn vehicle_using(host: &mut dyn Host, p: Ped) -> Vehicle {
    let mut c = Vec::new();
    push_entity(&mut c, p);
    push_bool(&mut c, false);
    ret_entity(invoke(host, GET_VEHICLE_PED_IS_USING, &c))
}

pub fn set_blocking(host: &mut dyn Host, p: Ped, on: bool) {
    let mut c = Vec::new();
    push_entity(&mut c, p);
    push_bool(&mut c, on);
    invoke(host, SET_BLOCKING_OF_NON_TEMPORARY_EVENTS, &c);
}

pub fn set_rel_group(host: &mut dyn Host, p: Ped, g: u32) {
    let mut c = Vec::new();
    push_entity(&mut c, p);
    push_u32(&mut c, g);
    invoke(host, SET_PED_RELATIONSHIP_GROUP_HASH, &c);
}

pub fn set_rel_group_default(host: &mut dyn Host, p: Ped, g: u32) {
    let mut c = Vec::new();
    push_entity(&mut c, p);
    push_u32(&mut c, g);
    invoke(host, SET_PED_RELATIONSHIP_GROUP_DEFAULT_HASH, &c);
}

pub fn get_rel_group(host: &mut dyn Host, p: Ped) -> u32 {
    invoke2(host, GET_PED_RELATIONSHIP_GROUP_HASH, p.a, p.b)[0] as u32
}

pub fn set_rel_between(host: &mut dyn Host, rel: i32, a: u32, b: u32) {
    let mut c = Vec::new();
    push_i32(&mut c, rel);
    push_u32(&mut c, a);
    push_u32(&mut c, b);
    invoke(host, SET_RELATIONSHIP_BETWEEN_GROUPS, &c);
}

pub fn get_player_group(host: &mut dyn Host, player: i32) -> i32 {
    let mut c = Vec::new();
    push_i32(&mut c, player);
    ret_i32(invoke(host, GET_PLAYER_GROUP, &c))
}

pub fn set_ped_as_group_member(host: &mut dyn Host, p: Ped, group: i32) {
    let mut c = Vec::new();
    push_entity(&mut c, p);
    push_i32(&mut c, group);
    invoke(host, SET_PED_AS_GROUP_MEMBER, &c);
}

pub fn remove_ped_from_group(host: &mut dyn Host, p: Ped) {
    invoke2(host, REMOVE_PED_FROM_GROUP, p.a, p.b);
}

pub fn set_can_attack_friendly(host: &mut dyn Host, p: Ped, can: bool, p2: bool) {
    let mut c = Vec::new();
    push_entity(&mut c, p);
    push_bool(&mut c, can);
    push_bool(&mut c, p2);
    invoke(host, SET_CAN_ATTACK_FRIENDLY, &c);
}

pub fn set_ped_can_be_targetted_by_player(host: &mut dyn Host, p: Ped, player: i32, on: bool) {
    let mut c = Vec::new();
    push_entity(&mut c, p);
    push_i32(&mut c, player);
    push_bool(&mut c, on);
    invoke(host, SET_PED_CAN_BE_TARGETTED_BY_PLAYER, &c);
}

pub fn set_ped_can_be_targetted(host: &mut dyn Host, p: Ped, on: bool) {
    let mut c = Vec::new();
    push_entity(&mut c, p);
    push_bool(&mut c, on);
    invoke(host, SET_PED_CAN_BE_TARGETTED, &c);
}

pub fn is_ped_in_combat(host: &mut dyn Host, p: Ped, target: Ped) -> bool {
    let mut c = Vec::new();
    push_entity(&mut c, p);
    push_entity(&mut c, target);
    ret_bool(invoke(host, IS_PED_IN_COMBAT, &c))
}

// Both target natives: never on a ped without running AI, and never again after one fault.
static TARGET_NATIVES_OFF: AtomicBool = AtomicBool::new(false);

fn target_native(host: &mut dyn Host, native: u64, p: Ped) -> Entity {
    if TARGET_NATIVES_OFF.load(Ordering::Relaxed) || !ped_simulated(host, p) {
        return Entity::default();
    }
    let e = ret_entity(invoke2(host, native, p.a, p.b));
    if host.native_last_fault() != 0 {
        TARGET_NATIVES_OFF.store(true, Ordering::Relaxed);
        return Entity::default();
    }
    e
}

pub fn get_current_target_for_ped(host: &mut dyn Host, p: Ped) -> Entity {
    target_native(host, GET_CURRENT_TARGET_FOR_PED, p)
}

pub fn get_melee_target_for_ped(host: &mut dyn Host, p: Ped) -> Ped {
    target_native(host, GET_MELEE_TARGET_FOR_PED, p)
}

pub fn is_ped_responding_to_threat(host: &mut dyn Host, p: Ped) -> bool {
    ret_bool(invoke2(host, IS_PED_RESPONDING_TO_THREAT, p.a, p.b))
}

pub fn set_ped_owns_animal(host: &mut dyn Host, owner: Ped, animal: Ped, p2: i32) {
    let mut c = Vec::new();
    push_entity(&mut c, owner);
    push_entity(&mut c, animal);
    push_i32(&mut c, p2);
    invoke(host, SET_PED_OWNS_ANIMAL, &c);
}

pub fn clear_ped_combat_group(host: &mut dyn Host, p: Ped) {
    invoke2(host, _CLEAR_PED_COMBAT_GROUP, p.a, p.b);
}

pub fn set_move_rate(host: &mut dyn Host, p: Ped, r: f32) {
    let mut c = Vec::new();
    push_entity(&mut c, p);
    push_f32(&mut c, r);
    invoke(host, SET_PED_MOVE_RATE_OVERRIDE, &c);
}

pub fn clear_tasks(host: &mut dyn Host, p: Ped, immediate: bool) {
    let mut c = Vec::new();
    push_entity(&mut c, p);
    push_bool(&mut c, true);
    push_bool(&mut c, true);
    let id = if immediate { CLEAR_PED_TASKS_IMMEDIATELY } else { CLEAR_PED_TASKS };
    invoke(host, id, &c);
}

pub fn task_follow(host: &mut dyn Host, p: Ped, t: Entity) {
    let mut c = Vec::new();
    push_entity(&mut c, p);
    push_entity(&mut c, t);
    push_vec3(&mut c, Vector3::make(-0.6, -1.8, 0.0));
    push_f32(&mut c, 2.0);
    push_i32(&mut c, -1);
    push_f32(&mut c, 1.5);
    push_bool(&mut c, true);
    push_bool(&mut c, false);
    push_bool(&mut c, false);
    push_bool(&mut c, false);
    push_bool(&mut c, false);
    invoke(host, TASK_FOLLOW_TO_OFFSET_OF_ENTITY, &c);
}

pub fn task_go_to(host: &mut dyn Host, p: Ped, t: Entity) {
    let mut c = Vec::new();
    push_entity(&mut c, p);
    push_entity(&mut c, t);
    push_i32(&mut c, -1);
    push_f32(&mut c, 1.5);
    push_f32(&mut c, 2.0);
    invoke(host, TASK_GO_TO_ENTITY, &c);
}

pub fn task_go_to_entity(host: &mut dyn Host, p: Ped, t: Entity, stop_at: f32, speed: f32) {
    let mut c = Vec::new();
    push_entity(&mut c, p);
    push_entity(&mut c, t);
    push_i32(&mut c, -1);
    push_f32(&mut c, stop_at);
    push_f32(&mut c, speed);
    invoke(host, TASK_GO_TO_ENTITY, &c);
}

pub fn task_stand(host: &mut dyn Host, p: Ped, ms: i32) {
    let mut c = Vec::new();
    push_entity(&mut c, p);
    push_i32(&mut c, ms);
    invoke(host, TASK_STAND_STILL, &c);
}

pub fn task_wander_in_area(
    host: &mut dyn Host,
    p: Ped,
    center: Vector3,
    radius: f32,
    min_len: f32,
    wait_s: f32,
) {
    let mut c = Vec::new();
    push_entity(&mut c, p);
    push_vec3(&mut c, center);
    push_f32(&mut c, radius);
    push_f32(&mut c, min_len);
    push_f32(&mut c, wait_s);
    push_bool(&mut c, false);
    invoke(host, TASK_WANDER_IN_AREA, &c);
}

pub fn task_combat(host: &mut dyn Host, p: Ped, t: Entity, animal: bool) {
    let mut c = Vec::new();
    push_entity(&mut c, p);
    push_entity(&mut c, t);
    if animal {
        push_i32(&mut c, 0);
        push_bool(&mut c, true);
        invoke(host, TASK_COMBAT_ANIMAL_CHARGE_PED, &c);
    } else {
        // Script-common: combatFlags=1, threatResponseFlags=1, duration=-1, p5=0
        push_i32(&mut c, 1);
        push_i32(&mut c, 1);
        push_i32(&mut c, -1);
        push_i32(&mut c, 0);
        invoke(host, TASK_COMBAT_PED, &c);
    }
}

pub fn task_enter_veh(host: &mut dyn Host, p: Ped, v: Vehicle, seat: i32) {
    let mut c = Vec::new();
    push_entity(&mut c, p);
    push_entity(&mut c, v);
    push_i32(&mut c, -1);
    push_i32(&mut c, seat);
    push_f32(&mut c, 2.0);
    push_i32(&mut c, 1);
    invoke(host, TASK_ENTER_VEHICLE, &c);
}

pub fn task_leave_any(host: &mut dyn Host, p: Ped) {
    let mut c = Vec::new();
    push_entity(&mut c, p);
    push_i32(&mut c, 0);
    push_i32(&mut c, 0);
    invoke(host, TASK_LEAVE_ANY_VEHICLE, &c);
}

pub fn seat_free(host: &mut dyn Host, v: Vehicle, seat: i32) -> bool {
    let mut c = Vec::new();
    push_entity(&mut c, v);
    push_i32(&mut c, seat);
    ret_bool(invoke(host, IS_VEHICLE_SEAT_FREE, &c))
}

pub fn free_aiming(host: &mut dyn Host, player: i32) -> bool {
    let mut c = Vec::new();
    push_i32(&mut c, player);
    ret_bool(invoke(host, IS_PLAYER_FREE_AIMING, &c))
}

pub fn task_knocked_out(host: &mut dyn Host, p: Ped, permanently: bool) {
    let mut c = Vec::new();
    push_entity(&mut c, p);
    push_i32(&mut c, 0); // duration; type unsure (int vs float): rely on permanently + CLEAR_PED_TASKS
    push_bool(&mut c, permanently);
    invoke(host, TASK_KNOCKED_OUT, &c);
}

pub fn is_ragdoll(host: &mut dyn Host, p: Ped) -> bool {
    ret_bool(invoke2(host, IS_PED_RAGDOLL, p.a, p.b))
}

pub fn call_entity_raw(host: &mut dyn Host, native: u64, e: Entity) -> u64 {
    invoke2(host, native, e.a, e.b)[0]
}

pub fn call_entity_entity(host: &mut dyn Host, native: u64, e: Entity) -> Entity {
    ret_entity(invoke2(host, native, e.a, e.b))
}

/// `GET_PED_NEARBY_PEDS` list object layout (see `cp_natives.h`): +0x08 count, +0x0c capacity,
/// +0x10 entry size (16), +0x28 entries. `Err` carries `[count, capacity, stride]`.
pub const K_NEARBY_ENTRY_SIZE: u32 = 16;
pub const K_NEARBY_MAX_CAPACITY: u32 = 4096;

pub fn decode_ped_list(bytes: &[u8]) -> Result<Vec<Entity>, [u32; 3]> {
    let word = |off: usize| -> u32 {
        match bytes.get(off..off + 4) {
            Some(b) => u32::from_le_bytes([b[0], b[1], b[2], b[3]]),
            None => 0,
        }
    };
    let count = word(0x08);
    let capacity = word(0x0C);
    let stride = word(0x10);
    if stride != K_NEARBY_ENTRY_SIZE || count > capacity || capacity > K_NEARBY_MAX_CAPACITY {
        return Err([count, capacity, stride]);
    }
    let need = 0x28usize.saturating_add(count as usize * K_NEARBY_ENTRY_SIZE as usize);
    if bytes.len() < need {
        return Err([count, capacity, stride]);
    }
    let mut v = Vec::with_capacity(count as usize);
    for i in 0..count as usize {
        let o = 0x28 + i * 16;
        let a = u64::from_le_bytes([
            bytes[o],
            bytes[o + 1],
            bytes[o + 2],
            bytes[o + 3],
            bytes[o + 4],
            bytes[o + 5],
            bytes[o + 6],
            bytes[o + 7],
        ]);
        let b = u64::from_le_bytes([
            bytes[o + 8],
            bytes[o + 9],
            bytes[o + 10],
            bytes[o + 11],
            bytes[o + 12],
            bytes[o + 13],
            bytes[o + 14],
            bytes[o + 15],
        ]);
        v.push(Entity::new(a, b));
    }
    Ok(v)
}

static NEARBY_OFF: AtomicBool = AtomicBool::new(false);

pub fn nearby_peds(host: &mut dyn Host, p: Ped) -> Vec<Entity> {
    if NEARBY_OFF.load(Ordering::Relaxed) || !does_exist(host, p) {
        return Vec::new();
    }
    let list = host.get_ped_nearby_peds(p);
    if host.native_last_fault() != 0 || list.is_none() {
        if host.native_last_fault() != 0 {
            NEARBY_OFF.store(true, Ordering::Relaxed);
        }
        return Vec::new();
    }
    match decode_ped_list(list.as_deref().unwrap_or(&[])) {
        Ok(v) => v,
        Err([count, capacity, stride]) => {
            NEARBY_OFF.store(true, Ordering::Relaxed);
            crate::log(&format!(
                "natives: nearby list has an unknown layout (count={count} capacity={capacity} stride={stride}) - not used"
            ));
            Vec::new()
        }
    }
}

pub fn relationship(host: &mut dyn Host, a: Ped, b: Ped) -> Option<u32> {
    let mut c = Vec::new();
    push_entity(&mut c, a);
    push_entity(&mut c, b);
    let r = invoke(host, GET_RELATIONSHIP_BETWEEN_PEDS, &c)[0] as u32;
    if host.native_last_fault() == 0 {
        Some(r)
    } else {
        None
    }
}

pub fn screen_pos(host: &mut dyn Host, at: Vector3) -> Option<(f32, f32)> {
    let (ok, x, y) = host.get_screen_coord_from_world_coord(at);
    if !ok || host.native_last_fault() != 0 {
        return None;
    }
    if x > 0.0 && x < 1.0 && y > 0.0 && y < 1.0 {
        Some((x, y))
    } else {
        None
    }
}

pub fn entity_int_bool(host: &mut dyn Host, native: u64, e: Entity, i: i32) -> bool {
    let mut c = Vec::new();
    push_entity(&mut c, e);
    push_i32(&mut c, i);
    ret_bool(invoke(host, native, &c))
}

pub fn is_task_active(host: &mut dyn Host, p: Ped, task: i32) -> bool {
    entity_int_bool(host, GET_IS_TASK_ACTIVE, p, task)
}

pub fn get_entity_max_health(host: &mut dyn Host, e: Entity) -> i32 {
    let mut c = Vec::new();
    push_entity(&mut c, e);
    push_bool(&mut c, false);
    ret_i32(invoke(host, GET_ENTITY_MAX_HEALTH, &c))
}

pub const K_GRAPPLE_BLOCK: usize = 0x100;

/// The `TASK_GRAPPLE` block (`cp_natives.h`): ped at 0x00, target at 0x10, the rest zeroed.
pub fn grapple_block(p: Ped, target: Ped) -> [u8; K_GRAPPLE_BLOCK] {
    let mut block = [0u8; K_GRAPPLE_BLOCK];
    block[0..8].copy_from_slice(&p.a.to_le_bytes());
    block[8..16].copy_from_slice(&p.b.to_le_bytes());
    block[16..24].copy_from_slice(&target.a.to_le_bytes());
    block[24..32].copy_from_slice(&target.b.to_le_bytes());
    block
}

static GRAPPLE_OFF: AtomicBool = AtomicBool::new(false);

pub fn task_grapple(host: &mut dyn Host, p: Ped, target: Ped) -> bool {
    if GRAPPLE_OFF.load(Ordering::Relaxed)
        || !does_exist(host, p)
        || !does_exist(host, target)
        || !ped_simulated(host, p)
        || !ped_simulated(host, target)
    {
        return false;
    }
    let mut block = grapple_block(p, target);
    let ok = host.task_grapple_block(&mut block);
    if !ok {
        GRAPPLE_OFF.store(true, Ordering::Relaxed);
    }
    ok
}

pub fn start_scenario(host: &mut dyn Host, p: Ped, scenario: u32) {
    let mut c = Vec::new();
    push_entity(&mut c, p);
    push_u32(&mut c, scenario);
    push_i32(&mut c, -1); // until told otherwise
    push_bool(&mut c, true); // with the enter animation
    push_u32(&mut c, 0); // conditional animation: the game picks
    push_f32(&mut c, -1.0); // heading: as it is
    push_bool(&mut c, false);
    invoke(host, TASK_START_SCENARIO_IN_PLACE_HASH, &c);
}

pub fn using_scenario(host: &mut dyn Host, p: Ped, scenario: u32) -> bool {
    let mut c = Vec::new();
    push_entity(&mut c, p);
    push_u32(&mut c, scenario);
    ret_bool(invoke(host, IS_PED_USING_SCENARIO_HASH, &c))
}

pub fn equipped_look(host: &mut dyn Host, p: Ped) -> u32 {
    call_entity_raw(host, GET_EQUIPPED_OUTFIT_FOR_PED, p) as u32
}

pub fn weapon_valid(host: &mut dyn Host, weapon: u32) -> bool {
    ret_bool(invoke1(host, IS_WEAPON_VALID, weapon as u64))
}

pub fn has_weapon(host: &mut dyn Host, p: Ped, weapon: u32) -> bool {
    ret_bool(invoke(
        host,
        HAS_PED_GOT_WEAPON,
        &[p.a, p.b, weapon as u64, 0xFFFFFFFF, 0],
    ))
}

pub fn equip_weapon(host: &mut dyn Host, p: Ped, weapon: u32) {
    invoke(
        host,
        SET_CURRENT_PED_WEAPON,
        &[p.a, p.b, weapon as u64, 1, 0, 0, 0, 4],
    );
}

pub fn set_leg_ik(host: &mut dyn Host, p: Ped, mode: i32) {
    let mut c = Vec::new();
    push_entity(&mut c, p);
    push_i32(&mut c, mode);
    invoke(host, SET_PED_LEG_IK_MODE, &c);
}

pub fn create_scenario_point_on(host: &mut dyn Host, on: Entity, scenario: u32, at: Vector3, heading: f32) -> Entity {
    let mut c = Vec::new();
    push_entity(&mut c, on);
    push_entity(&mut c, Entity::default()); // any free id
    push_u32(&mut c, scenario);
    push_vec3(&mut c, at);
    push_f32(&mut c, heading);
    push_i32(&mut c, 0); // not read
    push_f32(&mut c, 0.0); // radius: the scenario's own
    push_bool(&mut c, true);
    let e = ret_entity(invoke(host, CREATE_SCENARIO_POINT_HASH_ATTACHED_TO_ENTITY, &c));
    if host.native_last_fault() == 0 {
        e
    } else {
        Entity::default()
    }
}

pub fn scenario_point_exists(host: &mut dyn Host, point: Entity) -> bool {
    (call_entity_raw(host, DOES_SCENARIO_POINT_EXIST, point) & 0xFF) != 0
}

pub fn scenario_point_coords(host: &mut dyn Host, point: Entity) -> Vector3 {
    let mut c = Vec::new();
    push_entity(&mut c, point);
    push_bool(&mut c, true); // in the world, not in the space of what it is attached to
    ret_vec3(invoke(host, GET_SCENARIO_POINT_COORDS, &c))
}

pub fn delete_scenario_point(host: &mut dyn Host, point: Entity) {
    let mut point = point;
    host.delete_scenario_point_handle(&mut point);
}

pub fn use_scenario_point(host: &mut dyn Host, p: Ped, point: Entity) {
    let mut c = Vec::new();
    push_entity(&mut c, p);
    push_entity(&mut c, point);
    push_u32(&mut c, 0); // conditional animation: the game picks
    push_i32(&mut c, -1); // until told otherwise
    push_bool(&mut c, true);
    push_bool(&mut c, true); // be there at once
    push_u32(&mut c, 0);
    push_bool(&mut c, false);
    push_f32(&mut c, -1.0);
    push_bool(&mut c, false);
    push_bool(&mut c, false);
    invoke(host, TASK_USE_SCENARIO_POINT, &c);
}

pub fn leave_scenario_to(host: &mut dyn Host, p: Ped, towards: Vector3) -> bool {
    let mut c = Vec::new();
    push_entity(&mut c, p);
    push_vec3(&mut c, towards);
    push_i32(&mut c, 0);
    ret_bool(invoke(host, SET_PED_SHOULD_PLAY_QUICK_SCENARIO_EXIT, &c))
}

pub fn leave_scenario(host: &mut dyn Host, p: Ped) {
    call_entity_raw(host, SET_PED_SHOULD_PLAY_NORMAL_SCENARIO_EXIT, p);
}

pub fn camera_heading(host: &mut dyn Host) -> f32 {
    let r = ret_vec3(invoke1(host, GET_GAMEPLAY_CAM_ROT, 2)); // the usual rotation order
    if host.native_last_fault() == 0 {
        r.z
    } else {
        let p = player_ped(host);
        heading(host, p)
    }
}

pub fn task_bark(host: &mut dyn Host, p: Ped, at: Entity) {
    let mut c = Vec::new();
    push_entity(&mut c, p);
    push_entity(&mut c, at);
    push_bool(&mut c, false);
    invoke(host, TASK_BARK, &c);
}

pub fn stop_speaking(host: &mut dyn Host, p: Ped, stop: bool) {
    let mut c = Vec::new();
    push_entity(&mut c, p);
    push_bool(&mut c, stop);
    invoke(host, STOP_PED_SPEAKING, &c);
}

pub fn speech_playing(host: &mut dyn Host, p: Ped) -> bool {
    ret_bool(invoke2(host, IS_ANY_SPEECH_PLAYING, p.a, p.b))
}

pub fn stop_speech(host: &mut dyn Host, p: Ped) {
    for id in [STOP_CURRENT_PLAYING_SPEECH, STOP_CURRENT_PLAYING_AMBIENT_SPEECH] {
        let mut c = Vec::new();
        push_entity(&mut c, p);
        push_u32(&mut c, 0);
        invoke(host, id, &c);
    }
}

pub fn last_speech(host: &mut dyn Host, p: Ped) -> u32 {
    ret_i32(invoke2(host, GET_LAST_PLAYED_SPEECH_FOR_PED, p.a, p.b)) as u32
}

pub fn task_turn_to(host: &mut dyn Host, p: Ped, at: Entity, ms: i32) {
    let mut c = Vec::new();
    push_entity(&mut c, p);
    push_entity(&mut c, at);
    push_i32(&mut c, ms);
    push_f32(&mut c, -1.0);
    push_f32(&mut c, -1.0);
    push_f32(&mut c, -1.0);
    invoke(host, TASK_TURN_PED_TO_FACE_ENTITY, &c);
}

pub fn held_weapon(host: &mut dyn Host, p: Ped) -> u32 {
    call_entity_raw(host, GET_PED_CURRENT_HELD_WEAPON, p) as u32
}

pub fn held_weapon_entity(host: &mut dyn Host, p: Ped) -> Entity {
    let mut c = Vec::new();
    push_entity(&mut c, p);
    push_i32(&mut c, 0); // attach point: the main hand
    ret_entity(invoke(host, GET_CURRENT_PED_WEAPON_ENTITY_INDEX, &c))
}

pub fn weapon_group(host: &mut dyn Host, weapon: u32) -> u32 {
    ret_i32(invoke1(host, GET_WEAPONTYPE_GROUP, weapon as u64)) as u32
}

pub fn closest_object(host: &mut dyn Host, at: Vector3, radius: f32, model: u64) -> Entity {
    let mut c = Vec::new();
    push_vec3(&mut c, at);
    push_f32(&mut c, radius);
    for v in [model, 0, 0, 1] {
        c.push(v);
    }
    ret_entity(invoke(host, GET_CLOSEST_OBJECT_OF_TYPE, &c))
}

pub fn forward_vector(host: &mut dyn Host, e: Entity) -> Vector3 {
    ret_vec3(invoke2(host, GET_ENTITY_FORWARD_VECTOR, e.a, e.b))
}

pub fn task_go_to_coord(host: &mut dyn Host, p: Ped, at: Vector3, speed: f32) {
    let mut c = Vec::new();
    push_entity(&mut c, p);
    push_vec3(&mut c, at);
    push_f32(&mut c, speed);
    push_entity(&mut c, Entity::default()); // no vehicle
    push_bool(&mut c, false);
    push_i32(&mut c, 0);
    push_f32(&mut c, -1.0);
    invoke(host, TASK_GO_TO_COORD_ANY_MEANS, &c);
}

pub fn interior_of(host: &mut dyn Host, e: Entity) -> i32 {
    ret_i32(invoke2(host, GET_INTERIOR_FROM_ENTITY, e.a, e.b))
}

pub fn is_boat(host: &mut dyn Host, v: Vehicle) -> bool {
    let model = get_entity_model(host, v);
    ret_bool(invoke1(host, IS_THIS_MODEL_A_BOAT, model))
}

pub fn is_on_vehicle(host: &mut dyn Host, p: Ped) -> bool {
    let mut c = Vec::new();
    push_entity(&mut c, p);
    push_bool(&mut c, false);
    ret_bool(invoke(host, IS_PED_ON_VEHICLE, &c))
}

pub fn ped_simulated(host: &mut dyn Host, p: Ped) -> bool {
    for i in 0..600 {
        if is_task_active(host, p, i) {
            return true; // usually found early
        }
        if host.native_last_fault() != 0 {
            return false;
        }
    }
    false
}

pub fn free_aiming_at(host: &mut dyn Host, player: i32, e: Entity) -> bool {
    let mut c = Vec::new();
    push_i32(&mut c, player);
    push_entity(&mut c, e);
    ret_bool(invoke(host, IS_PLAYER_FREE_AIMING_AT_ENTITY, &c))
}

pub fn free_aim_target(host: &mut dyn Host, player: i32) -> Option<Entity> {
    let (ok, out) = host.get_entity_player_is_free_aiming_at(player);
    if ok && out.valid() {
        Some(out)
    } else {
        None
    }
}

pub fn player_target(host: &mut dyn Host, player: i32) -> Option<Entity> {
    let (ok, out) = host.get_player_target_entity(player);
    if ok && out.valid() {
        Some(out)
    } else {
        None
    }
}

pub fn blip_add(host: &mut dyn Host, e: Entity) -> i32 {
    let mut c = Vec::new();
    push_u32(&mut c, 0);
    push_entity(&mut c, e);
    push_u32(&mut c, 0);
    push_i32(&mut c, 0);
    push_vec3(&mut c, Vector3::default());
    push_bool(&mut c, false);
    ret_i32(invoke(host, BLIP_ADD_FOR_ENTITY, &c))
}

pub fn blip_remove(host: &mut dyn Host, blip: &mut i32) {
    if *blip == 0 {
        return;
    }
    host.remove_blip(blip);
    *blip = 0;
}

pub fn is_model_valid(host: &mut dyn Host, model: u64) -> bool {
    ret_bool(invoke1(host, IS_MODEL_VALID, model))
}

pub fn is_model_in_cdimage(host: &mut dyn Host, model: u64) -> bool {
    ret_bool(invoke1(host, IS_MODEL_IN_CDIMAGE, model))
}

pub fn has_model_loaded(host: &mut dyn Host, model: u64) -> bool {
    ret_bool(invoke1(host, HAS_MODEL_LOADED, model))
}

pub fn request_model(host: &mut dyn Host, model: u64) {
    invoke2(host, REQUEST_MODEL, model, 0);
}

pub fn set_model_no_longer_needed(host: &mut dyn Host, model: u64) {
    invoke1(host, SET_MODEL_AS_NO_LONGER_NEEDED, model);
}

pub fn set_entity_visible(host: &mut dyn Host, e: Entity, on: bool) {
    let mut c = Vec::new();
    push_entity(&mut c, e);
    push_bool(&mut c, on);
    invoke(host, SET_ENTITY_VISIBLE, &c);
}

pub fn is_entity_visible(host: &mut dyn Host, e: Entity) -> bool {
    ret_bool(invoke2(host, IS_ENTITY_VISIBLE, e.a, e.b))
}

pub fn is_entity_visible_to_script(host: &mut dyn Host, e: Entity) -> bool {
    ret_bool(invoke2(host, IS_ENTITY_VISIBLE_TO_SCRIPT, e.a, e.b))
}

pub fn is_entity_on_screen(host: &mut dyn Host, e: Entity) -> bool {
    ret_bool(invoke2(host, IS_ENTITY_ON_SCREEN, e.a, e.b))
}

pub fn get_entity_alpha(host: &mut dyn Host, e: Entity) -> i32 {
    ret_i32(invoke2(host, GET_ENTITY_ALPHA, e.a, e.b))
}

pub fn reset_entity_alpha(host: &mut dyn Host, e: Entity) {
    invoke2(host, RESET_ENTITY_ALPHA, e.a, e.b);
}

pub fn set_entity_alpha(host: &mut dyn Host, e: Entity, alpha: i32, skin: bool) {
    let mut c = Vec::new();
    push_entity(&mut c, e);
    push_i32(&mut c, alpha);
    push_bool(&mut c, skin);
    invoke(host, SET_ENTITY_ALPHA, &c);
}

pub fn get_entity_model(host: &mut dyn Host, e: Entity) -> u64 {
    invoke2(host, GET_ENTITY_MODEL, e.a, e.b)[0]
}

pub fn is_ped_ready_to_render(host: &mut dyn Host, p: Ped) -> bool {
    ret_bool(invoke2(host, IS_PED_READY_TO_RENDER, p.a, p.b))
}

pub fn get_number_of_streaming_requests(host: &mut dyn Host) -> u32 {
    invoke(host, GET_NUMBER_OF_STREAMING_REQUESTS, &[])[0] as u32
}

pub fn request_collision_at_coord(host: &mut dyn Host, pos: Vector3) {
    let mut c = Vec::new();
    push_vec3(&mut c, pos);
    invoke(host, REQUEST_COLLISION_AT_COORD, &c);
}

pub fn try_set_ped_default_component_variation(host: &mut dyn Host, p: Ped) -> bool {
    // Candidate hash — caller should SEH-wrap; returns true if call returned.
    invoke2(host, SET_PED_DEFAULT_COMPONENT_VARIATION, p.a, p.b);
    true
}

pub fn try_set_ped_random_component_variation(host: &mut dyn Host, p: Ped, p1: i32) -> bool {
    let mut c = Vec::new();
    push_entity(&mut c, p);
    push_i32(&mut c, p1);
    invoke(host, SET_PED_RANDOM_COMPONENT_VARIATION, &c);
    true
}

pub fn task_leave_veh(host: &mut dyn Host, p: Ped, v: Vehicle, flags: i32) {
    let mut c = Vec::new();
    push_entity(&mut c, p);
    push_entity(&mut c, v);
    push_i32(&mut c, flags);
    push_entity(&mut c, Ped::default());
    push_u32(&mut c, 0);
    push_i32(&mut c, 0);
    invoke(host, TASK_LEAVE_VEHICLE, &c);
}

pub fn set_ped_into_vehicle(host: &mut dyn Host, p: Ped, v: Vehicle, seat: i32) {
    let mut c = Vec::new();
    push_entity(&mut c, p);
    push_entity(&mut c, v);
    push_i32(&mut c, seat);
    invoke(host, SET_PED_INTO_VEHICLE, &c);
}

pub fn is_ped_in_vehicle(host: &mut dyn Host, p: Ped, v: Vehicle, at_get_in: bool) -> bool {
    let mut c = Vec::new();
    push_entity(&mut c, p);
    push_entity(&mut c, v);
    push_bool(&mut c, false);
    push_bool(&mut c, false);
    push_bool(&mut c, at_get_in);
    ret_bool(invoke(host, IS_PED_IN_VEHICLE, &c))
}

pub fn get_closest_ped(host: &mut dyn Host, pos: Vector3, radius: f32) -> Option<Ped> {
    let (ok, out) = host.get_closest_ped(pos, radius);
    if ok && out.valid() {
        Some(out)
    } else {
        None
    }
}

pub fn is_entity_a_ped(host: &mut dyn Host, e: Entity) -> bool {
    ret_bool(invoke2(host, IS_ENTITY_A_PED, e.a, e.b))
}

pub fn entity_bone_index_by_name(host: &mut dyn Host, e: Entity, name_hash: u32) -> i32 {
    let mut c = Vec::new();
    push_entity(&mut c, e);
    push_u32(&mut c, name_hash);
    ret_i32(invoke(host, GET_ENTITY_BONE_INDEX_BY_NAME, &c))
}

pub fn attach_to_entity(
    host: &mut dyn Host,
    child: Entity,
    parent: Entity,
    bone: i32,
    offset: Vector3,
    rot: Vector3,
    soft: bool,
    collision: bool,
    is_ped: bool,
) {
    let mut c = Vec::new();
    push_entity(&mut c, child);
    push_entity(&mut c, parent);
    push_i32(&mut c, bone);
    push_vec3(&mut c, offset);
    push_vec3(&mut c, rot);
    push_bool(&mut c, false); // p9
    push_bool(&mut c, soft);
    push_bool(&mut c, collision);
    push_bool(&mut c, is_ped);
    push_i32(&mut c, 0); // vertexIndex
    invoke(host, ATTACH_ENTITY_TO_ENTITY, &c);
}

pub fn detach_entity(host: &mut dyn Host, e: Entity, dynamic: bool, collision: bool) {
    let mut c = Vec::new();
    push_entity(&mut c, e);
    push_bool(&mut c, dynamic);
    push_bool(&mut c, collision);
    invoke(host, DETACH_ENTITY, &c);
}

pub fn is_attached(host: &mut dyn Host, e: Entity) -> bool {
    ret_bool(invoke2(host, IS_ENTITY_ATTACHED, e.a, e.b))
}

pub fn freeze_position(host: &mut dyn Host, e: Entity, on: bool) {
    let mut c = Vec::new();
    push_entity(&mut c, e);
    push_bool(&mut c, on);
    invoke(host, FREEZE_ENTITY_POSITION, &c);
}

pub fn set_collision(host: &mut dyn Host, e: Entity, enabled: bool, keep_physics: bool) {
    let mut c = Vec::new();
    push_entity(&mut c, e);
    push_bool(&mut c, enabled);
    push_bool(&mut c, true);
    push_bool(&mut c, keep_physics);
    invoke(host, SET_ENTITY_COLLISION, &c);
}

pub fn set_coords(host: &mut dyn Host, e: Entity, pos: Vector3, clear_area: bool) {
    let mut c = Vec::new();
    push_entity(&mut c, e);
    push_vec3(&mut c, pos);
    push_bool(&mut c, false);
    push_bool(&mut c, false);
    push_bool(&mut c, false);
    push_bool(&mut c, clear_area);
    push_f32(&mut c, 0.0);
    invoke(host, SET_ENTITY_COORDS, &c);
}

pub fn set_coords_no_offset(host: &mut dyn Host, e: Entity, pos: Vector3) {
    let mut c = Vec::new();
    push_entity(&mut c, e);
    push_vec3(&mut c, pos);
    push_bool(&mut c, false);
    push_bool(&mut c, false);
    push_bool(&mut c, false);
    push_f32(&mut c, 0.0);
    invoke(host, SET_ENTITY_COORDS_NO_OFFSET, &c);
}

pub fn set_heading(host: &mut dyn Host, e: Entity, heading: f32) {
    let mut c = Vec::new();
    push_entity(&mut c, e);
    push_f32(&mut c, heading);
    invoke(host, SET_ENTITY_HEADING, &c);
}

pub fn ped_bone_index(host: &mut dyn Host, p: Ped, bone_id: i32) -> i32 {
    let mut c = Vec::new();
    push_entity(&mut c, p);
    push_i32(&mut c, bone_id);
    ret_i32(invoke(host, GET_PED_BONE_INDEX, &c))
}

pub fn get_ground_z(host: &mut dyn Host, coords: Vector3) -> Option<f32> {
    let (ok, gz, _normal) = host.get_ground_z_and_normal(coords);
    if ok {
        Some(gz)
    } else {
        None
    }
}

pub fn get_safe_coord(host: &mut dyn Host, coords: Vector3, on_ground: bool, flags: i32) -> Option<Vector3> {
    let (ok, pos) = host.get_safe_coord_for_ped(coords, on_ground, flags);
    if ok {
        Some(pos)
    } else {
        None
    }
}

pub fn request_anim_dict(host: &mut dyn Host, dict_hash: i32) {
    invoke1(host, REQUEST_ANIM_DICT, dict_hash as u32 as u64);
}

pub fn has_anim_dict_loaded(host: &mut dyn Host, dict_hash: i32) -> bool {
    ret_bool(invoke1(host, HAS_ANIM_DICT_LOADED, dict_hash as u32 as u64))
}

pub fn remove_anim_dict(host: &mut dyn Host, dict_hash: i32) {
    invoke1(host, REMOVE_ANIM_DICT, dict_hash as u32 as u64);
}

pub fn joaat(s: &str) -> u32 {
    crate::pet::joaat(s)
}

pub fn get_hash_key(s: &str) -> u32 {
    // Prefer local joaat (Scarlett GET_HASH_KEY takes a script string pointer).
    joaat(s)
}

pub fn set_can_ragdoll(host: &mut dyn Host, p: Ped, on: bool) {
    let mut c = Vec::new();
    push_entity(&mut c, p);
    push_bool(&mut c, on);
    invoke(host, SET_PED_CAN_RAGDOLL, &c);
}

pub fn world_pos_of_bone(host: &mut dyn Host, e: Entity, bone: i32) -> Vector3 {
    let mut c = Vec::new();
    push_entity(&mut c, e);
    push_i32(&mut c, bone);
    ret_vec3(invoke(host, GET_WORLD_POSITION_OF_ENTITY_BONE, &c))
}

pub fn offset_from_world(host: &mut dyn Host, e: Entity, world: Vector3) -> Vector3 {
    let mut c = Vec::new();
    push_entity(&mut c, e);
    push_vec3(&mut c, world);
    ret_vec3(invoke(host, GET_OFFSET_FROM_ENTITY_GIVEN_WORLD_COORDS, &c))
}

pub fn set_no_collision_entity(host: &mut dyn Host, a: Entity, b: Entity, this_frame_only: bool) {
    let mut c = Vec::new();
    push_entity(&mut c, a);
    push_entity(&mut c, b);
    push_bool(&mut c, this_frame_only);
    invoke(host, SET_ENTITY_NO_COLLISION_ENTITY, &c);
}

/// Clearing counterpart of [`set_no_collision_entity`] with `this_frame_only = false`: upstream
/// never undoes the permanent pair, so a pet that rode in a car stays a ghost to that car after
/// it gets out. `_REMOVE_ALL_NO_COLLISION_ENTITIES` drops the pairs owned by one entity.
pub fn remove_all_no_collision_entities(host: &mut dyn Host, e: Entity) {
    let mut c = Vec::new();
    push_entity(&mut c, e);
    invoke(host, REMOVE_ALL_NO_COLLISION_ENTITIES, &c);
}

pub fn apply_damage_to_ped(host: &mut dyn Host, victim: Ped, damage: f32, armor: bool, source: Entity) {
    // VI signature (nativedb 1794606036): entity, int damage, int, entity source, bool, uint.
    // Damage is an int: pushing float bits read as ~1e9 and killed on the first tick.
    let mut dmg = (damage + 0.5) as i32;
    if dmg < 1 {
        dmg = 1;
    }
    let mut c = Vec::new();
    push_entity(&mut c, victim);
    push_i32(&mut c, dmg);
    push_i32(&mut c, if armor { 1 } else { 0 });
    push_entity(&mut c, source);
    push_bool(&mut c, false);
    push_i32(&mut c, 0);
    invoke(host, APPLY_DAMAGE_TO_PED, &c);
}

pub fn set_ped_combat_ability(host: &mut dyn Host, p: Ped, ability: i32) {
    let mut c = Vec::new();
    push_entity(&mut c, p);
    push_i32(&mut c, ability);
    invoke(host, SET_PED_COMBAT_ABILITY, &c);
}

pub fn set_ped_combat_attributes(host: &mut dyn Host, p: Ped, attr: i32, on: bool) {
    let mut c = Vec::new();
    push_entity(&mut c, p);
    push_i32(&mut c, attr);
    push_bool(&mut c, on);
    invoke(host, SET_PED_COMBAT_ATTRIBUTES, &c);
}

pub fn get_entity_health(host: &mut dyn Host, e: Entity) -> i32 {
    ret_i32(invoke2(host, GET_ENTITY_HEALTH, e.a, e.b))
}

pub fn set_entity_health(host: &mut dyn Host, e: Entity, health: i32) {
    // VI signature: entity, int health, entity source, bool, bool (7 cells).
    let mut c = Vec::new();
    push_entity(&mut c, e);
    push_i32(&mut c, health);
    push_entity(&mut c, Entity::default());
    push_bool(&mut c, false);
    push_bool(&mut c, false);
    invoke(host, SET_ENTITY_HEALTH, &c);
}

pub fn set_ai_melee_weapon_damage_modifier(host: &mut dyn Host, m: f32) {
    invoke1(host, SET_AI_MELEE_WEAPON_DAMAGE_MODIFIER, m.to_bits() as u64);
}

// ===========================================================================
// Tests
// ===========================================================================

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::{HashMap, VecDeque};
    use std::ffi::c_void;

    fn ent(a: u64, b: u64) -> Entity {
        Entity::new(a, b)
    }

    fn v3(x: f32, y: f32, z: f32) -> Vector3 {
        Vector3::make(x, y, z)
    }

    fn vec_cells(v: Vector3) -> Vec<u64> {
        let mut c = Vec::new();
        push_vec3(&mut c, v);
        c
    }

    /// Recording fake: records `(native id, pushed cells)` per call and replays canned returns.
    struct FakeHost {
        id: u64,
        buf: Vec<u64>,
        calls: Vec<(u64, Vec<u64>)>,
        responses: HashMap<u64, VecDeque<NativeRet>>,
        faults: HashMap<u64, u32>,
        fault_after: HashMap<u64, usize>,
        call_counts: HashMap<u64, usize>,
        last_fault: u32,
        exists: HashMap<u64, bool>,
        // out-pointer hooks
        deleted: Vec<Entity>,
        removed_blips: Vec<i32>,
        deleted_points: Vec<Entity>,
        grapple_ok: bool,
        grapple_blocks: Vec<[u8; K_GRAPPLE_BLOCK]>,
        ground: (bool, f32, Vector3),
        safe: (bool, Vector3),
        aim_at: (bool, Entity),
        target_ent: (bool, Entity),
        screen: (bool, f32, f32),
        nearby: Option<Vec<u8>>,
        nearby_fault: u32,
        closest: (bool, Ped),
    }

    impl FakeHost {
        fn new() -> Self {
            Self {
                id: 0,
                buf: Vec::new(),
                calls: Vec::new(),
                responses: HashMap::new(),
                faults: HashMap::new(),
                fault_after: HashMap::new(),
                call_counts: HashMap::new(),
                last_fault: 0,
                exists: HashMap::new(),
                deleted: Vec::new(),
                removed_blips: Vec::new(),
                deleted_points: Vec::new(),
                grapple_ok: false,
                grapple_blocks: Vec::new(),
                ground: (false, 0.0, Vector3::default()),
                safe: (false, Vector3::default()),
                aim_at: (false, Entity::default()),
                target_ent: (false, Entity::default()),
                screen: (false, 0.0, 0.0),
                nearby: None,
                nearby_fault: 0,
                closest: (false, Entity::default()),
            }
        }

        /// Queue one return for the next call of `id`.
        fn expect(&mut self, id: u64, r: NativeRet) -> &mut Self {
            self.responses.entry(id).or_default().push_back(r);
            self
        }

        /// Every call of `id` reports this fault code.
        fn fault(&mut self, id: u64, code: u32) -> &mut Self {
            self.faults.insert(id, code);
            self
        }

        /// Calls of `id` from index `idx` on (0-based) report fault code 7.
        fn fault_from(&mut self, id: u64, idx: usize) -> &mut Self {
            self.fault_after.insert(id, idx);
            self
        }

        fn ids(&self) -> Vec<u64> {
            self.calls.iter().map(|c| c.0).collect()
        }

        fn cells(&self, i: usize) -> &Vec<u64> {
            &self.calls[i].1
        }

        fn only(&self) -> (u64, Vec<u64>) {
            assert_eq!(self.calls.len(), 1, "expected exactly one native call");
            self.calls[0].clone()
        }
    }

    impl Host for FakeHost {
        fn native_init(&mut self, id: u64) {
            self.id = id;
            self.buf.clear();
        }
        fn native_push64(&mut self, cell: u64) {
            self.buf.push(cell);
        }
        fn native_call(&mut self) -> NativeRet {
            let id = self.id;
            let cells = std::mem::take(&mut self.buf);
            self.calls.push((id, cells));
            let idx = {
                let n = self.call_counts.entry(id).or_insert(0);
                let i = *n;
                *n += 1;
                i
            };
            let r = self
                .responses
                .get_mut(&id)
                .and_then(|q| q.pop_front())
                .unwrap_or([0, 0]);
            self.last_fault = self
                .faults
                .get(&id)
                .copied()
                .or_else(|| {
                    self.fault_after
                        .get(&id)
                        .map(|k| if idx >= *k { 7 } else { 0 })
                })
                .unwrap_or(0);
            r
        }
        fn native_exists(&mut self, id: u64) -> bool {
            self.exists.get(&id).copied().unwrap_or(true)
        }
        fn native_last_fault(&mut self) -> u32 {
            self.last_fault
        }
        fn delete_entity_handle(&mut self, e: &mut Entity) {
            self.deleted.push(*e);
        }
        fn remove_blip(&mut self, blip: &mut i32) {
            self.removed_blips.push(*blip);
        }
        fn delete_scenario_point_handle(&mut self, p: &mut Entity) {
            self.deleted_points.push(*p);
        }
        fn task_grapple_block(&mut self, block: &mut [u8; K_GRAPPLE_BLOCK]) -> bool {
            self.grapple_blocks.push(*block);
            self.grapple_ok
        }
        fn get_ground_z_and_normal(&mut self, _pos: Vector3) -> (bool, f32, Vector3) {
            self.ground
        }
        fn get_safe_coord_for_ped(&mut self, _c: Vector3, _g: bool, _f: i32) -> (bool, Vector3) {
            self.safe
        }
        fn get_entity_player_is_free_aiming_at(&mut self, _p: i32) -> (bool, Entity) {
            self.aim_at
        }
        fn get_player_target_entity(&mut self, _p: i32) -> (bool, Entity) {
            self.target_ent
        }
        fn get_screen_coord_from_world_coord(&mut self, _at: Vector3) -> (bool, f32, f32) {
            self.screen
        }
        fn get_ped_nearby_peds(&mut self, _p: Ped) -> Option<Vec<u8>> {
            if self.nearby_fault != 0 {
                self.last_fault = self.nearby_fault;
            }
            self.nearby.clone()
        }
        fn get_closest_ped(&mut self, _pos: Vector3, _r: f32) -> (bool, Ped) {
            self.closest
        }
    }

    // ---------------------------------------------------------------- constants

    #[test]
    fn constants_match_cpp_header() {
        assert_eq!(PLAYER_PED_ID, 0x6471F11FF69D8A77);
        assert_eq!(GET_PLAYER_INDEX, 0x26A8372BB81C7A4F);
        assert_eq!(GET_FRAME_COUNT, 0x030EFF3E882056A7);
        assert_eq!(IS_PLAYER_FREE_AIMING, 0xB41E31626C906982);
        assert_eq!(IS_PLAYER_FREE_AIMING_AT_ENTITY, 0x978EC2DA73983EE3);
        assert_eq!(TASK_KNOCKED_OUT, 0xF5B6A5D706FBD80F);
        assert_eq!(IS_PED_RAGDOLL, 0xA7E3A4AAB81B1688);
        assert_eq!(GET_ENTITY_PLAYER_IS_FREE_AIMING_AT, 0xF47CF152597E83EE);
        assert_eq!(GET_PLAYER_TARGET_ENTITY, 0x6637598F5199C222);
        assert_eq!(DOES_ENTITY_EXIST, 0xD1F0E9882BD42914);
        assert_eq!(GET_ENTITY_COORDS, 0x6C660BB25792A0F9);
        assert_eq!(GET_ENTITY_HEADING, 0x91D0AAF83DCF226A);
        assert_eq!(SET_ENTITY_AS_MISSION_ENTITY, 0xF7D1A79123E63D77);
        assert_eq!(SET_ENTITY_INVINCIBLE, 0x3BD903475A3C78C9);
        assert_eq!(DELETE_ENTITY, 0x42E65B68B32C7387);
        assert_eq!(IS_ENTITY_DEAD, 0x18AFB44582A4E077);
        assert_eq!(GET_OFFSET_FROM_ENTITY_IN_WORLD_COORDS, 0x4F1ED7B7E7660CD7);
        assert_eq!(IS_PED_IN_ANY_VEHICLE, 0xE2DA35F466854298);
        assert_eq!(GET_VEHICLE_PED_IS_USING, 0xE5D157829F6B52FE);
        assert_eq!(SET_BLOCKING_OF_NON_TEMPORARY_EVENTS, 0x9268240B607556B2);
        assert_eq!(SET_PED_RELATIONSHIP_GROUP_HASH, 0x7D62226D37F58B53);
        assert_eq!(SET_PED_RELATIONSHIP_GROUP_DEFAULT_HASH, 0xAE786617524C0DF9);
        assert_eq!(SET_RELATIONSHIP_BETWEEN_GROUPS, 0xC8A5C85240DA1476);
        assert_eq!(GET_PED_RELATIONSHIP_GROUP_HASH, 0x9D26A0FB82422FB7);
        assert_eq!(GET_PLAYER_GROUP, 0xCF9B81F4F8A39054);
        assert_eq!(SET_PED_AS_GROUP_MEMBER, 0x9A24CE4A60CB7F01);
        assert_eq!(REMOVE_PED_FROM_GROUP, 0x04EB943D128BFF80);
        assert_eq!(SET_CAN_ATTACK_FRIENDLY, 0x600638A24C4E34CB);
        assert_eq!(SET_PED_CAN_BE_TARGETTED_BY_PLAYER, 0x1F7C9589994A848D);
        assert_eq!(SET_PED_CAN_BE_TARGETTED, 0x7FAEC5529C0A7083);
        assert_eq!(IS_PED_IN_COMBAT, 0x9959D871B7A60E03);
        assert_eq!(GET_CURRENT_TARGET_FOR_PED, 0x6BFF5F4A3299015D);
        assert_eq!(GET_MELEE_TARGET_FOR_PED, 0xED6802C6E75C1611);
        assert_eq!(IS_PED_RESPONDING_TO_THREAT, 0xBCC0D32988ADA440);
        assert_eq!(SET_PED_OWNS_ANIMAL, 0xACC25696A15377DC);
        assert_eq!(_CLEAR_PED_COMBAT_GROUP, 0x879D40B162C2AFA6);
        assert_eq!(SET_PED_MOVE_RATE_OVERRIDE, 0x5AF5C62EF7A407F0);
        assert_eq!(CLEAR_PED_TASKS, 0xE9500D321E10C3ED);
        assert_eq!(CLEAR_PED_TASKS_IMMEDIATELY, 0x834CDF67555CB075);
        assert_eq!(TASK_FOLLOW_TO_OFFSET_OF_ENTITY, 0xCA847381CFB51BD1);
        assert_eq!(TASK_GO_TO_ENTITY, 0x14F2E77D95F8EDBA);
        assert_eq!(TASK_STAND_STILL, 0x126CE6A66E641EC1);
        assert_eq!(TASK_WANDER_IN_AREA, 0x5C5F0CEA1FABCB93);
        assert_eq!(TASK_COMBAT_PED, 0xF8453B7B0E991B7B);
        assert_eq!(TASK_COMBAT_ANIMAL_CHARGE_PED, 0x30660C9711C55BEB);
        assert_eq!(TASK_ENTER_VEHICLE, 0xB92F63573DF1AF55);
        assert_eq!(TASK_LEAVE_ANY_VEHICLE, 0xC090DDB8AFB2AB20);
        assert_eq!(TASK_LEAVE_VEHICLE, 0x5B6F41FD2C24319E);
        assert_eq!(SET_PED_INTO_VEHICLE, 0x61E3F9C208A4F29D);
        assert_eq!(IS_VEHICLE_SEAT_FREE, 0x355B131B1FAD3E4E);
        assert_eq!(IS_PED_IN_VEHICLE, 0xD86446245C11B5F8);
        assert_eq!(GET_CLOSEST_PED, 0x58807E9B3CC54789);
        assert_eq!(IS_ENTITY_A_PED, 0xD225B15A307E896E);
        assert_eq!(GET_ENTITY_BONE_INDEX_BY_NAME, 0x3893EDB145357016);
        assert_eq!(ATTACH_ENTITY_TO_ENTITY, 0x54F86920946442C7);
        assert_eq!(DETACH_ENTITY, 0x4071352C9B321629);
        assert_eq!(IS_ENTITY_ATTACHED, 0x40A63F48119529C5);
        assert_eq!(FREEZE_ENTITY_POSITION, 0x294E68AB82610485);
        assert_eq!(SET_ENTITY_COLLISION, 0xF6BAC47309907DF6);
        assert_eq!(SET_ENTITY_COORDS, 0xF9F5FD94F97BC258);
        assert_eq!(SET_ENTITY_COORDS_NO_OFFSET, 0x53E25C7ADC65CCAE);
        assert_eq!(SET_ENTITY_HEADING, 0xBA3B9AE430D463F9);
        assert_eq!(GET_PED_BONE_INDEX, 0x41A551CEC0BD72F7);
        assert_eq!(GET_GROUND_Z_AND_NORMAL_FOR_3D_COORD, 0x9CE61954D5D63565);
        assert_eq!(GET_SAFE_COORD_FOR_PED, 0x75BE663549E37178);
        assert_eq!(REQUEST_ANIM_DICT, 0xCDE06B4B579D5D52);
        assert_eq!(HAS_ANIM_DICT_LOADED, 0xFF64BF35D8009017);
        assert_eq!(REMOVE_ANIM_DICT, 0xAC5CC2B9B89CEBAF);
        assert_eq!(GET_HASH_KEY, 0x36D40BF6D8EA1B16);
        assert_eq!(SET_PED_CAN_RAGDOLL, 0xA95AB1D54ED7C88F);
        assert_eq!(GET_WORLD_POSITION_OF_ENTITY_BONE, 0xCB97E35A7D305AF1);
        assert_eq!(GET_OFFSET_FROM_ENTITY_GIVEN_WORLD_COORDS, 0xD3651963B68394E5);
        assert_eq!(SET_ENTITY_NO_COLLISION_ENTITY, 0x7DDC3C721FC840F9);
        assert_eq!(APPLY_DAMAGE_TO_PED, 0x29C0E72B968EA831);
        assert_eq!(SET_PED_COMBAT_ABILITY, 0xC94D0257389DD3F2);
        assert_eq!(SET_PED_COMBAT_ATTRIBUTES, 0xF86A1FE660886B8C);
        assert_eq!(GET_ENTITY_HEALTH, 0x158C3F087DC97878);
        assert_eq!(SET_ENTITY_HEALTH, 0x742054EA53D89812);
        assert_eq!(SET_AI_MELEE_WEAPON_DAMAGE_MODIFIER, 0x22BE8DAB99B9F212);
        assert_eq!(BLIP_ADD_FOR_ENTITY, 0x2591839EDC08B3D0);
        assert_eq!(REMOVE_BLIP, 0xB8555AB50D3C3625);
        assert_eq!(VI_CREATE_PED_ASYNC, 0x84FAC91ED5FE7B56);
        assert_eq!(VI_CREATE_PED_ASYNC_V2, 0x0565F19B487129C6);
        assert_eq!(IS_MODEL_VALID, 0xF848F103C6D37271);
        assert_eq!(IS_MODEL_IN_CDIMAGE, 0x8E930071290C4928);
        assert_eq!(HAS_MODEL_LOADED, 0x622A2E49ED7C4747);
        assert_eq!(REQUEST_MODEL, 0x9DB903CF05D701C5);
        assert_eq!(SET_MODEL_AS_NO_LONGER_NEEDED, 0xD742B065B5269106);
        assert_eq!(SET_ENTITY_VISIBLE, 0x37B27ED0E86B4B03);
        assert_eq!(IS_ENTITY_VISIBLE, 0x805BFB3500369134);
        assert_eq!(IS_ENTITY_VISIBLE_TO_SCRIPT, 0x1880CDE50DEC38DB);
        assert_eq!(IS_ENTITY_ON_SCREEN, 0x272487E09EC3EA2A);
        assert_eq!(GET_ENTITY_ALPHA, 0xB050D415E44AFE9D);
        assert_eq!(RESET_ENTITY_ALPHA, 0xB88626548BB4610B);
        assert_eq!(SET_ENTITY_ALPHA, 0xE2618458F20896D4);
        assert_eq!(GET_ENTITY_MODEL, 0x6DEF2C9A2589560C);
        assert_eq!(IS_PED_READY_TO_RENDER, 0x273014C35F437051);
        assert_eq!(GET_NUMBER_OF_STREAMING_REQUESTS, 0x5E5F5D677AF55278);
        assert_eq!(REQUEST_COLLISION_AT_COORD, 0x9D5FCC36F5C8DF0E);
        assert_eq!(SET_PED_RANDOM_COMPONENT_VARIATION, 0x55B556B1A49A69CE);
        assert_eq!(SET_PED_DEFAULT_COMPONENT_VARIATION, 0x2D1DB6A23A7663B3);
        assert_eq!(REL_COMPANION, 0x880E50D5);
        assert_eq!(REL_PLAYER, 0x6F0783F5);
        assert_eq!(GET_ID_OF_THIS_THREAD, 0x9410969FAAADA3CB);
        assert_eq!(MODEL_PLAYER_STORY000_00, 0x6B13B6B43F959856);
        assert_eq!(MODEL_AMBIENT_MALEBODY, 0x64C136F030398043);
        assert_eq!(MODEL_AMBIENT_FEMALEBODY, 0xC9888B65009B33B7);
        assert_eq!(MODEL_CMP_CHOP_M_00, 0x61DC03E7FFBA9BC1);
        assert_eq!(SET_ENTITY_CAN_BE_DAMAGED_BY_RELATIONSHIP_GROUP, 0x79B61FEAF10E504E);
        assert_eq!(HAS_ENTITY_BEEN_DAMAGED_BY_ENTITY, 0xEEBC537984918413);
        assert_eq!(IS_SCREEN_FADED_IN, 0x0430B50DC8065BD9);
        assert_eq!(GET_IS_LOADING_SCREEN_ACTIVE, 0x6F9A64F38E2B40A7);
        assert_eq!(GET_ENTITY_MAX_HEALTH, 0x92E8F3C3EA28A89F);
        assert_eq!(TASK_GRAPPLE, 0x310515848865D005);
        assert_eq!(GET_PED_COMBAT_ATTRIBUTE, 0x91D61B1C33D4DFA6);
        assert_eq!(GET_PED_CONFIG_FLAG, 0x376D4AEC811ACEE7);
        assert_eq!(GET_PED_COMBAT_MOVEMENT, 0x03514C0A2156DBED);
        assert_eq!(GET_PED_COMBAT_RANGE, 0x2471D05F0626080D);
        assert_eq!(GET_PED_INTERACTION_PERSONALITY, 0x4507736D2852C381);
        assert_eq!(GET_RELATIONSHIP_BETWEEN_PEDS, 0xF1508EDE145A52C5);
        assert_eq!(TASK_START_SCENARIO_IN_PLACE_HASH, 0xEDD6EAB0ADB4ABC9);
        assert_eq!(IS_PED_USING_SCENARIO_HASH, 0xA837DD93CB2953EE);
        assert_eq!(GET_EQUIPPED_OUTFIT_FOR_PED, 0xC876053467457493);
        assert_eq!(REQUEST_OUTFIT_FROM_PED, 0x0D705C30D6E46F42);
        assert_eq!(APPLY_INVENTORY_ITEM_TO_PED, 0x33E80177B03DA5B6);
        assert_eq!(RELEASE_OUTFIT, 0x73D9CF64D8561193);
        assert_eq!(VISE_REQUEST_MODEL_OUTFIT, 0x564953454D4F5231);
        assert_eq!(HAS_OUTFIT_REQUEST_LOADED, 0xFCB8DFE9665755DB);
        assert_eq!(IS_WEAPON_VALID, 0xA30CCB4C6C838EE9);
        assert_eq!(HAS_PED_GOT_WEAPON, 0x770BD74372134FD0);
        assert_eq!(SET_CURRENT_PED_WEAPON, 0xAB6883F352096D4D);
        assert_eq!(VI_GIVE_ITEM_TO_PED_ASYNC, 0xF6B90B9A3B4F8493);
        assert_eq!(SET_PED_LEG_IK_MODE, 0x900601423C690A47);
        assert_eq!(CREATE_SCENARIO_POINT_HASH_ATTACHED_TO_ENTITY, 0x658BF9B286B54EC8);
        assert_eq!(DOES_SCENARIO_POINT_EXIST, 0x69186B2E7BEB8A53);
        assert_eq!(GET_SCENARIO_POINT_COORDS, 0xDE9F8FD657BAD22C);
        assert_eq!(DELETE_SCENARIO_POINT, 0xB0A5FD7C7E6B7201);
        assert_eq!(TASK_USE_SCENARIO_POINT, 0xB4957DE3332519CD);
        assert_eq!(SET_PED_SHOULD_PLAY_QUICK_SCENARIO_EXIT, 0x6D68EE83B9C7FCBD);
        assert_eq!(SET_PED_SHOULD_PLAY_NORMAL_SCENARIO_EXIT, 0xB0D524675C56D663);
        assert_eq!(GET_GAMEPLAY_CAM_ROT, 0xA7D6A859FDAD2D4A);
        assert_eq!(TASK_BARK, 0xC94D0C0D7C403E07);
        assert_eq!(TASK_TURN_PED_TO_FACE_ENTITY, 0xEEACAC53A52DC2BF);
        assert_eq!(GET_PED_CURRENT_HELD_WEAPON, 0xA8FED2547BDA3A0F);
        assert_eq!(GET_CURRENT_PED_WEAPON_ENTITY_INDEX, 0x650F4A03C4C6F56C);
        assert_eq!(GET_WEAPONTYPE_GROUP, 0xAE6600DA1235EB35);
        assert_eq!(GET_CLOSEST_OBJECT_OF_TYPE, 0xB6C9BC961EBC05DD);
        assert_eq!(GET_ENTITY_FORWARD_VECTOR, 0xA44F6468DBED263F);
        assert_eq!(TASK_GO_TO_COORD_ANY_MEANS, 0x8705C177A43BB734);
        assert_eq!(IS_THIS_MODEL_A_BOAT, 0xA48BC4EA86630383);
        assert_eq!(IS_PED_ON_VEHICLE, 0x8671A054988DD514);
        assert_eq!(IS_PED_FATALLY_INJURED, 0xA912A57F27C6BAF8);
        assert_eq!(IS_PED_IN_WRITHE, 0xD91829BF21492ADE);
        assert_eq!(WAS_PED_KNOCKED_OUT, 0x153112DE9E89808C);
        assert_eq!(IS_PED_CUFFED, 0x436EF97A8B1AA64C);
        assert_eq!(GET_SCREEN_COORD_FROM_WORLD_COORD, 0x3374F13934AF2850);
        assert_eq!(GET_PED_NEARBY_PEDS, 0x8173B594DC070A03);
        assert_eq!(GET_IS_ANIMAL, 0x0BAB99D665EFF0E3);
        assert_eq!(IS_PED_IN_MELEE_COMBAT, 0xE152AEA6B1DF64D3);
        assert_eq!(GET_PED_IS_GRAPPLING, 0xEE449C98F1661C40);
        assert_eq!(GET_PED_IS_BEING_GRAPPLED, 0x4A74FBEAC42030DA);
        assert_eq!(GET_PED_GRAPPLE_STATE, 0x68E5597FDCEE0EA2);
        assert_eq!(GET_PED_GRAPPLE_STYLE, 0xF0290C1C8AC4EA52);
        assert_eq!(GET_PED_GRAPPLER, 0x9DD62CE82F48514A);
        assert_eq!(GET_IS_TASK_ACTIVE, 0x3855BEAA4F89FCCE);
        assert_eq!(CREATE_VOLUME_BY_HASH, 0xE5062379AFDFDD05);
        assert_eq!(CREATE_ITEMSET, 0xCCDFF9A55E50E9F7);
        assert_eq!(GET_ENTITIES_IN_VOLUME, 0xD0BFF476779E8E5E);
        assert_eq!(GET_INDEXED_ITEM_IN_ITEMSET, 0xF05489EDD8A5D1D3);
        assert_eq!(GET_ENTITY_FROM_ITEM, 0x2B1050F111FB3F50);
        assert_eq!(DESTROY_ITEMSET, 0xEFAB646D8ED43960);
        assert_eq!(DELETE_VOLUME, 0xA3B9C5ACBC079810);
        assert_eq!(STOP_PED_SPEAKING, 0xAADF1C2C629B28BF);
        assert_eq!(IS_ANY_SPEECH_PLAYING, 0xA05C61368D6F8DCA);
        assert_eq!(STOP_CURRENT_PLAYING_SPEECH, 0x907E26F2862D0F19);
        assert_eq!(STOP_CURRENT_PLAYING_AMBIENT_SPEECH, 0x90F124F047413F35);
        assert_eq!(GET_LAST_PLAYED_SPEECH_FOR_PED, 0x897996699400483D);
        assert_eq!(GET_INTERIOR_FROM_ENTITY, 0xA89B909E4BE89767);
    }

    // ---------------------------------------------------------------- push / ret helpers

    #[test]
    fn push_helpers_pack_cells() {
        let mut c = Vec::new();
        push_entity(&mut c, ent(0x1122334455667788, 0x99AABBCCDDEEFF00));
        push_vec3(&mut c, v3(1.5, -2.25, 100.0));
        push_bool(&mut c, true);
        push_bool(&mut c, false);
        push_i32(&mut c, -1);
        push_u32(&mut c, 0xDEAD_BEEF);
        push_f32(&mut c, -2.5);
        push_ptr(&mut c, std::ptr::null());
        push_ptr(&mut c, 0x1234usize as *const c_void);
        let lo = 1.5f32.to_bits() as u64 | (((-2.25f32).to_bits() as u64) << 32);
        let hi = 100.0f32.to_bits() as u64;
        assert_eq!(
            c,
            vec![
                0x1122334455667788,
                0x99AABBCCDDEEFF00,
                lo,
                hi,
                1,
                0,
                0xFFFF_FFFF,
                0xDEAD_BEEF,
                (-2.5f32).to_bits() as u64,
                0,
                0x1234,
            ]
        );
    }

    #[test]
    fn ret_helpers_unpack() {
        assert_eq!(ret_entity([0xAA, 0xBB]), ent(0xAA, 0xBB));
        let lo = 1.5f32.to_bits() as u64 | ((2.25f32.to_bits() as u64) << 32);
        let hi = (-3.75f32).to_bits() as u64;
        assert_eq!(ret_vec3([lo, hi]), v3(1.5, 2.25, -3.75));
        // Only the low byte decides the boolean.
        assert!(!ret_bool([0, 0]));
        assert!(ret_bool([1, 0]));
        assert!(ret_bool([0x1FF, 0]));
        assert!(!ret_bool([0x100, 0]));
        assert_eq!(ret_f32([0x4000_0000, 0]), 2.0);
        assert_eq!(ret_i32([0xFFFF_FFFF, 0]), -1);
        assert_eq!(ret_i32([0x7FFF_FFFF, 0]), i32::MAX);
    }

    // ---------------------------------------------------------------- player / world queries

    #[test]
    fn player_ped_and_index() {
        let mut host = FakeHost::new();
        host.expect(PLAYER_PED_ID, [0xAA, 0xBB]);
        assert_eq!(player_ped(&mut host), ent(0xAA, 0xBB));
        assert_eq!(host.only(), (PLAYER_PED_ID, vec![]));

        let mut host = FakeHost::new();
        host.expect(GET_PLAYER_INDEX, [0xFFFF_FFFF, 0]);
        assert_eq!(player_index(&mut host), -1);
        assert_eq!(host.only(), (GET_PLAYER_INDEX, vec![]));
    }

    #[test]
    fn in_game_short_circuits_on_loading_screen() {
        let mut host = FakeHost::new();
        host.expect(GET_IS_LOADING_SCREEN_ACTIVE, [1, 0]);
        assert!(!in_game(&mut host));
        assert_eq!(host.ids(), vec![GET_IS_LOADING_SCREEN_ACTIVE]);

        let mut host = FakeHost::new();
        host.expect(GET_IS_LOADING_SCREEN_ACTIVE, [0, 0])
            .expect(IS_SCREEN_FADED_IN, [1, 0]);
        assert!(in_game(&mut host));
        assert_eq!(
            host.ids(),
            vec![GET_IS_LOADING_SCREEN_ACTIVE, IS_SCREEN_FADED_IN]
        );

        let mut host = FakeHost::new();
        host.expect(GET_IS_LOADING_SCREEN_ACTIVE, [0, 0])
            .expect(IS_SCREEN_FADED_IN, [0, 0]);
        assert!(!in_game(&mut host));
    }

    #[test]
    fn set_damage_from_group_and_damaged_by() {
        let mut host = FakeHost::new();
        set_damage_from_group(&mut host, ent(1, 2), true, REL_COMPANION);
        assert_eq!(
            host.only(),
            (
                SET_ENTITY_CAN_BE_DAMAGED_BY_RELATIONSHIP_GROUP,
                vec![1, 2, 1, REL_COMPANION as u64]
            )
        );

        let mut host = FakeHost::new();
        set_damage_from_group(&mut host, ent(1, 2), false, REL_PLAYER);
        assert_eq!(
            host.only(),
            (
                SET_ENTITY_CAN_BE_DAMAGED_BY_RELATIONSHIP_GROUP,
                vec![1, 2, 0, REL_PLAYER as u64]
            )
        );

        let mut host = FakeHost::new();
        host.expect(HAS_ENTITY_BEEN_DAMAGED_BY_ENTITY, [1, 0]);
        assert!(damaged_by(&mut host, ent(3, 4), ent(5, 6)));
        assert_eq!(
            host.only(),
            (HAS_ENTITY_BEEN_DAMAGED_BY_ENTITY, vec![3, 4, 5, 6, 1, 1])
        );
    }

    #[test]
    fn objects_near_full_flow() {
        let at = v3(10.0, 20.0, 30.0);
        let radius = 5.0f32;
        let mut host = FakeHost::new();
        host.expect(CREATE_VOLUME_BY_HASH, [0x1234, 0])
            .expect(CREATE_ITEMSET, [0x77, 0])
            .expect(GET_ENTITIES_IN_VOLUME, [3, 0])
            .expect(GET_INDEXED_ITEM_IN_ITEMSET, [0x11, 0])
            .expect(GET_ENTITY_FROM_ITEM, [0xAA, 0xBB])
            .expect(GET_INDEXED_ITEM_IN_ITEMSET, [0, 0])
            .expect(GET_INDEXED_ITEM_IN_ITEMSET, [0x22, 0])
            .expect(GET_ENTITY_FROM_ITEM, [0xCC, 0xDD]);
        let out = objects_near(&mut host, at, radius);
        assert_eq!(out, Some(vec![ent(0xAA, 0xBB), ent(0xCC, 0xDD)]));
        assert_eq!(
            host.ids(),
            vec![
                CREATE_VOLUME_BY_HASH,
                CREATE_ITEMSET,
                GET_ENTITIES_IN_VOLUME,
                GET_INDEXED_ITEM_IN_ITEMSET,
                GET_ENTITY_FROM_ITEM,
                GET_INDEXED_ITEM_IN_ITEMSET,
                GET_INDEXED_ITEM_IN_ITEMSET,
                GET_ENTITY_FROM_ITEM,
                DESTROY_ITEMSET,
                DELETE_VOLUME,
            ]
        );
        // Create-volume arguments: volsphere hash, centre, zero origin, radius cube.
        let mut expected_vol = vec![0xE63A0D71u64];
        expected_vol.extend(vec_cells(at));
        expected_vol.extend(vec_cells(v3(0.0, 0.0, 0.0)));
        expected_vol.extend(vec_cells(v3(radius, radius, radius)));
        assert_eq!(host.cells(0), &expected_vol);
        assert_eq!(host.cells(1), &vec![1]);
        assert_eq!(host.cells(2), &vec![0x1234, 0x77, 3]);
        assert_eq!(host.cells(3), &vec![0, 0x77]);
        assert_eq!(host.cells(4), &vec![0x11]);
        assert_eq!(host.cells(5), &vec![1, 0x77]);
        assert_eq!(host.cells(6), &vec![2, 0x77]);
        assert_eq!(host.cells(7), &vec![0x22]);
        assert_eq!(host.cells(8), &vec![0x77]);
        assert_eq!(host.cells(9), &vec![0x1234]);
    }

    #[test]
    fn objects_near_failures() {
        // Volume call faults: no item set, no cleanup.
        let mut host = FakeHost::new();
        host.expect(CREATE_VOLUME_BY_HASH, [0x1234, 0])
            .fault(CREATE_VOLUME_BY_HASH, 3);
        assert_eq!(objects_near(&mut host, v3(0.0, 0.0, 0.0), 1.0), None);
        assert_eq!(host.ids(), vec![CREATE_VOLUME_BY_HASH]);

        // Zero volume handle.
        let mut host = FakeHost::new();
        host.expect(CREATE_VOLUME_BY_HASH, [0, 0]);
        assert_eq!(objects_near(&mut host, v3(0.0, 0.0, 0.0), 1.0), None);
        assert_eq!(host.ids(), vec![CREATE_VOLUME_BY_HASH]);

        // 0xFFFFFFFF volume handle.
        let mut host = FakeHost::new();
        host.expect(CREATE_VOLUME_BY_HASH, [0xFFFF_FFFF, 0]);
        assert_eq!(objects_near(&mut host, v3(0.0, 0.0, 0.0), 1.0), None);

        // No item set: volume still deleted.
        let mut host = FakeHost::new();
        host.expect(CREATE_VOLUME_BY_HASH, [0x1234, 0])
            .expect(CREATE_ITEMSET, [0, 0]);
        assert_eq!(objects_near(&mut host, v3(0.0, 0.0, 0.0), 1.0), Some(vec![]));
        assert_eq!(
            host.ids(),
            vec![CREATE_VOLUME_BY_HASH, CREATE_ITEMSET, DELETE_VOLUME]
        );
        assert_eq!(host.cells(2), &vec![0x1234]);
    }

    #[test]
    fn objects_near_caps_at_256_and_breaks_on_fault() {
        // Count 300 is capped to 256 iterations.
        let mut host = FakeHost::new();
        host.expect(CREATE_VOLUME_BY_HASH, [1, 0])
            .expect(CREATE_ITEMSET, [2, 0])
            .expect(GET_ENTITIES_IN_VOLUME, [300, 0]);
        assert_eq!(objects_near(&mut host, v3(0.0, 0.0, 0.0), 1.0), Some(vec![]));
        let ids = host.ids();
        assert_eq!(ids.len(), 3 + 256 + 2);
        assert_eq!(ids[3], GET_INDEXED_ITEM_IN_ITEMSET);
        assert_eq!(host.cells(3), &vec![0, 2]);
        assert_eq!(host.cells(3 + 255), &vec![255, 2]);
        assert_eq!(ids[3 + 256], DESTROY_ITEMSET);
        assert_eq!(ids[3 + 257], DELETE_VOLUME);

        // Fault on the second item lookup: the loop stops, both cleanups still run.
        let mut host = FakeHost::new();
        host.expect(CREATE_VOLUME_BY_HASH, [1, 0])
            .expect(CREATE_ITEMSET, [2, 0])
            .expect(GET_ENTITIES_IN_VOLUME, [5, 0])
            .expect(GET_INDEXED_ITEM_IN_ITEMSET, [0x11, 0])
            .expect(GET_ENTITY_FROM_ITEM, [0xAA, 0xBB])
            .fault_from(GET_INDEXED_ITEM_IN_ITEMSET, 1);
        assert_eq!(
            objects_near(&mut host, v3(0.0, 0.0, 0.0), 1.0),
            Some(vec![ent(0xAA, 0xBB)])
        );
        assert_eq!(
            host.ids(),
            vec![
                CREATE_VOLUME_BY_HASH,
                CREATE_ITEMSET,
                GET_ENTITIES_IN_VOLUME,
                GET_INDEXED_ITEM_IN_ITEMSET,
                GET_ENTITY_FROM_ITEM,
                GET_INDEXED_ITEM_IN_ITEMSET,
                DESTROY_ITEMSET,
                DELETE_VOLUME,
            ]
        );

        // Fault on the volume listing: n treated as 0, cleanups still run.
        let mut host = FakeHost::new();
        host.expect(CREATE_VOLUME_BY_HASH, [1, 0])
            .expect(CREATE_ITEMSET, [2, 0])
            .expect(GET_ENTITIES_IN_VOLUME, [5, 0])
            .fault(GET_ENTITIES_IN_VOLUME, 4);
        assert_eq!(objects_near(&mut host, v3(0.0, 0.0, 0.0), 1.0), Some(vec![]));
        assert_eq!(
            host.ids(),
            vec![
                CREATE_VOLUME_BY_HASH,
                CREATE_ITEMSET,
                GET_ENTITIES_IN_VOLUME,
                DESTROY_ITEMSET,
                DELETE_VOLUME,
            ]
        );
    }

    #[test]
    fn entity_queries_and_coords() {
        // DOES_ENTITY_EXIST / IS_ENTITY_DEAD: plain two-cell entity calls.
        let mut host = FakeHost::new();
        host.expect(DOES_ENTITY_EXIST, [1, 0]);
        assert!(does_exist(&mut host, ent(7, 8)));
        assert_eq!(host.only(), (DOES_ENTITY_EXIST, vec![7, 8]));

        let mut host = FakeHost::new();
        host.expect(IS_ENTITY_DEAD, [1, 0]);
        assert!(is_dead(&mut host, ent(7, 8)));
        assert_eq!(host.only(), (IS_ENTITY_DEAD, vec![7, 8]));

        // coords: entity + bool(true).
        let mut host = FakeHost::new();
        let r = vec_cells(v3(1.0, 2.0, 3.0));
        host.expect(GET_ENTITY_COORDS, [r[0], r[1]]);
        assert_eq!(coords(&mut host, ent(7, 8)), v3(1.0, 2.0, 3.0));
        assert_eq!(host.only(), (GET_ENTITY_COORDS, vec![7, 8, 1]));

        // heading: raw float return.
        let mut host = FakeHost::new();
        host.expect(GET_ENTITY_HEADING, [90.0f32.to_bits() as u64, 0]);
        assert_eq!(heading(&mut host, ent(7, 8)), 90.0);
        assert_eq!(host.only(), (GET_ENTITY_HEADING, vec![7, 8]));

        // offset_from: entity + vec3.
        let mut host = FakeHost::new();
        let off = v3(-1.0, 0.5, 2.0);
        let r = vec_cells(v3(4.0, 5.0, 6.0));
        host.expect(GET_OFFSET_FROM_ENTITY_IN_WORLD_COORDS, [r[0], r[1]]);
        assert_eq!(offset_from(&mut host, ent(7, 8), off), v3(4.0, 5.0, 6.0));
        let mut expected = vec![7u64, 8];
        expected.extend(vec_cells(off));
        assert_eq!(host.cells(0), &expected);
    }

    #[test]
    fn mission_invincible_delete() {
        let mut host = FakeHost::new();
        set_mission(&mut host, ent(1, 2));
        assert_eq!(
            host.only(),
            (SET_ENTITY_AS_MISSION_ENTITY, vec![1, 2, 1, 1])
        );

        let mut host = FakeHost::new();
        set_invincible(&mut host, ent(1, 2), true);
        assert_eq!(host.only(), (SET_ENTITY_INVINCIBLE, vec![1, 2, 1]));
        let mut host = FakeHost::new();
        set_invincible(&mut host, ent(1, 2), false);
        assert_eq!(host.only(), (SET_ENTITY_INVINCIBLE, vec![1, 2, 0]));

        // delete_entity: invalid handle is left alone and never reaches the host.
        let mut host = FakeHost::new();
        let mut e = Entity::default();
        delete_entity(&mut host, &mut e);
        assert_eq!(e, Entity::default());
        assert!(host.deleted.is_empty());

        let mut host = FakeHost::new();
        let mut e = ent(9, 10);
        delete_entity(&mut host, &mut e);
        assert_eq!(host.deleted, vec![ent(9, 10)]);
        assert_eq!(e, Entity::default());
        assert!(host.calls.is_empty());

        // delete_ped: invalid is a no-op; valid sets mission first then deletes.
        let mut host = FakeHost::new();
        let mut e = Entity::default();
        delete_ped(&mut host, &mut e);
        assert!(host.ids().is_empty());
        assert!(host.deleted.is_empty());

        let mut host = FakeHost::new();
        let mut e = ent(11, 12);
        delete_ped(&mut host, &mut e);
        assert_eq!(
            host.only(),
            (SET_ENTITY_AS_MISSION_ENTITY, vec![11, 12, 1, 1])
        );
        assert_eq!(host.deleted, vec![ent(11, 12)]);
        assert_eq!(e, Entity::default());
    }

    #[test]
    fn vehicle_and_relationship_groups() {
        let mut host = FakeHost::new();
        host.expect(IS_PED_IN_ANY_VEHICLE, [1, 0]);
        assert!(in_any_vehicle(&mut host, ent(1, 2)));
        assert_eq!(host.only(), (IS_PED_IN_ANY_VEHICLE, vec![1, 2, 0, 0, 0]));

        let mut host = FakeHost::new();
        host.expect(GET_VEHICLE_PED_IS_USING, [0x55, 0x66]);
        assert_eq!(vehicle_using(&mut host, ent(1, 2)), ent(0x55, 0x66));
        assert_eq!(host.only(), (GET_VEHICLE_PED_IS_USING, vec![1, 2, 0]));

        let mut host = FakeHost::new();
        set_blocking(&mut host, ent(1, 2), true);
        assert_eq!(
            host.only(),
            (SET_BLOCKING_OF_NON_TEMPORARY_EVENTS, vec![1, 2, 1])
        );

        let mut host = FakeHost::new();
        set_rel_group(&mut host, ent(1, 2), REL_COMPANION);
        assert_eq!(
            host.only(),
            (
                SET_PED_RELATIONSHIP_GROUP_HASH,
                vec![1, 2, REL_COMPANION as u64]
            )
        );

        let mut host = FakeHost::new();
        set_rel_group_default(&mut host, ent(1, 2), REL_PLAYER);
        assert_eq!(
            host.only(),
            (
                SET_PED_RELATIONSHIP_GROUP_DEFAULT_HASH,
                vec![1, 2, REL_PLAYER as u64]
            )
        );

        let mut host = FakeHost::new();
        host.expect(GET_PED_RELATIONSHIP_GROUP_HASH, [0x1234_5678_9ABC, 0]);
        assert_eq!(get_rel_group(&mut host, ent(1, 2)), 0x5678_9ABC);
        assert_eq!(host.only(), (GET_PED_RELATIONSHIP_GROUP_HASH, vec![1, 2]));

        let mut host = FakeHost::new();
        set_rel_between(&mut host, -1, REL_COMPANION, REL_PLAYER);
        assert_eq!(
            host.only(),
            (
                SET_RELATIONSHIP_BETWEEN_GROUPS,
                vec![0xFFFF_FFFF, REL_COMPANION as u64, REL_PLAYER as u64]
            )
        );

        let mut host = FakeHost::new();
        host.expect(GET_PLAYER_GROUP, [0xFFFF_FFFE, 0]);
        assert_eq!(get_player_group(&mut host, 3), -2);
        assert_eq!(host.only(), (GET_PLAYER_GROUP, vec![3]));

        let mut host = FakeHost::new();
        set_ped_as_group_member(&mut host, ent(1, 2), -1);
        assert_eq!(
            host.only(),
            (SET_PED_AS_GROUP_MEMBER, vec![1, 2, 0xFFFF_FFFF])
        );

        let mut host = FakeHost::new();
        remove_ped_from_group(&mut host, ent(1, 2));
        assert_eq!(host.only(), (REMOVE_PED_FROM_GROUP, vec![1, 2]));

        let mut host = FakeHost::new();
        set_can_attack_friendly(&mut host, ent(1, 2), true, false);
        assert_eq!(host.only(), (SET_CAN_ATTACK_FRIENDLY, vec![1, 2, 1, 0]));

        let mut host = FakeHost::new();
        set_ped_can_be_targetted_by_player(&mut host, ent(1, 2), 0, true);
        assert_eq!(
            host.only(),
            (SET_PED_CAN_BE_TARGETTED_BY_PLAYER, vec![1, 2, 0, 1])
        );

        let mut host = FakeHost::new();
        set_ped_can_be_targetted(&mut host, ent(1, 2), false);
        assert_eq!(host.only(), (SET_PED_CAN_BE_TARGETTED, vec![1, 2, 0]));

        let mut host = FakeHost::new();
        host.expect(IS_PED_IN_COMBAT, [1, 0]);
        assert!(is_ped_in_combat(&mut host, ent(1, 2), ent(3, 4)));
        assert_eq!(host.only(), (IS_PED_IN_COMBAT, vec![1, 2, 3, 4]));
    }

    #[test]
    fn combat_and_task_wrappers() {
        let mut host = FakeHost::new();
        host.expect(IS_PED_RESPONDING_TO_THREAT, [1, 0]);
        assert!(is_ped_responding_to_threat(&mut host, ent(1, 2)));
        assert_eq!(host.only(), (IS_PED_RESPONDING_TO_THREAT, vec![1, 2]));

        let mut host = FakeHost::new();
        set_ped_owns_animal(&mut host, ent(1, 2), ent(3, 4), 7);
        assert_eq!(host.only(), (SET_PED_OWNS_ANIMAL, vec![1, 2, 3, 4, 7]));

        let mut host = FakeHost::new();
        clear_ped_combat_group(&mut host, ent(1, 2));
        assert_eq!(host.only(), (_CLEAR_PED_COMBAT_GROUP, vec![1, 2]));

        let mut host = FakeHost::new();
        set_move_rate(&mut host, ent(1, 2), 1.5);
        assert_eq!(
            host.only(),
            (
                SET_PED_MOVE_RATE_OVERRIDE,
                vec![1, 2, 1.5f32.to_bits() as u64]
            )
        );

        let mut host = FakeHost::new();
        clear_tasks(&mut host, ent(1, 2), false);
        assert_eq!(host.only(), (CLEAR_PED_TASKS, vec![1, 2, 1, 1]));
        let mut host = FakeHost::new();
        clear_tasks(&mut host, ent(1, 2), true);
        assert_eq!(
            host.only(),
            (CLEAR_PED_TASKS_IMMEDIATELY, vec![1, 2, 1, 1])
        );

        // task_follow: ped, target, offset(-0.6,-1.8,0), 2.0, -1, 1.5, true, false x5.
        let mut host = FakeHost::new();
        task_follow(&mut host, ent(1, 2), ent(3, 4));
        let mut expected = vec![1u64, 2, 3, 4];
        expected.extend(vec_cells(v3(-0.6, -1.8, 0.0)));
        expected.push(2.0f32.to_bits() as u64);
        expected.push(0xFFFF_FFFF);
        expected.push(1.5f32.to_bits() as u64);
        expected.extend(vec![1, 0, 0, 0, 0]);
        assert_eq!(host.only(), (TASK_FOLLOW_TO_OFFSET_OF_ENTITY, expected));

        let mut host = FakeHost::new();
        task_go_to(&mut host, ent(1, 2), ent(3, 4));
        assert_eq!(
            host.only(),
            (
                TASK_GO_TO_ENTITY,
                vec![
                    1,
                    2,
                    3,
                    4,
                    0xFFFF_FFFF,
                    1.5f32.to_bits() as u64,
                    2.0f32.to_bits() as u64
                ]
            )
        );

        let mut host = FakeHost::new();
        task_go_to_entity(&mut host, ent(1, 2), ent(3, 4), 3.25, 4.5);
        assert_eq!(
            host.only(),
            (
                TASK_GO_TO_ENTITY,
                vec![
                    1,
                    2,
                    3,
                    4,
                    0xFFFF_FFFF,
                    3.25f32.to_bits() as u64,
                    4.5f32.to_bits() as u64
                ]
            )
        );

        let mut host = FakeHost::new();
        task_stand(&mut host, ent(1, 2), 2500);
        assert_eq!(host.only(), (TASK_STAND_STILL, vec![1, 2, 2500]));

        let mut host = FakeHost::new();
        task_wander_in_area(&mut host, ent(1, 2), v3(10.0, 20.0, 30.0), 25.0, 3.0, 2.0);
        let mut expected = vec![1u64, 2];
        expected.extend(vec_cells(v3(10.0, 20.0, 30.0)));
        expected.extend(vec![
            25.0f32.to_bits() as u64,
            3.0f32.to_bits() as u64,
            2.0f32.to_bits() as u64,
            0,
        ]);
        assert_eq!(host.only(), (TASK_WANDER_IN_AREA, expected));

        // task_combat: animal charge vs. human ped.
        let mut host = FakeHost::new();
        task_combat(&mut host, ent(1, 2), ent(3, 4), true);
        assert_eq!(
            host.only(),
            (TASK_COMBAT_ANIMAL_CHARGE_PED, vec![1, 2, 3, 4, 0, 1])
        );
        let mut host = FakeHost::new();
        task_combat(&mut host, ent(1, 2), ent(3, 4), false);
        assert_eq!(
            host.only(),
            (TASK_COMBAT_PED, vec![1, 2, 3, 4, 1, 1, 0xFFFF_FFFF, 0])
        );

        let mut host = FakeHost::new();
        task_enter_veh(&mut host, ent(1, 2), ent(3, 4), -1);
        assert_eq!(
            host.only(),
            (
                TASK_ENTER_VEHICLE,
                vec![
                    1,
                    2,
                    3,
                    4,
                    0xFFFF_FFFF,
                    0xFFFF_FFFF,
                    2.0f32.to_bits() as u64,
                    1
                ]
            )
        );

        let mut host = FakeHost::new();
        task_leave_any(&mut host, ent(1, 2));
        assert_eq!(host.only(), (TASK_LEAVE_ANY_VEHICLE, vec![1, 2, 0, 0]));

        let mut host = FakeHost::new();
        host.expect(IS_VEHICLE_SEAT_FREE, [1, 0]);
        assert!(seat_free(&mut host, ent(3, 4), 0));
        assert_eq!(host.only(), (IS_VEHICLE_SEAT_FREE, vec![3, 4, 0]));

        let mut host = FakeHost::new();
        host.expect(IS_PLAYER_FREE_AIMING, [1, 0]);
        assert!(free_aiming(&mut host, 1));
        assert_eq!(host.only(), (IS_PLAYER_FREE_AIMING, vec![1]));

        let mut host = FakeHost::new();
        task_knocked_out(&mut host, ent(1, 2), true);
        assert_eq!(host.only(), (TASK_KNOCKED_OUT, vec![1, 2, 0, 1]));

        let mut host = FakeHost::new();
        host.expect(IS_PED_RAGDOLL, [1, 0]);
        assert!(is_ragdoll(&mut host, ent(1, 2)));
        assert_eq!(host.only(), (IS_PED_RAGDOLL, vec![1, 2]));

        let mut host = FakeHost::new();
        host.expect(0x1234, [0x99, 0x88]);
        assert_eq!(call_entity_raw(&mut host, 0x1234, ent(1, 2)), 0x99);
        assert_eq!(host.only(), (0x1234, vec![1, 2]));
        let mut host = FakeHost::new();
        host.expect(0x1234, [0x99, 0x88]);
        assert_eq!(call_entity_entity(&mut host, 0x1234, ent(1, 2)), ent(0x99, 0x88));

        let mut host = FakeHost::new();
        host.expect(GET_IS_TASK_ACTIVE, [1, 0]);
        assert!(is_task_active(&mut host, ent(1, 2), 42));
        assert_eq!(host.only(), (GET_IS_TASK_ACTIVE, vec![1, 2, 42]));

        let mut host = FakeHost::new();
        host.expect(GET_ENTITY_MAX_HEALTH, [200, 0]);
        assert_eq!(get_entity_max_health(&mut host, ent(1, 2)), 200);
        assert_eq!(host.only(), (GET_ENTITY_MAX_HEALTH, vec![1, 2, 0]));
    }

    // ---------------------------------------------------------------- decode_ped_list / hooks

    fn ped_list(count: u32, capacity: u32, stride: u32, entries: &[(u64, u64)]) -> Vec<u8> {
        let mut b = vec![0u8; 0x28 + entries.len() * 16];
        b[0x08..0x0C].copy_from_slice(&count.to_le_bytes());
        b[0x0C..0x10].copy_from_slice(&capacity.to_le_bytes());
        b[0x10..0x14].copy_from_slice(&stride.to_le_bytes());
        for (i, (a, bb)) in entries.iter().enumerate() {
            let o = 0x28 + i * 16;
            b[o..o + 8].copy_from_slice(&a.to_le_bytes());
            b[o + 8..o + 16].copy_from_slice(&bb.to_le_bytes());
        }
        b
    }

    #[test]
    fn decode_ped_list_layout() {
        let good = ped_list(2, 4, K_NEARBY_ENTRY_SIZE, &[(0xAA, 0xBB), (0xCC, 0xDD)]);
        assert_eq!(
            decode_ped_list(&good),
            Ok(vec![ent(0xAA, 0xBB), ent(0xCC, 0xDD)])
        );

        // Zero entries only needs the header.
        let empty = ped_list(0, 0, 16, &[]);
        assert_eq!(decode_ped_list(&empty), Ok(vec![]));

        // Wrong stride.
        let bad = ped_list(1, 4, 8, &[(1, 2)]);
        assert_eq!(decode_ped_list(&bad), Err([1, 4, 8]));

        // Count larger than capacity.
        let bad = ped_list(3, 2, 16, &[(1, 2)]);
        assert_eq!(decode_ped_list(&bad), Err([3, 2, 16]));

        // Capacity beyond the hard cap.
        let bad = ped_list(1, K_NEARBY_MAX_CAPACITY + 1, 16, &[(1, 2)]);
        assert_eq!(decode_ped_list(&bad), Err([1, 4097, 16]));

        // Truncated entries.
        let mut short = ped_list(2, 4, 16, &[(1, 2), (3, 4)]);
        short.truncate(0x28 + 16);
        assert_eq!(decode_ped_list(&short), Err([2, 4, 16]));

        // Too small to even hold the header: stride reads as 0.
        assert_eq!(decode_ped_list(&[]), Err([0, 0, 0]));
        assert_eq!(decode_ped_list(&[0u8; 8]), Err([0, 0, 0]));
    }

    #[test]
    fn relationship_and_screen_pos() {
        let mut host = FakeHost::new();
        host.expect(GET_RELATIONSHIP_BETWEEN_PEDS, [5, 0]);
        assert_eq!(relationship(&mut host, ent(1, 2), ent(3, 4)), Some(5));
        assert_eq!(
            host.only(),
            (GET_RELATIONSHIP_BETWEEN_PEDS, vec![1, 2, 3, 4])
        );

        let mut host = FakeHost::new();
        host.expect(GET_RELATIONSHIP_BETWEEN_PEDS, [5, 0])
            .fault(GET_RELATIONSHIP_BETWEEN_PEDS, 3);
        assert_eq!(relationship(&mut host, ent(1, 2), ent(3, 4)), None);

        let mut host = FakeHost::new();
        host.screen = (true, 0.5, 0.25);
        assert_eq!(screen_pos(&mut host, v3(1.0, 2.0, 3.0)), Some((0.5, 0.25)));
        assert!(host.calls.is_empty());

        // Off-screen edges are rejected.
        for (x, y) in [(0.0, 0.5), (1.0, 0.5), (0.5, 0.0), (0.5, 1.0), (-0.1, 0.5)] {
            let mut host = FakeHost::new();
            host.screen = (true, x, y);
            assert_eq!(screen_pos(&mut host, v3(0.0, 0.0, 0.0)), None);
        }

        let mut host = FakeHost::new();
        host.screen = (false, 0.5, 0.5);
        assert_eq!(screen_pos(&mut host, v3(0.0, 0.0, 0.0)), None);

        // A native fault invalidates the coord even when the hook succeeded.
        let mut host = FakeHost::new();
        host.screen = (true, 0.5, 0.5);
        host.last_fault = 3;
        assert_eq!(screen_pos(&mut host, v3(0.0, 0.0, 0.0)), None);
    }

    #[test]
    fn out_pointer_hooks_respect_validity_and_ok() {
        // free_aim_target
        let mut host = FakeHost::new();
        host.aim_at = (true, ent(5, 6));
        assert_eq!(free_aim_target(&mut host, 0), Some(ent(5, 6)));
        host.aim_at = (true, Entity::default());
        assert_eq!(free_aim_target(&mut host, 0), None);
        host.aim_at = (false, ent(5, 6));
        assert_eq!(free_aim_target(&mut host, 0), None);

        // player_target
        let mut host = FakeHost::new();
        host.target_ent = (true, ent(7, 8));
        assert_eq!(player_target(&mut host, 0), Some(ent(7, 8)));
        host.target_ent = (true, Entity::default());
        assert_eq!(player_target(&mut host, 0), None);
        host.target_ent = (false, ent(7, 8));
        assert_eq!(player_target(&mut host, 0), None);

        // get_closest_ped
        let mut host = FakeHost::new();
        host.closest = (true, ent(9, 10));
        assert_eq!(
            get_closest_ped(&mut host, v3(0.0, 0.0, 0.0), 5.0),
            Some(ent(9, 10))
        );
        host.closest = (true, Entity::default());
        assert_eq!(get_closest_ped(&mut host, v3(0.0, 0.0, 0.0), 5.0), None);
        host.closest = (false, ent(9, 10));
        assert_eq!(get_closest_ped(&mut host, v3(0.0, 0.0, 0.0), 5.0), None);

        // get_ground_z
        let mut host = FakeHost::new();
        host.ground = (true, 12.5, v3(0.0, 0.0, 1.0));
        assert_eq!(get_ground_z(&mut host, v3(1.0, 2.0, 3.0)), Some(12.5));
        host.ground = (false, 12.5, v3(0.0, 0.0, 1.0));
        assert_eq!(get_ground_z(&mut host, v3(1.0, 2.0, 3.0)), None);

        // get_safe_coord
        let mut host = FakeHost::new();
        host.safe = (true, v3(4.0, 5.0, 6.0));
        assert_eq!(
            get_safe_coord(&mut host, v3(1.0, 2.0, 3.0), true, 0),
            Some(v3(4.0, 5.0, 6.0))
        );
        host.safe = (false, v3(4.0, 5.0, 6.0));
        assert_eq!(get_safe_coord(&mut host, v3(1.0, 2.0, 3.0), true, 0), None);
    }

    #[test]
    fn free_aiming_at_and_speech() {
        let mut host = FakeHost::new();
        host.expect(IS_PLAYER_FREE_AIMING_AT_ENTITY, [1, 0]);
        assert!(free_aiming_at(&mut host, 0, ent(3, 4)));
        assert_eq!(
            host.only(),
            (IS_PLAYER_FREE_AIMING_AT_ENTITY, vec![0, 3, 4])
        );

        let mut host = FakeHost::new();
        task_bark(&mut host, ent(1, 2), ent(3, 4));
        assert_eq!(host.only(), (TASK_BARK, vec![1, 2, 3, 4, 0]));

        let mut host = FakeHost::new();
        stop_speaking(&mut host, ent(1, 2), true);
        assert_eq!(host.only(), (STOP_PED_SPEAKING, vec![1, 2, 1]));

        let mut host = FakeHost::new();
        host.expect(IS_ANY_SPEECH_PLAYING, [1, 0]);
        assert!(speech_playing(&mut host, ent(1, 2)));
        assert_eq!(host.only(), (IS_ANY_SPEECH_PLAYING, vec![1, 2]));

        // stop_speech issues the speech and the ambient-speech stop in order.
        let mut host = FakeHost::new();
        stop_speech(&mut host, ent(1, 2));
        assert_eq!(
            host.ids(),
            vec![STOP_CURRENT_PLAYING_SPEECH, STOP_CURRENT_PLAYING_AMBIENT_SPEECH]
        );
        assert_eq!(host.cells(0), &vec![1, 2, 0]);
        assert_eq!(host.cells(1), &vec![1, 2, 0]);

        let mut host = FakeHost::new();
        host.expect(GET_LAST_PLAYED_SPEECH_FOR_PED, [0xFFFF_FFFF, 0]);
        assert_eq!(last_speech(&mut host, ent(1, 2)), 0xFFFF_FFFF);
        assert_eq!(host.only(), (GET_LAST_PLAYED_SPEECH_FOR_PED, vec![1, 2]));
    }

    #[test]
    fn camera_heading_and_fault_fallback() {
        let mut host = FakeHost::new();
        let raw = vec_cells(v3(10.0, 20.0, 45.0));
        host.expect(GET_GAMEPLAY_CAM_ROT, [raw[0], raw[1]]);
        assert_eq!(camera_heading(&mut host), 45.0);
        assert_eq!(host.only(), (GET_GAMEPLAY_CAM_ROT, vec![2]));

        // Fault: falls back to the player ped's heading.
        let mut host = FakeHost::new();
        host.expect(GET_GAMEPLAY_CAM_ROT, [raw[0], raw[1]])
            .fault(GET_GAMEPLAY_CAM_ROT, 3)
            .expect(PLAYER_PED_ID, [0xAA, 0xBB])
            .expect(GET_ENTITY_HEADING, [180.0f32.to_bits() as u64, 0]);
        assert_eq!(camera_heading(&mut host), 180.0);
        assert_eq!(
            host.ids(),
            vec![GET_GAMEPLAY_CAM_ROT, PLAYER_PED_ID, GET_ENTITY_HEADING]
        );
        assert_eq!(host.cells(2), &vec![0xAA, 0xBB]);
    }

    #[test]
    fn scenario_wrappers() {
        let mut host = FakeHost::new();
        start_scenario(&mut host, ent(1, 2), 0x1234_5678);
        assert_eq!(
            host.only(),
            (
                TASK_START_SCENARIO_IN_PLACE_HASH,
                vec![
                    1,
                    2,
                    0x1234_5678,
                    0xFFFF_FFFF,
                    1,
                    0,
                    (-1.0f32).to_bits() as u64,
                    0
                ]
            )
        );

        let mut host = FakeHost::new();
        host.expect(IS_PED_USING_SCENARIO_HASH, [1, 0]);
        assert!(using_scenario(&mut host, ent(1, 2), 0x99));
        assert_eq!(host.only(), (IS_PED_USING_SCENARIO_HASH, vec![1, 2, 0x99]));

        let mut host = FakeHost::new();
        host.expect(GET_EQUIPPED_OUTFIT_FOR_PED, [0x1234_5678_9ABC_DEF0, 0]);
        assert_eq!(equipped_look(&mut host, ent(1, 2)), 0x9ABC_DEF0);
        assert_eq!(host.only(), (GET_EQUIPPED_OUTFIT_FOR_PED, vec![1, 2]));

        // create_scenario_point_on: entity, zero id, scenario, pos, heading, 0, 0.0, true.
        let mut host = FakeHost::new();
        let at = v3(1.0, 2.0, 3.0);
        host.expect(CREATE_SCENARIO_POINT_HASH_ATTACHED_TO_ENTITY, [0x55, 0x66]);
        assert_eq!(
            create_scenario_point_on(&mut host, ent(1, 2), 0x77, at, 90.0),
            ent(0x55, 0x66)
        );
        let mut expected = vec![1u64, 2, 0, 0, 0x77];
        expected.extend(vec_cells(at));
        expected.extend(vec![
            90.0f32.to_bits() as u64,
            0,
            0.0f32.to_bits() as u64,
            1,
        ]);
        assert_eq!(
            host.only(),
            (CREATE_SCENARIO_POINT_HASH_ATTACHED_TO_ENTITY, expected)
        );

        // Fault on create: default entity returned.
        let mut host = FakeHost::new();
        host.expect(CREATE_SCENARIO_POINT_HASH_ATTACHED_TO_ENTITY, [0x55, 0x66])
            .fault(CREATE_SCENARIO_POINT_HASH_ATTACHED_TO_ENTITY, 2);
        assert_eq!(
            create_scenario_point_on(&mut host, ent(1, 2), 0x77, at, 90.0),
            Entity::default()
        );

        let mut host = FakeHost::new();
        host.expect(DOES_SCENARIO_POINT_EXIST, [0x100, 0]);
        assert!(!scenario_point_exists(&mut host, ent(1, 2)));
        let mut host = FakeHost::new();
        host.expect(DOES_SCENARIO_POINT_EXIST, [1, 0]);
        assert!(scenario_point_exists(&mut host, ent(1, 2)));

        let mut host = FakeHost::new();
        let r = vec_cells(v3(4.0, 5.0, 6.0));
        host.expect(GET_SCENARIO_POINT_COORDS, [r[0], r[1]]);
        assert_eq!(scenario_point_coords(&mut host, ent(1, 2)), v3(4.0, 5.0, 6.0));
        assert_eq!(host.only(), (GET_SCENARIO_POINT_COORDS, vec![1, 2, 1]));

        let mut host = FakeHost::new();
        delete_scenario_point(&mut host, ent(3, 4));
        assert_eq!(host.deleted_points, vec![ent(3, 4)]);

        let mut host = FakeHost::new();
        use_scenario_point(&mut host, ent(1, 2), ent(3, 4));
        assert_eq!(
            host.only(),
            (
                TASK_USE_SCENARIO_POINT,
                vec![
                    1,
                    2,
                    3,
                    4,
                    0,
                    0xFFFF_FFFF,
                    1,
                    1,
                    0,
                    0,
                    (-1.0f32).to_bits() as u64,
                    0,
                    0
                ]
            )
        );

        let mut host = FakeHost::new();
        host.expect(SET_PED_SHOULD_PLAY_QUICK_SCENARIO_EXIT, [1, 0]);
        assert!(leave_scenario_to(&mut host, ent(1, 2), v3(7.0, 8.0, 9.0)));
        let mut expected = vec![1u64, 2];
        expected.extend(vec_cells(v3(7.0, 8.0, 9.0)));
        expected.push(0);
        assert_eq!(
            host.only(),
            (SET_PED_SHOULD_PLAY_QUICK_SCENARIO_EXIT, expected)
        );

        let mut host = FakeHost::new();
        leave_scenario(&mut host, ent(1, 2));
        assert_eq!(
            host.only(),
            (SET_PED_SHOULD_PLAY_NORMAL_SCENARIO_EXIT, vec![1, 2])
        );
    }

    #[test]
    fn weapon_wrappers() {
        let mut host = FakeHost::new();
        host.expect(IS_WEAPON_VALID, [1, 0]);
        assert!(weapon_valid(&mut host, 0x1234));
        assert_eq!(host.only(), (IS_WEAPON_VALID, vec![0x1234]));

        let mut host = FakeHost::new();
        host.expect(HAS_PED_GOT_WEAPON, [1, 0]);
        assert!(has_weapon(&mut host, ent(1, 2), 0xDEAD_BEEF));
        assert_eq!(
            host.only(),
            (HAS_PED_GOT_WEAPON, vec![1, 2, 0xDEAD_BEEF, 0xFFFF_FFFF, 0])
        );

        let mut host = FakeHost::new();
        equip_weapon(&mut host, ent(1, 2), 0x55);
        assert_eq!(
            host.only(),
            (SET_CURRENT_PED_WEAPON, vec![1, 2, 0x55, 1, 0, 0, 0, 4])
        );

        let mut host = FakeHost::new();
        set_leg_ik(&mut host, ent(1, 2), 2);
        assert_eq!(host.only(), (SET_PED_LEG_IK_MODE, vec![1, 2, 2]));

        let mut host = FakeHost::new();
        host.expect(GET_PED_CURRENT_HELD_WEAPON, [0xCAFE_BABE_1234, 0]);
        assert_eq!(held_weapon(&mut host, ent(1, 2)), 0xBABE_1234);
        assert_eq!(host.only(), (GET_PED_CURRENT_HELD_WEAPON, vec![1, 2]));

        let mut host = FakeHost::new();
        host.expect(GET_CURRENT_PED_WEAPON_ENTITY_INDEX, [0x77, 0x88]);
        assert_eq!(held_weapon_entity(&mut host, ent(1, 2)), ent(0x77, 0x88));
        assert_eq!(
            host.only(),
            (GET_CURRENT_PED_WEAPON_ENTITY_INDEX, vec![1, 2, 0])
        );

        let mut host = FakeHost::new();
        host.expect(GET_WEAPONTYPE_GROUP, [0xFFFF_FFFE, 0]);
        assert_eq!(weapon_group(&mut host, 0x55), 0xFFFF_FFFE);
        assert_eq!(host.only(), (GET_WEAPONTYPE_GROUP, vec![0x55]));
    }

    #[test]
    fn turn_to_closest_object_forward_and_vehicle_checks() {
        let mut host = FakeHost::new();
        task_turn_to(&mut host, ent(1, 2), ent(3, 4), 3000);
        assert_eq!(
            host.only(),
            (
                TASK_TURN_PED_TO_FACE_ENTITY,
                vec![
                    1,
                    2,
                    3,
                    4,
                    3000,
                    (-1.0f32).to_bits() as u64,
                    (-1.0f32).to_bits() as u64,
                    (-1.0f32).to_bits() as u64
                ]
            )
        );

        let mut host = FakeHost::new();
        let at = v3(10.0, 20.0, 30.0);
        host.expect(GET_CLOSEST_OBJECT_OF_TYPE, [0xAA, 0xBB]);
        assert_eq!(closest_object(&mut host, at, 4.0, 0x1234), ent(0xAA, 0xBB));
        let mut expected = vec_cells(at);
        expected.extend(vec![4.0f32.to_bits() as u64, 0x1234, 0, 0, 1]);
        assert_eq!(host.only(), (GET_CLOSEST_OBJECT_OF_TYPE, expected));

        let mut host = FakeHost::new();
        let r = vec_cells(v3(0.0, 1.0, 0.0));
        host.expect(GET_ENTITY_FORWARD_VECTOR, [r[0], r[1]]);
        assert_eq!(forward_vector(&mut host, ent(1, 2)), v3(0.0, 1.0, 0.0));
        assert_eq!(host.only(), (GET_ENTITY_FORWARD_VECTOR, vec![1, 2]));

        let mut host = FakeHost::new();
        let at = v3(1.5, 2.5, 3.5);
        task_go_to_coord(&mut host, ent(1, 2), at, 2.0);
        let mut expected = vec![1u64, 2];
        expected.extend(vec_cells(at));
        expected.extend(vec![
            2.0f32.to_bits() as u64,
            0,
            0,
            0,
            0,
            (-1.0f32).to_bits() as u64,
        ]);
        assert_eq!(host.only(), (TASK_GO_TO_COORD_ANY_MEANS, expected));

        let mut host = FakeHost::new();
        host.expect(GET_INTERIOR_FROM_ENTITY, [0xFFFF_FFFE, 0]);
        assert_eq!(interior_of(&mut host, ent(1, 2)), -2);
        assert_eq!(host.only(), (GET_INTERIOR_FROM_ENTITY, vec![1, 2]));

        // is_boat: entity model first, then IS_THIS_MODEL_A_BOAT on it.
        let mut host = FakeHost::new();
        host.expect(GET_ENTITY_MODEL, [0xAAA, 0])
            .expect(IS_THIS_MODEL_A_BOAT, [1, 0]);
        assert!(is_boat(&mut host, ent(1, 2)));
        assert_eq!(host.ids(), vec![GET_ENTITY_MODEL, IS_THIS_MODEL_A_BOAT]);
        assert_eq!(host.cells(0), &vec![1, 2]);
        assert_eq!(host.cells(1), &vec![0xAAA]);

        let mut host = FakeHost::new();
        host.expect(GET_ENTITY_MODEL, [0xAAA, 0])
            .expect(IS_THIS_MODEL_A_BOAT, [0, 0]);
        assert!(!is_boat(&mut host, ent(1, 2)));

        let mut host = FakeHost::new();
        host.expect(IS_PED_ON_VEHICLE, [1, 0]);
        assert!(is_on_vehicle(&mut host, ent(1, 2)));
        assert_eq!(host.only(), (IS_PED_ON_VEHICLE, vec![1, 2, 0]));
    }

    #[test]
    fn blips_and_models() {
        let mut host = FakeHost::new();
        host.expect(BLIP_ADD_FOR_ENTITY, [42, 0]);
        assert_eq!(blip_add(&mut host, ent(1, 2)), 42);
        assert_eq!(
            host.only(),
            (BLIP_ADD_FOR_ENTITY, vec![0, 1, 2, 0, 0, 0, 0, 0])
        );

        // Zero blip is never removed; a live blip is cleared after removal.
        let mut host = FakeHost::new();
        let mut b = 0;
        blip_remove(&mut host, &mut b);
        assert_eq!(b, 0);
        assert!(host.removed_blips.is_empty());

        let mut host = FakeHost::new();
        let mut b = 42;
        blip_remove(&mut host, &mut b);
        assert_eq!(host.removed_blips, vec![42]);
        assert_eq!(b, 0);

        let mut host = FakeHost::new();
        host.expect(IS_MODEL_VALID, [1, 0]);
        assert!(is_model_valid(&mut host, 0xABC));
        assert_eq!(host.only(), (IS_MODEL_VALID, vec![0xABC]));

        let mut host = FakeHost::new();
        host.expect(IS_MODEL_IN_CDIMAGE, [0, 0]);
        assert!(!is_model_in_cdimage(&mut host, 0xABC));
        assert_eq!(host.only(), (IS_MODEL_IN_CDIMAGE, vec![0xABC]));

        let mut host = FakeHost::new();
        host.expect(HAS_MODEL_LOADED, [1, 0]);
        assert!(has_model_loaded(&mut host, 0xABC));
        assert_eq!(host.only(), (HAS_MODEL_LOADED, vec![0xABC]));

        let mut host = FakeHost::new();
        request_model(&mut host, 0xABC);
        assert_eq!(host.only(), (REQUEST_MODEL, vec![0xABC, 0]));

        let mut host = FakeHost::new();
        set_model_no_longer_needed(&mut host, 0xABC);
        assert_eq!(host.only(), (SET_MODEL_AS_NO_LONGER_NEEDED, vec![0xABC]));
    }

    #[test]
    fn entity_visibility_alpha_and_streaming() {
        let mut host = FakeHost::new();
        set_entity_visible(&mut host, ent(1, 2), true);
        assert_eq!(host.only(), (SET_ENTITY_VISIBLE, vec![1, 2, 1]));

        for id in [
            IS_ENTITY_VISIBLE,
            IS_ENTITY_VISIBLE_TO_SCRIPT,
            IS_ENTITY_ON_SCREEN,
            IS_PED_READY_TO_RENDER,
            IS_ENTITY_A_PED,
            IS_ENTITY_ATTACHED,
        ] {
            let mut host = FakeHost::new();
            host.expect(id, [1, 0]);
            let got = match id {
                IS_ENTITY_VISIBLE => is_entity_visible(&mut host, ent(1, 2)),
                IS_ENTITY_VISIBLE_TO_SCRIPT => is_entity_visible_to_script(&mut host, ent(1, 2)),
                IS_ENTITY_ON_SCREEN => is_entity_on_screen(&mut host, ent(1, 2)),
                IS_PED_READY_TO_RENDER => is_ped_ready_to_render(&mut host, ent(1, 2)),
                IS_ENTITY_A_PED => is_entity_a_ped(&mut host, ent(1, 2)),
                _ => is_attached(&mut host, ent(1, 2)),
            };
            assert!(got);
            assert_eq!(host.only(), (id, vec![1, 2]));
        }

        let mut host = FakeHost::new();
        host.expect(GET_ENTITY_ALPHA, [128, 0]);
        assert_eq!(get_entity_alpha(&mut host, ent(1, 2)), 128);
        assert_eq!(host.only(), (GET_ENTITY_ALPHA, vec![1, 2]));

        let mut host = FakeHost::new();
        reset_entity_alpha(&mut host, ent(1, 2));
        assert_eq!(host.only(), (RESET_ENTITY_ALPHA, vec![1, 2]));

        let mut host = FakeHost::new();
        set_entity_alpha(&mut host, ent(1, 2), 200, true);
        assert_eq!(host.only(), (SET_ENTITY_ALPHA, vec![1, 2, 200, 1]));

        let mut host = FakeHost::new();
        host.expect(GET_ENTITY_MODEL, [0xABC, 0]);
        assert_eq!(get_entity_model(&mut host, ent(1, 2)), 0xABC);
        assert_eq!(host.only(), (GET_ENTITY_MODEL, vec![1, 2]));

        let mut host = FakeHost::new();
        host.expect(GET_NUMBER_OF_STREAMING_REQUESTS, [7, 0]);
        assert_eq!(get_number_of_streaming_requests(&mut host), 7);
        assert_eq!(host.only(), (GET_NUMBER_OF_STREAMING_REQUESTS, vec![]));

        let mut host = FakeHost::new();
        let pos = v3(1.0, 2.0, 3.0);
        request_collision_at_coord(&mut host, pos);
        assert_eq!(host.only(), (REQUEST_COLLISION_AT_COORD, vec_cells(pos)));

        let mut host = FakeHost::new();
        assert!(try_set_ped_default_component_variation(&mut host, ent(1, 2)));
        assert_eq!(host.only(), (SET_PED_DEFAULT_COMPONENT_VARIATION, vec![1, 2]));

        let mut host = FakeHost::new();
        assert!(try_set_ped_random_component_variation(&mut host, ent(1, 2), 3));
        assert_eq!(
            host.only(),
            (SET_PED_RANDOM_COMPONENT_VARIATION, vec![1, 2, 3])
        );
    }

    #[test]
    fn attach_transform_and_bones() {
        let mut host = FakeHost::new();
        let off = v3(0.1, 0.2, 0.3);
        let rot = v3(1.0, 2.0, 3.0);
        attach_to_entity(
            &mut host,
            ent(1, 2),
            ent(3, 4),
            -1,
            off,
            rot,
            true,
            false,
            true,
        );
        let mut expected = vec![1u64, 2, 3, 4, 0xFFFF_FFFF];
        expected.extend(vec_cells(off));
        expected.extend(vec_cells(rot));
        expected.extend(vec![0, 1, 0, 1, 0]);
        assert_eq!(host.only(), (ATTACH_ENTITY_TO_ENTITY, expected));

        let mut host = FakeHost::new();
        detach_entity(&mut host, ent(1, 2), true, false);
        assert_eq!(host.only(), (DETACH_ENTITY, vec![1, 2, 1, 0]));

        let mut host = FakeHost::new();
        freeze_position(&mut host, ent(1, 2), true);
        assert_eq!(host.only(), (FREEZE_ENTITY_POSITION, vec![1, 2, 1]));

        let mut host = FakeHost::new();
        set_collision(&mut host, ent(1, 2), false, true);
        assert_eq!(host.only(), (SET_ENTITY_COLLISION, vec![1, 2, 0, 1, 1]));

        let mut host = FakeHost::new();
        let pos = v3(7.0, 8.0, 9.0);
        set_coords(&mut host, ent(1, 2), pos, true);
        let mut expected = vec![1u64, 2];
        expected.extend(vec_cells(pos));
        expected.extend(vec![0, 0, 0, 1, 0]);
        assert_eq!(host.only(), (SET_ENTITY_COORDS, expected));

        let mut host = FakeHost::new();
        set_coords_no_offset(&mut host, ent(1, 2), pos);
        let mut expected = vec![1u64, 2];
        expected.extend(vec_cells(pos));
        expected.extend(vec![0, 0, 0, 0]);
        assert_eq!(host.only(), (SET_ENTITY_COORDS_NO_OFFSET, expected));

        let mut host = FakeHost::new();
        set_heading(&mut host, ent(1, 2), 45.5);
        assert_eq!(
            host.only(),
            (SET_ENTITY_HEADING, vec![1, 2, 45.5f32.to_bits() as u64])
        );

        let mut host = FakeHost::new();
        host.expect(GET_PED_BONE_INDEX, [0x1234, 0]);
        assert_eq!(ped_bone_index(&mut host, ent(1, 2), 0x128), 0x1234);
        assert_eq!(host.only(), (GET_PED_BONE_INDEX, vec![1, 2, 0x128]));

        // Anim dict hashes: negative i32 is zero-extended as u32.
        let mut host = FakeHost::new();
        request_anim_dict(&mut host, -2);
        assert_eq!(host.only(), (REQUEST_ANIM_DICT, vec![0xFFFF_FFFE]));

        let mut host = FakeHost::new();
        host.expect(HAS_ANIM_DICT_LOADED, [1, 0]);
        assert!(has_anim_dict_loaded(&mut host, -2));
        assert_eq!(host.only(), (HAS_ANIM_DICT_LOADED, vec![0xFFFF_FFFE]));

        let mut host = FakeHost::new();
        remove_anim_dict(&mut host, 0x55);
        assert_eq!(host.only(), (REMOVE_ANIM_DICT, vec![0x55]));

        let mut host = FakeHost::new();
        set_can_ragdoll(&mut host, ent(1, 2), true);
        assert_eq!(host.only(), (SET_PED_CAN_RAGDOLL, vec![1, 2, 1]));

        let mut host = FakeHost::new();
        let r = vec_cells(v3(1.0, 2.0, 3.0));
        host.expect(GET_WORLD_POSITION_OF_ENTITY_BONE, [r[0], r[1]]);
        assert_eq!(world_pos_of_bone(&mut host, ent(1, 2), 5), v3(1.0, 2.0, 3.0));
        assert_eq!(
            host.only(),
            (GET_WORLD_POSITION_OF_ENTITY_BONE, vec![1, 2, 5])
        );

        let mut host = FakeHost::new();
        let world = v3(9.0, 8.0, 7.0);
        host.expect(GET_OFFSET_FROM_ENTITY_GIVEN_WORLD_COORDS, [r[0], r[1]]);
        assert_eq!(
            offset_from_world(&mut host, ent(1, 2), world),
            v3(1.0, 2.0, 3.0)
        );
        let mut expected = vec![1u64, 2];
        expected.extend(vec_cells(world));
        assert_eq!(
            host.only(),
            (GET_OFFSET_FROM_ENTITY_GIVEN_WORLD_COORDS, expected)
        );

        let mut host = FakeHost::new();
        set_no_collision_entity(&mut host, ent(1, 2), ent(3, 4), true);
        assert_eq!(
            host.only(),
            (SET_ENTITY_NO_COLLISION_ENTITY, vec![1, 2, 3, 4, 1])
        );

        let mut host = FakeHost::new();
        remove_all_no_collision_entities(&mut host, ent(5, 6));
        assert_eq!(host.only(), (REMOVE_ALL_NO_COLLISION_ENTITIES, vec![5, 6]));
    }

    #[test]
    fn health_and_damage() {
        let mut host = FakeHost::new();
        host.expect(GET_ENTITY_HEALTH, [150, 0]);
        assert_eq!(get_entity_health(&mut host, ent(1, 2)), 150);
        assert_eq!(host.only(), (GET_ENTITY_HEALTH, vec![1, 2]));

        let mut host = FakeHost::new();
        set_entity_health(&mut host, ent(1, 2), 250);
        assert_eq!(
            host.only(),
            (SET_ENTITY_HEALTH, vec![1, 2, 250, 0, 0, 0, 0])
        );

        // Damage rounding and the 1-damage floor.
        let cases: [(f32, u64); 5] = [(2.6, 3), (0.0, 1), (-3.0, 1), (4.49, 4), (10.0, 10)];
        for (damage, expected) in cases {
            let mut host = FakeHost::new();
            apply_damage_to_ped(&mut host, ent(1, 2), damage, true, ent(3, 4));
            assert_eq!(
                host.only(),
                (APPLY_DAMAGE_TO_PED, vec![1, 2, expected, 1, 3, 4, 0, 0]),
                "damage {damage}"
            );
        }
        let mut host = FakeHost::new();
        apply_damage_to_ped(&mut host, ent(1, 2), 5.0, false, ent(3, 4));
        assert_eq!(
            host.only(),
            (APPLY_DAMAGE_TO_PED, vec![1, 2, 5, 0, 3, 4, 0, 0])
        );

        let mut host = FakeHost::new();
        set_ped_combat_ability(&mut host, ent(1, 2), 2);
        assert_eq!(host.only(), (SET_PED_COMBAT_ABILITY, vec![1, 2, 2]));

        let mut host = FakeHost::new();
        set_ped_combat_attributes(&mut host, ent(1, 2), 46, true);
        assert_eq!(host.only(), (SET_PED_COMBAT_ATTRIBUTES, vec![1, 2, 46, 1]));

        let mut host = FakeHost::new();
        set_ai_melee_weapon_damage_modifier(&mut host, 2.5);
        assert_eq!(
            host.only(),
            (
                SET_AI_MELEE_WEAPON_DAMAGE_MODIFIER,
                vec![2.5f32.to_bits() as u64]
            )
        );
    }

    #[test]
    fn joaat_and_hash_key() {
        assert_eq!(joaat("volsphere"), 0xE63A0D71);
        assert_eq!(joaat("VOLSPHERE"), 0xE63A0D71);
        assert_eq!(get_hash_key("volsphere"), 0xE63A0D71);
        assert_eq!(joaat("weapon_pistol"), 0x1B06D571);
    }

    // ---------------------------------------------------------------- stateful latches / ped_simulated

    #[test]
    fn ped_simulated_loop() {
        // True on the fourth task probe.
        let p = ent(1, 2);
        let mut host = FakeHost::new();
        host.expect(GET_IS_TASK_ACTIVE, [0, 0])
            .expect(GET_IS_TASK_ACTIVE, [0, 0])
            .expect(GET_IS_TASK_ACTIVE, [0, 0])
            .expect(GET_IS_TASK_ACTIVE, [1, 0]);
        assert!(ped_simulated(&mut host, p));
        assert_eq!(host.calls.len(), 4);
        assert_eq!(host.cells(0), &vec![1, 2, 0]);
        assert_eq!(host.cells(3), &vec![1, 2, 3]);

        // All 600 probes false.
        let mut host = FakeHost::new();
        assert!(!ped_simulated(&mut host, p));
        assert_eq!(host.calls.len(), 600);
        assert_eq!(host.cells(599), &vec![1, 2, 599]);

        // Fault on the first probe: stops immediately.
        let mut host = FakeHost::new();
        host.fault(GET_IS_TASK_ACTIVE, 5);
        assert!(!ped_simulated(&mut host, p));
        assert_eq!(host.calls.len(), 1);

        // Fault on the second probe: two calls then stop.
        let mut host = FakeHost::new();
        host.fault_from(GET_IS_TASK_ACTIVE, 1);
        assert!(!ped_simulated(&mut host, p));
        assert_eq!(host.calls.len(), 2);
    }

    #[test]
    fn static_latches_and_grapple() {
        // These latches are process-wide, so this is the only test that touches them.
        TARGET_NATIVES_OFF.store(false, Ordering::Relaxed);
        GRAPPLE_OFF.store(false, Ordering::Relaxed);
        NEARBY_OFF.store(false, Ordering::Relaxed);

        let p = ent(1, 2);
        let t = ent(3, 4);

        // --- target natives: ped not simulated -> no call, no latch.
        let mut host = FakeHost::new();
        host.fault(GET_IS_TASK_ACTIVE, 5);
        assert_eq!(get_current_target_for_ped(&mut host, p), Entity::default());
        assert_eq!(host.ids(), vec![GET_IS_TASK_ACTIVE]);
        assert!(!TARGET_NATIVES_OFF.load(Ordering::Relaxed));

        // --- target natives: simulated, clean call returns the entity.
        let mut host = FakeHost::new();
        host.expect(GET_IS_TASK_ACTIVE, [1, 0])
            .expect(GET_CURRENT_TARGET_FOR_PED, [0x11, 0x22]);
        assert_eq!(get_current_target_for_ped(&mut host, p), ent(0x11, 0x22));
        assert_eq!(
            host.ids(),
            vec![GET_IS_TASK_ACTIVE, GET_CURRENT_TARGET_FOR_PED]
        );
        assert_eq!(host.cells(1), &vec![1, 2]);

        let mut host = FakeHost::new();
        host.expect(GET_IS_TASK_ACTIVE, [1, 0])
            .expect(GET_MELEE_TARGET_FOR_PED, [0x33, 0x44]);
        assert_eq!(get_melee_target_for_ped(&mut host, p), ent(0x33, 0x44));

        // --- target natives: a fault latches them off for good.
        let mut host = FakeHost::new();
        host.expect(GET_IS_TASK_ACTIVE, [1, 0])
            .expect(GET_MELEE_TARGET_FOR_PED, [0x33, 0x44])
            .fault(GET_MELEE_TARGET_FOR_PED, 9);
        assert_eq!(get_melee_target_for_ped(&mut host, p), Entity::default());
        assert!(TARGET_NATIVES_OFF.load(Ordering::Relaxed));
        assert_eq!(
            host.ids(),
            vec![GET_IS_TASK_ACTIVE, GET_MELEE_TARGET_FOR_PED]
        );

        let mut host = FakeHost::new();
        assert_eq!(get_current_target_for_ped(&mut host, p), Entity::default());
        assert!(host.calls.is_empty());

        // --- grapple: guards, block layout, latch.
        let mut host = FakeHost::new();
        assert!(!task_grapple(&mut host, p, t));
        assert_eq!(host.ids(), vec![DOES_ENTITY_EXIST]);

        let mut host = FakeHost::new();
        host.expect(DOES_ENTITY_EXIST, [1, 0])
            .expect(DOES_ENTITY_EXIST, [0, 0]);
        assert!(!task_grapple(&mut host, p, t));
        assert_eq!(host.ids(), vec![DOES_ENTITY_EXIST, DOES_ENTITY_EXIST]);

        let sim: NativeRet = [1, 0];
        let mut host = FakeHost::new();
        host.expect(DOES_ENTITY_EXIST, [1, 0])
            .expect(DOES_ENTITY_EXIST, [1, 0])
            .expect(GET_IS_TASK_ACTIVE, sim)
            .fault(GET_IS_TASK_ACTIVE, 5);
        assert!(!task_grapple(&mut host, p, t));
        // p simulated, target not: stops at the target's probe.
        assert_eq!(
            host.ids(),
            vec![
                DOES_ENTITY_EXIST,
                DOES_ENTITY_EXIST,
                GET_IS_TASK_ACTIVE,
                GET_IS_TASK_ACTIVE
            ]
        );
        assert!(host.grapple_blocks.is_empty());

        // Both simulated, hook succeeds: block carries p at 0x00 and target at 0x10, rest zero.
        let mut host = FakeHost::new();
        host.expect(DOES_ENTITY_EXIST, [1, 0])
            .expect(DOES_ENTITY_EXIST, [1, 0])
            .expect(GET_IS_TASK_ACTIVE, sim)
            .expect(GET_IS_TASK_ACTIVE, sim);
        host.grapple_ok = true;
        assert!(task_grapple(&mut host, p, t));
        assert_eq!(host.grapple_blocks.len(), 1);
        let block = host.grapple_blocks[0];
        assert_eq!(&block[0..8], &p.a.to_le_bytes());
        assert_eq!(&block[8..16], &p.b.to_le_bytes());
        assert_eq!(&block[16..24], &t.a.to_le_bytes());
        assert_eq!(&block[24..32], &t.b.to_le_bytes());
        assert!(block[32..].iter().all(|&b| b == 0));
        let block2 = grapple_block(p, t);
        assert_eq!(block, block2);
        assert!(!GRAPPLE_OFF.load(Ordering::Relaxed));

        // Hook failure latches it off.
        let mut host = FakeHost::new();
        host.expect(DOES_ENTITY_EXIST, [1, 0])
            .expect(DOES_ENTITY_EXIST, [1, 0])
            .expect(GET_IS_TASK_ACTIVE, sim)
            .expect(GET_IS_TASK_ACTIVE, sim);
        host.grapple_ok = false;
        assert!(!task_grapple(&mut host, p, t));
        assert!(GRAPPLE_OFF.load(Ordering::Relaxed));
        let mut host = FakeHost::new();
        assert!(!task_grapple(&mut host, p, t));
        assert!(host.calls.is_empty());

        // --- nearby_peds: clean list decodes.
        GRAPPLE_OFF.store(false, Ordering::Relaxed);
        let bytes = ped_list(2, 4, 16, &[(0xAA, 0xBB), (0xCC, 0xDD)]);
        let mut host = FakeHost::new();
        host.expect(DOES_ENTITY_EXIST, [1, 0]);
        host.nearby = Some(bytes.clone());
        assert_eq!(
            nearby_peds(&mut host, p),
            vec![ent(0xAA, 0xBB), ent(0xCC, 0xDD)]
        );
        assert_eq!(host.ids(), vec![DOES_ENTITY_EXIST]);
        assert!(!NEARBY_OFF.load(Ordering::Relaxed));

        // Missing list: empty, no latch.
        let mut host = FakeHost::new();
        host.expect(DOES_ENTITY_EXIST, [1, 0]);
        assert_eq!(nearby_peds(&mut host, p), Vec::<Entity>::new());
        assert!(!NEARBY_OFF.load(Ordering::Relaxed));

        // Ped no longer exists: no list query.
        let mut host = FakeHost::new();
        host.expect(DOES_ENTITY_EXIST, [0, 0]);
        host.nearby = Some(bytes.clone());
        assert_eq!(nearby_peds(&mut host, p), Vec::<Entity>::new());
        assert_eq!(host.ids(), vec![DOES_ENTITY_EXIST]);

        // Unknown layout latches it off.
        let mut host = FakeHost::new();
        host.expect(DOES_ENTITY_EXIST, [1, 0]);
        host.nearby = Some(ped_list(1, 4, 8, &[(1, 2)]));
        assert_eq!(nearby_peds(&mut host, p), Vec::<Entity>::new());
        assert!(NEARBY_OFF.load(Ordering::Relaxed));
        let mut host = FakeHost::new();
        host.expect(DOES_ENTITY_EXIST, [1, 0]);
        host.nearby = Some(bytes.clone());
        assert_eq!(nearby_peds(&mut host, p), Vec::<Entity>::new());
        assert!(host.calls.is_empty());

        // A fault also latches it off.
        NEARBY_OFF.store(false, Ordering::Relaxed);
        let mut host = FakeHost::new();
        host.expect(DOES_ENTITY_EXIST, [1, 0]);
        host.nearby = Some(bytes);
        host.nearby_fault = 6;
        assert_eq!(nearby_peds(&mut host, p), Vec::<Entity>::new());
        assert!(NEARBY_OFF.load(Ordering::Relaxed));
        let mut host = FakeHost::new();
        host.expect(DOES_ENTITY_EXIST, [1, 0]);
        assert_eq!(nearby_peds(&mut host, p), Vec::<Entity>::new());
        assert!(host.calls.is_empty());

        // Leave the latches clean for anything else that might run.
        TARGET_NATIVES_OFF.store(false, Ordering::Relaxed);
        GRAPPLE_OFF.store(false, Ordering::Relaxed);
        NEARBY_OFF.store(false, Ordering::Relaxed);
    }
}
