//! Release transaction host effects (`Pet` methods; §12.5 S2 equivalent extraction).
//! Phases, log lines and Roster transition live in `features::release`.

use super::*;

impl Pet {
    /// `delete_entity` branch**: the animal stays in the world and its archive becomes `Released`.
    pub fn begin_release_op(&mut self, host: &mut dyn Host, uid: &str) -> bool {
        // Spawning / Dismissing / Releasing / Cooldown are all locked (design §2.3): never hijack
        // an in-flight op or race a pending spawn slot.
        if self.ops_locked() || self.op == PetOp::Spawning || host.spawn_busy() {
            logf!("roster: release begin refused uid={uid} op_locked={}", self.ops_locked() as i32);
            return false;
        }
        if self.op == PetOp::Releasing || self.release.phase == ReleasePhase::Farewell {
            return false;
        }
        let Some(entry) = self.roster.find(uid).cloned() else {
            return false;
        };
        if !entry.state.occupies_slot() {
            return false;
        }
        // Unified post-spawn cooldown: every release entry point (Num0 dismiss and roster
        // activation) goes through the same `can_dismiss_now` gate as `summon_or_dismiss`.
        if self.op == PetOp::Ready && !self.can_dismiss_now(host) {
            logf!("roster: release begin refused uid={uid} cooldown");
            return false;
        }
        let ent = if self.st.uid == uid && self.st.ped.valid() {
            self.st.ped
        } else {
            Entity::default()
        };
        let pos = if ent.valid() {
            let c = host.coords(ent);
            (c.x, c.y, c.z)
        } else {
            entry.last_seen
        };
        // Single source of truth for the release phases and log lines (§12.5 S2): the
        // `features::release::ReleasePlan` owns the stage semantics and Roster transition;
        // `Pet` supplies host-side native effects and atomic persistence.
        let plan = crate::features::release::ReleasePlan::begin(
            &self.roster,
            uid,
            (ent.a, ent.b),
            K_DISMISS_DELETE_DELAY_FRAMES,
            host.now_ms(),
        )
        .expect("entry validated against the same Roster above");
        for line in &plan.logs {
            logf!("{line}");
        }
        self.release = ReleaseOp {
            phase: plan.stage,
            uid: plan.uid,
            name: plan.name,
            ent,
            frames: plan.frames,
            pos,
            started_ms: plan.now_ms,
            logs: plan.logs,
        };
        if ent.valid() {
            host.clear_tasks(ent, true);
            host.task_stand(ent, K_DISMISS_DELETE_DELAY_FRAMES);
            self.op = PetOp::Releasing;
        } else {
            // A stabled companion has no live ped: skip the farewell window.
            self.release.phase = ReleasePhase::WildRestore;
            self.finish_release(host);
        }
        true
    }

    /// Releases the currently active companion (or `active_uid`) in one step.
    pub fn release_active(&mut self, host: &mut dyn Host) -> bool {
        let uid = if !self.st.uid.is_empty() {
            self.st.uid.clone()
        } else {
            self.roster.active_uid.clone()
        };
        if uid.is_empty() {
            return false;
        }
        self.begin_release_op(host, &uid)
    }

    pub(crate) fn tick_release_op(&mut self, host: &mut dyn Host) {
        if self.op != PetOp::Releasing || self.release.phase != ReleasePhase::Farewell {
            return;
        }
        self.release.frames += 1;
        if self.release.frames <= K_DISMISS_DELETE_DELAY_FRAMES {
            return;
        }
        self.release_log(crate::features::release::log_anim_done(
            &self.release.uid,
            self.release.frames,
        ));
        self.release.phase = ReleasePhase::WildRestore;
        self.finish_release(host);
    }

    pub(crate) fn finish_release(&mut self, host: &mut dyn Host) {
        let uid = self.release.uid.clone();
        let name = self.release.name.clone();
        let ent = self.release.ent;
        let pos = self.release.pos;
        // Phase 2: clear blip / prompt / attack / follow / vehicle / toy / mission and restore
        // native wild AI; the ped itself is never deleted, frozen or hidden.
        if ent.valid() {
            host.clear_tasks(ent, true);
            host.restore_wild_ai(ent);
            host.set_blocking(ent, false);
            host.set_invincible(ent, false);
            self.clear_pet_runtime_refs(host, "release");
            if self.st.ped == ent {
                self.st.ped = Ped::default();
                self.st.mode = Mode::Dismissed;
            }
            if self.stowed == ent {
                self.stowed = Ped::default();
            }
            self.dismiss_watch = Ped::default();
            host.spawn_unpin_live();
        } else {
            self.clear_pet_runtime_refs(host, "release stabled");
        }
        self.release_log(crate::features::release::log_released(
            &uid,
            &name,
            (ent.a, ent.b),
        ));
        // Phase 3/4: keep the animal in the world; archive as Released with timestamp/position,
        // clear active_uid without auto-promotion, and atomically persist both truth files.
        self.roster.release(&uid, host.now_ms(), pos);
        if self.roster.active_uid == uid {
            self.roster.active_uid.clear();
        }
        if self.st.uid == uid {
            self.st.uid.clear();
            self.settings.active_uid.clear();
            self.settings.name.clear();
        }
        self.pending_roster = None;
        self.set_wait_status();
        if self.save_release_transaction() {
            self.release_log(crate::features::release::log_persisted(&uid));
        }
        self.release.phase = ReleasePhase::Persisted;
        self.op = PetOp::Cooldown;
        self.cooldown_until = host.now_ms() + K_OP_COOLDOWN_MS;
    }

    pub(crate) fn release_log(&mut self, line: String) {
        logf!("{line}");
        self.release.logs.push(line);
    }

    pub(crate) fn save_release_transaction(&mut self) -> bool {
        let Some(dir) = self.data_dir.clone() else {
            self.dirty = true;
            return false;
        };
        let ok_settings = settings_save_active_view(&dir, &self.settings);
        let file = BondingFile { tuning: self.bond_cfg, roster: self.roster.clone() };
        let ok_bonding = bonding_save(&dir, &file);
        self.dirty = !(ok_settings && ok_bonding);
        ok_settings && ok_bonding
    }

}
