//! Host-side rename editor dispatch (D4, DESIGN-0.2 §3.3-3.5).
//!
//! Reserved for integration into `gta-vi-pets/src/lib.rs` ( owns `lib.rs` / `features/mod.rs`):
//! maintainer / wires `mod rename_ui;` plus `pets_core::api::legacy::{rename, rename_ui, bond}`.
//! Once wired, `on_tick` feeds every queued key to [`consume_frame`] first and skips
//! `settings::on_key` / `companion::on_key` when [`blocks_hotkeys`] is true; `on_hud` calls
//! [`draw_editor`] while editing.
//!
//! No native calls or disk writes happen on the `register_key` window thread; all state is
//! consumed on the script tick through the injected [`RenameCommitter`].

use std::path::Path;
use std::sync::Mutex;

use pets_abi::vise_draw_api_v1;
use pets_core::api::legacy::bond::{apply_rename, RenameSink};
use pets_core::api::legacy::bonding::BondingFile;
use pets_core::api::legacy::hud::HudState;
use pets_core::api::legacy::i18n::{tr, Language};
use pets_core::api::legacy::persist::Settings;
use pets_core::api::legacy::rename::RenameOrigin;
use pets_core::api::legacy::rename_ui::{log_text_key, RenameUi, RenameUiEvent};
use pets_host::{draw, log_line};

static UI: Mutex<RenameUi> = Mutex::new(RenameUi::new());

/// Side-effect boundary for a committed rename (supplied by the host at wiring time).
pub trait RenameCommitter {
    /// Applies the rename transaction and returns log lines to emit.
    fn commit(&mut self, uid: &str, name: &str) -> Result<Vec<String>, String>;
}

/// Default committer: reuse the existing `bonding.dat` + `pets.json` atomic transaction.
pub struct RosterCommitter<'a> {
    pub dll_dir: &'a Path,
    pub bonding: &'a mut BondingFile,
    pub settings: &'a mut Settings,
    pub hud: &'a mut HudState,
    pub sink: &'a mut dyn RenameSink,
}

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
                let mut logs = commit.logs;
                logs.push(log_text_key(&commit.new_name));
                Ok(logs)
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
pub fn text_set_value() -> String {
    UI.lock()
        .unwrap_or_else(|e| e.into_inner())
        .text_set_value()
}

#[cfg(test)]
mod tests {
    use super::*;
    use pets_core::api::legacy::input::{VK_BACK, VK_ESCAPE, VK_RETURN, VK_SPACE};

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
}
