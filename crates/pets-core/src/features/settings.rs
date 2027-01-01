//! Settings Draft/Snapshot transaction, full INI overwrite and two-level reserved key policy
//! (design §3.4-3.5, C5/C6/C7).
//!
//! Every row edit mutates only `draft`; `apply` diffs against `snapshot` and produces one full
//! `[pets]` + `[keys]` INI write, while `cancel` / `Back` discards the draft with no disk write.
//! Reserved keys are data-driven (`KeyPolicy` loaded from `[keys]` / keymap.json): an
//! absolute tier plus `E` / `PadX` native-coexist exception for `bond_revive` / `wild_calm`.
//! Standalone module: no crate imports, no `unsafe`, no hardcoded native hashes or raw VK literals.

use std::collections::BTreeMap;

/// Committed settings state copied when a settings page opens.
#[derive(Clone, Debug, PartialEq)]
pub struct SettingsSnapshot {
    pub enabled: bool,
    pub language: String,
    pub toggles: BTreeMap<String, bool>,
    pub numbers: BTreeMap<String, i32>,
    pub keys: BTreeMap<String, u32>,
}

/// Pending edits; never written to disk before `apply`.
#[derive(Clone, Debug, PartialEq)]
pub struct SettingsDraft {
    pub enabled: bool,
    pub language: String,
    pub toggles: BTreeMap<String, bool>,
    pub numbers: BTreeMap<String, i32>,
    pub keys: BTreeMap<String, u32>,
}

/// Transaction state root.
#[derive(Clone, Debug, PartialEq)]
pub struct SettingsTransaction {
    pub snapshot: SettingsSnapshot,
    pub draft: SettingsDraft,
}

impl SettingsTransaction {
    pub fn open(snapshot: SettingsSnapshot) -> Self {
        let draft = SettingsDraft {
            enabled: snapshot.enabled,
            language: snapshot.language.clone(),
            toggles: snapshot.toggles.clone(),
            numbers: snapshot.numbers.clone(),
            keys: snapshot.keys.clone(),
        };
        Self { snapshot, draft }
    }

    pub fn set_enabled(&mut self, on: bool) {
        self.draft.enabled = on;
    }

    pub fn set_language(&mut self, language: &str) {
        self.draft.language = language.to_string();
    }

    pub fn set_bool(&mut self, key: &str, on: bool) {
        self.draft.toggles.insert(key.to_string(), on);
    }

    pub fn set_number(&mut self, key: &str, value: i32) {
        self.draft.numbers.insert(key.to_string(), value);
    }

    pub fn set_key(&mut self, action: &str, vk: u32) {
        self.draft.keys.insert(action.to_string(), vk);
    }

    /// Counts changed rows between draft and snapshot.
    pub fn changed(&self) -> usize {
        let mut n = 0;
        if self.draft.enabled != self.snapshot.enabled { n += 1; }
        if self.draft.language != self.snapshot.language { n += 1; }
        n += self.draft.toggles.iter().filter(|(k, v)| self.snapshot.toggles.get(*k) != Some(*v)).count();
        n += self.draft.toggles.len() - self.draft.toggles.keys().filter(|k| self.snapshot.toggles.contains_key(*k)).count();
        n += self.draft.numbers.iter().filter(|(k, v)| self.snapshot.numbers.get(*k) != Some(*v)).count();
        n += self.draft.numbers.len() - self.draft.numbers.keys().filter(|k| self.snapshot.numbers.contains_key(*k)).count();
        n += self.draft.keys.iter().filter(|(k, v)| self.snapshot.keys.get(*k) != Some(*v)).count();
        n += self.draft.keys.len() - self.draft.keys.keys().filter(|k| self.snapshot.keys.contains_key(*k)).count();
        n
    }

    /// Consumes the draft as the new committed snapshot and renders the full INI to write once.
    pub fn apply(&mut self) -> SettingsApply {
        let changed = self.changed();
        let ini = render_ini_full(&self.draft);
        let log = format!("settings: applied changed={changed} enabled={}", u8::from(self.draft.enabled));
        self.snapshot = SettingsSnapshot {
            enabled: self.draft.enabled,
            language: self.draft.language.clone(),
            toggles: self.draft.toggles.clone(),
            numbers: self.draft.numbers.clone(),
            keys: self.draft.keys.clone(),
        };
        SettingsApply { ini, changed, enabled: self.draft.enabled, log }
    }

