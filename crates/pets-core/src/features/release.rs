//! Pure release transaction logic (design §2.2-2.3, D2).
//!
//! "解散 = 放生" is one step, with no confirmation and **no `delete_entity`**: farewell animation
//! window -> clear MOD pet flags and restore wild AI -> animal stays in the world -> archive
//! becomes `Released` (retaining name/history/timestamp/position) -> atomic persist; `active_uid`
//! is cleared with no auto-promotion.
//!
//! This module is standalone so it can be unit-tested before wires it into `lib.rs`.
//! Roster / slot semantics reuse [`crate::bonding::Roster`] as the **single source of truth**;
//! no raw native hashes, no `unsafe`, no UI literals are hardcoded here.

use crate::bonding::Roster;

/// Four phases of the release transaction.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum ReleaseStage {
    #[default]
    Idle,
    Farewell,
    WildRestore,
    Persisted,
}

/// State carried from `begin` through the delayed-frame farewell window to `persisted`.
#[derive(Clone, Debug, PartialEq)]
pub struct ReleasePlan {
    pub stage: ReleaseStage,
    pub uid: String,
    pub name: String,
    pub ent: (u64, u64),
    pub frames: i32,
    pub delay_frames: i32,
    pub pos: (f32, f32, f32),
    pub now_ms: u64,
    pub logs: Vec<String>,
}

/// Pure step result: `delete_entity_calls` is always 0 and `entity_kept` always true.
#[derive(Clone, Debug, PartialEq)]
pub struct ReleaseStep {
    pub plan: ReleasePlan,
    pub pet_flags_cleared: bool,
    pub delete_entity_calls: usize,
    pub entity_kept: bool,
    pub persisted: bool,
}

pub fn log_begin(uid: &str, name: &str, ent: (u64, u64)) -> String {
    format!("roster: release begin uid={uid} name={name} ent={},{}", ent.0, ent.1)
}

pub fn log_anim_done(uid: &str, frames: i32) -> String {
    format!("roster: release anim done uid={uid} frames={frames}")
}

pub fn log_released(uid: &str, name: &str, ent: (u64, u64)) -> String {
    format!(
        "roster: released uid={uid} name={name} ent={},{} pet_flags=cleared entity_kept=1",
        ent.0, ent.1
    )
}

pub fn log_persisted(uid: &str) -> String {
    format!("roster: persisted uid={uid} state=released")
}

impl ReleasePlan {
    /// Phase 1: begins the farewell window using the authoritative [`Roster`] entry (name and
    /// last-seen position). `ent == (0, 0)` indicates a stabled companion with no live ped.
    /// Returns `None` for unknown or already Released/Fallen/Fismissed uids.
    pub fn begin(
        roster: &Roster,
        uid: &str,
        ent: (u64, u64),
        delay_frames: i32,
        now_ms: u64,
    ) -> Option<Self> {
        let entry = roster.find(uid)?;
        if !entry.state.occupies_slot() {
            return None;
        }
        let name = entry.name.clone();
        let pos = entry.last_seen;
        let mut logs = Vec::new();
        logs.push(log_begin(uid, &name, ent));
        Some(Self {
            stage: if ent == (0, 0) { ReleaseStage::WildRestore } else { ReleaseStage::Farewell },
            uid: uid.to_string(),
            name,
            ent,
            frames: 0,
            delay_frames,
            pos,
            now_ms,
            logs,
        })
    }

