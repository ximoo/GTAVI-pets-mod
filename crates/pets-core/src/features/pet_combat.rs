//! K9 Combat / hold / pin / owner protection (§12.5 S2 equivalent extraction from `pet.rs`).
//! Child module of `pet`: method bodies are carried over verbatim.

use super::*;

impl Pet {
    // -----------------------------------------------------------------------
    // Orphans
    // -----------------------------------------------------------------------

    pub(crate) fn orphan_push(&mut self, host: &mut dyn Host, p: Ped) {
        if !p.valid() {
            return;
        }
        if self.orphan_n < K_ORPHAN_CAP {
            self.orphans[self.orphan_n] = p;
            self.orphan_n += 1;
            return;
        }
        host.delete_entity(p);
    }

    pub(crate) fn orphan_cleanup(&mut self, host: &mut dyn Host) {
        for i in 0..self.orphan_n {
            let p = self.orphans[i];
            if !p.valid() {
                continue;
            }
            if host.does_exist(p) {
                logf!("pet cleanup: deleting orphan ped a={:016X} b={:016X}", p.a, p.b);
                host.delete_entity(p);
            }
            self.orphans[i] = Ped::default();
        }
        self.orphan_n = 0;
    }

    // -----------------------------------------------------------------------
    // Hold / pin (police-dog takedown)
    // -----------------------------------------------------------------------

    pub(crate) fn hold_unprotect(&mut self, host: &mut dyn Host, t: Entity) -> bool {
        let exists = host.does_exist(t);
        if host.native_last_fault() != 0 {
            return false;
        }
        if !exists {
            return true;
        }
        host.set_invincible(t, false);
        host.native_last_fault() == 0
    }

    pub(crate) fn hold_retry_pending(&mut self, host: &mut dyn Host, force: bool) {
        if !self.hold_pending.valid() {
            return;
        }
        if !force && self.hold_pending_due != 0 {
            if host.does_exist(self.hold_pending)
                && (host.call_entity_raw(NATIVE_GET_PED_IS_BEING_GRAPPLED, self.hold_pending) & 0xff) != 0
            {
                self.hold_pending_due = self.script_ms + K_HOLD_RELEASE_MS;
            }
            if self.script_ms < self.hold_pending_due {
                return;
            }
        }
        let t = self.hold_pending;
        if self.hold_unprotect(host, t) {
            logf!("hold: pending release done");
            self.hold_pending = Entity::default();
        }
    }

    pub(crate) fn pin_unpin(&mut self, host: &mut dyn Host, t: Entity) -> bool {
        let exists = host.does_exist(t);
        if host.native_last_fault() != 0 {
            return false;
        }
        if !exists {
            return true;
        }
        host.clear_tasks(t, true);
        host.native_last_fault() == 0
    }

    pub(crate) fn pin_retry_pending(&mut self, host: &mut dyn Host) {
        if self.pin_pending.valid() {
            let t = self.pin_pending;
            if self.pin_unpin(host, t) {
                logf!("pin: pending release done");
                self.pin_pending = Entity::default();
            }
        }
    }

    pub(crate) fn pin_release(&mut self, host: &mut dyn Host, why: &str) {
        if !self.pin_target.valid() {
            return;
        }
        let t = self.pin_target;
        self.pin_target = Entity::default();
        if self.pin_unpin(host, t) {
            logf!("pin: released ({})", why);
        } else {
            logf!("pin: release did not go through ({}) - will retry", why);
            if self.pin_pending.valid() && !same_entity(self.pin_pending, t) {
                self.pin_retry_pending(host);
            }
            self.pin_pending = t;
        }
    }

