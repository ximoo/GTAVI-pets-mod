//! Rename editor UI state and input gating (design DESIGN-0.2 §3.3-3.4).
//!
//! The editor consumes **all** key events while open so K9 hotkeys (whistle, summon, menu toggle,
//! settings navigation) cannot fire during text entry. Esc / gamepad B cancels with no disk write
//! and no HUD change. Display text reuses existing i18n keys; no UI literals are hardcoded here.

use crate::features::rename::{
    log_key, log_rename_commit, RenameOrigin, RenameOutcome, RenameState,
};
use crate::i18n::{tr, Language};
use crate::log;

/// What the host should do after one key event.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RenameUiEvent {
    /// Not editing: forward to settings / K9 key handlers.
    PassThrough,
    /// Editing, key swallowed (including repeat / key-up / non-editing keys).
    Swallowed,
    /// Draft rejected by the canonical archive-safe validator (`sanitize_reason`);
    /// stay in editing mode.
    Invalid,
    /// Valid name committed; caller runs the rename transaction for `uid`.
    Commit { uid: String, name: String, log: String },
    /// Esc / gamepad B; caller must not write any save or change HUD.
    Cancel { uid: String, log: String },
}

/// Editor view shown by `register_hud` / `text_set`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RenameEditorView {
    pub title: String,
    pub draft_with_caret: String,
    pub hint: String,
    pub invalid: bool,
}

/// UI wrapper around [`RenameState`], with no host side effects.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RenameUi {
    pub state: RenameState,
}

impl RenameUi {
    pub const fn new() -> Self {
        Self { state: RenameState::new() }
    }

    /// Returns true while the editor is open; `on_tick` uses this to skip `settings::on_key` and
    /// `companion::on_key`, blocking every K9 hotkey (design §3.3).
    pub fn blocks_hotkeys(&self) -> bool {
        self.state.editing()
    }

    pub fn editing(&self) -> bool {
        self.state.editing()
    }

    pub fn target_uid(&self) -> Option<&str> {
        self.state.target_uid()
    }

    /// Opens the editor for any roster uid (active or stabled); no active switch is required.
    pub fn begin(&mut self, origin: RenameOrigin, target_uid: &str, current_name: &str) -> String {
        self.state.begin(origin, target_uid, current_name)
    }

    /// Feeds a raw key edge. Logs `rename: key vk=<vk> down=<0|1> editing=<0|1>` for every
    /// event while editing, then consumes it unconditionally.
    pub fn on_key(&mut self, vk: i32, ch: Option<char>, down: bool, repeat: bool) -> RenameUiEvent {
        if !self.editing() {
            return RenameUiEvent::PassThrough;
        }
        log_key(vk, down, true);
        let uid = self.target_uid().unwrap_or_default().to_string();
        match self.state.consume_raw(vk, ch, down, repeat) {
            RenameOutcome::PassThrough => RenameUiEvent::PassThrough,
            RenameOutcome::Edited => RenameUiEvent::Swallowed,
            RenameOutcome::Invalid(_) => RenameUiEvent::Invalid,
            RenameOutcome::Cancel(log) => RenameUiEvent::Cancel { uid, log },
            RenameOutcome::Commit(name) => {
                let log = log_rename_commit(&uid, &self.state.origin_name, &name);
                RenameUiEvent::Commit { uid, name, log }
            }
        }
    }

    /// Builds the editor HUD lines from existing i18n keys (`prompt_rename`, `name`, `settings_hint`).
    pub fn view(&self, lang: Language) -> RenameEditorView {
        let draft = self.state.draft().unwrap_or_default();
        let caret = self.state.caret();
        let mut out = String::with_capacity(draft.len() + 1);
        for (i, c) in draft.chars().enumerate() {
            if i == caret {
                out.push('|');
            }
            out.push(c);
        }
        if caret >= draft.chars().count() {
            out.push('|');
        }
        RenameEditorView {
            title: format!("{}: {}", tr(lang, "name"), tr(lang, "prompt_rename")),
            draft_with_caret: out,
            hint: tr(lang, "settings_hint").to_string(),
            invalid: self.state.invalid,
        }
    }

    /// Value for VISE `text_set` while editing (1..255 bytes, no control characters).
    pub fn text_set_value(&self) -> String {
        self.state.draft().unwrap_or_default().to_string()
    }
}

