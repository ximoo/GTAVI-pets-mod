//! Pure 3-tab native Settings page specification derived from `config/ui_layout.json` (`gameui`)
//! and `i18n.rs` `settings_*` keys (DESIGN-COMPANION §3.3, §3.4, §10).
//!
//! Runtime page creation and polling live in `pets-host::adapters::vise_gameui` and
//! `gta-vi-pets::gameui_page`; this module is the canonical, offline-testable contract for
//! row ids, kinds, ranges, visible-when controllers and Draft/Snapshot dispatch.

// Canonical pure contract module (plan A); runtime host wiring shares the same JSON/i18n truth.
#![allow(dead_code)]

use crate::config::EMBEDDED_UI_LAYOUT_JSON;
use crate::features::gameui::GameUiRowKind;
use crate::features::settings::SettingsTransaction;
use crate::i18n::{tr, Language};
use crate::ports_assets::Json;

/// Single parsed `gameui` section of the versioned UI layout manifest.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GameUiSpec {
    pub json: Json,
}

fn int_of(v: &Json, key: &str) -> Result<i32, &'static str> {
    v.integer(key)
        .and_then(|n| i32::try_from(n).ok())
        .ok_or("invalid gameui integer")
}

fn str_of<'a>(v: &'a Json, key: &str) -> Result<&'a str, &'static str> {
    v.string(key).ok_or("invalid gameui string")
}

fn arr_of<'a>(v: &'a Json, key: &str) -> Result<&'a [Json], &'static str> {
    v.array(key).ok_or("invalid gameui array")
}

impl GameUiSpec {
    pub fn parse(manifest_json: &str) -> Result<Self, &'static str> {
        let root = Json::parse(manifest_json).map_err(|_| "invalid ui layout json")?;
        let gameui = root.get("gameui").ok_or("missing gameui section")?;
        if gameui.get("tab_keys").and_then(Json::as_array).map(|a| a.len()) != Some(3) {
            return Err("gameui must declare three tabs");
        }
        for tab in ["pet", "roster", "appearance"] {
            if gameui.get(tab).and_then(Json::as_object).is_none() {
                return Err("missing gameui tab");
            }
        }
        Ok(Self { json: gameui.clone() })
    }

    pub fn embedded() -> Self {
        Self::parse(EMBEDDED_UI_LAYOUT_JSON).expect("embedded config/ui_layout.json gameui must be valid")
    }

    pub fn page_title_key(&self) -> &str {
        self.json.string("page_title_key").unwrap_or("settings_gameui_title")
    }

    pub fn tab_key(&self, index: usize) -> Option<&str> {
        arr_of(&self.json, "tab_keys").ok()?.get(index).and_then(Json::as_str)
    }

    pub fn tab_label(&self, lang: Language, index: usize) -> Option<String> {
        self.tab_key(index).map(|k| tr(lang, k).to_string())
    }

    pub fn label(&self, lang: Language, key: &str) -> String {
        tr(lang, key).to_string()
    }

    /// The 12 pet behavior rows (1100..1111); dead status row 1112 is folded into 1100 help.
    pub fn pet_rows(&self) -> Vec<GameUiRowSpec> {
        let pet = match self.json.get("pet") {
            Some(v) => v,
            None => return Vec::new(),
        };
        arr_of(pet, "rows")
            .unwrap_or(&[])
            .iter()
            .filter_map(|r| {
                Some(GameUiRowSpec {
                    id: int_of(r, "id").ok()? as u32,
                    kind: GameUiRowKind::from_key(str_of(r, "kind").ok()?),
                    label_key: str_of(r, "label_key").ok()?.to_string(),
                    ini: str_of(r, "ini").ok()?.to_string(),
                    min: int_of(r, "min").unwrap_or(0),
                    max: int_of(r, "max").unwrap_or(1),
                    step: int_of(r, "step").unwrap_or(1),
                    default: int_of(r, "default").unwrap_or(0),
                })
            })
            .collect()
    }

    pub fn roster_slots(&self) -> Vec<u32> {
        self.json
            .get("roster")
            .and_then(|r| arr_of(r, "slots").ok())
            .map(|a| a.iter().filter_map(|v| v.as_i64().and_then(|n| u32::try_from(n).ok())).collect())
            .unwrap_or_default()
    }

    pub fn roster_slot_label_keys(&self) -> Vec<String> {
        self.json
            .get("roster")
            .and_then(|r| arr_of(r, "slot_label_keys").ok())
            .map(|a| a.iter().filter_map(Json::as_str).map(str::to_string).collect())
            .unwrap_or_default()
    }

    pub fn roster_actions(&self) -> Vec<(u32, String, String)> {
        self.json
            .get("roster")
            .and_then(|r| arr_of(r, "actions").ok())
            .map(|a| {
                a.iter()
                    .filter_map(|v| {
                        Some((
                            int_of(v, "id").ok()? as u32,
                            str_of(v, "action").ok()?.to_string(),
                            str_of(v, "label_key").ok()?.to_string(),
                        ))
                    })
                    .collect()
            })
            .unwrap_or_default()
    }

    pub fn rename_row(&self) -> Option<u32> {
        self.json.get("roster").and_then(|r| int_of(r, "rename_row").ok()).map(|n| n as u32)
    }

    pub fn history_rows(&self) -> Vec<u32> {
        self.json
            .get("roster")
            .and_then(|r| arr_of(r, "history_rows").ok())
            .map(|a| a.iter().filter_map(|v| v.as_i64().and_then(|n| u32::try_from(n).ok())).collect())
            .unwrap_or_default()
    }

    pub fn preview_row(&self) -> Option<u32> {
        self.json.get("appearance").and_then(|a| int_of(a, "preview_row").ok()).map(|n| n as u32)
    }

    pub fn outfit_categories(&self) -> Vec<(u32, String, String)> {
        self.json
            .get("appearance")
            .and_then(|a| arr_of(a, "categories").ok())
            .map(|a| {
                a.iter()
                    .filter_map(|v| {
                        Some((
                            int_of(v, "id").ok()? as u32,
                            str_of(v, "category").ok()?.to_string(),
                            str_of(v, "label_key").ok()?.to_string(),
                        ))
                    })
                    .collect()
            })
            .unwrap_or_default()
    }

    pub fn key_rows(&self) -> Vec<(u32, String, String)> {
        self.json
            .get("appearance")
            .and_then(|a| arr_of(a, "keys").ok())
            .map(|a| {
                a.iter()
                    .filter_map(|v| {
                        Some((
                            int_of(v, "id").ok()? as u32,
                            str_of(v, "action").ok()?.to_string(),
                            str_of(v, "label_key").ok()?.to_string(),
                        ))
                    })
                    .collect()
            })
            .unwrap_or_default()
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GameUiRowSpec {
    pub id: u32,
    pub kind: GameUiRowKind,
    pub label_key: String,
    pub ini: String,
    pub min: i32,
    pub max: i32,
    pub step: i32,
    pub default: i32,
}

/// Native poll event mapped into the Draft side of the transaction; no disk write here.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GameUiRowChange {
    pub row: u32,
    pub value: i32,
}

