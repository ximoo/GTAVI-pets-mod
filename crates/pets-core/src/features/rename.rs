//! Pet free-rename state machine and UTF-8 name validation (design DESIGN-0.2 §3.2-3.6, D4).
//!
//! Every `BondedPet` in the roster owns an independent free-form `name`; names may repeat across
//! uids (distinguished by `uid`) and may be changed any number of times. There is no preset name
//! cycle. `Closed -> Editing { target_uid, draft, caret, origin } -> Commit(name) | Cancel`.
//!
//! Pure logic: no `unsafe`, no FFI, no hardcoded native hashes, raw VK literals or UI text.

use crate::input::{
    VK_BACK, VK_DELETE, VK_ESCAPE, VK_LEFT, VK_PAD_A, VK_PAD_B, VK_PAD_DLEFT, VK_PAD_DRIGHT,
    VK_RETURN, VK_RIGHT,
};
use crate::log;

/// Unicode scalar bound of a validated name (DESIGN-0.2 §3.2: 1..=24 scalars).
const UTF8_SCALAR_BOUND: usize = 24;
/// UTF-8 byte bound of a validated name (DESIGN-0.2 §3.2: <=72 bytes).
const UTF8_BYTE_BOUND: usize = 72;

/// Where the rename editor was opened from (L1 roster entry, L2 roster tab or F6 name row).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RenameOrigin {
    Menu,
    L1Roster,
    L2Roster,
}

impl RenameOrigin {
    pub fn key(self) -> &'static str {
        match self {
            RenameOrigin::Menu => "menu",
            RenameOrigin::L1Roster => "l1_roster",
            RenameOrigin::L2Roster => "l2_roster",
        }
    }
}

/// Semantic key fed into the editor (already translated from a VK / UTF-8 char).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RenameKey {
    Char(char),
    Backspace,
    Delete,
    Left,
    Right,
    Home,
    End,
    Commit,
    Cancel,
}

/// Maps a key edge to an editor action. `None` means the event does not edit the draft but is
/// still consumed while the editor is open (see [`RenameState::consume_raw`]).
pub fn map_key(vk: i32, ch: Option<char>, down: bool) -> Option<RenameKey> {
    if !down {
        return None;
    }
    if vk == VK_ESCAPE || vk == VK_PAD_B {
        return Some(RenameKey::Cancel);
    }
    if vk == VK_RETURN || vk == VK_PAD_A {
        return Some(RenameKey::Commit);
    }
    if vk == VK_BACK {
        return Some(RenameKey::Backspace);
    }
    if vk == VK_DELETE {
        return Some(RenameKey::Delete);
    }
    if vk == VK_LEFT || vk == VK_PAD_DLEFT {
        return Some(RenameKey::Left);
    }
    if vk == VK_RIGHT || vk == VK_PAD_DRIGHT {
        return Some(RenameKey::Right);
    }
    let c = ch?;
    if c.is_control() {
        return None;
    }
    Some(RenameKey::Char(c))
}

/// Validation failure reason for [`sanitize_name`] / [`sanitize_reason`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NameInvalid {
    Empty,
    Control,
    Scalars,
    Bytes,
    JsonUnsafe,
}

impl NameInvalid {
    pub fn reason(self) -> &'static str {
        match self {
            NameInvalid::Empty => "empty",
            NameInvalid::Control => "control",
            NameInvalid::Scalars => "scalars",
            NameInvalid::Bytes => "bytes",
            NameInvalid::JsonUnsafe => "json_unsafe",
        }
    }
}

fn check_scalars(trimmed: &str) -> Result<(), NameInvalid> {
    if trimmed.is_empty() {
        return Err(NameInvalid::Empty);
    }
    if trimmed.chars().any(|c| c.is_control()) {
        return Err(NameInvalid::Control);
    }
    if trimmed.chars().count() > UTF8_SCALAR_BOUND {
        return Err(NameInvalid::Scalars);
    }
    if trimmed.len() > UTF8_BYTE_BOUND {
        return Err(NameInvalid::Bytes);
    }
    Ok(())
}

/// `sanitize_name(raw)` (DESIGN-0.2 §3.2): trim, reject empty/control characters, 1..=24 Unicode
/// scalars and <=72 UTF-8 bytes. Free Unicode (including CJK) is allowed; `"` and `\` are left
/// to the caller's archive escaping policy.
pub fn sanitize_name(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    check_scalars(trimmed).ok().map(|()| trimmed.to_string())
}

