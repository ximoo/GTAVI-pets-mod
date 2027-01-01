//! Settings-page key-capture host adapter.
//!
//! Uses the single global `register_key` callback already registered by the composition root;
//! the window thread only enqueues events and never calls natives. On the script tick the
//! capture state machine consumes one legal key event into a Draft, then `KeyMap::rebind`
//! enforces the two-level reserved filter and full-table conflict detection. No `[keys]` write
//! happens here: the caller stages the resulting `KeyMap` in the settings Draft and commits it
//! only on Apply. Logs `keymap: rebound action=<a> vk=<vk>`.

use pets_abi::limits::KEY_EVENT_QUEUE_MAX;
use pets_core::api::legacy::input::{
    Action, KeyEvent, KeyMap, RebindError, VK_BACK, VK_ESCAPE, VK_PAD_B,
};

use crate::log_line;

/// Where capture was started (declared by the GameUI focus contract).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CaptureOrigin {
    AppearanceRow(u32),
}

/// Capture state: idle or waiting for one legal key event for `action`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CaptureState {
    Idle,
    Capturing { action: Action, origin: CaptureOrigin },
}

/// One capture outcome produced on the script tick.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CaptureOutcome {
    Captured { action: Action, vk: i32 },
    Rejected { action: Action, vk: i32, reason: RebindError },
    Cancelled { action: Action },
    BackRollback { action: Action },
}

/// Host-side capture state machine with a bounded event queue. Acceptance is injected
/// by the caller (`FnMut(&KeyMap) -> bool`) so the adapter stays independent of INI paths
/// and never writes `[keys]` before Apply.
pub struct KeyCaptureHost {
    pub state: CaptureState,
    pub keymap: KeyMap,
    queue: Vec<KeyEvent>,
}

impl Default for KeyCaptureHost {
    fn default() -> Self {
        Self::new(KeyMap::default())
    }
}

impl KeyCaptureHost {
    pub fn new(keymap: KeyMap) -> Self {
        Self { state: CaptureState::Idle, keymap, queue: Vec::new() }
    }

    pub fn is_capturing(&self) -> bool {
        self.state != CaptureState::Idle
    }

    pub fn action(&self) -> Option<Action> {
        match self.state {
            CaptureState::Idle => None,
            CaptureState::Capturing { action, .. } => Some(action),
        }
    }

    /// Window-thread-safe enqueue from the single global `register_key` callback; filters
    /// repeats and drops events past the ABI queue bound. Never calls natives.
    pub fn enqueue(&mut self, ev: KeyEvent) {
        if !ev.repeat && self.queue.len() < KEY_EVENT_QUEUE_MAX {
            self.queue.push(ev);
        }
    }

    pub fn enqueue_raw(&mut self, vk: u32, down: i32, mods: u32, repeat: bool) {
        self.enqueue(KeyEvent { vk: vk as i32, down: down != 0, repeat, mods });
    }

    pub fn begin(&mut self, action: Action, origin: CaptureOrigin) {
        self.state = CaptureState::Capturing { action, origin };
    }

    pub fn cancel(&mut self) -> bool {
        match std::mem::replace(&mut self.state, CaptureState::Idle) {
            CaptureState::Idle => false,
            CaptureState::Capturing { .. } => true,
        }
    }

    /// Back / Cancel discards the Draft in memory; the caller rolls back the settings
    /// transaction and never writes `[keys]`.
    pub fn rollback(&mut self) -> bool {
        self.queue.clear();
        self.cancel()
    }

    /// Restore defaults and hand the new `KeyMap` to the caller for atomic INI write.
    pub fn restore_defaults(&mut self) -> KeyMap {
        self.rollback();
        self.keymap.restore_defaults();
        log_line("keymap: restored defaults");
        self.keymap.clone()
    }

    /// Explicit opt-in to the 0.1.0 F6 panel binding; F6 stays absolutely reserved otherwise.
    pub fn restore_legacy_f6(&mut self) -> KeyMap {
        self.rollback();
        self.keymap.restore_legacy_f6();
        log_line(&format!(
            "keymap: rebound action={} vk={}",
            Action::MenuToggle.as_str(),
            self.keymap.vk(Action::MenuToggle).unwrap_or_default()
        ));
        self.keymap.clone()
    }

