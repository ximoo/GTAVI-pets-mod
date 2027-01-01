//! Global `Pet` singleton and `cp_pet.h` function wrappers (§12.5 S2 extraction).

use super::*;

// Module-level singleton and the `cp_pet.h` function wrappers.
// ---------------------------------------------------------------------------

static PET: OnceLock<Mutex<Pet>> = OnceLock::new();

fn pet_lock() -> std::sync::MutexGuard<'static, Pet> {
    PET.get_or_init(|| Mutex::new(Pet::default()))
        .lock()
        .unwrap_or_else(|e| e.into_inner())
}

/// Borrows the global pet for the duration of `f` (`pet_state` / `pet_settings` in the C++ API).
pub fn pet_with<R>(f: impl FnOnce(&mut Pet) -> R) -> R {
    let mut p = pet_lock();
    f(&mut p)
}

/// `pet_state()`: a snapshot of the global `PetState`.
pub fn pet_state() -> PetState {
    pet_lock().st.clone()
}

/// `pet_settings()`: a snapshot of the global `Settings`.
pub fn pet_settings() -> Settings {
    pet_lock().settings.clone()
}

/// `pet_dirty()`: whether settings need saving.
pub fn pet_dirty() -> bool {
    pet_lock().dirty
}

/// `pet_dirty() = d`: the menu marks settings dirty after changing them.
pub fn pet_set_dirty(d: bool) {
    pet_lock().dirty = d;
}

/// `pet_init(st, s)`.
pub fn pet_init(host: &mut dyn Host, st: PetState, s: Settings) {
    pet_lock().init(host, st, s);
}

/// `pet_set_data_dir(dir)`.
pub fn pet_set_data_dir(dir: Option<PathBuf>) {
    pet_lock().set_data_dir(dir);
}

/// `pet_save_now()`.
pub fn pet_save_now() {
    pet_lock().save_now();
}

/// `pet_apply_config(cfg)`.
pub fn pet_apply_config(host: &mut dyn Host, cfg: &Config) {
    pet_lock().apply_config(host, cfg);
}

/// `pet_breed(st, s)`.
pub fn pet_breed() -> &'static crate::breeds::Breed {
    pet_lock().breed()
}

/// `pet_name(st, s)`.
pub fn pet_name() -> String {
    pet_lock().name().to_string()
}

/// `pet_alive(st)`.
pub fn pet_alive(host: &mut dyn Host) -> bool {
    pet_lock().alive(host)
}

/// `pet_ops_locked()`.
pub fn pet_ops_locked() -> bool {
    pet_lock().ops_locked()
}

/// `pet_ops_ready()`.
pub fn pet_ops_ready() -> bool {
    pet_lock().ops_ready()
}

/// `pet_cycle_breed(dir)`.
pub fn pet_cycle_breed(dir: i32) {
    pet_lock().cycle_breed(dir);
}

/// `pet_cycle_name(dir)`.
pub fn pet_cycle_name(dir: i32) {
    pet_lock().cycle_name(dir);
}

/// `pet_toggle_species()`.
pub fn pet_toggle_species() {
    pet_lock().toggle_species();
}

/// Boot-time auto-summon of a `Dismissed` companion; never dismisses or releases.
pub fn pet_boot_summon(host: &mut dyn Host) {
    pet_lock().boot_summon(host);
}

/// `pet_summon_or_dismiss()`.
pub fn pet_summon_or_dismiss(host: &mut dyn Host) {
    pet_lock().summon_or_dismiss(host);
}

/// Release the active companion in one step (D2: farewell → wild AI → archive `Released`,
/// never `delete_entity`). Returns false when the op lock or post-spawn cooldown refuses.
pub fn pet_release_active(host: &mut dyn Host) -> bool {
    pet_lock().release_active(host)
}

/// `pet_test_spawn_human()`.
pub fn pet_test_spawn_human(host: &mut dyn Host) {
    pet_lock().test_spawn_human(host);
}

/// `pet_cmd_follow()`.
pub fn pet_cmd_follow(host: &mut dyn Host) {
    pet_lock().cmd_follow(host);
}