/// Detailed validation reason for logs and HUD hints.
pub fn sanitize_reason(raw: &str) -> Result<String, NameInvalid> {
    let trimmed = raw.trim();
    check_scalars(trimmed)?;
    Ok(trimmed.to_string())
}

/// Archive-safe validation for the current 0.2 `persist.rs` / `bonding.rs` writers.
///
/// `pets.json` uses a minimal substring JSON reader (no `\"` / `\\` unescaping) and `bonding.dat`
/// is `key=value` INI. Rejecting `"`/`\`/`=` guarantees an exact UTF-8 round-trip on both files
/// while preserving arbitrary Unicode names (Chinese, emoji, spaces, punctuation).
pub fn sanitize_for_archive(raw: &str) -> Option<String> {
    let name = sanitize_name(raw)?;
    if name.contains(['"', '\\', '=']) {
        return None;
    }
    Some(name)
}

/// State of the rename editor.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RenamePhase {
    Closed,
    Editing {
        target_uid: String,
        draft: String,
        /// Unicode scalar index of the caret (always on a char boundary).
        caret: usize,
        origin: RenameOrigin,
    },
}

/// Outcome of one key event applied to the state machine.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RenameOutcome {
    /// Not editing: the key should reach normal K9 / settings handlers.
    PassThrough,
    /// Editing: draft or caret changed (or a non-editing key was swallowed).
    Edited,
    /// Invalid draft on Commit: stay in `Editing` and show the invalid hint.
    Invalid(NameInvalid),
    /// Validated name committed; phase is back to `Closed`.
    Commit(String),
    /// Editor cancelled; draft discarded, phase is back to `Closed`, carries the cancel log line.
    Cancel(String),
}

/// Pure rename editor state machine.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RenameState {
    pub phase: RenamePhase,
    /// True when the last Commit was rejected (cleared on the next edit or begin).
    pub invalid: bool,
    /// Name before editing began, kept for `k9: rename: cancelled draft=<draft> origin=<old>`.
    pub origin_name: String,
}

impl Default for RenameState {
    fn default() -> Self {
        Self { phase: RenamePhase::Closed, invalid: false, origin_name: String::new() }
    }
}

impl RenameState {
    pub const fn new() -> Self {
        Self { phase: RenamePhase::Closed, invalid: false, origin_name: String::new() }
    }

    pub fn editing(&self) -> bool {
        matches!(self.phase, RenamePhase::Editing { .. })
    }

    /// Opens the editor on `target_uid` with `current_name` as the initial draft and the caret at
    /// the end. Does not require the target to be the currently active companion.
    pub fn begin(&mut self, origin: RenameOrigin, target_uid: &str, current_name: &str) -> String {
        let draft = current_name.to_string();
        let caret = draft.chars().count();
        self.phase = RenamePhase::Editing {
            target_uid: target_uid.to_string(),
            draft,
            caret,
            origin,
        };
        self.invalid = false;
        self.origin_name = current_name.to_string();
        log_editor_open(target_uid, current_name)
    }

    pub fn target_uid(&self) -> Option<&str> {
        match &self.phase {
            RenamePhase::Editing { target_uid, .. } => Some(target_uid),
            RenamePhase::Closed => None,
        }
    }

    pub fn draft(&self) -> Option<&str> {
        match &self.phase {
            RenamePhase::Editing { draft, .. } => Some(draft),
            RenamePhase::Closed => None,
        }
    }

    pub fn caret(&self) -> usize {
        match &self.phase {
            RenamePhase::Editing { caret, .. } => *caret,
            RenamePhase::Closed => 0,
        }
    }

    /// Byte offset of the caret in `draft` (UTF-8 char boundary).
    pub fn caret_byte(&self) -> usize {
        match &self.phase {
            RenamePhase::Editing { draft, caret, .. } => draft.char_indices().nth(*caret).map(|(i, _)| i).unwrap_or(draft.len()),
            RenamePhase::Closed => 0,
        }
    }

    pub fn origin(&self) -> Option<RenameOrigin> {
        match &self.phase {
            RenamePhase::Editing { origin, .. } => Some(*origin),
            RenamePhase::Closed => None,
        }
    }

