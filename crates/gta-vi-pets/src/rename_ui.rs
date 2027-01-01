//! Host-side rename editor dispatch (D4, DESIGN-0.2 §3.3-3.5).
//!
//! Pure editor state and the rename transaction belong to `pets-core`'s
//! `features/mod.rs` feature tree (`rename`, `rename_ui`, `bond`), re-exported to hosts
//! through `pets_core::api::legacy`; this host crate's `lib.rs` declares `mod rename_ui;`
//! and wires tick key events / HUD drawing into the functions below. `on_tick` feeds every
//! queued key to [`consume_frame`] first and skips `settings::on_key` / `companion::on_key`
//! when [`blocks_hotkeys`] is true; `on_hud` calls [`draw_editor`] while editing.
//!
//! No native calls or disk writes happen on the `register_key` window thread; all state is
//! consumed on the script tick through the injected [`RenameCommitter`].

#[cfg(test)]
use std::path::Path;
use std::sync::Mutex;

use pets_abi::vise_draw_api_v1;
#[cfg(test)]
use pets_core::api::legacy::bond::{apply_rename, RenameSink};
#[cfg(test)]
use pets_core::api::legacy::bonding::BondingFile;
#[cfg(test)]
use pets_core::api::legacy::hud::HudState;
use pets_core::api::legacy::i18n::{tr, Language};
#[cfg(test)]
use pets_core::api::legacy::persist::Settings;
use pets_core::api::legacy::rename::RenameOrigin;
use pets_core::api::legacy::rename_ui::{RenameUi, RenameUiEvent};
use pets_host::{draw, log_line};

static UI: Mutex<RenameUi> = Mutex::new(RenameUi::new());

#[cfg(test)]
/// Serializes tests that share the process-wide editor `UI` mutex.
pub(crate) static TEST_LOCK: Mutex<()> = Mutex::new(());

/// Side-effect boundary for a committed rename (supplied by the host at wiring time).
pub trait RenameCommitter {
    /// Applies the rename transaction and returns log lines to emit.
    fn commit(&mut self, uid: &str, name: &str) -> Result<Vec<String>, String>;
}

/// Default committer: reuse the existing `bonding.dat` + `pets.json` atomic transaction.
#[cfg(test)]
pub struct RosterCommitter<'a> {
    pub dll_dir: &'a Path,
    pub bonding: &'a mut BondingFile,
    pub settings: &'a mut Settings,
    pub hud: &'a mut HudState,
    pub sink: &'a mut dyn RenameSink,
}

#[cfg(test)]
impl RenameCommitter for RosterCommitter<'_> {
    fn commit(&mut self, uid: &str, name: &str) -> Result<Vec<String>, String> {
        match apply_rename(
            self.dll_dir,
            self.bonding,
            self.settings,
            self.hud,
            self.sink,
            uid,
            name,
        ) {
            Ok(commit) => {
                // `log_text_key` already emits the canonical no-hash line once.
                Ok(commit.logs)
            }
            Err(err) => Err(err.reason().to_string()),
        }
    }
}

/// Opens the editor for any roster uid (active or stabled). Does not switch the active pet.
pub fn begin(origin: RenameOrigin, target_uid: &str, current_name: &str) -> String {
    let log = UI
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .begin(origin, target_uid, current_name);
    log_line(&log);
    log
}

pub fn editing() -> bool {
    UI.lock().unwrap_or_else(|e| e.into_inner()).editing()
}

#[cfg(test)]
pub fn reset_for_test() {
    *UI.lock().unwrap_or_else(|e| e.into_inner()) = RenameUi::new();
}

/// True while the editor is open: `on_tick` must skip `settings::on_key` and `companion::on_key`.
pub fn blocks_hotkeys() -> bool {
    editing()
}

/// Consumes one key event while editing. Returns `true` when the event was swallowed (so no
/// K9 hotkey can fire); `false` when the editor is closed and normal handlers should run.
pub fn consume_key(
    vk: u32,
    down: i32,
    mods: u32,
    ch: Option<char>,
    committer: &mut dyn RenameCommitter,
) -> bool {
    let repeat = (mods & pets_abi::VISE_KEY_MOD_REPEAT) != 0;
    let event = UI
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .on_key(vk as i32, ch, down != 0, repeat);
    match event {
        RenameUiEvent::PassThrough => false,
        RenameUiEvent::Swallowed | RenameUiEvent::Invalid => true,
        RenameUiEvent::Cancel { log, .. } => {
            log_line(&log);
            true
        }
        RenameUiEvent::Commit { uid, name, log } => {
            log_line(&log);
            match committer.commit(&uid, &name) {
                Ok(logs) => {
                    for line in logs {
                        log_line(&line);
                    }
                }
                Err(reason) => log_line(&format!("k9: rename: save failed reason={reason}")),
            }
            true
        }
    }
}

/// Consumes all queued `(vk, down, mods, ch)` events for one tick; returns the consumed count.
pub fn consume_frame(
    events: &[(u32, i32, u32, Option<char>)],
    committer: &mut dyn RenameCommitter,
) -> usize {
    let mut consumed = 0;
    for &(vk, down, mods, ch) in events {
        if consume_key(vk, down, mods, ch, committer) {
            consumed += 1;
        }
    }
    consumed
}

