//! K9 Bonding / roster / wild adoption / downed-revive (§12.5 S2 equivalent extraction from `pet.rs`).
//! Child module of `pet`: method bodies are carried over verbatim.

use super::*;

impl Pet {
    /// `apply_bond_pat`: one successful bond interaction (hold E / Num7 pat).
    pub fn apply_bond_pat(&mut self, host: &mut dyn Host, source: &str) {
        let now = host.now_ms();
        if now < self.bond_cooldown_until {
            return;
        }
        self.bond_cooldown_until = now + self.cfg.bond_cooldown_ms.max(1) as u64;
        if self.st.bond_level >= 3 {
            let t = tr(self.lang(), "bond_max").to_string();
            self.toast(host, &t);
            logf!("bond: pat ({}) — already max level", source);
            return;
        }
        let hits = self.cfg.bond_hits_per_level.max(1) as u32;
        self.st.bond_xp = self.st.bond_xp.saturating_add(1);
        logf!(
            "bond: pat ({}) xp={}/{} level={}",
            source,
            self.st.bond_xp,
            hits,
            self.st.bond_level
        );
        if self.st.bond_xp as u32 >= hits {
            self.st.bond_xp = 0;
            self.st.bond_level = (self.st.bond_level + 1).min(3);
            let level = self.st.bond_level;
            let level_key = format!("bond_level_{level}");
            let level_name = tr(self.lang(), &level_key).to_string();
            let text = fmt_args(tr(self.lang(), "bond_up_fmt"), &[&level.to_string(), &level_name]);
            self.toast(host, &text);
            let target = self.bond_cfg.max_health(level);
            if self.st.ped.valid() && target > 0 {
                let hp = host.get_entity_health(self.st.ped);
                let max = host.get_entity_max_health(self.st.ped);
                if max > 0 && target > hp {
                    host.set_entity_health(self.st.ped, target.min(max));
                }
            }
            if level == 1 {
                self.toast_tutorial(host, K_TUT_BOND_2, "tutorial_bond_2");
            } else if level == 3 {
                self.toast_tutorial(host, K_TUT_BOND_3, "tutorial_bond_3");
            }
        }
        self.settings.bond_level = self.st.bond_level as i32;
        self.settings.bond_xp = self.st.bond_xp as i32;
        self.sync_active_roster();
        self.dirty = true;
    }

    pub(crate) fn set_roster_state(&mut self, uid: &str, state: RosterState) {
        if uid.is_empty() {
            return;
        }
        if let Some(p) = self.roster.find_mut(uid) {
            p.state = state;
        }
    }

    pub(crate) fn sync_active_roster(&mut self) {
        let uid = self.st.uid.clone();
        if uid.is_empty() || self.roster.find(&uid).is_none() {
            return;
        }
        let species = crate::breeds::species_key(self.settings.species_enum()).to_string();
        let name = self
            .roster
            .find(&uid)
            .map(|p| p.name.clone())
            .filter(|n| !n.is_empty())
            .unwrap_or_else(|| self.settings.name.clone());
        self.settings.name = name.clone();
        let breed_id = self.settings.breed_id.clone();
        let level = self.st.bond_level.min(3);
        let xp = self.st.bond_xp;
        let hunger = self.settings.hunger;
        let affection = self.settings.affection;
        let adopted = self.st.adopted;
        if let Some(p) = self.roster.find_mut(&uid) {
            p.name = name;
            p.species = species;
            p.breed_id = breed_id;
            p.bond_level = level;
            p.bond_xp = xp;
            p.hunger = hunger;
            p.affection = affection;
            p.adopted_from_world = adopted;
        }
    }

    /// Renames the active companion: `BondedPet.name` is the truth, `settings.name` a cache.
    pub fn set_pet_name(&mut self, name: &str) -> bool {
        let uid = if !self.st.uid.is_empty() {
            self.st.uid.clone()
        } else {
            self.roster.active_uid.clone()
        };
        if uid.is_empty() {
            return false;
        }
        let Some(p) = self.roster.find_mut(&uid) else {
            return false;
        };
        p.name = name.to_string();
        self.settings.name = name.to_string();
        self.dirty = true;
        true
    }