    /// Applies one semantic editor action.
    pub fn apply_key(&mut self, key: RenameKey) -> RenameOutcome {
        let RenamePhase::Editing { draft, caret, .. } = &mut self.phase else {
            return RenameOutcome::PassThrough;
        };
        match key {
            RenameKey::Commit => {
                match sanitize_name(draft) {
                    Some(name) => {
                        let chars = name.chars().count();
                        let bytes = name.len();
                        log_sanitize_ok(chars, bytes);
                        self.phase = RenamePhase::Closed;
                        self.invalid = false;
                        RenameOutcome::Commit(name)
                    }
                    None => {
                        let err = sanitize_reason(draft).unwrap_err();
                        log_sanitize_rejected(err.reason());
                        self.invalid = true;
                        RenameOutcome::Invalid(err)
                    }
                }
            }
            RenameKey::Cancel => {
                let log = log_cancelled(draft, &self.origin_name.clone());
                self.phase = RenamePhase::Closed;
                self.invalid = false;
                RenameOutcome::Cancel(log)
            }
            RenameKey::Left => {
                *caret = caret.saturating_sub(1);
                self.invalid = false;
                RenameOutcome::Edited
            }
            RenameKey::Right => {
                *caret = (*caret + 1).min(draft.chars().count());
                self.invalid = false;
                RenameOutcome::Edited
            }
            RenameKey::Home => {
                *caret = 0;
                self.invalid = false;
                RenameOutcome::Edited
            }
            RenameKey::End => {
                *caret = draft.chars().count();
                self.invalid = false;
                RenameOutcome::Edited
            }
            RenameKey::Backspace => {
                if *caret > 0 {
                    let byte = draft.char_indices().nth(*caret - 1).map(|(i, _)| i).unwrap_or(draft.len());
                    draft.remove(byte);
                    *caret -= 1;
                }
                self.invalid = false;
                RenameOutcome::Edited
            }
            RenameKey::Delete => {
                let byte = draft.char_indices().nth(*caret).map(|(i, _)| i);
                if let Some(byte) = byte {
                    draft.remove(byte);
                }
                self.invalid = false;
                RenameOutcome::Edited
            }
            RenameKey::Char(c) => {
                if sanitize_name(&format!("{draft}{c}")).is_some() {
                    let byte = draft.char_indices().nth(*caret).map(|(i, _)| i).unwrap_or(draft.len());
                    draft.insert(byte, c);
                    *caret += 1;
                }
                self.invalid = false;
                RenameOutcome::Edited
            }
        }
    }

    /// Consumes a raw key edge. While editing, **every** key event is consumed (returns
    /// `RenameOutcome::Edited` for non-editing keys) so K9 hotkeys cannot fire; repeats are
    /// swallowed without mutating the draft.
    pub fn consume_raw(&mut self, vk: i32, ch: Option<char>, down: bool, repeat: bool) -> RenameOutcome {
        if !self.editing() {
            return RenameOutcome::PassThrough;
        }
        if repeat || !down {
            return RenameOutcome::Edited;
        }
        match map_key(vk, ch, down) {
            Some(key) => self.apply_key(key),
            None => RenameOutcome::Edited,
        }
    }

}

/// `k9: rename: editor open origin=<old> uid=<uid>`.
pub fn log_editor_open(uid: &str, old: &str) -> String {
    let line = format!("k9: rename: editor open origin={old} uid={uid}");
    log(&line);
    line
}

/// `k9: rename: sanitize ok len=<chars> bytes=<bytes>`.
pub fn log_sanitize_ok(chars: usize, bytes: usize) -> String {
    let line = format!("k9: rename: sanitize ok len={chars} bytes={bytes}");
    log(&line);
    line
}

/// `k9: rename: sanitize rejected reason=<reason>`.
pub fn log_sanitize_rejected(reason: &str) -> String {
    let line = format!("k9: rename: sanitize rejected reason={reason}");
    log(&line);
    line
}

/// `k9: rename: cancelled draft=<draft> origin=<old>`.
pub fn log_cancelled(draft: &str, old: &str) -> String {
    let line = format!("k9: rename: cancelled draft={draft} origin={old}");
    log(&line);
    line
}

/// Exact design commit log line: `rename: uid=<uid> "<old>" -> "<new>"`.
pub fn log_rename_commit(uid: &str, old: &str, new: &str) -> String {
    let line = format!("rename: uid={uid} \"{old}\" -> \"{new}\"");
    log(&line);
    line
}

/// `k9: rename: applied <old> -> <new> uid=<uid>`.
pub fn log_applied(uid: &str, old: &str, new: &str) -> String {
    let line = format!("k9: rename: applied {old} -> {new} uid={uid}");
    log(&line);
    line
}

/// `k9: rename: hud.name=<name>`.
pub fn log_hud(name: &str) -> String {
    let line = format!("k9: rename: hud.name={name}");
    log(&line);
    line
}