    pub(crate) fn pin_tick(&mut self, host: &mut dyn Host, t: Entity, d: f32) {
        if self.pin_target.valid() {
            let c = host.coords(t);
            if host.native_last_fault() == 0 && dist3(c, self.pin_pos) > 2.5 {
                self.pin_release(host, "moved off pin spot");
            }
            return;
        }
        if d > 1.6 || !self.cfg.hold_takedown {
            return;
        }
        host.task_knocked_out(t, true);
        let f = host.native_last_fault();
        if f == 0 {
            self.pin_target = t;
            self.pin_pos = host.coords(t);
            if self.pin_pending.valid() && same_entity(self.pin_pending, t) {
                self.pin_pending = Entity::default();
            }
        }
        logf!("pin: takedown ok={} fault={} dist={:.2}", f == 0, f, d);
    }

    pub(crate) fn hold_release(&mut self, host: &mut dyn Host, why: &str) {
        if !self.hold_active {
            return;
        }
        self.hold_active = false;
        let t = self.hold_target;
        self.hold_target = Entity::default();
        if !self.hold_protected {
            logf!("hold: released ({})", why);
            return;
        }
        self.hold_protected = false;
        logf!("hold: released ({}), protection ends in {} ms", why, K_HOLD_RELEASE_MS);
        if self.hold_pending.valid() && !same_entity(self.hold_pending, t) {
            self.hold_retry_pending(host, true);
        }
        self.hold_pending = t;
        self.hold_pending_due = self.script_ms + K_HOLD_RELEASE_MS;
    }

    pub(crate) fn hold_begin(&mut self, host: &mut dyn Host, t: Entity) {
        self.hold_release(host, "new target");
        if !self.cfg.attack_hold {
            return;
        }
        self.hold_attack = true;
        self.hold_target = t;
        self.hold_active = true;
        self.hold_protected = false;
        self.hold_floor_bad = false;
        self.hold_player_shoots = false;
        self.hold_softened = false;
        self.hold_protect_bad = false;
        self.hold_pins = 0;
        self.force_tries = 0;
        self.force_at = 0;
        self.force_next = 0;
        self.force_close_since = 0;
        let kill_below = self.cfg.hold_kill_below;
        self.hold_floor = if kill_below > 0 { kill_below } else { K_HOLD_FLOOR };
        let hp = host.get_entity_health(t);
        if hp > 0 && hp < self.hold_floor {
            self.hold_floor = hp;
        }
        self.hold_pin_seen = 0;
        self.hold_last_log = 0;
        self.hold_aim_armed = false;
        self.hold_not_aiming_since = 0;
        logf!("hold: target taken, health={} floor={}", hp, self.hold_floor);
    }

    pub(crate) fn hold_forcing(&self, now: u64) -> bool {
        self.hold_active && self.force_at != 0 && now - self.force_at < K_FORCE_TRY_MS
    }

    pub(crate) fn hold_force_tick(&mut self, host: &mut dyn Host, t: Entity, d: f32, now: u64) {
        if !self.cfg.hold_force_pin || self.hold_pin_seen != 0 || !self.hold_softened {
            return;
        }
        if d > K_FORCE_FAR || self.hold_forcing(now) || now < self.force_next {
            self.force_close_since = 0;
            return;
        }
        if d < K_FORCE_NEAR {
            if self.force_close_since == 0 {
                self.force_close_since = now;
            }
            if now - self.force_close_since < K_FORCE_TOO_CLOSE_MS {
                return;
            }
        }
        if host.in_any_vehicle(t) || host.is_ragdoll(t) {
            return;
        }
        if (host.call_entity_raw(NATIVE_GET_PED_IS_GRAPPLING, self.st.ped) & 0xff) != 0
            || (host.call_entity_raw(NATIVE_GET_PED_IS_BEING_GRAPPLED, t) & 0xff) != 0
        {
            return;
        }
        self.force_at = now;
        self.force_close_since = 0;
        let pet_hp = host.get_entity_health(self.st.ped);
        logf!("force: try {} at {:.2} m, pet health={}", self.force_tries + 1, d, pet_hp);
        if !host.task_grapple(self.st.ped, t) {
            self.force_at = 0;
            self.force_next = now + K_FORCE_REFUSED_MS;
            logf!("force: order not given");
            return;
        }
        self.force_tries += 1;
        let rest = self.force_tries % K_FORCE_SERIES == 0;
        self.force_next = now + K_FORCE_TRY_MS + if rest { K_FORCE_REST_MS } else { K_FORCE_FIGHT_MS };
    }