/// `text_set` / `text_key` update log line after a successful commit.
///
/// The native `text_key` call computes its own hash, so no hash value is logged here.
pub fn log_text_key(name: &str) -> String {
    let line = format!("gameui: text_key updated name={name}");
    log(&line);
    line
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::features::rename::{RenamePhase, RenameState};
    use crate::input::{VK_ESCAPE, VK_F6, VK_PAD_B, VK_RETURN, VK_SPACE};

    #[test]
    fn editing_consumes_all_keys_and_cancel_keeps_origin() {
        let mut ui = RenameUi::new();
        assert_eq!(ui.on_key(VK_ESCAPE, None, true, false), RenameUiEvent::PassThrough);
        ui.begin(RenameOrigin::L2Roster, "uid-3", "阿柴");
        assert!(ui.blocks_hotkeys());
        // K9 hotkey-like key (F6) with no character is swallowed, not forwarded.
        assert_eq!(ui.on_key(VK_F6, None, true, false), RenameUiEvent::Swallowed);
        assert_eq!(ui.on_key(VK_SPACE, Some('小'), true, false), RenameUiEvent::Swallowed);
        assert_eq!(ui.text_set_value(), "阿柴小");
        let cancel = ui.on_key(VK_ESCAPE, None, true, false);
        assert!(matches!(cancel, RenameUiEvent::Cancel { .. }));
        assert!(!ui.blocks_hotkeys());
        assert_eq!(ui.text_set_value(), "");
        ui.begin(RenameOrigin::Menu, "uid-3", "阿柴");
        assert!(matches!(ui.on_key(VK_PAD_B, None, true, false), RenameUiEvent::Cancel { .. }));
    }

    #[test]
    fn view_marks_caret_and_reuses_i18n() {
        let mut ui = RenameUi::new();
        ui.begin(RenameOrigin::L1Roster, "uid-4", "小黑");
        let v = ui.view(Language::Zh);
        assert_eq!(v.draft_with_caret, "小黑|");
        assert!(v.title.contains("改名"));
        assert_eq!(ui.on_key(VK_F6, None, true, false), RenameUiEvent::Swallowed);
    }

    #[test]
    fn json_unsafe_commit_returns_invalid_without_commit_event_or_log() {
        let mut ui = RenameUi {
            state: RenameState {
                phase: RenamePhase::Editing {
                    target_uid: "uid-8".into(),
                    draft: "阿柴\"x".into(),
                    caret: 5,
                    origin: RenameOrigin::L2Roster,
                },
                invalid: false,
                origin_name: "阿柴".into(),
            },
        };
        assert_eq!(ui.on_key(VK_RETURN, None, true, false), RenameUiEvent::Invalid);
        assert!(ui.editing());
        assert!(ui.state.invalid);
        assert_eq!(ui.view(Language::Zh).hint, tr(Language::Zh, "settings_hint"));
    }

    #[test]
    fn typing_archive_chars_never_reaches_commit() {
        let mut ui = RenameUi::new();
        ui.begin(RenameOrigin::Menu, "uid-9", "阿柴");
        for ch in ['"', '\\', '='] {
            assert_eq!(ui.on_key(VK_SPACE, Some(ch), true, false), RenameUiEvent::Swallowed);
        }
        for ch in ['小', '黑'] {
            assert_eq!(ui.on_key(VK_SPACE, Some(ch), true, false), RenameUiEvent::Swallowed);
        }
        assert_eq!(ui.text_set_value(), "阿柴小黑");
        match ui.on_key(VK_RETURN, None, true, false) {
            RenameUiEvent::Commit { uid, name, log } => {
                assert_eq!(uid, "uid-9");
                assert_eq!(name, "阿柴小黑");
                assert_eq!(log, "rename: uid=uid-9 \"阿柴\" -> \"阿柴小黑\"");
            }
            other => panic!("expected Commit, got {other:?}"),
        }
        assert!(!ui.editing());
    }

    #[test]
    fn view_hint_is_neutral_and_text_key_log_has_no_fake_hash() {
        let mut ui = RenameUi::new();
        ui.begin(RenameOrigin::Menu, "uid-10", "阿柴");
        for lang in [Language::Zh, Language::En, Language::Tr] {
            let view = ui.view(lang);
            assert_eq!(view.hint, tr(lang, "settings_hint"));
            assert_ne!(view.hint, tr(lang, "menu_hint"));
            assert!(!view.hint.contains("F6"));
        }
        let line = log_text_key("小黑");
        assert_eq!(line, "gameui: text_key updated name=小黑");
        assert!(!line.contains("hash="));
    }

    #[test]
    fn cancel_event_never_carries_commit_log() {
        let mut ui = RenameUi::new();
        ui.begin(RenameOrigin::L1Roster, "uid-11", "阿柴");
        assert_eq!(ui.on_key(VK_SPACE, Some('"'), true, false), RenameUiEvent::Swallowed);
        match ui.on_key(VK_ESCAPE, None, true, false) {
            RenameUiEvent::Cancel { uid, log } => {
                assert_eq!(uid, "uid-11");
                assert!(log.contains("cancelled"), "{log}");
                assert!(!log.starts_with("rename: uid="));
            }
            other => panic!("expected Cancel, got {other:?}"),
        }
    }
}