    /// Flushes the live active companion (name/look/outfit/mood/hunger/affection/bond_xp/last_seen)
    /// back into its `BondedPet` before a roster switch or rename (design §2.3 invariant 2).
    pub fn flush_active_to_roster(&mut self) {
        self.sync_active_roster();
        self.dirty = true;
    }

    /// Switches the active companion by uid. Always flushes the previous live companion first and
    /// refuses Released/Fallen history (design §2.3 invariant 1/2).
    pub fn set_active_uid(&mut self, uid: &str) -> bool {
        if !self.roster.find(uid).map_or(false, |p| p.state.occupies_slot()) {
            return false;
        }
        self.flush_active_to_roster();
        self.roster.set_active(uid);
        if let Some(p) = self.roster.find(uid).cloned() {
            self.apply_roster_entry(&p);
        }
        true
    }

    /// Establishes `GTA-VI-PETs.ini [pets] language` as the single language source: INI wins over
    /// any legacy `pets.json` `"lang"`, which is read once and migrated into the INI.
    pub fn sync_language_from_ini(&mut self) {
        let ini_lang = self.cfg.language.clone();
        if let Some(dir) = self.data_dir.clone() {
            if let Some(legacy) = legacy_language_from_json(&dir) {
                if ini_lang.eq_ignore_ascii_case("en") && !legacy.eq_ignore_ascii_case(&ini_lang) {
                    // Single-key write preserves every other [pets] setting and the whole [keys]
                    // section; a full render with empty `keys` would wipe custom key bindings.
                    if crate::config::config_write_key(&dir, "language", &legacy) {
                        self.cfg.language = legacy;
                        logf!("config: migrated legacy pets.json lang={} into ini [pets] language", self.cfg.language);
                    } else {
                        logf!("config: failed to migrate legacy pets.json lang={} into ini", legacy);
                        self.settings.lang = ini_lang;
                        return;
                    }
                }
            }
        }
        self.settings.lang = self.cfg.language.clone();
    }

    /// Sets the authoritative INI language and mirrors it to the active-view cache.
    pub fn set_ini_language(&mut self, lang: &str) {
        self.cfg.language = lang.to_string();
        self.settings.lang = lang.to_string();
        self.dirty = true;
    }

    pub(crate) fn load_bonding(&mut self) {
        let max = self.cfg.max_bonded.max(1) as usize;
        if let Some(dir) = self.data_dir.clone() {
            let file = bonding_load(&dir, &self.settings, max);
            self.bond_cfg = file.tuning;
            self.roster = file.roster;
        } else if self.roster.is_empty() {
            self.roster = Roster::from_legacy(&self.settings, max);
        } else {
            self.roster.max = max;
        }
        if self.st.uid.is_empty() {
            if let Some(p) = self.roster.active() {
                self.st.uid = p.uid.clone();
            }
        }
        let uid = self.st.uid.clone();
        if let Some(p) = self.roster.find(&uid).cloned() {
            self.st.bond_level = p.bond_level.min(3);
            self.st.bond_xp = p.bond_xp;
            self.settings.bond_level = self.st.bond_level as i32;
            self.settings.bond_xp = self.st.bond_xp as i32;
        }
        if !self.st.uid.is_empty() {
            self.settings.active_uid = self.st.uid.clone();
        }
    }

    pub(crate) fn next_uid(&mut self) -> String {
        loop {
            self.adopt_seq += 1;
            let uid = format!("world-{}", self.adopt_seq);
            if self.roster.find(&uid).is_none() {
                return uid;
            }
        }
    }