    pub(crate) fn hold_spares(&self) -> bool {
        self.hold_spare && !self.lethal
    }

    pub(crate) fn hold_drop_protection(&mut self, host: &mut dyn Host, t: Entity) {
        if !self.hold_protected {
            return;
        }
        self.hold_protected = false;
        if self.hold_unprotect(host, t) {
            return;
        }
        if self.hold_pending.valid() && !same_entity(self.hold_pending, t) {
            self.hold_retry_pending(host, true);
        }
        self.hold_pending = t;
        self.hold_pending_due = 0;
    }

    pub(crate) fn hold_protect_tick(&mut self, host: &mut dyn Host, t: Entity, d: f32, now: u64) {
        if !self.hold_softened && d <= 3.0 {
            self.hold_softened = true;
            let max = host.get_entity_max_health(t);
            let hp = host.get_entity_health(t);
            let want = (max.min(hp) * 45 / 100).max(self.hold_floor + 10);
            if self.cfg.hold_fast_pin && max > 0 && hp > want {
                host.set_entity_health(t, want);
                let hp2 = host.get_entity_health(t);
                logf!("hold: fast pin, health {} -> {} of {}", hp, hp2, max);
            }
        }
        let pinning = (host.call_entity_raw(NATIVE_GET_PED_IS_BEING_GRAPPLED, t) & 0xff) != 0
            && same_entity(host.call_entity_entity(NATIVE_GET_PED_GRAPPLER, t), self.st.ped);
        if pinning {
            if self.hold_pin_seen == 0 {
                self.hold_pins += 1;
                let hp = host.get_entity_health(t);
                let kill_below = self.cfg.hold_kill_below;
                let first_owed = self.hold_pins == 1 && self.hold_floor >= kill_below && !self.hold_player_shoots;
                self.hold_spare = kill_below <= 0 || first_owed || hp <= 0 || hp >= kill_below;
                if self.hold_spares() && hp > 0 && hp < self.hold_floor && first_owed {
                    host.set_entity_health(t, self.hold_floor);
                }
                self.hold_pin_start = now;
                self.hold_aim_armed = false;
                self.hold_not_aiming_since = 0;
                if self.hold_forcing(now) {
                    logf!("force: grab {} ms after the order", now - self.force_at);
                }
                logf!(
                    "hold: PIN {} started, health={} - {}",
                    self.hold_pins,
                    hp,
                    if self.hold_spares() { "spared" } else { "finisher" }
                );
            }
            self.hold_pin_seen = now;
        }
        if pinning && !self.hold_spares() {
            self.hold_drop_protection(host, t);
            if same_entity(self.hold_pending, t) {
                self.hold_pending_due = 0;
            }
        }
        if pinning && self.hold_spares() && !self.hold_protected && !self.hold_protect_bad {
            host.set_invincible(t, true);
            self.hold_protected = host.native_last_fault() == 0;
            self.hold_protect_bad = !self.hold_protected;
            if self.hold_protected && self.hold_pending.valid() && same_entity(self.hold_pending, t) {
                self.hold_pending = Entity::default();
            }
            logf!("hold: protected for the pin ok={}", self.hold_protected as i32);
        } else if !pinning
            && self.hold_pin_seen != 0
            && self.hold_pin_seen - self.hold_pin_start < K_REAL_PIN_MS
            && now - self.hold_pin_seen > K_GRAB_LOST_MS
        {
            logf!("hold: pin {} did not take ({} ms)", self.hold_pins, self.hold_pin_seen - self.hold_pin_start);
            self.hold_pins -= 1;
            self.hold_pin_seen = 0;
            if self.force_at != 0 && self.hold_forcing(now) {
                self.force_at = if now > K_FORCE_TRY_MS { now - K_FORCE_TRY_MS } else { 1 };
                self.force_next = self.force_next.min(now + K_FORCE_FIGHT_MS);
            }
            self.hold_drop_protection(host, t);
        } else if self.hold_pin_seen != 0 && now - self.hold_pin_seen > K_HOLD_PIN_GRACE_MS {
            self.force_next = self.hold_pin_seen + K_FORCE_AFTER_PIN_MS;
            self.hold_pin_seen = 0;
            self.force_tries = 0;
            self.force_at = 0;
            self.hold_drop_protection(host, t);
            let hp = host.get_entity_health(t);
            logf!("hold: pin over, health={} - pet may pin again", hp);
        }
        if self.lethal || self.hold_protected || self.hold_floor_bad || self.hold_player_shoots || self.hold_pin_seen != 0 {
            return;
        }
        if self.hold_pins > 0 && self.cfg.hold_kill_below > 0 {
            return;
        }
        let hp = host.get_entity_health(t);
        if hp <= 0 || hp >= self.hold_floor {
            return;
        }
        host.set_entity_health(t, self.hold_floor);
        if host.native_last_fault() != 0 || host.get_entity_health(t) < self.hold_floor {
            self.hold_floor_bad = true;
            logf!("hold: could not top up health ({}) - left alone for this attack", hp);
        }
    }

