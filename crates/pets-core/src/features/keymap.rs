//! Pure rebind-capture state machine and conflict / reserved-key gate.
//!
//! The L2 appearance-and-keys row enters [`CaptureState::Capturing`]; the next legal key
//! event writes a Draft, Esc / gamepad B cancels, and Back rolls back the whole settings
//! transaction. Apply runs [`KeyMap::rebind`] (two-level reserved filter + full-table
//! conflict detection) before the host atomically writes `[keys]`. The absolute reserved
//! table is immutable and cannot be relaxed by INI.

#![allow(dead_code)]

use crate::input::{
    Action, KeyEvent, KeyMap, RebindError, VK_BACK, VK_ESCAPE, VK_PAD_B,
};
use crate::log;

/// Where the capture was started from (declared by GameUI focus contract).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CaptureOrigin {
    AppearanceRow(u32),
    Menu(String),
}

impl CaptureOrigin {
    pub fn as_str(&self) -> String {
        match self {
            CaptureOrigin::AppearanceRow(row) => format!("appearance_row={row}"),
            CaptureOrigin::Menu(name) => name.clone(),
        }
    }
}

/// Capture state: either idle or waiting for one legal key event for `action`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CaptureState {
    Idle,
    Capturing { action: Action, origin: CaptureOrigin },
}

/// Result of feeding one queued key event to [`CaptureState`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CaptureOutcome {
    Ignored,
    Captured { action: Action, vk: i32 },
    Cancelled { action: Action },
    BackRollback { action: Action },
}

fn rebind_line(a: Action, v: i32) -> String {
    format!("keymap: rebound action={} vk={}", a.as_str(), v)
}

/// Outcome of applying a captured key to the Draft `KeyMap`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RebindOutcome {
    Applied { action: Action, vk: i32, log: String },
    Rejected { action: Action, vk: i32, reason: RebindError, log: String },
}

impl CaptureState {
    pub fn new() -> Self {
        Self::Idle
    }

    pub fn is_capturing(&self) -> bool {
        matches!(self, Self::Capturing { .. })
    }

    pub fn action(&self) -> Option<Action> {
        match self {
            Self::Idle => None,
            Self::Capturing { action, .. } => Some(*action),
        }
    }

    pub fn origin(&self) -> Option<String> {
        match self {
            Self::Idle => None,
            Self::Capturing { origin, .. } => Some(origin.as_str()),
        }
    }

    /// Begin capturing the next legal key event for `action`.
    pub fn begin(&mut self, action: Action, origin: CaptureOrigin) {
        *self = Self::Capturing { action, origin };
    }

    /// Esc / gamepad B cancel only the capture; Back rolls back the whole transaction.
    pub fn on_back(&mut self) -> CaptureOutcome {
        match std::mem::take(self) {
            Self::Capturing { action, .. } => CaptureOutcome::BackRollback { action },
            Self::Idle => CaptureOutcome::Ignored,
        }
    }

    /// Feed one event from the single global `register_key` queue (script tick only).
    pub fn on_key(&mut self, ev: KeyEvent) -> CaptureOutcome {
        let Self::Capturing { action, .. } = *self else {
            return CaptureOutcome::Ignored;
        };
        if !ev.down || ev.repeat {
            return CaptureOutcome::Ignored;
        }
        if ev.vk == VK_ESCAPE || ev.vk == VK_PAD_B {
            *self = Self::Idle;
            return CaptureOutcome::Cancelled { action };
        }
        if ev.vk == VK_BACK {
            return self.on_back();
        }
        *self = Self::Idle;
        CaptureOutcome::Captured { action, vk: ev.vk }
    }

    pub fn cancel(&mut self) -> bool {
        match std::mem::take(self) {
            Self::Idle => false,
            Self::Capturing { .. } => true,
        }
    }
}

impl Default for CaptureState {
    fn default() -> Self {
        Self::new()
    }
}

/// Deterministic action order for the single L2 capture row: cycle through all declared actions.
pub fn next_capture_action(current: Option<Action>) -> Action {
    let Some(current) = current else {
        return Action::ALL[0];
    };
    let idx = Action::ALL.iter().position(|&a| a == current).unwrap_or(0);
    Action::ALL[(idx + 1) % Action::ALL.len()]
}