pub fn apply_row_change(tx: &mut SettingsTransaction, spec: &GameUiRowSpec, change: GameUiRowChange) {
    if change.row != spec.id {
        return;
    }
    if spec.ini == "enabled" {
        tx.set_enabled(change.value != 0);
    } else if spec.kind == GameUiRowKind::Bool {
        tx.set_bool(&spec.ini, change.value != 0);
    } else {
        tx.set_number(&spec.ini, change.value.clamp(spec.min, spec.max));
    }
}

/// Field names whose absence hides dependent native rows (gated one by one in the host).
pub fn field_dependencies(spec: &GameUiSpec) -> Vec<(&'static str, Vec<u32>)> {
    let mut deps: Vec<(&'static str, Vec<u32>)> = vec![
        ("settings_page_get_focused_row", Vec::new()),
        ("settings_page_select_tab", Vec::new()),
        ("settings_page_row_set_visible_when", Vec::new()),
        ("text_set", Vec::new()),
        ("text_key", Vec::new()),
    ];
    if let Some(preview) = spec.preview_row() {
        deps[0].1.push(preview);
        for (id, _, _) in spec.outfit_categories() {
            deps[0].1.push(id);
        }
    }
    for (id, _, _) in spec.key_rows() {
        deps[1].1.push(id);
    }
    if let Some(rename) = spec.rename_row() {
        deps[4].1.push(rename);
    }
    if let Some(row) = spec.pet_rows().first() {
        deps[2].1.push(row.id);
    }
    deps
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::features::settings::SettingsSnapshot;
    use std::collections::BTreeMap;

    #[test]
    fn embedded_spec_declares_12_pet_rows_matching_k9_ranges() {
        let spec = GameUiSpec::embedded();
        let rows = spec.pet_rows();
        assert_eq!(rows.len(), 12, "dead status row 1112 removed");
        assert_eq!(rows.first().unwrap().id, 1100);
        assert_eq!(rows.last().unwrap().id, 1111);
        assert!(!rows.iter().any(|r| r.id == 1112));
        let by_ini = |k: &str| rows.iter().find(|r| r.ini == k).unwrap().clone();
        assert_eq!(by_ini("enabled").kind, GameUiRowKind::Bool);
        assert_eq!(by_ini("WhistleVolume").min, 0);
        assert_eq!(by_ini("WhistleVolume").max, 100);
        assert_eq!(by_ini("WhistleVolume").step, 5);
        assert_eq!(by_ini("WhistleVolume").default, 50);
        assert_eq!(by_ini("SearchRadius").min, 5);
        assert_eq!(by_ini("SearchRadius").max, 50);
        assert_eq!(by_ini("RoamRadius").min, 2);
        assert_eq!(by_ini("RoamRadius").max, 20);
        assert_eq!(by_ini("TeleportDistance").min, 10);
        assert_eq!(by_ini("TeleportDistance").max, 150);
        assert_eq!(rows.iter().filter(|r| r.kind == GameUiRowKind::Bool).count(), 8);
        assert_eq!(rows.iter().filter(|r| r.kind == GameUiRowKind::Int).count(), 4);
    }

    #[test]
    fn three_tabs_and_roster_shape_match_design() {
        let spec = GameUiSpec::embedded();
        assert_eq!(spec.tab_label(Language::Zh, 0).as_deref(), Some("宠物"));
        assert_eq!(spec.tab_label(Language::Zh, 1).as_deref(), Some("名册"));
        assert_eq!(spec.tab_label(Language::Zh, 2).as_deref(), Some("外观与按键"));
        assert_eq!(spec.roster_slots(), vec![1200, 1201, 1202]);
        assert_eq!(spec.roster_slot_label_keys().len(), 3);
        assert_eq!(spec.roster_actions().len(), 6);
        assert_eq!(spec.rename_row(), Some(1209));
        assert_eq!(spec.history_rows().len(), 3);
    }

    #[test]
    fn appearance_tab_has_preview_focus_and_category_rows() {
        let spec = GameUiSpec::embedded();
        assert_eq!(spec.preview_row(), Some(1300));
        assert_eq!(spec.outfit_categories().len(), 4);
        assert_eq!(spec.key_rows().len(), 3);
        assert_eq!(spec.label(Language::Zh, "settings_appearance_preview"), "3D 预览");
        assert_eq!(spec.label(Language::En, "settings_outfit_harness"), "Harness");
    }

    #[test]
    fn row_change_only_mutates_draft_and_clamps_numeric_range() {
        let spec = GameUiSpec::embedded();
        let row = spec.pet_rows().iter().find(|r| r.ini == "WhistleVolume").unwrap().clone();
        let mut numbers = BTreeMap::new();
        numbers.insert("WhistleVolume".into(), 50);
        let mut tx = SettingsTransaction::open(SettingsSnapshot {
            enabled: true,
            language: "en".into(),
            toggles: BTreeMap::new(),
            numbers,
            keys: BTreeMap::new(),
        });
        apply_row_change(&mut tx, &row, GameUiRowChange { row: row.id, value: 500 });
        assert_eq!(tx.draft.numbers["WhistleVolume"], 100);
        assert_eq!(tx.changed(), 1);
        assert_eq!(tx.snapshot.numbers["WhistleVolume"], 50, "snapshot untouched");
        let cancel = tx.cancel();
        assert_eq!(cancel.log, "settings: cancelled changed=1");
    }

    #[test]
    fn field_dependencies_cover_five_late_gameui_fields() {
        let spec = GameUiSpec::embedded();
        let deps = field_dependencies(&spec);
        assert_eq!(deps.len(), 5);
        assert!(deps.iter().any(|(n, r)| *n == "settings_page_get_focused_row" && r.contains(&1300)));
        assert!(deps.iter().any(|(n, r)| *n == "text_key" && r.contains(&1209)));
        assert!(deps.iter().any(|(n, r)| *n == "settings_page_row_set_visible_when" && !r.is_empty()));
    }

    #[test]
    fn invalid_manifest_is_rejected() {
        assert!(GameUiSpec::parse("{}").is_err());
        assert!(GameUiSpec::parse(r#"{"gameui":{"tab_keys":["a","b"]}}"#).is_err());
        assert!(GameUiSpec::parse(EMBEDDED_UI_LAYOUT_JSON).is_ok());
    }
}