/// Renders the editor through `vise_draw_api_v1` (`register_hud`).
pub fn draw_editor(api: &vise_draw_api_v1, lang: Language) -> bool {
    let ui = UI.lock().unwrap_or_else(|e| e.into_inner());
    if !ui.editing() {
        return false;
    }
    let view = ui.view(lang);
    let layout = pets_core::api::ui_layout();
    let c = &layout.colors;
    let g = &layout.geometry;
    draw::with_api(api, || {
        draw::rect(g.scrim[0], g.scrim[1], g.scrim[2], g.scrim[3], c.scrim);
        draw::rect(g.frame[0], g.frame[1], g.frame[2], g.frame[3], c.pink);
        draw::rect(g.frame_inner[0], g.frame_inner[1], g.frame_inner[2], g.frame_inner[3], c.bg);
        draw::text(&view.title, g.title[0], g.title[1], g.title[2], c.text, 0, 0);
        draw::text(
            &view.draft_with_caret,
            g.label_x,
            g.row_y0,
            g.row_font,
            if view.invalid { c.pink } else { c.cyan },
            0,
            0,
        );
        draw::text(
            &format!("{}: {}", tr(lang, "prompt_rename"), view.hint),
            g.hint[0],
            g.hint[1],
            g.hint[2],
            c.dim,
            0,
            0,
        );
    });
    true
}

/// Draft value to push via native GameUI `text_set` (1..255 bytes, no control chars).
#[cfg(test)]
pub fn text_set_value() -> String {
    UI.lock()
        .unwrap_or_else(|e| e.into_inner())
        .text_set_value()
}

#[cfg(test)]
mod tests {
    use super::*;
    use pets_core::api::legacy::bond::NoopSink;
    use pets_core::api::legacy::bonding::{
        bonding_load, bonding_path, bonding_save, BondedPet, BondTuning, BondingFile, Roster,
        RosterState,
    };
    use pets_core::api::legacy::breeds::Species;
    use pets_core::api::legacy::input::{VK_BACK, VK_ESCAPE, VK_RETURN, VK_SPACE};
    use pets_core::api::legacy::rename_ui::log_text_key;
    use pets_core::api::legacy::persist::{pets_path, settings_load, settings_save};
    use std::fs;
    use std::sync::atomic::{AtomicU32, Ordering};

    static TMP_SEQ: AtomicU32 = AtomicU32::new(0);