    pub(crate) fn break_pin(&mut self, host: &mut dyn Host, ped: Ped) {
        if !ped.valid() || !host.does_exist(ped) || !host.ped_simulated(ped) {
            return;
        }
        if (host.call_entity_raw(NATIVE_GET_PED_IS_GRAPPLING, ped) & 0xff) == 0 {
            return;
        }
        host.clear_tasks(ped, true);
        let still = host.call_entity_raw(NATIVE_GET_PED_IS_GRAPPLING, ped) & 0xff;
        logf!("hold: pet pulled off the target, still grappling={}", still);
    }

    /// `clear_attack_state`.
    pub fn clear_attack_state(&mut self, host: &mut dyn Host) {
        self.hold_release(host, "attack reset");
        let ped = self.st.ped;
        self.break_pin(host, ped);
        self.pin_release(host, "attack reset");
        self.hold_attack = false;
        self.st.attack_target = Entity::default();
        self.st.attack_since = 0;
        self.st.last_attack_task = 0;
        self.last_attack_dps = 0;
        self.attack_armed = false;
    }

    pub(crate) fn clear_pet_runtime_refs(&mut self, host: &mut dyn Host, why: &str) {
        self.ride_misses = 0;
        self.ride_total = 0;
        self.ride_sat_well = false;
        self.drop_ride_spot(host);
        self.drop_toy(host);
        self.play = false;
        self.fetch = Fetch::None;
        self.toy = Entity::default();
        self.sit_pose = -1;
        logf!("pet: clear refs ({}) ped a={:016X} b={:016X}", why, self.st.ped.a, self.st.ped.b);
        if self.st.carried {
            self.st.carried = false;
        }
        let blip = self.st.blip;
        host.blip_remove(blip);
        self.st.blip = 0;
        self.st.in_vehicle = false;
        self.st.veh_hitch = false;
        self.st.veh_escort = false;
        self.st.veh_attempts = 0;
        self.st.veh_seat = -1;
        self.st.veh = Vehicle::default();
        self.st.follow_state = FollowState::Idle;
        self.st.stuck_count = 0;
        self.stuck_at = 0;
        self.st.seat_kind = SeatKind::Auto;
        self.st.veh_class = VehicleClass::Other;
        self.st.veh_open_bed = false;
        self.veh_real_seat_done = false;
        self.veh_attempted = Vehicle::default();
        self.veh_waiting = false;
        self.set_prompt_clear(host);
        self.clear_attack_state(host);
        self.last_befriend = 0;
    }

