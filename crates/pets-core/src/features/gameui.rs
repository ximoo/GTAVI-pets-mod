//! Native GameUI 3-tab contract and per-field size-gate logic (DESIGN-COMPANION §3.1/§3.3/§3.4).
//!
//! Pure logic only: no FFI, no `unsafe`, no native hashes or table sizes. The host adapter
//! (`pets-host::adapters::vise_gameui`) supplies a field-presence predicate built from
//! `pets_abi::has_field!`, and this module decides which rows must be hidden, which focus
//! contract receives, and how L1 / L2 exclusivity is enforced.

// Canonical pure contract module (plan A): runtime host wiring consumes the same
// config/ui_layout.json gameui section and i18n keys from the host adapter / composition root.
#![allow(dead_code)]

use crate::features::settings::{SettingsApply, SettingsCancel, SettingsTransaction};

/// Native Settings row kinds (mirror `pets_abi::VISE_SETTINGS_ROW_*`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GameUiRowKind {
    Bool,
    Int,
    Float,
    List,
    Action,
}

impl GameUiRowKind {
    pub fn from_key(key: &str) -> Self {
        match key {
            "bool" => Self::Bool,
            "int" => Self::Int,
            "float" => Self::Float,
            "list" => Self::List,
            _ => Self::Action,
        }
    }

    pub fn code(self) -> u32 {
        match self {
            Self::Bool => 0,
            Self::Int => 1,
            Self::Float => 2,
            Self::List => 3,
            Self::Action => 4,
        }
    }
}

/// The three native Settings tabs (宠物 / 名册 / 外观与按键).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum GameUiTab {
    Pet,
    Roster,
    Appearance,
}

impl GameUiTab {
    pub fn index(self) -> usize {
        match self {
            Self::Pet => 0,
            Self::Roster => 1,
            Self::Appearance => 2,
        }
    }

    pub fn from_index(index: usize) -> Option<Self> {
        match index {
            0 => Some(Self::Pet),
            1 => Some(Self::Roster),
            2 => Some(Self::Appearance),
            _ => None,
        }
    }
}

/// UI layer exclusivity: L1 (hover interaction menu) and L2 (native Settings) never coexist.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UiLayer {
    None,
    L1InteractMenu,
    L2GameUi,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LayerTransition {
    Opened,
    RejectedBecauseOtherLayerOpen,
    Closed,
}

/// Focus contract handed to the 3D preview and key-capture state machines.
/// The settings page only produces the focus/row contract; it never draws or spawns a preview entity.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GameUiFocus {
    None,
    Preview { row: u32, category: String },
    RebindCapture { row: u32, action: String },
    Rename { row: u32, slot: usize },
    RosterAction { row: u32, action: String, slot: usize },
    Setting { row: u32, ini: String },
}

/// Pure focus dispatcher from a focused native row id to a typed intent.
pub fn focus_intent(
    focused_row: Option<u32>,
    pet_rows: &[(u32, String)],
    preview_row: u32,
    categories: &[(u32, String)],
    key_rows: &[(u32, String)],
    rename_row: u32,
    slot_rows: &[u32],
    roster_actions: &[(u32, String)],
) -> GameUiFocus {
    let Some(row) = focused_row else { return GameUiFocus::None };
    if row == preview_row {
        return GameUiFocus::Preview { row, category: String::new() };
    }
    for (id, category) in categories {
        if *id == row {
            return GameUiFocus::Preview { row, category: category.clone() };
        }
    }
    for (id, action) in key_rows {
        if *id == row {
            return GameUiFocus::RebindCapture { row, action: action.clone() };
        }
    }
    if row == rename_row {
        let slot = slot_rows.iter().position(|&id| id == row).unwrap_or_default();
        return GameUiFocus::Rename { row, slot };
    }
    for (idx, &id) in slot_rows.iter().enumerate() {
        if id == row {
            return GameUiFocus::RosterAction { row, action: "select_slot".into(), slot: idx };
        }
    }
    for (id, action) in roster_actions {
        if *id == row {
            return GameUiFocus::RosterAction { row, action: action.clone(), slot: 0 };
        }
    }
    for (id, ini) in pet_rows {
        if *id == row {
            return GameUiFocus::Setting { row, ini: ini.clone() };
        }
    }
    GameUiFocus::None
}

