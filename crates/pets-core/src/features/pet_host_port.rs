//! Domain-side host port for the K9 state machine (§12.5 S2 equivalent extraction).
//! Child module of `pet` so the existing `Host` trait stays identical.

use super::*;

// Host: every native / platform call, defaulting to silent no-ops.
// ---------------------------------------------------------------------------

/// The platform and native surface `pet.cpp` used: `natives.cpp`, the spawn queue
/// (`cp_spawn.h`), the overlay (`cp_overlay.h`), the whistle, the look tick and the watcher.
pub trait Host {
    // --- time / platform ---
    /// `GetTickCount64()`.
    fn now_ms(&mut self) -> u64 {
        0
    }
    /// `GetAsyncKeyState(VK_LBUTTON) & 0x8000`.
    fn lmb_down(&mut self) -> bool {
        false
    }
    /// `overlay_game_foreground()`.
    fn game_foreground(&mut self) -> bool {
        false
    }
    /// `natives::joaat`.
    fn joaat(&mut self, s: &str) -> u32 {
        joaat(s)
    }
    /// `native_exists`.
    fn native_exists(&mut self, _id: u64) -> bool {
        true
    }
    /// `native_last_fault()`: 0 = no fault.
    fn native_last_fault(&mut self) -> u32 {
        0
    }

    // --- spawn queue (`cp_spawn.h`) ---
    fn spawn_request(&mut self, _model: u64, _pos: Vector3, _heading: f32, _kind: SpawnKind, _label: &str) -> bool {
        true
    }
    fn spawn_tick(&mut self) -> SpawnTick {
        SpawnTick::Pending
    }
    fn spawn_busy(&mut self) -> bool {
        false
    }
    fn spawn_cancel(&mut self) {}
    fn spawn_live_pinned(&mut self) -> bool {
        false
    }
    fn spawn_live_pin_handle(&mut self) -> u32 {
        0
    }
    fn spawn_unpin_live(&mut self) {}
    fn give_weapon_tick(&mut self) {}
    fn give_weapon(&mut self, _ped: Ped, _weapon: u32) -> bool {
        false
    }

    // --- overlay / sound / watch / looks ---
    fn toast(&mut self, _text: &str, _kind: ToastKind, _ms: i32) {}
    fn set_hud_enabled(&mut self, _on: bool) {}
    fn whistle(&mut self, _volume: i32) {}
    fn watch_tick(&mut self) {}
    fn look_tick(&mut self) {}
    fn look_busy(&mut self) -> bool {
        false
    }
    fn wear_look(&mut self, _ped: Ped, _look: u32) -> bool {
        false
    }
    /// `PED::_GET_EQUIPPED_OUTFIT_FOR_PED`: the ped's current outfit, 0 when unknown.
    fn equipped_look(&mut self, _ped: Ped) -> u32 {
        0
    }
    /// Outcome of an accepted `wear_look` request: `Some(true)` applied+saved, `Some(false)`
    /// refused/timed out (the host logged `outfit: refused ... reason=...`), `None` in flight
    /// or no request. Separates request acceptance from the real `§5.5` apply so `gets` is
    /// never logged for a request that later fails.
    fn look_wear_result(&mut self, _ped: Ped, _look: u32) -> Option<bool> {
        None
    }