    // -----------------------------------------------------------------------
    // Combat defaults, owner safety
    // -----------------------------------------------------------------------

    pub(crate) fn link_friend_groups(&mut self, host: &mut dyn Host, a: u32, b: u32) {
        host.set_rel_between(0, a, b);
        host.set_rel_between(0, b, a);
        host.set_rel_between(1, a, b);
        host.set_rel_between(1, b, a);
    }

    pub(crate) fn restore_safe_combat_defaults(&mut self, host: &mut dyn Host, ped: Ped) {
        host.set_ped_combat_ability(ped, 0);
        host.set_ped_combat_attributes(ped, 5, false);
        host.set_ped_combat_attributes(ped, 46, false);
        host.set_ped_combat_attributes(ped, 1, false);
        host.clear_ped_combat_group(ped);
        host.set_ai_melee_weapon_damage_modifier(1.0);
        self.attack_armed = false;
    }

    pub(crate) fn befriend_owner(&mut self, host: &mut dyn Host, ped: Ped) {
        if !ped.valid() {
            return;
        }
        let player = host.player_ped();
        if !player.valid() {
            return;
        }
        let idx = host.player_index();
        host.set_blocking(ped, true);
        host.set_rel_group(ped, REL_COMPANION);
        host.set_rel_group_default(ped, REL_COMPANION);
        let mut player_rel = host.get_rel_group(player);
        if player_rel == 0 {
            player_rel = REL_PLAYER;
        }
        self.link_friend_groups(host, REL_COMPANION, REL_PLAYER);
        if player_rel != REL_PLAYER {
            self.link_friend_groups(host, REL_COMPANION, player_rel);
        }
        let group = host.get_player_group(idx);
        if group != 0 {
            host.set_ped_as_group_member(ped, group);
        }
        host.set_ped_owns_animal(player, ped, 0);
        host.set_can_attack_friendly(ped, false, false);
        host.set_ped_can_be_targetted_by_player(ped, idx, false);
        host.set_ped_can_be_targetted(ped, false);
        host.set_damage_from_group(player, false, REL_COMPANION);
        self.last_befriend = host.now_ms();
    }

    /// `pet_targeting_owner`: `None` when the pet is not going for the player.
    pub(crate) fn pet_targeting_owner(&mut self, host: &mut dyn Host) -> Option<Entity> {
        let player = host.player_ped();
        if !self.alive(host) || !player.valid() {
            return None;
        }
        if !host.ped_simulated(self.st.ped) {
            return None;
        }
        let mut pveh = Vehicle::default();
        if host.in_any_vehicle(player) {
            pveh = host.vehicle_using(player);
        }
        let mut in_combat_player = host.is_ped_in_combat(self.st.ped, player);
        let cur = host.get_current_target_for_ped(self.st.ped);
        let melee = host.get_melee_target_for_ped(self.st.ped);
        let threat = host.is_ped_responding_to_threat(self.st.ped);
        let hits_owner = |t: Entity| -> bool {
            if !t.valid() {
                return false;
            }
            if same_entity(t, player) {
                return true;
            }
            pveh.valid() && same_entity(t, pveh)
        };
        if in_combat_player && self.st.mode == Mode::Attacking && !hits_owner(cur) && !hits_owner(melee) {
            let now = host.now_ms();
            if now - self.guard_logged > 10000 {
                self.guard_logged = now;
                logf!("guard: IS_PED_IN_COMBAT says owner, but the pet's target is someone else - ignored");
            }
            in_combat_player = false;
        }
        if in_combat_player || hits_owner(cur) || hits_owner(melee) {
            if hits_owner(cur) {
                return Some(cur);
            }
            if hits_owner(melee) {
                return Some(melee);
            }
            return Some(player);
        }
        if threat && self.st.mode != Mode::Attacking {
            let d = dist3(host.coords(self.st.ped), host.coords(player));
            if d < 8.0 {
                return Some(player);
            }
        }
        None
    }