    /// Cancel / Back: discard draft, restore snapshot, no disk write.
    pub fn cancel(&mut self) -> SettingsCancel {
        let changed = self.changed();
        self.draft = SettingsDraft {
            enabled: self.snapshot.enabled,
            language: self.snapshot.language.clone(),
            toggles: self.snapshot.toggles.clone(),
            numbers: self.snapshot.numbers.clone(),
            keys: self.snapshot.keys.clone(),
        };
        SettingsCancel { changed, log: format!("settings: cancelled changed={changed}") }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct SettingsApply {
    pub ini: String,
    pub changed: usize,
    pub enabled: bool,
    pub log: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SettingsCancel {
    pub changed: usize,
    pub log: String,
}

/// Full `[pets]` + `[keys]` overwrite: every boolean is written as `key=value`, so `0` always
/// sticks (C5) and Apply is a single atomic write (C6).
pub fn render_ini_full(d: &SettingsDraft) -> String {
    let mut out = String::from("[pets]\n");
    out.push_str(&format!("enabled={}\n", u8::from(d.enabled)));
    out.push_str(&format!("language={}\n", d.language));
    for (key, val) in &d.toggles {
        out.push_str(&format!("{key}={}\n", u8::from(*val)));
    }
    for (key, val) in &d.numbers {
        out.push_str(&format!("{key}={val}\n"));
    }
    out.push_str("\n[keys]\n");
    // `legacy_f6` must precede action bindings so a saved F6 menu_toggle survives reload.
    if let Some(legacy) = d.keys.get("legacy_f6").copied() {
        if legacy != 0 {
            out.push_str("legacy_f6=1\n");
        }
    }
    for (action, vk) in &d.keys {
        if action == "legacy_f6" {
            continue;
        }
        out.push_str(&format!("{action}={vk}\n"));
    }
    out
}

/// Two-level reserved key policy (data-driven from `[keys]` / `keymap.json`).
#[derive(Clone, Debug, PartialEq)]
pub struct KeyPolicy {
    pub absolute_reserved: Vec<u32>,
    /// `E` / `PadX` native-coexist exception keys.
    pub native_coexist: Vec<u32>,
    /// Actions allowed to use `native_coexist` via long-press-only consumption.
    pub coexist_actions: Vec<String>,
    /// Actions never bound to a direct key (e.g. release has no default key, Delete unbound).
    pub unbound_actions: Vec<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RebindError {
    AbsoluteReserved,
    Conflict,
    UnboundAction,
}

pub fn validate_rebind(
    policy: &KeyPolicy,
    action: &str,
    vk: u32,
    current: &BTreeMap<String, u32>,
) -> Result<(), RebindError> {
    if policy.unbound_actions.iter().any(|a| a == action) {
        return Err(RebindError::UnboundAction);
    }
    if policy.absolute_reserved.contains(&vk) {
        return Err(RebindError::AbsoluteReserved);
    }
    if !policy.native_coexist.contains(&vk)
        || !policy.coexist_actions.iter().any(|a| a == action)
    {
        if current.iter().any(|(other, &bound)| other != action && bound == vk) {
            return Err(RebindError::Conflict);
        }
    }
    Ok(())
}

/// Single-consumption priority: exactly one layer wins a key event, fixing Enter/A double firing.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum InputLayer {
    RebindCapture,
    Edit,
    InteractMenu,
    SettingsPage,
    L0,
}

impl InputLayer {
    pub fn name(self) -> &'static str {
        match self {
            InputLayer::RebindCapture => "rebind_capture",
            InputLayer::Edit => "edit",
            InputLayer::InteractMenu => "interact_menu",
            InputLayer::SettingsPage => "settings_page",
            InputLayer::L0 => "l0",
        }
    }
}

pub fn consume_single(layers: &[InputLayer]) -> Option<InputLayer> {
    layers.iter().copied().min()
}

pub fn log_consumed(layer: InputLayer, vk: u32) -> String {
    format!("input: consumed by={} vk={vk}", layer.name())
}

/// Native-coexist `E` / `PadX`: only a completed long press consumes the event; short presses and
/// menu-open states are yielded back to the game's native interaction.
pub fn coexist_consume(
    is_coexist_key: bool,
    hold_ms: u64,
    threshold_ms: u64,
    menu_open: bool,
) -> bool {
    if !is_coexist_key || menu_open {
        return false;
    }
    hold_ms >= threshold_ms
}

/// Insert means "add/adopt" or VISE overlay, never "left"; Delete is never bound to release.
pub fn is_insert_add(action: &str) -> bool {
    matches!(action, "adopt" | "add" | "insert_add")
}

#[cfg(test)]
mod tests {
    use super::*;

 // Test-only default key policy mirrors `[keys]` / keymap.json (design §3.5); loads it
    // from configuration so production code has no hardcoded VK numbers.
    fn policy() -> KeyPolicy {
        KeyPolicy {
            absolute_reserved: (112..=123).collect::<Vec<_>>() // F1..F12
                .into_iter()
                .chain([9, 13, 27, 32, 45, 96, 97, 117, 118, 119, 120, 65, 68, 81, 83, 87])
                .chain(37..=40) // arrows
                .collect(),
            native_coexist: vec![69, 197], // VK_E, PadX
            coexist_actions: vec!["bond_revive".into(), "wild_calm".into()],
            unbound_actions: vec!["release".into()],
        }
    }

    fn snapshot() -> SettingsSnapshot {
        let mut toggles = BTreeMap::new();
        toggles.insert("ShowHud".into(), true);
        toggles.insert("AttackLethal".into(), true);
        toggles.insert("RealFollow".into(), true);
        let mut numbers = BTreeMap::new();
        numbers.insert("WhistleVolume".into(), 50);
        let mut keys = BTreeMap::new();
        keys.insert("bond_revive".into(), 69);
        keys.insert("wild_calm".into(), 69);
        keys.insert("interact_menu".into(), 77);
        SettingsSnapshot {
            enabled: true,
            language: "en".into(),
            toggles,
            numbers,
            keys,
        }
    }

    #[test]
    fn draft_edits_do_not_touch_snapshot_until_apply() {
        let mut tx = SettingsTransaction::open(snapshot());
        assert_eq!(tx.changed(), 0);
        tx.set_bool("AttackLethal", false);
        tx.set_number("WhistleVolume", 25);
        tx.set_key("interact_menu", 66);
        assert_eq!(tx.changed(), 3);
        assert!(tx.snapshot.toggles["AttackLethal"], "snapshot untouched");
        assert_eq!(tx.snapshot.numbers["WhistleVolume"], 50);
        let apply = tx.apply();
        assert_eq!(apply.changed, 3);
        assert_eq!(apply.log, "settings: applied changed=3 enabled=1");
        assert!(apply.ini.contains("AttackLethal=0"));
        assert!(apply.ini.contains("WhistleVolume=25"));
        assert!(!tx.snapshot.toggles["AttackLethal"], "snapshot updated on Apply");
    }

    #[test]
    fn cancel_and_back_discard_draft_without_writing() {
        let mut tx = SettingsTransaction::open(snapshot());
        tx.set_enabled(false);
        tx.set_bool("ShowHud", false);
        tx.set_language("zh");
        assert_eq!(tx.changed(), 3);
        let cancel = tx.cancel();
        assert_eq!(cancel.changed, 3);
        assert_eq!(cancel.log, "settings: cancelled changed=3");
        assert_eq!(tx.changed(), 0);
        assert!(tx.draft.enabled && tx.draft.toggles["ShowHud"]);
        assert_eq!(tx.draft.language, "en");
    }

    #[test]
    fn full_ini_overwrite_turns_bools_off() {
        let mut tx = SettingsTransaction::open(snapshot());
        tx.set_enabled(false);
        tx.set_bool("ShowHud", false);
        tx.set_bool("AttackLethal", false);
        let apply = tx.apply();
        assert!(apply.ini.contains("enabled=0\n"));
        assert!(apply.ini.contains("ShowHud=0\n"));
        assert!(apply.ini.contains("AttackLethal=0\n"));
        assert!(!apply.enabled);
        assert_eq!(apply.log, "settings: applied changed=3 enabled=0");
    }

    #[test]
    fn render_ini_full_writes_legacy_f6_before_action_bindings() {
        let mut s = snapshot();
        s.keys.insert("legacy_f6".into(), 1);
        s.keys.insert("menu_toggle".into(), 117);
        let tx = SettingsTransaction::open(s);
        let ini = render_ini_full(&tx.draft);
        let keys = ini.split_once("[keys]\n").unwrap().1;
        let lines: Vec<&str> = keys.lines().collect();
        assert_eq!(lines.first(), Some(&"legacy_f6=1"));
        assert!(lines.contains(&"menu_toggle=117"));
        assert_eq!(lines.iter().filter(|l| l.starts_with("legacy_f6=")).count(), 1);
    }

    #[test]
    fn absolute_reserved_keys_are_rejected() {
        let p = policy();
        let keys = snapshot().keys;
        for vk in [120, 45, 13, 27, 32, 65, 97] {
            assert_eq!(
                validate_rebind(&p, "interact_menu", vk, &keys),
                Err(RebindError::AbsoluteReserved),
                "vk={vk} is hard reserved"
            );
        }
    }

    #[test]
    fn coexist_e_and_padx_allowed_for_bond_revive_and_wild_calm() {
        let p = policy();
        let keys = snapshot().keys;
        assert_eq!(validate_rebind(&p, "bond_revive", 69, &keys), Ok(()));
        assert_eq!(validate_rebind(&p, "wild_calm", 197, &keys), Ok(()));
        assert_eq!(
            validate_rebind(&p, "interact_menu", 69, &keys),
            Err(RebindError::Conflict),
            "E is not a general-purpose free key"
        );
    }

    #[test]
    fn long_press_consumes_short_press_yields_and_menu_wins() {
        assert!(!coexist_consume(true, 100, 900, false), "short E returns to native");
        assert!(coexist_consume(true, 900, 900, false), "long E consumes");
        assert!(!coexist_consume(true, 950, 900, true), "menu yields to native");
        assert!(!coexist_consume(false, 950, 900, false));
    }

    #[test]
    fn delete_is_not_bound_to_release() {
        let p = policy();
        let keys = snapshot().keys;
        assert_eq!(validate_rebind(&p, "release", 46, &keys), Err(RebindError::UnboundAction));
        assert!(!keys.values().any(|&vk| vk == 46), "Delete unbound by default");
    }

    #[test]
    fn insert_and_delete_mapping_fixed() {
        assert!(is_insert_add("adopt"));
        assert!(!is_insert_add("left"));
        assert!(!is_insert_add("release"));
    }

    #[test]
    fn single_winner_priority_prevents_enter_a_double_trigger() {
        assert_eq!(
            consume_single(&[InputLayer::L0, InputLayer::SettingsPage, InputLayer::InteractMenu]),
            Some(InputLayer::InteractMenu)
        );
        assert_eq!(
            consume_single(&[InputLayer::L0, InputLayer::Edit, InputLayer::RebindCapture]),
            Some(InputLayer::RebindCapture)
        );
        assert_eq!(consume_single(&[]), None);
        assert_eq!(log_consumed(InputLayer::InteractMenu, 13), "input: consumed by=interact_menu vk=13");
    }

    #[test]
    fn conflict_rebind_is_rejected() {
        let p = policy();
        let mut keys = snapshot().keys;
        keys.insert("l0_summon".into(), 100);
        assert_eq!(validate_rebind(&p, "l0_follow", 100, &keys), Err(RebindError::Conflict));
        assert_eq!(validate_rebind(&p, "l0_summon", 100, &keys), Ok(()));
        assert_eq!(validate_rebind(&p, "l0_follow", 66, &keys), Ok(()));
    }
}