/// Result of a per-field size gate over the rows that depend on late GameUI fields.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FieldGateReport {
    pub absent: Vec<String>,
    pub hidden_rows: Vec<u32>,
    pub logs: Vec<String>,
}

impl FieldGateReport {
    /// `present(name)` comes from `pets_abi::gated_field_present` in the host adapter.
    /// Every absent field hides its dependent rows and emits `gameui: field absent <name>`.
    /// No missing function pointer is ever called and no offset is guessed.
    pub fn evaluate(
        required: &[(&str, &[u32])],
        present: &dyn Fn(&str) -> bool,
    ) -> Self {
        let mut absent = Vec::new();
        let mut hidden_rows = Vec::new();
        let mut logs = Vec::new();
        for &(name, rows) in required {
            if !present(name) {
                absent.push(name.to_string());
                logs.push(format!("gameui: field absent {name}"));
                for &row in rows {
                    if !hidden_rows.contains(&row) {
                        hidden_rows.push(row);
                    }
                }
            }
        }
        Self { absent, hidden_rows, logs }
    }

    pub fn field_usable(&self, name: &str) -> bool {
        !self.absent.iter().any(|a| a == name)
    }
}

/// L1/L2 exclusivity state machine.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct UiLayerState {
    current: UiLayer,
}

impl Default for UiLayerState {
    fn default() -> Self {
        Self { current: UiLayer::None }
    }
}

impl UiLayerState {
    pub fn current(self) -> UiLayer {
        self.current
    }

    pub fn open_l2(&mut self) -> LayerTransition {
        if self.current != UiLayer::None && self.current != UiLayer::L2GameUi {
            return LayerTransition::RejectedBecauseOtherLayerOpen;
        }
        self.current = UiLayer::L2GameUi;
        LayerTransition::Opened
    }

    pub fn open_l1(&mut self) -> LayerTransition {
        if self.current != UiLayer::None && self.current != UiLayer::L1InteractMenu {
            return LayerTransition::RejectedBecauseOtherLayerOpen;
        }
        self.current = UiLayer::L1InteractMenu;
        LayerTransition::Opened
    }

    pub fn close(&mut self) -> LayerTransition {
        let was = self.current;
        self.current = UiLayer::None;
        if was == UiLayer::None {
            LayerTransition::RejectedBecauseOtherLayerOpen
        } else {
            LayerTransition::Closed
        }
    }
}

/// Apply / Cancel commit boundary for the 3-tab page.
pub fn commit_draft(tx: &mut SettingsTransaction) -> SettingsApply {
    tx.apply()
}