    // --- natives (`cp_natives.h`) ---
    fn player_ped(&mut self) -> Ped {
        Ped::default()
    }
    fn player_index(&mut self) -> i32 {
        0
    }
    fn does_exist(&mut self, _e: Entity) -> bool {
        false
    }
    fn is_dead(&mut self, _e: Entity) -> bool {
        true
    }
    fn damaged_by(&mut self, _e: Entity, _by: Entity) -> bool {
        false
    }
    fn in_game(&mut self) -> bool {
        true
    }
    fn coords(&mut self, _e: Entity) -> Vector3 {
        Vector3::default()
    }
    fn heading(&mut self, _e: Entity) -> f32 {
        0.0
    }
    fn offset_from(&mut self, _e: Entity, _off: Vector3) -> Vector3 {
        Vector3::default()
    }
    fn set_mission(&mut self, _e: Entity) {}
    fn set_invincible(&mut self, _e: Entity, _on: bool) {}
    fn delete_entity(&mut self, _e: Entity) {}
    /// Restores ambient/wild AI and native combat/target attributes on release (design §2.3).
    fn restore_wild_ai(&mut self, _p: Ped) {}
    fn in_any_vehicle(&mut self, _p: Ped) -> bool {
        false
    }
    fn vehicle_using(&mut self, _p: Ped) -> Vehicle {
        Vehicle::default()
    }
    fn set_blocking(&mut self, _p: Ped, _on: bool) {}
    fn set_rel_group(&mut self, _p: Ped, _g: u32) {}
    fn set_rel_group_default(&mut self, _p: Ped, _g: u32) {}
    fn get_rel_group(&mut self, _p: Ped) -> u32 {
        0
    }
    fn set_rel_between(&mut self, _rel: i32, _a: u32, _b: u32) {}
    fn get_player_group(&mut self, _player: i32) -> i32 {
        0
    }
    fn set_ped_as_group_member(&mut self, _p: Ped, _group: i32) {}
    fn set_can_attack_friendly(&mut self, _p: Ped, _can: bool, _p2: bool) {}
    fn set_ped_can_be_targetted_by_player(&mut self, _p: Ped, _player: i32, _on: bool) {}
    fn set_ped_can_be_targetted(&mut self, _p: Ped, _on: bool) {}
    fn set_damage_from_group(&mut self, _e: Entity, _can: bool, _group: u32) {}
    fn is_ped_in_combat(&mut self, _p: Ped, _target: Ped) -> bool {
        false
    }
    fn get_current_target_for_ped(&mut self, _p: Ped) -> Entity {
        Entity::default()
    }
    fn get_melee_target_for_ped(&mut self, _p: Ped) -> Ped {
        Ped::default()
    }
    fn is_ped_responding_to_threat(&mut self, _p: Ped) -> bool {
        false
    }
    fn set_ped_owns_animal(&mut self, _owner: Ped, _animal: Ped, _p2: i32) {}
    fn clear_ped_combat_group(&mut self, _p: Ped) {}
    fn set_move_rate(&mut self, _p: Ped, _r: f32) {}
    fn clear_tasks(&mut self, _p: Ped, _immediate: bool) {}
    fn task_follow(&mut self, _p: Ped, _t: Entity) {}
    fn task_go_to(&mut self, _p: Ped, _t: Entity) {}
    fn task_go_to_entity(&mut self, _p: Ped, _t: Entity, _stop_at: f32, _speed: f32) {}
    fn task_go_to_coord(&mut self, _p: Ped, _at: Vector3, _speed: f32) {}
    fn task_stand(&mut self, _p: Ped, _ms: i32) {}
    fn task_wander_in_area(&mut self, _p: Ped, _center: Vector3, _radius: f32, _min_len: f32, _wait_s: f32) {}
    fn task_combat(&mut self, _p: Ped, _t: Entity, _animal: bool) {}
    fn task_leave_veh(&mut self, _p: Ped, _v: Vehicle, _flags: i32) {}
    fn task_leave_any(&mut self, _p: Ped) {}
    fn seat_free(&mut self, _v: Vehicle, _seat: i32) -> bool {
        false
    }
    fn is_ped_in_vehicle(&mut self, _p: Ped, _v: Vehicle, _at_get_in: bool) -> bool {
        false
    }
    fn is_on_vehicle(&mut self, _p: Ped) -> bool {
        false
    }
    fn is_boat(&mut self, _v: Vehicle) -> bool {
        false
    }
    fn is_entity_a_ped(&mut self, _e: Entity) -> bool {
        false
    }
    fn entity_bone_index_by_name(&mut self, _e: Entity, _name_hash: u32) -> i32 {
        -1
    }
    fn ped_bone_index(&mut self, _p: Ped, _bone_id: i32) -> i32 {
        -1
    }
    fn attach_to_entity(
        &mut self,
        _child: Entity,
        _parent: Entity,
        _bone: i32,
        _offset: Vector3,
        _rot: Vector3,
        _soft: bool,
        _collision: bool,
        _is_ped: bool,
    ) {
    }
    fn detach_entity(&mut self, _e: Entity, _dynamic: bool, _collision: bool) {}
    fn is_attached(&mut self, _e: Entity) -> bool {
        false
    }
    fn freeze_position(&mut self, _e: Entity, _on: bool) {}
    fn set_collision(&mut self, _e: Entity, _enabled: bool, _keep_physics: bool) {}
    fn set_coords(&mut self, _e: Entity, _pos: Vector3, _clear_area: bool) {}
    fn set_coords_no_offset(&mut self, _e: Entity, _pos: Vector3) {}
    fn set_heading(&mut self, _e: Entity, _heading: f32) {}
    fn get_ground_z(&mut self, _coords: Vector3) -> Option<f32> {
        None
    }
    fn get_safe_coord(&mut self, _coords: Vector3, _on_ground: bool, _flags: i32) -> Option<Vector3> {
        None
    }
    fn request_anim_dict(&mut self, _hash: i32) {}
    fn has_anim_dict_loaded(&mut self, _hash: i32) -> bool {
        false
    }
    fn remove_anim_dict(&mut self, _hash: i32) {}
    fn set_can_ragdoll(&mut self, _p: Ped, _on: bool) {}
    fn world_pos_of_bone(&mut self, _e: Entity, _bone: i32) -> Vector3 {
        Vector3::default()
    }
    fn offset_from_world(&mut self, _e: Entity, _world: Vector3) -> Vector3 {
        Vector3::default()
    }
    fn set_no_collision_entity(&mut self, _a: Entity, _b: Entity, _this_frame_only: bool) {}
    /// `_REMOVE_ALL_NO_COLLISION_ENTITIES`: drop the pairs a permanent `set_no_collision_entity`
    /// registered on `e`.
    fn remove_all_no_collision_entities(&mut self, _e: Entity) {}
    fn apply_damage_to_ped(&mut self, _victim: Ped, _damage: f32, _armor: bool, _source: Entity) {}
    fn set_ped_combat_ability(&mut self, _p: Ped, _ability: i32) {}
    fn set_ped_combat_attributes(&mut self, _p: Ped, _attr: i32, _on: bool) {}
    fn get_entity_health(&mut self, _e: Entity) -> i32 {
        0
    }
    fn get_entity_max_health(&mut self, _e: Entity) -> i32 {
        0
    }
    fn set_entity_health(&mut self, _e: Entity, _health: i32) {}
    fn set_ai_melee_weapon_damage_modifier(&mut self, _m: f32) {}
    fn free_aiming(&mut self, _player: i32) -> bool {
        false
    }
    fn free_aiming_at(&mut self, _player: i32, _e: Entity) -> bool {
        false
    }
    fn free_aim_target(&mut self, _player: i32) -> Option<Entity> {
        None
    }
    fn player_target(&mut self, _player: i32) -> Option<Entity> {
        None
    }
    fn task_knocked_out(&mut self, _p: Ped, _permanently: bool) {}
    fn is_ragdoll(&mut self, _p: Ped) -> bool {
        false
    }
    fn call_entity_raw(&mut self, _native: u64, _e: Entity) -> u64 {
        0
    }
    fn call_entity_entity(&mut self, _native: u64, _e: Entity) -> Entity {
        Entity::default()
    }
    fn is_task_active(&mut self, _p: Ped, _task: i32) -> bool {
        false
    }
    fn ped_simulated(&mut self, _p: Ped) -> bool {
        true
    }
    fn task_grapple(&mut self, _p: Ped, _target: Ped) -> bool {
        false
    }
    fn nearby_peds(&mut self, _p: Ped) -> Vec<Entity> {
        Vec::new()
    }
    fn relationship(&mut self, _a: Ped, _b: Ped) -> Option<u32> {
        None
    }
    fn start_scenario(&mut self, _p: Ped, _scenario: u32) {}
    fn using_scenario(&mut self, _p: Ped, _scenario: u32) -> bool {
        false
    }
    fn set_leg_ik(&mut self, _p: Ped, _mode: i32) {}
    fn create_scenario_point_on(&mut self, _on: Entity, _scenario: u32, _at: Vector3, _heading: f32) -> Entity {
        Entity::default()
    }
    fn scenario_point_exists(&mut self, _point: Entity) -> bool {
        false
    }
    fn scenario_point_coords(&mut self, _point: Entity) -> Vector3 {
        Vector3::default()
    }
    fn delete_scenario_point(&mut self, _point: Entity) {}
    fn use_scenario_point(&mut self, _p: Ped, _point: Entity) {}
    fn leave_scenario_to(&mut self, _p: Ped, _towards: Vector3) -> bool {
        false
    }
    fn leave_scenario(&mut self, _p: Ped) {}
    fn camera_heading(&mut self) -> f32 {
        0.0
    }
    fn task_bark(&mut self, _p: Ped, _at: Entity) {}
    fn stop_speaking(&mut self, _p: Ped, _stop: bool) {}
    fn speech_playing(&mut self, _p: Ped) -> bool {
        false
    }
    fn stop_speech(&mut self, _p: Ped) {}
    fn last_speech(&mut self, _p: Ped) -> u32 {
        0
    }
    fn task_turn_to(&mut self, _p: Ped, _at: Entity, _ms: i32) {}
    fn held_weapon(&mut self, _p: Ped) -> u32 {
        0
    }
    fn held_weapon_entity(&mut self, _p: Ped) -> Entity {
        Entity::default()
    }
    fn weapon_group(&mut self, _weapon: u32) -> u32 {
        0
    }
    fn closest_object(&mut self, _at: Vector3, _radius: f32, _model: u64) -> Entity {
        Entity::default()
    }
    fn forward_vector(&mut self, _e: Entity) -> Vector3 {
        Vector3::default()
    }
    fn interior_of(&mut self, _e: Entity) -> i32 {
        0
    }
    fn screen_pos(&mut self, _at: Vector3) -> Option<(f32, f32)> {
        None
    }
    fn blip_add(&mut self, _e: Entity) -> i32 {
        0
    }
    fn blip_remove(&mut self, _blip: i32) {}
    fn get_entity_model(&mut self, _e: Entity) -> u64 {
        0
    }
    fn request_collision_at_coord(&mut self, _pos: Vector3) {}
    fn set_entity_visible(&mut self, _e: Entity, _on: bool) {}
    fn reset_entity_alpha(&mut self, _e: Entity) {}
    /// Objects within radius of a point; `None` when the game would not list them.
    fn objects_near(&mut self, _at: Vector3, _radius: f32) -> Option<Vec<Entity>> {
        None
    }
    /// How long the interact key (E / gamepad X) has been held; 0 when released.
    fn interact_held_ms(&mut self) -> u64 {
        0
    }
    /// Shows or clears the world-space hold prompt.
    fn set_prompt(&mut self, _prompt: Option<&PromptSpec>) {}
    fn is_ped_in_writhe(&mut self, _p: Ped) -> bool {
        false
    }
    fn is_ped_fatally_injured(&mut self, _p: Ped) -> bool {
        false
    }
    /// `TASK_ENTER_VEHICLE` on a specific seat, waiting up to `timeout_ms`.
    fn task_enter_veh(&mut self, _p: Ped, _v: Vehicle, _seat: i32, _timeout_ms: i32) {}
    fn set_ped_into_vehicle(&mut self, _p: Ped, _v: Vehicle, _seat: i32) {}
    fn entity_velocity(&mut self, _e: Entity) -> Vector3 {
        Vector3::default()
    }
    /// Optional platform hook: a known vehicle class for this vehicle.
    fn vehicle_class(&mut self, _veh: Vehicle) -> Option<VehicleClass> {
        None
    }
}

