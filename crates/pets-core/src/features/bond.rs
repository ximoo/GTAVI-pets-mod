//! Rename transaction over the three-file truth (design DESIGN-COMPANION §2.4, §3.2; DESIGN-0.2 §3.2).
//!
//! `BondedPet.name` in `bonding.dat` is the single source of truth for every roster entry;
//! `Settings.name` in `pets.json` is only the active companion's view cache. A rename of the
//! active companion flushes live state first, updates both files with `tmp -> atomic rename` and
//! syncs `HudState.name` / `text_set` / roster / toast. A rename of a stabled (non-active) entry
//! writes only `bonding.dat` and never switches or mutates the active companion.
//!
//! Depends on existing `bonding::bonding_save` and `persist::settings_save` ( / );
//! no new truth file and no double persistence path.

use std::path::Path;

use crate::bonding::{bonding_save, BondingFile};
use crate::features::rename::{log_applied, log_hud, log_rename_commit, sanitize_for_archive};
use crate::hud::HudState;
use crate::log;
use crate::persist::{settings_save, Settings};

/// Host side effects of an active-companion rename (injected so this module stays pure).
pub trait RenameSink {
    /// Flush live active companion fields into its `BondedPet` before the rename.
    fn flush_active_to_roster(&mut self);
    /// Mirror the new name into `HudState.name` (and `text_set` on the native GameUI page).
    fn set_hud_name(&mut self, name: &str);
    /// Update the native GameUI `text_set` value for the rename row.
    fn set_text_key(&mut self, name: &str);
    /// Show a short toast containing the new free-form name.
    fn toast(&mut self, text: &str);
}

/// No-op sink for pure logic tests and hosts that only persist.
#[derive(Clone, Copy, Debug, Default)]
pub struct NoopSink;

impl RenameSink for NoopSink {
    fn flush_active_to_roster(&mut self) {}
    fn set_hud_name(&mut self, _name: &str) {}
    fn set_text_key(&mut self, _name: &str) {}
    fn toast(&mut self, _text: &str) {}
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RenameError {
    InvalidName,
    UnknownUid,
    PersistFailed,
}

impl RenameError {
    pub fn reason(self) -> &'static str {
        match self {
            RenameError::InvalidName => "invalid_name",
            RenameError::UnknownUid => "unknown_uid",
            RenameError::PersistFailed => "save_failed",
        }
    }
}

/// Result of one atomic rename transaction.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RenameCommit {
    pub uid: String,
    pub old_name: String,
    pub new_name: String,
    pub active_renamed: bool,
    pub bonding_saved: bool,
    pub settings_saved: bool,
    pub logs: Vec<String>,
}

/// True when `uid` is the currently active companion.
pub fn is_active_uid(bonding: &BondingFile, settings: &Settings, uid: &str) -> bool {
    let active = if !bonding.roster.active_uid.is_empty() {
        bonding.roster.active_uid.as_str()
    } else {
        settings.active_uid.as_str()
    };
    !active.is_empty() && active == uid
}