    /// Drain queued key events on the script tick and apply at most one capture.
    /// `persist` is called only after a successful rebind and must not write to disk before Apply.
    pub fn tick(&mut self, persist: &mut dyn FnMut(&KeyMap) -> bool) -> Vec<CaptureOutcome> {
        let events = std::mem::take(&mut self.queue);
        let mut outcomes = Vec::new();
        for ev in events {
            let Some(action) = self.action() else {
                continue;
            };
            if !ev.down || ev.repeat {
                continue;
            }
            if ev.vk == VK_ESCAPE || ev.vk == VK_PAD_B {
                self.state = CaptureState::Idle;
                outcomes.push(CaptureOutcome::Cancelled { action });
                continue;
            }
            if ev.vk == VK_BACK {
                self.state = CaptureState::Idle;
                outcomes.push(CaptureOutcome::BackRollback { action });
                continue;
            }
            self.state = CaptureState::Idle;
            if self.keymap.is_reserved_for(action, ev.vk) {
                log_line(&format!(
                    "keymap: rejected action={} vk={} reason={}",
                    action.as_str(),
                    ev.vk,
                    RebindError::Reserved.as_str()
                ));
                outcomes.push(CaptureOutcome::Rejected {
                    action,
                    vk: ev.vk,
                    reason: RebindError::Reserved,
                });
                continue;
            }
            let snapshot = self.keymap.clone();
            match self.keymap.rebind(action, ev.vk) {
                Ok(()) => {
                    if !persist(&self.keymap) {
                        self.keymap = snapshot;
                        log_line(&format!(
                            "keymap: persist: write failed action={} vk={}",
                            action.as_str(),
                            ev.vk
                        ));
                        outcomes.push(CaptureOutcome::Rejected {
                            action,
                            vk: ev.vk,
                            reason: RebindError::Invalid,
                        });
                        continue;
                    }
                    log_line(&format!("keymap: rebound action={} vk={}", action.as_str(), ev.vk));
                    outcomes.push(CaptureOutcome::Captured { action, vk: ev.vk });
                }
                Err(reason) => {
                    log_line(&format!(
                        "keymap: rejected action={} vk={} reason={}",
                        action.as_str(),
                        ev.vk,
                        reason.as_str()
                    ));
                    outcomes.push(CaptureOutcome::Rejected { action, vk: ev.vk, reason });
                }
            }
        }
        outcomes
    }
}

/// Deterministic next action for the single L2 capture row.
pub fn next_capture_action(current: Option<Action>) -> Action {
    let Some(current) = current else {
        return Action::ALL[0];
    };
    let idx = Action::ALL.iter().position(|&a| a == current).unwrap_or(0);
    Action::ALL[(idx + 1) % Action::ALL.len()]
}

#[cfg(test)]
mod tests {
    use super::*;
    use pets_core::api::legacy::input::{DEFAULT_RESERVED_VKS, VK_E, VK_F6, VK_NUMPAD1, VK_PAD_X};

    fn ev(vk: i32) -> KeyEvent {
        KeyEvent { vk, down: true, repeat: false, mods: 0 }
    }

    fn persist(_: &KeyMap) -> bool {
        true
    }

    #[test]
    fn capture_legal_key_rebinds_and_logs() {
        let mut host = KeyCaptureHost::default();
        host.begin(Action::Follow, CaptureOrigin::AppearanceRow(1310));
        host.enqueue(ev(b'K' as i32));
        let outcomes = host.tick(&mut persist);
        assert_eq!(outcomes, vec![CaptureOutcome::Captured { action: Action::Follow, vk: b'K' as i32 }]);
        assert_eq!(host.keymap.vk(Action::Follow), Some(b'K' as i32));
        assert!(!host.is_capturing());
    }

    #[test]
    fn esc_and_gamepad_b_cancel_without_touching_keymap() {
        for cancel_vk in [VK_ESCAPE, VK_PAD_B] {
            let mut host = KeyCaptureHost::default();
            host.begin(Action::Sit, CaptureOrigin::AppearanceRow(1310));
            host.enqueue(ev(cancel_vk));
            let outcomes = host.tick(&mut persist);
            assert_eq!(outcomes, vec![CaptureOutcome::Cancelled { action: Action::Sit }]);
            assert_eq!(host.keymap.vk(Action::Sit), Some(98));
        }
    }

