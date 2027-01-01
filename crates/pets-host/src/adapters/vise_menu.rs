//! VISE host adapter: equivalent migration from `pet_host.rs` (§12.5 S2).

use super::*;

// ---------------------------------------------------------------------------

impl menu::Host for K9Host {
    fn settings(&self) -> &Settings {
        &self.settings
    }

    fn settings_mut(&mut self) -> &mut Settings {
        &mut self.settings
    }

    fn pet_state(&self) -> &menu::PetState {
        &self.menu_pet
    }

    fn show_hud(&mut self) -> bool {
        self.config.show_hud
    }

    fn now_ms(&mut self) -> u64 {
        tick_count()
    }

    fn take_key(&mut self, vk: i32) -> bool {
        self.poll_aux_keys();
        let now = tick_count();
        self.keys.take(vk, now)
    }

    fn show_menu(&mut self, on: bool) {
        platform::overlay_show_menu(&mut self.overlay, on);
    }

    fn set_menu_lines(&mut self, lines: &[String], icons: &[i32], cursor: usize) {
        platform::overlay_set_menu_lines(&mut self.overlay, lines, icons, cursor as i32);
    }

    fn set_menu_words(&mut self, title: &str, on_word: &str, off_word: &str) {
        platform::overlay_set_menu_words(
            &mut self.overlay,
            Some(title),
            Some(on_word),
            Some(off_word),
        );
    }

    fn set_hud_state(&mut self, state: &HudState) {
        platform::overlay_set_hud_state(&mut self.overlay, state);
    }

    fn set_hud_enabled(&mut self, on: bool) {
        platform::overlay_set_hud_enabled(&mut self.overlay, on);
    }

    fn set_hud_pos(&mut self, pos: i32) {
        platform::overlay_set_hud_pos(&mut self.overlay, pos);
    }

    fn toast(&mut self, text: &str) {
        let mut ov = mem::take(&mut self.overlay);
        platform::overlay_toast(&mut ov, self, text, 0);
        self.overlay = ov;
    }

    fn mark_dirty(&mut self) {
        pet::pet_set_dirty(true);
    }

    fn pet_save_now(&mut self) {
        self.sync_to_pet();
        pet::pet_save_now();
        self.sync_from_pet();
    }

    fn pet_toggle_species(&mut self) {
        self.sync_to_pet();
        pet::pet_toggle_species();
        self.sync_from_pet();
    }

    fn pet_cycle_breed(&mut self, dir: i32) {
        self.sync_to_pet();
        pet::pet_cycle_breed(dir);
        self.sync_from_pet();
    }

    fn pet_cycle_name(&mut self, dir: i32) {
        self.sync_to_pet();
        pet::pet_cycle_name(dir);
        self.sync_from_pet();
    }

    fn pet_look_step(&mut self, dir: i32) {
        self.sync_to_pet();
        pet::pet_look_step(dir);
        self.sync_from_pet();
    }

    fn pet_bond_state(&mut self) -> Option<(u8, u8)> {
        pet::pet_with(|p| p.bond_state())
    }

    fn pet_roster_info(&mut self) -> (usize, usize) {
        pet::pet_with(|p| p.roster_info())
    }

    fn pet_roster_step(&mut self, dir: i32) {
        pet::pet_with(|p| p.roster_step(dir));
    }

    fn pet_roster_activate(&mut self) {
        self.sync_to_pet();
        {
            let host: &mut dyn pet::Host = self;
            pet::pet_with(|p| p.roster_activate(host));
        }
        self.sync_from_pet();
    }

    fn pet_seat_key(&mut self) -> &'static str {
        pet::pet_with(|p| p.seat_key())
    }

    fn pet_seat_step(&mut self, dir: i32) {
        self.sync_to_pet();
        pet::pet_with(|p| p.seat_step(dir));
        self.sync_from_pet();
    }

    fn pet_summon_or_dismiss(&mut self) {
        self.sync_to_pet();
        pet::pet_summon_or_dismiss(self);
        self.sync_from_pet();
    }

    fn pet_cmd_carry(&mut self) {
        self.sync_to_pet();
        pet::pet_cmd_carry(self);
        self.sync_from_pet();
    }

    fn pet_cmd_roam(&mut self) {
        self.sync_to_pet();
        pet::pet_cmd_roam(self);
        self.sync_from_pet();
    }

    fn pet_toggle_home(&mut self) {
        self.sync_to_pet();
        pet::pet_toggle_home(self);
        self.sync_from_pet();
    }

    fn pet_apply_invincible(&mut self) {
        self.sync_to_pet();
        pet::pet_apply_invincible(self);
        self.sync_from_pet();
    }

    fn pet_at_home(&mut self) -> bool {
        self.sync_to_pet();
        let r = pet::pet_at_home(self);
        self.sync_from_pet();
        r
    }

    fn pet_defend_state(&mut self) -> i32 {
        self.sync_to_pet();
        let r = pet::pet_defend_state();
        self.sync_from_pet();
        r
    }

    fn pet_lethal(&mut self) -> bool {
        self.sync_to_pet();
        let r = pet::pet_lethal();
        self.sync_from_pet();
        r
    }

    fn pet_hurt(&mut self) -> bool {
        pet::pet_hurt(self)
    }

    fn pet_health_fraction(&mut self) -> f32 {
        pet::pet_health_fraction(self)
    }

    fn pet_sniff_info(&mut self) -> menu::SniffInfo {
        match pet::pet_sniff_info(self) {
            Some(i) => menu::SniffInfo {
                phase: i.phase,
                metres: i.metres,
                dir: i.dir,
                drug: i.drug.map(str::to_string),
            },
            None => menu::SniffInfo::default(),
        }
    }
}

// ---------------------------------------------------------------------------
// hud_vis::Host (HUD visibility)