    /// Advances one frame. Never schedules a `delete_entity`; on completion the entity is kept
    /// and the authoritative `Roster::release` performs the state/active_uid transition.
    pub fn tick(&mut self, now_ms: u64, roster: &mut Roster) -> ReleaseStep {
        let mut step = ReleaseStep {
            plan: self.clone(),
            pet_flags_cleared: false,
            delete_entity_calls: 0,
            entity_kept: true,
            persisted: false,
        };
        if self.stage == ReleaseStage::Farewell {
            self.frames += 1;
            if self.frames <= self.delay_frames {
                step.plan = self.clone();
                return step;
            }
            self.logs.push(log_anim_done(&self.uid, self.frames));
            self.stage = ReleaseStage::WildRestore;
        }
        if self.stage == ReleaseStage::WildRestore {
            self.logs.push(log_released(&self.uid, &self.name, self.ent));
            step.pet_flags_cleared = true;
            self.now_ms = now_ms;
            roster.release(&self.uid, now_ms, self.pos);
            self.logs.push(log_persisted(&self.uid));
            self.stage = ReleaseStage::Persisted;
            step.persisted = true;
        }
        step.plan = self.clone();
        step
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bonding::{BondedPet, RosterState};
    use crate::breeds::Species;

    fn roster() -> Roster {
        let mut r = Roster::new(3);
        let mut a = BondedPet::new_world_adopt(
            "a".into(),
            "小白".into(),
            Species::Dog,
            "crm_dog_boxer_f_00".into(),
            0,
            0,
            1,
        );
        a.last_seen = (1.0, 2.0, 3.0);
        r.add(a, false).unwrap();
        r.add(
            BondedPet::new_world_adopt(
                "b".into(),
                "Buddy".into(),
                Species::Cat,
                "crm_cat_feral_m_00".into(),
                0,
                0,
                2,
            ),
            false,
        )
        .unwrap();
        r.set_active("a");
        r
    }

    #[test]
    fn release_keeps_entity_and_emits_four_logs_in_order() {
        let mut r = roster();
        let mut plan = ReleasePlan::begin(&r, "a", (4097, 8194), 1, 1000).unwrap();
        assert_eq!(plan.stage, ReleaseStage::Farewell);
        let s1 = plan.tick(1008, &mut r);
        assert_eq!(s1.delete_entity_calls, 0);
        assert_eq!(s1.plan.stage, ReleaseStage::Farewell);
        let s2 = plan.tick(1016, &mut r);
        assert_eq!(s2.delete_entity_calls, 0, "never delete the released animal");
        assert!(s2.entity_kept && s2.pet_flags_cleared && s2.persisted);
        assert_eq!(plan.logs.len(), 4);
        assert_eq!(plan.logs[0], "roster: release begin uid=a name=小白 ent=4097,8194");
        assert_eq!(plan.logs[1], "roster: release anim done uid=a frames=2");
        assert_eq!(plan.logs[2], "roster: released uid=a name=小白 ent=4097,8194 pet_flags=cleared entity_kept=1");
        assert_eq!(plan.logs[3], "roster: persisted uid=a state=released");
    }

    #[test]
    fn released_archive_keeps_name_and_clears_active_without_promotion() {
        let mut r = roster();
        let mut plan = ReleasePlan::begin(&r, "a", (1, 2), 1, 100).unwrap();
        plan.tick(108, &mut r);
        plan.tick(116, &mut r);
        let a = r.find("a").unwrap();
        assert_eq!(a.state, RosterState::Released);
        assert_eq!(a.name, "小白");
        assert_eq!(a.released_at_ms, 116);
        assert_eq!(a.release_pos, Some((1.0, 2.0, 3.0)));
        assert!(r.active_uid.is_empty(), "no auto-promotion of Stabled entries");
        assert_eq!(r.find("b").unwrap().state, RosterState::Stabled);
        assert_eq!(r.active_or_stabled_count(), 1);
    }

    #[test]
    fn capacity_counts_only_active_and_stabled() {
        let mut r = Roster::new(1);
        assert!(!r.is_full());
        assert_eq!(r.active_or_stabled_count(), 0);
        r.add(
            BondedPet::new_world_adopt(
                "r1".into(),
                "Old".into(),
                Species::Dog,
                "crm_dog_boxer_f_00".into(),
                0,
                0,
                1,
            ),
            false,
        )
        .unwrap();
        assert!(r.release("r1", 100, (0.0, 0.0, 0.0)));
        assert!(!r.is_full());
        assert_eq!(r.active_or_stabled_count(), 0);
        r.add(
            BondedPet::new_world_adopt(
                "new".into(),
                "New".into(),
                Species::Cat,
                "crm_cat_feral_m_00".into(),
                0,
                0,
                2,
            ),
            false,
        )
        .unwrap();
        assert!(r.is_full());
        assert_eq!(r.len(), 2, "history is never deleted");
    }

    #[test]
    fn stabled_release_skips_animation_window() {
        let mut r = roster();
        let mut plan = ReleasePlan::begin(&r, "b", (0, 0), 1, 500).unwrap();
        assert_eq!(plan.stage, ReleaseStage::WildRestore);
        let s = plan.tick(500, &mut r);
        assert!(s.persisted && s.entity_kept && s.delete_entity_calls == 0);
        assert_eq!(plan.logs.len(), 3, "no anim-done line without a live ped");
        assert_eq!(r.find("b").unwrap().state, RosterState::Released);
        assert_eq!(r.active_uid, "a");
    }

    #[test]
    fn release_is_idempotent_on_history() {
        let mut r = roster();
        assert!(r.release("a", 100, (1.0, 2.0, 3.0)));
        assert!(!r.release("a", 200, (9.0, 9.0, 9.0)));
        assert!(!r.release("missing", 200, (0.0, 0.0, 0.0)));
        assert_eq!(r.find("a").unwrap().released_at_ms, 100);
        assert!(ReleasePlan::begin(&r, "a", (1, 2), 1, 300).is_none());
        assert!(ReleasePlan::begin(&r, "missing", (1, 2), 1, 300).is_none());
    }
}