    pub(crate) fn guard_owner_safety(&mut self, host: &mut dyn Host) {
        if !self.alive(host) {
            return;
        }
        if self.st.mode == Mode::Attacking {
            let player = host.player_ped();
            if player.valid() && same_entity(self.st.attack_target, player) {
                let dmg = host.damaged_by(self.st.ped, player);
                logf!("guard: pet targeted owner — reset (ordered at the player, hit by the player={})", dmg as i32);
                self.auto_backoff = true;
                host.clear_tasks(self.st.ped, true);
                self.clear_attack_state(host);
                self.befriend_owner(host, self.st.ped);
                let ped = self.st.ped;
                self.restore_safe_combat_defaults(host, ped);
                self.apply_follow(host);
            } else {
                if self.script_ms - self.guard_last_seen > 500 {
                    self.guard_since = 0;
                }
                self.guard_last_seen = self.script_ms;
                let on_owner = self.pet_targeting_owner(host);
                let is_owner = on_owner.is_some();
                if !is_owner {
                    self.guard_since = 0;
                } else if self.guard_since == 0 || !same_entity(self.guard_since_for, self.st.attack_target) {
                    self.guard_since = self.script_ms;
                    self.guard_since_for = self.st.attack_target;
                }
                let gap = if is_owner {
                    dist3(host.coords(self.st.ped), host.coords(player))
                } else {
                    99.0
                };
                if is_owner && (gap < 4.0 || self.script_ms - self.guard_since >= 1500) {
                    let waited = self.script_ms - self.guard_since;
                    self.guard_since = 0;
                    self.guard_since_for = Entity::default();
                    let dmg = host.damaged_by(self.st.ped, player);
                    logf!(
                        "guard: pet targeted owner — reset ({:.1} m away, {} ms, hit by the player={})",
                        gap,
                        waited,
                        dmg as i32
                    );
                    self.auto_backoff = true;
                    host.clear_tasks(self.st.ped, true);
                    self.clear_attack_state(host);
                    self.befriend_owner(host, self.st.ped);
                    let ped = self.st.ped;
                    self.restore_safe_combat_defaults(host, ped);
                    self.apply_follow(host);
                }
            }
            return;
        }
        if self.pet_targeting_owner(host).is_none() {
            return;
        }
        if (self.play || self.st.mode == Mode::Staying)
            && self.drop_at != 0
            && self.script_ms - self.drop_at < 3000
            && self.drop_calms <= 4
        {
            if self.drop_calms != 0 && self.script_ms - self.drop_calmed_at < 400 {
                return;
            }
            self.drop_calmed_at = self.script_ms;
            self.drop_calms += 1;
            logf!("play: pet turned on the owner after a drop ({}) - calmed", self.drop_calms);
            host.clear_tasks(self.st.ped, true);
            self.clear_attack_state(host);
            self.befriend_owner(host, self.st.ped);
            let ped = self.st.ped;
            self.restore_safe_combat_defaults(host, ped);
            self.excited = false;
            if self.st.mode == Mode::Staying {
                self.sit_down(host);
            } else if self.fetch == Fetch::Chase {
                self.fetch_sent = false;
            } else if self.fetch == Fetch::Return {
                let player = host.player_ped();
                host.task_follow(self.st.ped, player);
            } else {
                self.play_settle(host);
            }
            return;
        }
        let dmg = {
            let player = host.player_ped();
            host.damaged_by(self.st.ped, player)
        };
        logf!("guard: pet targeted owner — reset (hit by the player={})", dmg as i32);
        host.clear_tasks(self.st.ped, true);
        self.clear_attack_state(host);
        self.befriend_owner(host, self.st.ped);
        let ped = self.st.ped;
        self.restore_safe_combat_defaults(host, ped);
        self.apply_follow(host);
    }

}