/// `pet_cmd_sit()`.
pub fn pet_cmd_sit(host: &mut dyn Host) {
    pet_lock().cmd_sit(host);
}

/// `pet_cmd_come()`.
pub fn pet_cmd_come(host: &mut dyn Host) {
    pet_lock().cmd_come(host);
}

/// `pet_cmd_attack(aimed_only)`.
pub fn pet_cmd_attack(host: &mut dyn Host, aimed_only: bool) {
    pet_lock().cmd_attack(host, aimed_only);
}

/// `pet_look_step(dir)`.
pub fn pet_look_step(dir: i32) {
    pet_lock().look_step(dir);
}

/// `pet_look_label()`: "3 of 8".
pub fn pet_look_label() -> String {
    pet_lock().look_label()
}

/// `pet_look_position()`: (0-based index or -1, count) of the pet's current look.
pub fn pet_look_position() -> (i32, i32) {
    pet_lock().look_position()
}

/// `pet_cmd_play()`.
pub fn pet_cmd_play(host: &mut dyn Host) {
    pet_lock().cmd_play(host);
}

/// `pet_sniff_label()`: "On a scent: 8 m, left"; empty = not looking for drugs.
pub fn pet_sniff_label(host: &mut dyn Host) -> String {
    pet_lock().sniff_label(host)
}

/// `pet_sniff_info()`: phase / metres / dir / drug.
pub fn pet_sniff_info(host: &mut dyn Host) -> Option<SniffInfo> {
    pet_lock().sniff_info(host)
}

/// `pet_defend_state()`: 0 defends by itself, 1 passive, 2 attacks switched off.
pub fn pet_defend_state() -> i32 {
    pet_lock().defend_state()
}

/// `pet_health_fraction()`: 0..1; 1 with no pet out.
pub fn pet_health_fraction(host: &mut dyn Host) -> f32 {
    pet_lock().health_fraction(host)
}

/// `pet_cmd_search()`.
pub fn pet_cmd_search(host: &mut dyn Host) {
    pet_lock().cmd_search(host);
}

/// `pet_toggle_lethal()`.
pub fn pet_toggle_lethal(host: &mut dyn Host) {
    pet_lock().toggle_lethal(host);
}

/// `pet_lethal()`.
pub fn pet_lethal() -> bool {
    pet_lock().is_lethal()
}

/// `pet_hurt()`.
pub fn pet_hurt(host: &mut dyn Host) -> bool {
    pet_lock().hurt(host)
}

/// `pet_apply_invincible()`.
pub fn pet_apply_invincible(host: &mut dyn Host) {
    pet_lock().apply_invincible(host);
}

/// `pet_toggle_home()`.
pub fn pet_toggle_home(host: &mut dyn Host) {
    pet_lock().toggle_home(host);
}

/// `pet_at_home()`.
pub fn pet_at_home(host: &mut dyn Host) -> bool {
    pet_lock().at_home(host)
}

/// `pet_cmd_feed()`.
pub fn pet_cmd_feed(host: &mut dyn Host) {
    pet_lock().cmd_feed(host);
}

/// `pet_cmd_pet()`.
pub fn pet_cmd_pet(host: &mut dyn Host) {
    pet_lock().cmd_pet(host);
}

/// `pet_cmd_carry()`.
pub fn pet_cmd_carry(host: &mut dyn Host) {
    pet_lock().cmd_carry(host);
}

/// `pet_cmd_roam()`.
pub fn pet_cmd_roam(host: &mut dyn Host) {
    pet_lock().cmd_roam(host);
}

/// `pet_tick()`: one tick of the companion state machine.
pub fn pet_tick(host: &mut dyn Host) {
    pet_lock().tick(host);
}

/// `pet_tick_kill_switch()`: `enabled = 0` tick — no spawn, no interaction, no roster writes.
pub fn pet_tick_kill_switch(host: &mut dyn Host) {
    pet_lock().tick_kill_switch(host);
}

/// `pet_hud_state()`: the HUD card model for the current frame.
pub fn pet_hud_state(host: &mut dyn Host) -> HudState {
    pet_lock().hud_state(host)
}