    fn fixture() -> (std::path::PathBuf, BondingFile, Settings, HudState) {
        let dir = std::env::temp_dir().join(format!(
            "pets-rename-ui-test-{}-{}",
            std::process::id(),
            TMP_SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let mut roster = Roster::new(3);
        let mut a = BondedPet::new_world_adopt(
            "uid-a".into(), "阿柴".into(), Species::Dog, "breed-a".into(), 0, 0, 1,
        );
        a.state = RosterState::Active;
        let mut b = BondedPet::new_world_adopt(
            "uid-b".into(), "Buddy".into(), Species::Cat, "breed-b".into(), 0, 0, 1,
        );
        b.state = RosterState::Stabled;
        roster.add(a, false).unwrap();
        roster.add(b, false).unwrap();
        roster.set_active("uid-a");
        let mut settings = Settings::default();
        settings.active_uid = "uid-a".into();
        settings.name = "阿柴".into();
        let mut hud = HudState::new();
        hud.present = true;
        hud.name = "阿柴".into();
        (dir, BondingFile { tuning: BondTuning::default(), roster }, settings, hud)
    }

    fn crate_input_space() -> u32 {
        VK_SPACE as u32
    }

    struct RecordingCommitter {
        commits: Vec<(String, String)>,
        logs: Vec<String>,
    }
    impl RenameCommitter for RecordingCommitter {
        fn commit(&mut self, uid: &str, name: &str) -> Result<Vec<String>, String> {
            self.commits.push((uid.to_string(), name.to_string()));
            let log = format!("rename: uid={uid} \"Chop\" -> \"{name}\"");
            self.logs.push(log.clone());
            Ok(vec![log])
        }
    }

    #[test]
    fn dispatch_consumes_keys_and_commits_once() {
        let _guard = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        reset_for_test();
        begin(RenameOrigin::L2Roster, "uid-9", "Chop");
        assert!(blocks_hotkeys());
        let mut c = RecordingCommitter { commits: Vec::new(), logs: Vec::new() };
        assert_eq!(consume_key(VK_ESCAPE as u32, 1, 0, None, &mut c), true);
        assert!(c.commits.is_empty(), "Esc must not commit");
        assert!(!blocks_hotkeys());
        begin(RenameOrigin::L2Roster, "uid-9", "Chop");
        assert_eq!(consume_key(VK_BACK as u32, 1, 0, None, &mut c), true);
        assert_eq!(consume_key(crate_input_space(), 1, 0, Some('小'), &mut c), true);
        assert_eq!(text_set_value(), "Cho小");
        let events = [(crate_input_space(), 1, 0, Some('黑'))];
        assert_eq!(consume_frame(&events, &mut c), 1);
        assert_eq!(consume_key(VK_RETURN as u32, 1, 0, None, &mut c), true);
        assert_eq!(c.commits, vec![("uid-9".into(), "Cho小黑".into())]);
        assert!(!blocks_hotkeys(), "editing closes after commit");
    }

    #[test]
    fn json_unsafe_commit_is_invalid_and_emits_no_success_log() {
        let _guard = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        for bad in ["阿柴\"x", "阿柴\\x", "阿柴=x"] {
            reset_for_test();
            begin(RenameOrigin::L2Roster, "uid-a", bad);
            let mut c = RecordingCommitter { commits: Vec::new(), logs: Vec::new() };
            assert!(consume_key(VK_RETURN as u32, 1, 0, None, &mut c));
            assert!(c.commits.is_empty(), "no commit for {bad}");
            assert!(c.logs.is_empty(), "no success commit log for {bad}: {:?}", c.logs);
            assert!(blocks_hotkeys(), "invalid draft must stay in Editing for {bad}");
        }
    }

    #[test]
    fn typed_archive_chars_never_reach_committer() {
        let _guard = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        reset_for_test();
        begin(RenameOrigin::Menu, "uid-a", "阿柴");
        let mut c = RecordingCommitter { commits: Vec::new(), logs: Vec::new() };
        for ch in ['"', '\\', '=', '小', '黑'] {
            assert!(consume_key(crate_input_space(), 1, 0, Some(ch), &mut c));
        }
        assert_eq!(text_set_value(), "阿柴小黑");
        assert!(consume_key(VK_RETURN as u32, 1, 0, None, &mut c));
        assert_eq!(c.commits, vec![("uid-a".into(), "阿柴小黑".into())]);
        assert_eq!(c.logs, vec!["rename: uid=uid-a \"Chop\" -> \"阿柴小黑\"".to_string()]);
        assert!(!blocks_hotkeys());
    }

    #[test]
    fn esc_cancel_with_roster_committer_never_writes_or_notifies() {
        let _guard = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let (dir, mut bf, mut settings, mut hud) = fixture();
        bonding_save(&dir, &bf);
        settings_save(&dir, &settings);
        let before_bonding = fs::read_to_string(bonding_path(&dir)).unwrap();
        let before_settings = fs::read_to_string(pets_path(&dir)).unwrap();
        let mut sink = NoopSink;
        let mut committer = RosterCommitter {
            dll_dir: &dir, bonding: &mut bf, settings: &mut settings, hud: &mut hud, sink: &mut sink,
        };
        reset_for_test();
        begin(RenameOrigin::L1Roster, "uid-a", "阿柴");
        assert!(consume_key(VK_BACK as u32, 1, 0, None, &mut committer));
        assert!(consume_key(crate_input_space(), 1, 0, Some('X'), &mut committer));
        assert!(consume_key(VK_ESCAPE as u32, 1, 0, None, &mut committer));
        assert!(!blocks_hotkeys());
        assert_eq!(bf.roster.find("uid-a").unwrap().name, "阿柴");
        assert_eq!(settings.name, "阿柴");
        assert_eq!(hud.name, "阿柴");
        assert_eq!(fs::read_to_string(bonding_path(&dir)).unwrap(), before_bonding);
        assert_eq!(fs::read_to_string(pets_path(&dir)).unwrap(), before_settings);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn roster_committer_non_active_utf8_rename_round_trips_and_logs_text_key() {
        let _guard = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let (dir, mut bf, mut settings, mut hud) = fixture();
        bonding_save(&dir, &bf);
        settings_save(&dir, &settings);
        let before_settings = fs::read_to_string(pets_path(&dir)).unwrap();
        let mut sink = NoopSink;
        let mut committer = RosterCommitter {
            dll_dir: &dir, bonding: &mut bf, settings: &mut settings, hud: &mut hud, sink: &mut sink,
        };
        reset_for_test();
        begin(RenameOrigin::L1Roster, "uid-b", "Buddy");
        for ch in ['雪', '球', '·', '🐕'] {
            assert!(consume_key(crate_input_space(), 1, 0, Some(ch), &mut committer));
        }
        assert!(consume_key(VK_RETURN as u32, 1, 0, None, &mut committer));
        assert!(!blocks_hotkeys());
        assert_eq!(bf.roster.find("uid-b").unwrap().name, "Buddy雪球·🐕");
        assert_eq!(settings.name, "阿柴");
        assert_eq!(hud.name, "阿柴");
        assert_eq!(fs::read_to_string(pets_path(&dir)).unwrap(), before_settings);
        assert_eq!(
            bonding_load(&dir, &settings, 3).roster.find("uid-b").unwrap().name,
            "Buddy雪球·🐕"
        );
        assert_eq!(settings_load(&dir).name, "阿柴");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn text_key_log_has_no_misleading_hash_field() {
        let line = log_text_key("阿柴小黑");
        assert_eq!(line, "gameui: text_key updated name=阿柴小黑");
        assert!(!line.contains("hash="));
    }
}