/// Apply one captured key to the Draft `KeyMap`, enforcing both reserved tiers and conflicts.
/// The host must persist the resulting `KeyMap` only on `RebindOutcome::Applied`.
pub fn apply_capture(keymap: &mut KeyMap, action: Action, vk: i32) -> RebindOutcome {
    let reject = |a: Action, v: i32, reason: RebindError| {
        format!("keymap: rejected action={} vk={} reason={}", a.as_str(), v, reason.as_str())
    };
    // Reserved check is explicit so the log reason distinguishes it from a normal conflict.
    if keymap.is_reserved_for(action, vk) {
        let line = reject(action, vk, RebindError::Reserved);
        log(&line);
        return RebindOutcome::Rejected {
            action,
            vk,
            reason: RebindError::Reserved,
            log: line,
        };
    }
    match keymap.rebind(action, vk) {
        Ok(()) => {
            let line = rebind_line(action, vk);
            log(&line);
            RebindOutcome::Applied { action, vk, log: line }
        }
        Err(reason) => {
            let line = reject(action, vk, reason);
            log(&line);
            RebindOutcome::Rejected { action, vk, reason, log: line }
        }
    }
}

/// Restore all defaults from the declarative table and clear the legacy F6 opt-in.
pub fn restore_defaults(keymap: &mut KeyMap) -> String {
    keymap.restore_defaults();
    let line = "keymap: restored defaults".to_string();
    log(&line);
    line
}

/// Explicitly opt back into the 0.1.0 F6 panel binding (absolute reserved otherwise).
pub fn restore_legacy_f6(keymap: &mut KeyMap) -> String {
    keymap.restore_legacy_f6();
    let vk = keymap.vk(Action::MenuToggle).unwrap_or_default();
    let line = rebind_line(Action::MenuToggle, vk);
    log(&line);
    line
}

