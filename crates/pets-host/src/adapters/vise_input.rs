//! VISE host adapter: equivalent migration from `pet_host.rs` (§12.5 S2).

use super::*;

// ---------------------------------------------------------------------------
// input::Host (hotkeys)
// ---------------------------------------------------------------------------

impl input::Host for K9Host {
    fn now_ms(&mut self) -> u64 {
        tick_count()
    }

    fn game_foreground(&mut self) -> bool {
        platform::overlay_game_foreground(self)
    }

    fn key_down(&mut self, vk: i32) -> bool {
        let now = tick_count();
        key_is_down(vk, self.pad, &self.pulse, now)
    }

    fn start_key_thread(&mut self) -> bool {
        false
    }

    fn menu_toggle(&mut self) {
        // L1 is the only menu toggle: it is drawn by the native list menu in `gta-vi-pets`.
        // The legacy K9 overlay menu must never open, so this is deliberately a no-op.
    }

    fn menu_open(&mut self) -> bool {
        menu::menu_open(&self.menu)
    }

    fn menu_tick(&mut self) {
        let mut m = mem::take(&mut self.menu);
        menu::menu_tick(&mut m, self);
        self.menu = m;
    }

    fn pet_summon_or_dismiss(&mut self) {
        self.sync_to_pet();
        pet::pet_summon_or_dismiss(self);
        self.sync_from_pet();
    }

    fn pet_cmd_follow(&mut self) {
        self.sync_to_pet();
        pet::pet_cmd_follow(self);
        self.sync_from_pet();
    }

    fn pet_cmd_sit(&mut self) {
        self.sync_to_pet();
        pet::pet_cmd_sit(self);
        self.sync_from_pet();
    }

    fn pet_cmd_come(&mut self) {
        self.sync_to_pet();
        pet::pet_cmd_come(self);
        self.sync_from_pet();
    }

    fn pet_cmd_attack(&mut self, aimed_only: bool) {
        self.sync_to_pet();
        pet::pet_cmd_attack(self, aimed_only);
        self.sync_from_pet();
    }

    fn pet_cmd_play(&mut self) {
        self.sync_to_pet();
        pet::pet_cmd_play(self);
        self.sync_from_pet();
    }

    fn pet_cmd_feed(&mut self) {
        self.sync_to_pet();
        pet::pet_cmd_feed(self);
        self.sync_from_pet();
    }

    fn pet_cmd_pet(&mut self) {
        self.sync_to_pet();
        pet::pet_cmd_pet(self);
        self.sync_from_pet();
    }

    fn pet_cmd_carry(&mut self) {
        self.sync_to_pet();
        pet::pet_cmd_carry(self);
        self.sync_from_pet();
    }

    fn pet_cmd_search(&mut self) {
        self.sync_to_pet();
        pet::pet_cmd_search(self);
        self.sync_from_pet();
    }

    fn pet_toggle_lethal(&mut self) {
        self.sync_to_pet();
        pet::pet_toggle_lethal(self);
        self.sync_from_pet();
    }

    fn watch_toggle(&mut self) {
        platform::watch_toggle();
    }

    fn pet_cmd_roam(&mut self) {
        self.sync_to_pet();
        pet::pet_cmd_roam(self);
        self.sync_from_pet();
    }

    fn bird_view_toggle(&mut self) {
        self.live_action(crate::adapters::live::LiveAction::BirdViewToggle);
    }

    fn mark_enemy(&mut self) {
        self.live_action(crate::adapters::live::LiveAction::MarkEnemy);
    }

    fn mount_ride(&mut self) {
        self.live_action(crate::adapters::live::LiveAction::MountRide);
    }

    fn saddle_bag(&mut self) {
        self.live_action(crate::adapters::live::LiveAction::SaddleBag);
    }

    fn handover_weapon(&mut self) {
        self.live_action(crate::adapters::live::LiveAction::HandoverWeapon);
    }

    fn carry_bag(&mut self) {
        self.live_action(crate::adapters::live::LiveAction::CarryBag);
    }

    fn contraband_bring(&mut self) {
        self.live_action(crate::adapters::live::LiveAction::ContrabandBring);
    }
}

// ---------------------------------------------------------------------------
// menu::Host (F6 menu)