    /// Candidate filter (design 2.1): existing, ped, alive, on foot, free, not attached/ragdoll,
    /// dog/cat breed by model hash, optionally within `dist`.
    pub(crate) fn candidate_breed(
        &mut self,
        host: &mut dyn Host,
        e: Ped,
        player: Ped,
        dist: Option<f32>,
    ) -> Option<&'static crate::breeds::Breed> {
        if !e.valid() || same_entity(e, player) || same_entity(e, self.st.ped) {
            return None;
        }
        if self.stowed.valid() && same_entity(e, self.stowed) {
            return None;
        }
        if self.st.attack_target.valid() && same_entity(e, self.st.attack_target) {
            return None;
        }
        if !host.does_exist(e) || !host.is_entity_a_ped(e) {
            return None;
        }
        if host.is_dead(e) || host.in_any_vehicle(e) || host.is_attached(e) {
            return None;
        }
        let model = host.get_entity_model(e);
        let breed = breed_find_by_hash(model)?;
        if !matches!(breed.species, Species::Dog | Species::Cat | Species::Wildlife) {
            return None;
        }
        // A wild animal may already be knocked down: that is how it gets subdued.
        if breed.species != Species::Wildlife && host.is_ragdoll(e) {
            return None;
        }
        if let Some(limit) = dist {
            let ppos = host.coords(player);
            if dist3(ppos, host.coords(e)) > limit {
                return None;
            }
        }
        Some(breed)
    }

    /// Scans `host.nearby_peds(player)` and keeps the nearest valid dog/cat candidate.
    pub fn scan_adopt_candidate(&mut self, host: &mut dyn Host) -> Option<AdoptCandidate> {
        let player = host.player_ped();
        if !player.valid() || !host.does_exist(player) {
            self.candidate = None;
            return None;
        }
        let now = host.now_ms();
        let ppos = host.coords(player);
        let range = self.cfg.adopt_range;
        let prev = self.candidate;
        let peds = host.nearby_peds(player);
        let mut best: Option<(f32, AdoptCandidate)> = None;
        for e in peds {
            let Some(breed) = self.candidate_breed(host, e, player, None) else {
                continue;
            };
            let d = dist3(ppos, host.coords(e));
            if d > range {
                continue;
            }
            let model = host.get_entity_model(e);
            let better = match best.as_ref() {
                None => true,
                Some((bd, c)) => d < *bd || (d == *bd && (e.a, e.b) < (c.ped.a, c.ped.b)),
            };
            if better {
                let first_seen_ms = match prev {
                    Some(c) if same_entity(c.ped, e) => c.first_seen_ms,
                    _ => now,
                };
                best = Some((
                    d,
                    AdoptCandidate {
                        ped: e,
                        breed_id: breed.id,
                        model,
                        species: breed.species,
                        first_seen_ms,
                        last_seen_ms: now,
                    },
                ));
            }
        }
        self.candidate = best.as_ref().map(|(_, c)| *c);
        self.candidate
    }

    pub(crate) fn tick_adopt(&mut self, host: &mut dyn Host, now: u64) {
        let scanning = match self.op {
            PetOp::Idle => true,
            PetOp::Ready => !self.alive(host),
            _ => false,
        };
        if !scanning || self.st.ped.valid() {
            self.candidate = None;
            return;
        }
        if self.last_adopt_scan != 0 && now.saturating_sub(self.last_adopt_scan) < self.cfg.adopt_scan_ms as u64 {
            if let Some(c) = self.candidate {
                let player = host.player_ped();
                if self
                    .candidate_breed(host, c.ped, player, Some(self.cfg.adopt_range))
                    .is_none()
                {
                    self.candidate = None;
                } else if let Some(cur) = self.candidate.as_mut() {
                    cur.last_seen_ms = now;
                }
            }
            return;
        }
        self.last_adopt_scan = now;
        let _ = self.scan_adopt_candidate(host);
    }

    /// Turns the current candidate into the active companion without spawning anything.
    pub fn try_adopt_current_candidate(&mut self, host: &mut dyn Host) -> bool {
        let Some(cand) = self.candidate else {
            return false;
        };
        let player = host.player_ped();
        if !player.valid() {
            return false;
        }
        if self
            .candidate_breed(host, cand.ped, player, Some(self.cfg.adopt_range))
            .is_none()
        {
            self.candidate = None;
            return false;
        }
        if self.op != PetOp::Idle && self.op != PetOp::Ready {
            return false;
        }
        if self.op == PetOp::Ready && self.alive(host) {
            return false;
        }
        if cand.species == Species::Wildlife {
            let need = self.wild_tuning().hits.max(1);
            if !(self.wild_tame.ped == cand.ped && self.wild_tame.hits >= need) {
                return false;
            }
        }
        let max = self.roster.max;
        // Released/Fallen archives are kept as read-only history; only Active|Stabled count.
        let replace = false;
        if self.roster.is_full() && !replace {
            let text = fmt_args(
                tr(self.lang(), "roster_full"),
                &[&self.roster.len().to_string(), &max.to_string()],
            );
            self.toast(host, &text);
            return false;
        }
        let now = host.now_ms();
        let nm = self.display_name();
        let uid = self.next_uid();
        let entry = BondedPet::new_world_adopt(
            uid.clone(),
            nm.clone(),
            cand.species,
            cand.breed_id.to_string(),
            cand.model,
            0,
            now,
        );
        if self.roster.add(entry, replace).is_err() {
            let text = fmt_args(
                tr(self.lang(), "roster_full"),
                &[&self.roster.len().to_string(), &max.to_string()],
            );
            self.toast(host, &text);
            return false;
        }
        self.roster.set_active(&uid);
        let ped = cand.ped;
        if self.stowed.valid() && !same_entity(self.stowed, ped) {
            self.drop_stowed(host, "adopting a new companion");
        }
        self.stowed = Ped::default();
        self.st.ped = ped;
        self.st.uid = uid.clone();
        self.st.adopted = true;
        self.st.bond_level = 0;
        self.st.bond_xp = 0;
        self.settings.adopted = true;
        self.settings.active_uid = uid.clone();
        self.settings.bond_level = 0;
        self.settings.bond_xp = 0;
        self.settings.set_species(cand.species);
        self.settings.breed_id = cand.breed_id.to_string();
        let list = breeds_for(cand.species);
        if let Some(i) = list.iter().position(|b| b.id == cand.breed_id) {
            self.st.breed_idx = i;
        }
        self.candidate = None;
        self.wild_tame = wildlife::TameState::default();
        self.look_for = Ped::default();
        self.home_declined = false;
        self.home_roam = false;
        self.st.carried = false;
        self.st.downed_until = 0;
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
        self.op = PetOp::Ready;
        self.ready_at = now;
        self.st.mode = Mode::Bonding;
        self.st.status = tr(self.lang(), "status_bonding").to_string();
        self.apply_follow(host);
        let text = fmt_args(tr(self.lang(), "adopt_ok_fmt"), &[&nm]);
        self.toast(host, &text);
        self.toast_tutorial(host, K_TUT_BOND_1, "tutorial_bond_1");
        self.sync_active_roster();
        self.dirty = true;
        logf!(
            "adopt: {} -> uid={} breed={} model=0x{:016X}",
            nm,
            uid,
            cand.breed_id,
            cand.model
        );
        true
    }

    pub(crate) fn tick_prompt(&mut self, host: &mut dyn Host, now: u64) {
        if !host.in_game() {
            self.set_prompt_clear(host);
            return;
        }
        let held = host.interact_held_ms();
        if held == 0 {
            self.interact_latch = false;
        }
        let player = host.player_ped();
        let can_interact = self.player_can_interact(host);

        if self.st.mode == Mode::Downed && self.op == PetOp::Ready && self.alive(host) {
            let d = dist3(host.coords(player), host.coords(self.st.ped));
            if d > self.cfg.adopt_interact_range || !can_interact {
                self.set_prompt_clear(host);
                if held == 0 {
                    self.st.status = tr(self.lang(), "status_downed").to_string();
                }
                return;
            }
            if held == 0 {
                self.set_prompt_clear(host);
                self.st.status = tr(self.lang(), "status_downed").to_string();
                return;
            }
            let hold_ms = self.cfg.revive_hold_ms.max(1) as u64;
            let progress = ((held.min(hold_ms) * 1000) / hold_ms) as u16;
            let nm = self.display_name();
            let text = fmt_args(tr(self.lang(), "prompt_revive_hold"), &["E / X", &nm]);
            let prompt = PromptSpec {
                key: "prompt_revive_hold",
                text,
                progress_0_1000: progress.min(1000),
                hold_ms: hold_ms as u32,
            };
            self.publish_prompt(host, prompt);
            if held < hold_ms {
                self.st.status = tr(self.lang(), "status_reviving").to_string();
            }
            if held >= hold_ms && !self.interact_latch {
                self.interact_latch = true;
                self.revive_pet(host);
                return;
            }
            return;
        }

        if self.op != PetOp::Idle && self.op != PetOp::Ready {
            self.set_prompt_clear(host);
            return;
        }
        let active = self.op == PetOp::Ready && self.alive(host);
        if active {
            // Once adopted the pet is a companion, not an adoption candidate: no hold prompt on
            // screen. Holding the interact key still bonds silently.
            self.set_prompt_clear(host);
            if self.st.veh_hitch
                || self.st.in_vehicle
                || self.st.carried
                || matches!(self.st.mode, Mode::Attacking | Mode::Waiting | Mode::Lost | Mode::Dead)
            {
                return;
            }
            let d = dist3(host.coords(player), host.coords(self.st.ped));
            let cooling = now < self.bond_cooldown_until;
            if d > self.cfg.adopt_interact_range || !can_interact || cooling {
                return;
            }
            let hold_ms = self.cfg.bond_hold_ms.max(1) as u64;
            if held >= hold_ms && !self.interact_latch {
                self.interact_latch = true;
                self.apply_bond_pat(host, "hold");
            }
            return;
        }

        let Some(cand) = self.candidate else {
            self.set_prompt_clear(host);
            self.wild_tame = wildlife::TameState::default();
            return;
        };
        if self.op != PetOp::Idle || host.spawn_busy() {
            self.set_prompt_clear(host);
            return;
        }
        if cand.species == Species::Wildlife {
            self.tick_wild_prompt(host, now, cand);
            return;
        }
        if self.wild_tame.ped.valid() {
            self.wild_tame = wildlife::TameState::default();
        }
        let d = dist3(host.coords(player), host.coords(cand.ped));
        if d > self.cfg.adopt_interact_range || !can_interact {
            self.set_prompt_clear(host);
            return;
        }
        let hold_ms = self.cfg.bond_hold_ms.max(1) as u64;
        let progress = ((held.min(hold_ms) * 1000) / hold_ms) as u16;
        let text = fmt_args(tr(self.lang(), "prompt_bond_hold"), &["E / X"]);
        let prompt = PromptSpec {
            key: "prompt_bond_hold",
            text,
            progress_0_1000: progress.min(1000),
            hold_ms: hold_ms as u32,
        };
        self.publish_prompt(host, prompt);
        if held >= hold_ms && !self.interact_latch {
            self.interact_latch = true;
            if self.try_adopt_current_candidate(host) {
                self.set_prompt_clear(host);
            }
        }
    }

    pub(crate) fn wild_tuning(&self) -> wildlife::WildTuning {
        wildlife::WildTuning::from_config(&self.cfg)
    }

    pub(crate) fn wild_snapshot(
        &mut self,
        host: &mut dyn Host,
        ped: Ped,
        player: Ped,
    ) -> wildlife::WildSnapshot {
        let alive = ped.valid() && host.does_exist(ped) && !host.is_dead(ped);
        if !alive {
            return wildlife::WildSnapshot::default();
        }
        let hostile = host.is_ped_in_combat(ped, player)
            || same_entity(host.get_current_target_for_ped(ped), player)
            || same_entity(host.get_melee_target_for_ped(ped), player);
        wildlife::WildSnapshot {
            alive,
            hostile,
            ragdoll: host.is_ragdoll(ped),
            writhe: host.is_ped_in_writhe(ped) || host.is_ped_fatally_injured(ped),
            hp: host.get_entity_health(ped),
            max_hp: host.get_entity_max_health(ped),
        }
    }

 /// : two-stage wildlife prompt (weaken hint, then calm holds) for the current candidate.
    pub(crate) fn tick_wild_prompt(&mut self, host: &mut dyn Host, now: u64, cand: AdoptCandidate) {
        let player = host.player_ped();
        let tune = self.wild_tuning();
        let snap = self.wild_snapshot(host, cand.ped, player);
        let d = if player.valid() {
            dist3(host.coords(player), host.coords(cand.ped))
        } else {
            f32::INFINITY
        };
        let held = host.interact_held_ms();
        let obs = wildlife::WildObs {
            ped: cand.ped,
            usable: snap.alive && d <= self.cfg.adopt_range,
            subdued: wildlife::subdued(&snap, tune.weaken_frac),
            in_hold_range: d <= self.cfg.adopt_interact_range,
            can_interact: self.player_can_interact(host),
            held_ms: held.min(u32::MAX as u64) as u32,
            latch: self.interact_latch,
            now_ms: now,
        };
        let action = wildlife::step(&mut self.wild_tame, &obs, &tune);
        let lang = self.lang();
        let total = tune.hits.max(1);
        match action {
            wildlife::WildAction::Hit { hits } => {
                self.interact_latch = true;
                let text = wildlife::calm_label(lang, hits, total);
                self.toast(host, &text);
                logf!("wild: calm hit {}/{} on 0x{:X}", hits, total, cand.ped.a);
                if let Some(p) = wildlife::prompt_for(lang, action, &tune) {
                    self.publish_prompt(host, p);
                } else {
                    self.set_prompt_clear(host);
                }
            }
            wildlife::WildAction::Adopt => {
                self.interact_latch = true;
                self.set_prompt_clear(host);
                if self.try_adopt_current_candidate(host) {
                    self.wild_tame = wildlife::TameState::default();
                    logf!("wild: adopted 0x{:X} after {} calm hits", cand.ped.a, total);
                }
            }
            other => {
                if let Some(p) = wildlife::prompt_for(lang, other, &tune) {
                    self.publish_prompt(host, p);
                } else {
                    self.set_prompt_clear(host);
                }
            }
        }
    }

    pub(crate) fn enter_downed(&mut self, host: &mut dyn Host) {
        if self.st.mode == Mode::Downed || self.st.mode == Mode::Dead {
            return;
        }
        let now = host.now_ms();
        logf!("pet: downed — bleeding out for {} ms", self.cfg.bleedout_ms);
        self.clear_attack_state(host);
        self.st.mode = Mode::Downed;
        self.st.downed_until = now + self.cfg.bleedout_ms.max(1) as u64;
        self.downed_at = now;
        self.revive_progress = 0;
        self.st.status = tr(self.lang(), "status_downed").to_string();
        let nm = self.display_name();
        let text = fmt_args(tr(self.lang(), "bleedout_fmt"), &[&nm]);
        self.toast(host, &text);
        if self.alive(host) {
            let ped = self.st.ped;
            host.clear_tasks(ped, true);
            host.task_stand(ped, -1);
        }
    }

    pub(crate) fn tick_downed(&mut self, host: &mut dyn Host, now: u64) {
        if self.st.mode != Mode::Downed {
            return;
        }
        if !self.st.ped.valid() || !host.does_exist(self.st.ped) || host.is_dead(self.st.ped) {
            self.die(host, "died");
            return;
        }
        if self.st.downed_until != 0 && now >= self.st.downed_until {
            self.die(host, "bled out");
        }
    }

    pub(crate) fn revive_pet(&mut self, host: &mut dyn Host) {
        if self.st.mode != Mode::Downed || !self.alive(host) {
            return;
        }
        let ped = self.st.ped;
        let max = host.get_entity_max_health(ped);
        let base = if max > 0 { max } else { self.bond_cfg.max_health(self.st.bond_level) };
        let hp = ((base as f32) * K_REVIVE_HEALTH_FRAC).round() as i32;
        host.set_entity_health(ped, hp.max(1).min(base.max(1)));
        self.st.downed_until = 0;
        self.revive_progress = 0;
        self.health_before = host.get_entity_health(ped);
        self.set_prompt_clear(host);
        self.st.mode = Mode::Following;
        self.apply_follow(host);
        let nm = self.display_name();
        let text = fmt_args(tr(self.lang(), "revive_ok_fmt"), &[&nm]);
        self.toast(host, &text);
        logf!("pet: revived -> {} hp", self.health_before);
    }

    pub(crate) fn die(&mut self, host: &mut dyn Host, reason: &str) {
        let nm = self.display_name();
        logf!("pet: died ({})", reason);
        let text = fmt_args(tr(self.lang(), "died_fmt"), &[&nm]);
        self.toast(host, &text);
        self.st.downed_until = 0;
        self.st.follow_state = FollowState::Idle;
        let uid = self.st.uid.clone();
        self.set_prompt_clear(host);
        self.begin_dismiss_op_keep(host, reason, false);
        self.set_roster_state(&uid, RosterState::Fallen);
        self.st.mode = Mode::Dead;
        self.pending_roster = None;
    }

    pub(crate) fn ped_lost(&mut self, host: &mut dyn Host, why: &str) {
        logf!("pet: lost ({}) — ped gone", why);
        let blip = self.st.blip;
        if blip != 0 {
            host.blip_remove(blip);
            self.st.blip = 0;
        }
        self.st.ped = Ped::default();
        self.st.follow_state = FollowState::Lost;
        self.st.mode = Mode::Lost;
        self.st.status = tr(self.lang(), "status_lost").to_string();
        self.op = PetOp::Idle;
        self.st.in_vehicle = false;
        self.st.veh_hitch = false;
        self.st.veh_escort = false;
        self.veh_real_seat_done = false;
        self.veh_waiting = false;
        self.set_prompt_clear(host);
        let nm = self.display_name();
        let text = fmt_args(tr(self.lang(), "lost_waiting_fmt"), &[&nm]);
        self.toast(host, &text);
        self.sync_active_roster();
    }

    // -----------------------------------------------------------------------
    // Roster / menu hooks (design 2.6, 2.7)
    // -----------------------------------------------------------------------

    /// Bond level and progress of the active companion, `None` when there is none.
    pub fn bond_state(&self) -> Option<(u8, u8)> {
        if self.op == PetOp::Ready || self.st.ped.valid() {
            Some((self.st.bond_level.min(3), self.st.bond_xp))
        } else {
            None
        }
    }

    pub fn roster_info(&self) -> (usize, usize) {
        (self.roster.len(), self.roster.max)
    }

    pub fn roster_step(&mut self, dir: i32) {
        let n = self.roster.len() as i32;
        if n <= 0 {
            return;
        }
        let mut i = self.roster_sel as i32 + if dir < 0 { -1 } else { 1 };
        i = i.rem_euclid(n);
        self.roster_sel = i as usize;
    }

    pub(crate) fn apply_roster_entry(&mut self, entry: &BondedPet) {
        let sp = species_from_key(&entry.species).unwrap_or(Species::Dog);
        self.settings.set_species(sp);
        self.settings.breed_id = entry.breed_id.clone();
        if !entry.name.is_empty() {
            self.settings.name = entry.name.clone();
        }
        self.settings.bond_level = entry.bond_level.clamp(0, 3) as i32;
        self.settings.bond_xp = entry.bond_xp as i32;
        self.settings.adopted = entry.adopted_from_world;
        self.settings.active_uid = entry.uid.clone();
        self.st.bond_level = entry.bond_level.min(3);
        self.st.bond_xp = entry.bond_xp;
        self.st.adopted = entry.adopted_from_world;
        self.st.uid = entry.uid.clone();
        let sp = self.settings.species_enum();
        if let Some(i) = breeds_for(sp).iter().position(|b| b.id == self.settings.breed_id) {
            self.st.breed_idx = i;
        }
        self.roster.set_active(&entry.uid);
        self.dirty = true;
    }

    pub(crate) fn activate_roster_entry(&mut self, host: &mut dyn Host, entry: &BondedPet) {
        self.flush_active_to_roster();
        self.apply_roster_entry(entry);
        self.force_spawn = true;
        let before = self.op;
        self.summon_or_dismiss(host);
        if before != PetOp::Spawning && self.op == PetOp::Spawning {
            let text = fmt_args(tr(self.lang(), "roster_summon_fmt"), &[&entry.name]);
            self.toast(host, &text);
        }
        self.sync_active_roster();
    }

    /// Summons or dismisses the selected roster companion.
    pub fn roster_activate(&mut self, host: &mut dyn Host) {
        if self.roster.is_empty() || self.ops_locked() {
            return;
        }
        let idx = self.roster_sel.min(self.roster.len() - 1);
        let Some(entry) = self.roster.pets.get(idx).cloned() else {
            return;
        };
        let active = self.op == PetOp::Ready && self.alive(host);
        if active && entry.uid == self.st.uid {
            let nm = self.display_name();
            if self.begin_release_op(host, &entry.uid) {
                let text = fmt_args(tr(self.lang(), "dismissed_fmt"), &[&nm]);
                self.toast(host, &text);
            }
            return;
        }
        if active {
            self.begin_dismiss_op(host, "roster swap");
            self.pending_roster = Some(entry.uid.clone());
            return;
        }
        self.activate_roster_entry(host, &entry);
    }

    pub(crate) fn flush_pending_roster(&mut self, host: &mut dyn Host) {
        let Some(uid) = self.pending_roster.clone() else {
            return;
        };
        if self.ops_locked() {
            return;
        }
        self.pending_roster = None;
        if let Some(entry) = self.roster.find(&uid).cloned() {
            self.activate_roster_entry(host, &entry);
        }
    }

}