pub fn rollback_draft(tx: &mut SettingsTransaction) -> SettingsCancel {
    tx.cancel()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::features::settings::SettingsSnapshot;
    use std::collections::BTreeMap;

    #[test]
    fn row_kind_codes_follow_vise_header() {
        assert_eq!(GameUiRowKind::Bool.code(), 0);
        assert_eq!(GameUiRowKind::Int.code(), 1);
        assert_eq!(GameUiRowKind::Float.code(), 2);
        assert_eq!(GameUiRowKind::List.code(), 3);
        assert_eq!(GameUiRowKind::Action.code(), 4);
        assert_eq!(GameUiRowKind::from_key("bool"), GameUiRowKind::Bool);
        assert_eq!(GameUiRowKind::from_key("unknown"), GameUiRowKind::Action);
    }

    #[test]
    fn three_tab_indices_roundtrip() {
        for tab in [GameUiTab::Pet, GameUiTab::Roster, GameUiTab::Appearance] {
            assert_eq!(GameUiTab::from_index(tab.index()), Some(tab));
        }
        assert_eq!(GameUiTab::from_index(3), None);
    }

    #[test]
    fn l1_and_l2_never_open_simultaneously() {
        let mut layers = UiLayerState::default();
        assert_eq!(layers.open_l1(), LayerTransition::Opened);
        assert_eq!(layers.open_l2(), LayerTransition::RejectedBecauseOtherLayerOpen);
        assert_eq!(layers.current(), UiLayer::L1InteractMenu);
        assert_eq!(layers.close(), LayerTransition::Closed);
        assert_eq!(layers.open_l2(), LayerTransition::Opened);
        assert_eq!(layers.open_l1(), LayerTransition::RejectedBecauseOtherLayerOpen);
        assert_eq!(layers.close(), LayerTransition::Closed);
    }

    #[test]
    fn focus_intent_routes_preview_rebind_rename_and_settings() {
        let pet_rows = vec![(1100, "enabled".into()), (1108, "WhistleVolume".into())];
        let categories = vec![(1301, "harness".into())];
        let keys = vec![(1310, "capture".into())];
        let slot_rows = vec![1200, 1201, 1202];
        let roster_actions = vec![(1203, "set_active".into())];
        assert_eq!(
            focus_intent(Some(1300), &pet_rows, 1300, &categories, &keys, 1209, &slot_rows, &roster_actions),
            GameUiFocus::Preview { row: 1300, category: String::new() }
        );
        assert_eq!(
            focus_intent(Some(1301), &pet_rows, 1300, &categories, &keys, 1209, &slot_rows, &roster_actions),
            GameUiFocus::Preview { row: 1301, category: "harness".into() }
        );
        assert_eq!(
            focus_intent(Some(1310), &pet_rows, 1300, &categories, &keys, 1209, &slot_rows, &roster_actions),
            GameUiFocus::RebindCapture { row: 1310, action: "capture".into() }
        );
        assert_eq!(
            focus_intent(Some(1209), &pet_rows, 1300, &categories, &keys, 1209, &slot_rows, &roster_actions),
            GameUiFocus::Rename { row: 1209, slot: 0 }
        );
        assert_eq!(
            focus_intent(Some(1201), &pet_rows, 1300, &categories, &keys, 1209, &slot_rows, &roster_actions),
            GameUiFocus::RosterAction { row: 1201, action: "select_slot".into(), slot: 1 }
        );
        assert_eq!(
            focus_intent(Some(1108), &pet_rows, 1300, &categories, &keys, 1209, &slot_rows, &roster_actions),
            GameUiFocus::Setting { row: 1108, ini: "WhistleVolume".into() }
        );
        assert_eq!(focus_intent(None, &pet_rows, 1300, &categories, &keys, 1209, &slot_rows, &roster_actions), GameUiFocus::None);
        assert_eq!(focus_intent(Some(9999), &pet_rows, 1300, &categories, &keys, 1209, &slot_rows, &roster_actions), GameUiFocus::None);
    }

    #[test]
    fn field_gate_hides_dependent_rows_and_logs_absent_name() {
        let req: &[(&str, &[u32])] = &[
            ("settings_page_get_focused_row", &[1300]),
            ("settings_page_row_set_visible_when", &[1108]),
            ("settings_page_select_tab", &[1200]),
        ];
        let present = |name: &str| name != "settings_page_row_set_visible_when";
        let report = FieldGateReport::evaluate(req, &present);
        assert_eq!(report.absent, vec!["settings_page_row_set_visible_when"]);
        assert_eq!(report.hidden_rows, vec![1108]);
        assert_eq!(report.logs, vec!["gameui: field absent settings_page_row_set_visible_when"]);
        assert!(report.field_usable("settings_page_select_tab"));
        assert!(!report.field_usable("settings_page_row_set_visible_when"));
    }

    #[test]
    fn apply_and_cancel_follow_draft_snapshot_transaction() {
        let mut toggles = BTreeMap::new();
        toggles.insert("ShowHud".into(), true);
        let mut numbers = BTreeMap::new();
        numbers.insert("WhistleVolume".into(), 50);
        let mut tx = SettingsTransaction::open(SettingsSnapshot {
            enabled: true,
            language: "en".into(),
            toggles,
            numbers,
            keys: BTreeMap::new(),
        });
        tx.set_bool("ShowHud", false);
        tx.set_number("WhistleVolume", 35);
        let cancel = rollback_draft(&mut tx);
        assert_eq!(cancel.log, "settings: cancelled changed=2");
        assert!(tx.draft.toggles["ShowHud"] && tx.draft.numbers["WhistleVolume"] == 50);
        tx.set_enabled(false);
        let apply = commit_draft(&mut tx);
        assert_eq!(apply.log, "settings: applied changed=1 enabled=0");
        assert!(apply.ini.contains("enabled=0\n"));
    }
}