    #[test]
    fn back_rolls_back_capture_and_drops_queued_events() {
        let mut host = KeyCaptureHost::default();
        host.begin(Action::Sit, CaptureOrigin::AppearanceRow(1310));
        host.enqueue(ev(VK_BACK));
        host.enqueue(ev(b'K' as i32));
        let outcomes = host.tick(&mut persist);
        assert_eq!(outcomes, vec![CaptureOutcome::BackRollback { action: Action::Sit }]);
        assert_eq!(host.keymap.vk(Action::Sit), Some(98));
        assert!(!host.is_capturing());
    }

    #[test]
    fn reserved_and_conflicting_keys_are_rejected() {
        let mut host = KeyCaptureHost::default();
        host.begin(Action::Follow, CaptureOrigin::AppearanceRow(1310));
        host.enqueue(ev(VK_F6));
        assert_eq!(
            host.tick(&mut persist),
            vec![CaptureOutcome::Rejected { action: Action::Follow, vk: VK_F6, reason: RebindError::Reserved }]
        );
        host.begin(Action::Sit, CaptureOrigin::AppearanceRow(1310));
        host.enqueue(ev(VK_NUMPAD1));
        assert_eq!(
            host.tick(&mut persist),
            vec![CaptureOutcome::Rejected { action: Action::Sit, vk: VK_NUMPAD1, reason: RebindError::Conflict(Action::Follow) }]
        );
        assert_eq!(host.keymap.vk(Action::Sit), Some(98));
    }

    #[test]
    fn coexist_e_padx_and_absolute_reserved_hold() {
        let mut host = KeyCaptureHost::default();
        assert!(host.keymap.is_reserved_for(Action::Follow, VK_E));
        assert_eq!(host.keymap.rebind(Action::BondRevive, VK_E), Ok(()));
        assert_eq!(host.keymap.rebind(Action::WildCalm, VK_PAD_X), Ok(()));
        for &vk in DEFAULT_RESERVED_VKS {
            assert!(host.keymap.is_reserved_for(Action::MenuToggle, vk));
        }
        host.keymap.load_from_pairs([("reserved", "1"), ("follow", "117")]);
        assert_eq!(host.keymap.vk(Action::Follow), Some(VK_NUMPAD1));
    }

    #[test]
    fn persist_failure_keeps_draft_uncaptured() {
        let mut host = KeyCaptureHost::default();
        host.begin(Action::Follow, CaptureOrigin::AppearanceRow(1310));
        host.enqueue(ev(b'K' as i32));
        let outcomes = host.tick(&mut |_| false);
        assert_eq!(
            outcomes,
            vec![CaptureOutcome::Rejected { action: Action::Follow, vk: b'K' as i32, reason: RebindError::Invalid }]
        );
        assert_eq!(host.keymap.vk(Action::Follow), Some(VK_NUMPAD1));
    }

    #[test]
    fn restore_defaults_and_legacy_f6_work() {
        let mut host = KeyCaptureHost::default();
        host.keymap.rebind(Action::Follow, b'K' as i32).unwrap();
        let km = host.restore_defaults();
        assert_eq!(km.vk(Action::Follow), Some(VK_NUMPAD1));
        assert!(!km.legacy_f6());
        let km = host.restore_legacy_f6();
        assert!(km.legacy_f6());
        assert_eq!(km.vk(Action::MenuToggle), Some(pets_core::api::legacy::input::VK_F6));
        let km = host.restore_defaults();
        assert!(!km.legacy_f6());
    }

    #[test]
    fn window_queue_filters_repeats_and_respects_bound() {
        let mut host = KeyCaptureHost::default();
        host.enqueue_raw(b'K' as u32, 1, pets_abi::VISE_KEY_MOD_REPEAT, true);
        assert_eq!(host.tick(&mut persist), vec![]);
        for i in 0..KEY_EVENT_QUEUE_MAX + 4 {
            host.enqueue_raw(b'K' as u32 + i as u32, 1, 0, false);
        }
        assert_eq!(host.queue.len(), KEY_EVENT_QUEUE_MAX);
        assert_eq!(host.rollback(), false);
    }

    #[test]
    fn capture_action_cycles_all_actions() {
        assert_eq!(next_capture_action(None), Action::ALL[0]);
        assert_eq!(next_capture_action(Some(Action::ALL[0])), Action::ALL[1]);
        assert_eq!(next_capture_action(Some(*Action::ALL.last().unwrap())), Action::ALL[0]);
    }
}