/// `rename: key vk=<vk> down=<0|1> editing=<0|1>`.
pub fn log_key(vk: i32, down: bool, editing: bool) -> String {
    let line = format!(
        "rename: key vk={vk} down={} editing={}",
        u8::from(down),
        u8::from(editing)
    );
    log(&line);
    line
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitize_accepts_unicode_and_enforces_bounds() {
        assert_eq!(sanitize_name("  小黑  "), Some("小黑".into()));
        assert_eq!(sanitize_name("Chop"), Some("Chop".into()));
        assert_eq!(sanitize_name(&"一".repeat(UTF8_SCALAR_BOUND)).map(|s| s.chars().count()), Some(UTF8_SCALAR_BOUND));
        assert_eq!(sanitize_name(&"一".repeat(UTF8_SCALAR_BOUND + 1)), None);
        assert_eq!(sanitize_reason(&"一".repeat(UTF8_SCALAR_BOUND + 1)), Err(NameInvalid::Scalars));
        // 4-byte scalars hit the 72-byte bound before the 24-scalar bound.
        assert_eq!(sanitize_name(&"🐕".repeat(UTF8_BYTE_BOUND / 4)).map(|s| s.len()), Some(UTF8_BYTE_BOUND));
        assert_eq!(sanitize_name(&"🐕".repeat(UTF8_BYTE_BOUND / 4 + 1)), None);
        assert_eq!(sanitize_reason(&"🐕".repeat(UTF8_BYTE_BOUND / 4 + 1)), Err(NameInvalid::Bytes));
        assert_eq!(sanitize_name("   "), None);
        assert_eq!(sanitize_reason("\t"), Err(NameInvalid::Empty));
        assert_eq!(sanitize_reason("a\nb"), Err(NameInvalid::Control));
        assert_eq!(sanitize_reason("a\u{7f}b"), Err(NameInvalid::Control));
        assert_eq!(sanitize_name("a\"b\\c"), Some("a\"b\\c".into()));
        assert_eq!(sanitize_for_archive("阿柴\"x"), None);
        assert_eq!(sanitize_for_archive("阿柴=x"), None);
        assert_eq!(sanitize_for_archive("阿柴·小黑"), Some("阿柴·小黑".into()));
    }

    #[test]
    fn editor_draft_caret_and_commit_round_trip() {
        let mut st = RenameState::new();
        assert_eq!(st.consume_raw(VK_RETURN, None, true, false), RenameOutcome::PassThrough);
        st.begin(RenameOrigin::L2Roster, "uid-1", "Chop");
        assert!(st.editing());
        assert_eq!(st.target_uid(), Some("uid-1"));
        assert_eq!(st.draft(), Some("Chop"));
        assert_eq!(st.caret(), 4);
        assert_eq!(st.consume_raw(VK_BACK, None, true, false), RenameOutcome::Edited);
        assert_eq!(st.draft(), Some("Cho"));
        assert_eq!(st.consume_raw(crate::input::VK_SPACE, Some('小'), true, false), RenameOutcome::Edited);
        assert_eq!(st.draft(), Some("Cho小"));
        assert_eq!(st.caret_byte(), 6);
        assert_eq!(st.consume_raw(crate::input::VK_SPACE, Some('黑'), true, false), RenameOutcome::Edited);
        assert_eq!(st.apply_key(RenameKey::Commit), RenameOutcome::Commit("Cho小黑".into()));
        assert!(!st.editing());
        assert_eq!(sanitize_name("Cho小黑"), Some("Cho小黑".into()));
    }

    #[test]
    fn invalid_commit_stays_editing_and_cancel_discards() {
        let mut st = RenameState::new();
        st.begin(RenameOrigin::L1Roster, "uid-2", "Rex");
        assert_eq!(st.apply_key(RenameKey::Backspace), RenameOutcome::Edited);
        assert_eq!(st.apply_key(RenameKey::Backspace), RenameOutcome::Edited);
        assert_eq!(st.apply_key(RenameKey::Backspace), RenameOutcome::Edited);
        assert_eq!(st.apply_key(RenameKey::Commit), RenameOutcome::Invalid(NameInvalid::Empty));
        assert!(st.editing());
        assert!(st.invalid);
        assert_eq!(st.apply_key(RenameKey::Char('小')), RenameOutcome::Edited);
        assert!(!st.invalid);
        assert!(matches!(st.apply_key(RenameKey::Cancel), RenameOutcome::Cancel(_)));
        assert!(!st.editing());
        assert_eq!(st.draft(), None);
    }
}