/// Full two-tier gate used by capture and INI load: absolute reserved can never be
/// disabled by configuration; `E` / `PadX` coexist only for coexist actions.
pub fn filter_key(keymap: &KeyMap, action: Action, vk: i32) -> Result<(), RebindError> {
    if !(1..=255).contains(&vk) {
        return Err(RebindError::Invalid);
    }
    if keymap.is_reserved_for(action, vk) {
        return Err(RebindError::Reserved);
    }
    if let Some(other) = keymap.action_for_vk(vk) {
        if other != action {
            return Err(RebindError::Conflict(other));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::input::{DEFAULT_RESERVED_VKS, VK_E, VK_NUMPAD1, VK_PAD_X};

    fn ev(vk: i32) -> KeyEvent {
        KeyEvent { vk, down: true, repeat: false, mods: 0 }
    }

    #[test]
    fn capture_begin_and_legal_key_writes_draft() {
        let mut cap = CaptureState::new();
        assert!(!cap.is_capturing());
        assert_eq!(cap.on_key(ev(VK_NUMPAD1)), CaptureOutcome::Ignored);
        cap.begin(Action::Follow, CaptureOrigin::AppearanceRow(1310));
        assert_eq!(cap.action(), Some(Action::Follow));
        assert_eq!(cap.origin(), Some("appearance_row=1310".to_string()));
        assert_eq!(cap.on_key(ev(VK_NUMPAD1)), CaptureOutcome::Captured { action: Action::Follow, vk: VK_NUMPAD1 });
        assert!(!cap.is_capturing());
    }

    #[test]
    fn repeat_and_key_up_are_ignored_while_capturing() {
        let mut cap = CaptureState::new();
        cap.begin(Action::Follow, CaptureOrigin::AppearanceRow(1310));
        assert_eq!(
            cap.on_key(KeyEvent { vk: VK_NUMPAD1, down: true, repeat: true, mods: 0 }),
            CaptureOutcome::Ignored
        );
        assert_eq!(
            cap.on_key(KeyEvent { vk: VK_NUMPAD1, down: false, repeat: false, mods: 0 }),
            CaptureOutcome::Ignored
        );
        assert!(cap.is_capturing());
        assert_eq!(cap.on_key(ev(VK_NUMPAD1)), CaptureOutcome::Captured { action: Action::Follow, vk: VK_NUMPAD1 });
    }

    #[test]
    fn esc_and_gamepad_b_cancel_without_changing_draft() {
        for cancel_vk in [VK_ESCAPE, VK_PAD_B] {
            let mut cap = CaptureState::new();
            cap.begin(Action::Sit, CaptureOrigin::AppearanceRow(1310));
            assert_eq!(cap.on_key(ev(cancel_vk)), CaptureOutcome::Cancelled { action: Action::Sit });
            assert!(!cap.is_capturing());
        }
    }

    #[test]
    fn back_rolls_back_the_whole_capture() {
        let mut cap = CaptureState::new();
        cap.begin(Action::Sit, CaptureOrigin::AppearanceRow(1310));
        assert_eq!(cap.on_key(ev(VK_BACK)), CaptureOutcome::BackRollback { action: Action::Sit });
        assert!(!cap.is_capturing());
        assert_eq!(cap.on_back(), CaptureOutcome::Ignored);
    }

    #[test]
    fn apply_capture_rejects_reserved_and_conflicts() {
        let mut km = KeyMap::default();
        assert_eq!(
            apply_capture(&mut km, Action::Follow, VK_ESCAPE),
            RebindOutcome::Rejected { action: Action::Follow, vk: VK_ESCAPE, reason: RebindError::Reserved, log: "keymap: rejected action=follow vk=27 reason=reserved".into() }
        );
        assert_eq!(km.vk(Action::Follow), Some(VK_NUMPAD1));
        assert_eq!(
            apply_capture(&mut km, Action::Sit, VK_NUMPAD1),
            RebindOutcome::Rejected { action: Action::Sit, vk: VK_NUMPAD1, reason: RebindError::Conflict(Action::Follow), log: "keymap: rejected action=sit vk=97 reason=conflict".into() }
        );
        assert_eq!(km.vk(Action::Sit), Some(98));
    }

    #[test]
    fn apply_capture_writes_expected_rebind_log() {
        let mut km = KeyMap::default();
        let outcome = apply_capture(&mut km, Action::Follow, b'K' as i32);
        assert_eq!(
            outcome,
            RebindOutcome::Applied { action: Action::Follow, vk: b'K' as i32, log: format!("keymap: rebound action=follow vk={}", b'K' as i32) }
        );
        assert_eq!(km.vk(Action::Follow), Some(b'K' as i32));
        let roundtrip = KeyMap::default()
            .load_from_pairs(km.to_ini_lines().lines().skip(1).filter_map(|l| l.split_once('=')).map(|(k, v)| (k.to_string(), v.to_string())))
            .clone();
        assert_eq!(roundtrip.vk(Action::Follow), Some(b'K' as i32));
    }

    #[test]
    fn coexist_e_padx_exception_and_absolute_reserved_immutability() {
        let mut km = KeyMap::default();
        assert_eq!(filter_key(&km, Action::Follow, VK_E), Err(RebindError::Reserved));
        assert_eq!(filter_key(&km, Action::BondRevive, VK_E), Ok(()));
        assert_eq!(filter_key(&km, Action::WildCalm, VK_PAD_X), Ok(()));
        for &vk in DEFAULT_RESERVED_VKS {
            assert_eq!(filter_key(&km, Action::MenuToggle, vk), Err(RebindError::Reserved));
        }
        km.load_from_pairs([("reserved", "1"), ("legacy_f6", "1"), ("follow", "117")]);
        assert!(km.legacy_f6());
        for &vk in DEFAULT_RESERVED_VKS {
            assert!(km.reserved().contains(&vk), "absolute reserved vk={vk} was weakened");
        }
    }

    #[test]
    fn restore_defaults_and_legacy_f6_are_explicit() {
        let mut km = KeyMap::default();
        km.rebind(Action::Follow, b'K' as i32).unwrap();
        assert_eq!(restore_defaults(&mut km), "keymap: restored defaults");
        assert_eq!(km.vk(Action::Follow), Some(VK_NUMPAD1));
        assert!(!km.legacy_f6());
        let line = restore_legacy_f6(&mut km);
        assert_eq!(line, format!("keymap: rebound action=menu_toggle vk={}", crate::input::VK_F6));
        assert_eq!(km.vk(Action::MenuToggle), Some(crate::input::VK_F6));
    }

    #[test]
    fn capture_action_cycles_deterministically() {
        assert_eq!(next_capture_action(None), Action::ALL[0]);
        assert_eq!(next_capture_action(Some(Action::ALL[0])), Action::ALL[1]);
        assert_eq!(next_capture_action(Some(*Action::ALL.last().unwrap())), Action::ALL[0]);
    }
}