/// Executes the full rename transaction for `uid` (active or stabled).
///
/// Returns `InvalidName` / `UnknownUid` with **no** writes and no HUD mutation; returns
/// `PersistFailed` with the in-memory name already applied (design §3.2: never leave a half
/// state, log `k9: rename: save failed`).
pub fn apply_rename(
    dll_dir: &Path,
    bonding: &mut BondingFile,
    settings: &mut Settings,
    hud: &mut HudState,
    sink: &mut dyn RenameSink,
    uid: &str,
    raw_name: &str,
) -> Result<RenameCommit, RenameError> {
    let new_name = sanitize_for_archive(raw_name).ok_or(RenameError::InvalidName)?;
    if bonding.roster.find(uid).is_none() {
        return Err(RenameError::UnknownUid);
    }
    let active = is_active_uid(bonding, settings, uid);
    if active {
        sink.flush_active_to_roster();
    }
    let old_name = bonding
        .roster
        .find(uid)
        .map(|p| p.name.clone())
        .ok_or(RenameError::UnknownUid)?;
    if let Some(p) = bonding.roster.find_mut(uid) {
        p.name = new_name.clone();
    }
    if active {
        settings.name = new_name.clone();
        hud.name = new_name.clone();
        sink.set_hud_name(&new_name);
        sink.set_text_key(&new_name);
        sink.toast(&new_name);
    }

    let mut logs = Vec::new();
    logs.push(log_rename_commit(uid, &old_name, &new_name));
    logs.push(log_applied(uid, &old_name, &new_name));
    logs.push(format!("k9: rename: bonding.dat uid={uid} name={new_name}"));
    if active {
        logs.push(format!(
            "k9: rename: pets.json name={new_name} bytes={}",
            new_name.len()
        ));
        logs.push(log_hud(&new_name));
    }

    let bonding_saved = bonding_save(dll_dir, bonding);
    let settings_saved = if active { settings_save(dll_dir, settings) } else { true };
    if !bonding_saved || !settings_saved {
        let line = format!("k9: rename: save failed bonding={} settings={}", u8::from(bonding_saved), u8::from(settings_saved));
        log(&line);
        logs.push(line);
        return Err(RenameError::PersistFailed);
    }
    Ok(RenameCommit {
        uid: uid.to_string(),
        old_name,
        new_name,
        active_renamed: active,
        bonding_saved,
        settings_saved,
        logs,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bonding::{BondedPet, BondTuning};
    use crate::breeds::Species;
    use std::fs;
    use std::sync::atomic::{AtomicU32, Ordering};

    static TMP_SEQ: AtomicU32 = AtomicU32::new(0);

    fn temp_dir(tag: &str) -> std::path::PathBuf {
        let n = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("pets-r009-bond-{tag}-{}-{n}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn fixture() -> (std::path::PathBuf, BondingFile, Settings, HudState) {
        let dir = temp_dir("fx");
        let mut roster = crate::bonding::Roster::new(3);
        let mut a = BondedPet::new_world_adopt(
            "uid-a".into(), "Chop".into(), Species::Dog, "breed-a".into(), 0, 0, 1,
        );
        a.state = crate::bonding::RosterState::Active;
        let mut b = BondedPet::new_world_adopt(
            "uid-b".into(), "Buddy".into(), Species::Cat, "breed-b".into(), 0, 0, 1,
        );
        b.state = crate::bonding::RosterState::Stabled;
        roster.add(a, false).unwrap();
        roster.add(b, false).unwrap();
        roster.set_active("uid-a");
        let mut settings = Settings::default();
        settings.active_uid = "uid-a".into();
        settings.name = "Chop".into();
        let mut hud = HudState::new();
        hud.present = true;
        hud.name = "Chop".into();
        (dir, BondingFile { tuning: BondTuning::default(), roster }, settings, hud)
    }

    #[test]
    fn active_rename_syncs_both_files_and_hud() {
        let (dir, mut bf, mut settings, mut hud) = fixture();
        let commit = apply_rename(&dir, &mut bf, &mut settings, &mut hud, &mut NoopSink, "uid-a", "  小黑  ").unwrap();
        assert_eq!(commit.new_name, "小黑");
        assert!(commit.active_renamed);
        assert!(commit.logs.contains(&"rename: uid=uid-a \"Chop\" -> \"小黑\"".into()));
        assert_eq!(bf.roster.find("uid-a").unwrap().name, "小黑");
        assert_eq!(settings.name, "小黑");
        assert_eq!(hud.name, "小黑");
        assert_eq!(crate::bonding::bonding_load(&dir, &settings, 3).roster.find("uid-a").unwrap().name, "小黑");
        assert_eq!(crate::persist::settings_load(&dir).name, "小黑");
        let _ = fs::remove_dir_all(&dir);
    }
}
