//! Native GameUI 3-tab Settings page composition (DESIGN-COMPANION §3.1/§3.3/§3.4).
//!
//! Single source of truth for row ids, ranges, labels and tab titles is
//! `config/ui_layout.json` (`gameui` section) + `i18n.rs` `settings_*` keys. The page is
//! created / polled / destroyed only on the script tick thread; `vise_plugin_shutdown`
//! merely sets `SHUTDOWN_DEFERRED` so VISE's worker thread never calls page APIs.
//! Apply commits `settings::SettingsTransaction` once; Cancel / Back rolls it back.
//! owns the 3D preview entity and key-capture state machine; this module publishes
//! only the focus/row contract (no fake drawing, no stub entity).

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Mutex, OnceLock};

use pets_core::api::legacy::config::EMBEDDED_UI_LAYOUT_JSON;
use pets_core::api::legacy::ports_assets::Json;
use pets_core::api::{tr, Language};
use pets_host::adapters::vise_gameui as gui;

use crate::{companion, settings};

static CREATED: AtomicBool = AtomicBool::new(false);
static SHUTDOWN_DEFERRED: AtomicBool = AtomicBool::new(false);
static HANDLES: OnceLock<Mutex<gui::PageHandles>> = OnceLock::new();
static FOCUS: OnceLock<Mutex<FocusContract>> = OnceLock::new();

fn handles_slot() -> &'static Mutex<gui::PageHandles> {
    HANDLES.get_or_init(|| Mutex::new(gui::PageHandles::default()))
}

fn focus_slot() -> &'static Mutex<FocusContract> {
    FOCUS.get_or_init(|| Mutex::new(FocusContract::default()))
}
static LAST_FOCUS_LOG: AtomicU32 = AtomicU32::new(0);
static WAS_OPEN: AtomicBool = AtomicBool::new(false);
static SPEC: OnceLock<GameUiLayout> = OnceLock::new();

/// Focus/row contract consumed by (3D preview + key-capture state machines).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FocusContract {
    pub declared_row: u32,
    pub tab: usize,
    pub kind: &'static str,
    pub category: String,
    pub action: String,
}

/// Parsed `gameui` section of `config/ui_layout.json`.
#[derive(Clone, Debug)]
pub struct GameUiLayout {
    pub json: Json,
}

fn int_of(v: &Json, key: &str) -> Option<i32> {
    v.integer(key).and_then(|n| i32::try_from(n).ok())
}

fn str_of<'a>(v: &'a Json, key: &str) -> Option<&'a str> {
    v.string(key)
}

impl GameUiLayout {
    pub fn embedded() -> Self {
        let root = Json::parse(EMBEDDED_UI_LAYOUT_JSON).expect("embedded ui_layout.json must parse");
        let json = root.get("gameui").expect("ui_layout.json must contain gameui section").clone();
        Self { json }
    }

    fn tab_keys(&self) -> &[Json] {
        self.json.array("tab_keys").unwrap_or(&[])
    }

    fn key<'a>(&'a self, name: &'a str) -> &'a str {
        str_of(&self.json, name).unwrap_or(name)
    }

    fn label(&self, lang: Language, key: &str) -> String {
        tr(lang, key).to_string()
    }

    fn pet_rows(&self) -> Vec<gui::PageRowSpec> {
        let Some(pet) = self.json.get("pet") else { return Vec::new() };
        let lang = if settings::lang_zh() { Language::Zh } else { Language::En };
        let mut rows = Vec::new();
        for r in pet.array("rows").unwrap_or(&[]) {
            let Some(id) = int_of(r, "id") else { continue };
            let Some(kind) = str_of(r, "kind") else { continue };
            let Some(label_key) = str_of(r, "label_key") else { continue };
            let Some(ini) = str_of(r, "ini") else { continue };
            let help = if ini == "enabled" {
                let enabled_key = str_of(&self.json, "status_enabled_key").unwrap_or("settings_gameui_enabled");
                let disabled_key = str_of(&self.json, "status_disabled_key").unwrap_or("settings_gameui_disabled");
                let status_key = str_of(&self.json, "status_help_key").unwrap_or("settings_gameui_status");
                let state = tr(lang, if companion::enabled() { enabled_key } else { disabled_key });
                tr(lang, status_key).replace("%s", state)
            } else {
                String::new()
            };
            let mut spec = gui::page_row(id as u32, 0, kind, self.label(lang, label_key), help);
            spec.ini = ini.to_string();
            spec.int_min = int_of(r, "min").unwrap_or(0);
            spec.int_max = int_of(r, "max").unwrap_or(1);
            spec.int_step = int_of(r, "step").unwrap_or(1);
            spec.int_default = int_of(r, "default").unwrap_or(0);
            spec.int_value = spec.int_default;
            let mut required: Vec<&'static str> = vec!["settings_page_row_add", "settings_page_row_poll"];
            if id == 1100 || id == 1108 {
                required.push("settings_page_row_set_visible_when");
            }
            spec.required_fields = leak_fields(required);
            rows.push(spec);
        }
        if let Some(apply_id) = int_of(&self.json, "apply_row") {
            let mut spec = gui::page_row(
                apply_id as u32, 0, "action",
                self.label(lang, self.key("apply_key")), String::new(),
            );
            spec.required_fields = &["settings_page_row_add", "settings_page_row_poll"];
            rows.push(spec);
        }
        if let Some(cancel_id) = int_of(&self.json, "cancel_row") {
            let mut spec = gui::page_row(
                cancel_id as u32, 0, "action",
                self.label(lang, self.key("cancel_key")), String::new(),
            );
            spec.required_fields = &["settings_page_row_add", "settings_page_row_poll"];
            rows.push(spec);
        }
        rows
    }

    fn roster_rows(&self) -> Vec<gui::PageRowSpec> {
        let Some(roster) = self.json.get("roster") else { return Vec::new() };
        let lang = if settings::lang_zh() { Language::Zh } else { Language::En };
        let mut rows = Vec::new();
        if let Some(summary) = int_of(roster, "summary_row") {
            let mut spec = gui::page_row(
                summary as u32, 1, "action",
                self.label(lang, self.key("status_help_key")), String::new(),
            );
            spec.required_fields = &["settings_page_row_add", "settings_page_select_tab"];
            rows.push(spec);
        }
        let slot_keys = roster.array("slot_label_keys").unwrap_or(&[]);
        for (idx, slot) in roster.array("slots").unwrap_or(&[]).iter().enumerate() {
            let Some(id) = slot.as_i64() else { continue };
            let key = slot_keys.get(idx).and_then(Json::as_str).unwrap_or("settings_roster_slot_0");
            let mut spec = gui::page_row(id as u32, 1, "action", self.label(lang, key), String::new());
            spec.required_fields = &["settings_page_row_add", "settings_page_select_tab"];
            rows.push(spec);
        }
        for act in roster.array("actions").unwrap_or(&[]) {
            let (Some(id), Some(label_key)) = (int_of(act, "id"), str_of(act, "label_key")) else { continue };
            let mut spec = gui::page_row(id as u32, 1, "action", self.label(lang, label_key), String::new());
            spec.required_fields = &["settings_page_row_add", "settings_page_select_tab"];
            rows.push(spec);
        }
        if let Some(rename) = int_of(roster, "rename_row") {
            let key = str_of(roster, "rename_label_key").unwrap_or("settings_roster_rename");
            let mut spec = gui::page_row(rename as u32, 1, "action", self.label(lang, key), String::new());
            spec.required_fields = &["settings_page_row_add", "settings_page_select_tab", "text_key"];
            rows.push(spec);
        }
        for (idx, hist) in roster.array("history_rows").unwrap_or(&[]).iter().enumerate() {
            let Some(id) = hist.as_i64() else { continue };
            let key = str_of(roster, "history_label_key").unwrap_or("settings_roster_history");
            let label = self.label(lang, key).replace("%s", &(idx + 1).to_string());
            let mut spec = gui::page_row(id as u32, 1, "action", label, String::new());
            spec.required_fields = &["settings_page_row_add", "settings_page_select_tab"];
            rows.push(spec);
        }
        rows
    }

    fn appearance_rows(&self) -> Vec<gui::PageRowSpec> {
        let Some(appearance) = self.json.get("appearance") else { return Vec::new() };
        let lang = if settings::lang_zh() { Language::Zh } else { Language::En };
        let mut rows = Vec::new();
        if let Some(preview) = int_of(appearance, "preview_row") {
            let key = str_of(appearance, "preview_label_key").unwrap_or("settings_appearance_preview");
            let mut spec = gui::page_row(preview as u32, 2, "action", self.label(lang, key), String::new());
            spec.required_fields = &["settings_page_row_add", "settings_page_select_tab", "settings_page_get_focused_row"];
            rows.push(spec);
        }
        for cat in appearance.array("categories").unwrap_or(&[]) {
            let (Some(id), Some(label_key)) = (int_of(cat, "id"), str_of(cat, "label_key")) else { continue };
            let mut spec = gui::page_row(id as u32, 2, "action", self.label(lang, label_key), String::new());
            spec.required_fields = &["settings_page_row_add", "settings_page_select_tab", "settings_page_get_focused_row"];
            rows.push(spec);
        }
        for key_row in appearance.array("keys").unwrap_or(&[]) {
            let (Some(id), Some(label_key)) = (int_of(key_row, "id"), str_of(key_row, "label_key")) else { continue };
            let mut spec = gui::page_row(id as u32, 2, "action", self.label(lang, label_key), String::new());
            spec.required_fields = &["settings_page_row_add", "settings_page_select_tab", "settings_page_get_focused_row"];
            rows.push(spec);
        }
        rows
    }

    fn all_rows(&self) -> Vec<gui::PageRowSpec> {
        let mut rows = self.pet_rows();
        rows.extend(self.roster_rows());
        rows.extend(self.appearance_rows());
        rows
    }
}

fn leak_fields(fields: Vec<&'static str>) -> &'static [&'static str] {
    Box::leak(fields.into_boxed_slice())
}

fn spec() -> &'static GameUiLayout {
    SPEC.get_or_init(GameUiLayout::embedded)
}

/// Whether the 3-tab native GameUI page is live (L2). `settings.rs` short-circuits its
/// self-drawn 14-row page whenever this is true, enforcing L1/L2 exclusivity.
pub fn gameui_active() -> bool {
    !SHUTDOWN_DEFERRED.load(Ordering::Acquire)
        && handles_slot().lock().unwrap_or_else(|e| e.into_inner()).is_valid()
        && gui::active()
}

/// Probe the GameUI ABI once in `vise_plugin_init`; no page API is called here.
pub fn probe() -> bool {
    let ok = gui::probe().is_some();
    if !ok {
        pets_host::log_line("settings: native GameUI unavailable, fallback pause page active");
    }
    ok
}

/// Create the native 3-tab page on the first `on_tick` (script fiber).
pub fn create() -> bool {
    if CREATED.load(Ordering::Acquire) || SHUTDOWN_DEFERRED.load(Ordering::Acquire) {
        return gameui_active();
    }
    CREATED.store(true, Ordering::Release);
    let layout = spec();
    let lang = if settings::lang_zh() { Language::Zh } else { Language::En };
    let title = tr(lang, layout.key("page_title_key")).to_string();
    let tab_keys = layout.tab_keys();
    let tab_labels: [&str; 3] = [
        tr(lang, layout.key(tab_keys.first().and_then(Json::as_str).unwrap_or("settings_tab_pet"))),
        tr(lang, layout.key(tab_keys.get(1).and_then(Json::as_str).unwrap_or("settings_tab_roster"))),
        tr(lang, layout.key(tab_keys.get(2).and_then(Json::as_str).unwrap_or("settings_tab_appearance"))),
    ];
    let section_keys = ["section_key"];
    let _ = section_keys;
    let section_labels: Vec<String> = ["pet", "roster", "appearance"]
        .iter()
        .map(|tab| {
            let key = layout.json.get(*tab).and_then(|v| str_of(v, "section_key")).unwrap_or("settings_section_pet");
            tr(lang, key).to_string()
        })
        .collect();
    let sections: [&str; 3] = [&section_labels[0], &section_labels[1], &section_labels[2]];
    let rows = layout.all_rows();
    let handles = gui::create_page(&title, &tab_labels, &sections, &rows, settings::lang_zh());
    let valid = handles.is_valid();
    if valid {
        pets_host::log_line(&format!(
            "gameui: page created id={} tab={} section={} rows={}",
            handles.page_id,
            handles.tabs.len(),
            handles.sections.len(),
            handles.rows.len()
        ));
        *handles_slot().lock().unwrap_or_else(|e| e.into_inner()) = handles;
        settings::open_transaction();
    } else {
        pets_host::log_line("settings: native GameUI unavailable, fallback pause page active");
    }
    valid
}

/// Called from `vise_plugin_shutdown` on the VISE worker thread: only sets a flag.
pub fn shutdown_deferred() {
    SHUTDOWN_DEFERRED.store(true, Ordering::Release);
    if CREATED.load(Ordering::Acquire) {
        pets_host::log_line("gameui: shutdown deferred to script tick");
    }
}

/// Open the native page (jump entry from `register_pause_entry` when L2 is active).
pub fn open() {
    if !gameui_active() {
        return;
    }
    if companion::interaction_menu_open() {
        companion::close_interaction_menu();
    }
    let page_id = handles_slot().lock().unwrap_or_else(|e| e.into_inner()).page_id;
    if page_id == 0 {
        return;
    }
    if gui::open_page(page_id) {
        pets_host::log_line(&format!("gameui: page open id={page_id} st=0"));
        pets_host::emit_event("pets.settings.open", "");
    }
}

/// Explicit Cancel / Back: discard the Draft without writing the INI.
pub fn cancel() {
    if let Some(info) = settings::cancel_transaction() {
        pets_host::log_line(&info.log);
    }
    // Restore native row values from the committed Snapshot so the visible UI matches.
    let pet_specs = spec().pet_rows();
    let native_rows = handles_slot().lock().unwrap_or_else(|e| e.into_inner()).rows.clone();
    for row in native_rows {
        if let Some(pet) = pet_specs.iter().find(|r| r.declared_id == row.declared_id) {
            if let Some(value) = settings::snapshot_value(&pet.ini) {
                gui::set_int(row.native_id, value);
            }
        }
    }
    *focus_slot().lock().unwrap_or_else(|e| e.into_inner()) = FocusContract::default();
    LAST_FOCUS_LOG.store(0, Ordering::Relaxed);
}

/// Apply: one atomic INI write + companion apply in fixed order.
pub fn apply() {
    if let Some(info) = settings::apply_transaction() {
        pets_host::log_line(&info.log);
    }
}

/// Current focus/row contract for .
#[allow(dead_code)] // preview / key-capture consumer
pub fn focus_contract() -> FocusContract {
    focus_slot().lock().unwrap_or_else(|e| e.into_inner()).clone()
}

fn classify_focus(declared_id: u32, layout: &GameUiLayout) -> FocusContract {
    let lang = if settings::lang_zh() { Language::Zh } else { Language::En };
    if let Some(preview) = int_of(layout.json.get("appearance").unwrap_or(&Json::Null), "preview_row") {
        if declared_id == preview as u32 {
            return FocusContract { declared_row: declared_id, tab: 2, kind: "preview", category: String::new(), action: String::new() };
        }
    }
    for (id, category, label_key) in appearance_entries(layout, "categories") {
        if id == declared_id {
            return FocusContract {
                declared_row: declared_id, tab: 2, kind: "preview",
                category, action: tr(lang, &label_key).to_string(),
            };
        }
    }
    for (id, action, label_key) in appearance_entries(layout, "keys") {
        if id == declared_id {
            return FocusContract {
                declared_row: declared_id, tab: 2, kind: "rebind_capture",
                category: String::new(), action: format!("{action}:{}", tr(lang, &label_key)),
            };
        }
    }
    if let Some(rename) = int_of(layout.json.get("roster").unwrap_or(&Json::Null), "rename_row") {
        if declared_id == rename as u32 {
            return FocusContract { declared_row: declared_id, tab: 1, kind: "rename", category: String::new(), action: String::new() };
        }
    }
    if let Some(roster) = layout.json.get("roster") {
        for act in roster.array("actions").unwrap_or(&[]) {
            if int_of(act, "id").map(|n| n as u32) == Some(declared_id) {
                return FocusContract {
                    declared_row: declared_id, tab: 1, kind: "roster_action",
                    category: String::new(),
                    action: str_of(act, "action").unwrap_or("").to_string(),
                };
            }
            for slot in roster.array("slots").unwrap_or(&[]) {
                if slot.as_i64().and_then(|n| u32::try_from(n).ok()) == Some(declared_id) {
                    return FocusContract {
                        declared_row: declared_id, tab: 1, kind: "roster_slot",
                        category: String::new(), action: String::new(),
                    };
                }
            }
        }
    }
    FocusContract { declared_row: declared_id, tab: 0, kind: "setting", category: String::new(), action: String::new() }
}

fn appearance_entries(layout: &GameUiLayout, section: &str) -> Vec<(u32, String, String)> {
    let Some(appearance) = layout.json.get("appearance") else { return Vec::new() };
    let value_key = if section == "categories" { "category" } else { "action" };
    appearance
        .array(section)
        .unwrap_or(&[])
        .iter()
        .filter_map(|v| {
            Some((
                int_of(v, "id")? as u32,
                str_of(v, value_key).unwrap_or("").to_string(),
                str_of(v, "label_key")?.to_string(),
            ))
        })
        .collect()
}

#[allow(dead_code)] // test contract check
fn roster_action_exists(action: &str) -> bool {
    let Some(roster) = spec().json.get("roster") else { return false };
    roster.array("actions").unwrap_or(&[]).iter().any(|v| str_of(v, "action") == Some(action))
}

fn handle_row_change(declared_id: u32, value: i32) {
    let layout = spec();
    if Some(declared_id) == int_of(&layout.json, "apply_row").map(|n| n as u32) {
        apply();
        return;
    }
    if Some(declared_id) == int_of(&layout.json, "cancel_row").map(|n| n as u32) {
        cancel();
        return;
    }
    if let Some(pet) = layout.json.get("pet") {
        for r in pet.array("rows").unwrap_or(&[]) {
            if int_of(r, "id").map(|n| n as u32) != Some(declared_id) {
                continue;
            }
            let Some(ini) = str_of(r, "ini") else { return };
            let is_bool = str_of(r, "kind") == Some("bool");
            settings::draft_set(ini, value, is_bool);
            pets_host::log_line(&format!(
                "gameui: row changed id={declared_id} int={value} float=0 ini={ini}={value} ok=1"
            ));
            return;
        }
    }
    if let Some(roster) = layout.json.get("roster") {
        if int_of(roster, "rename_row").map(|n| n as u32) == Some(declared_id) {
            settings::set_editing(true);
            pets_host::emit_event("pets.settings.rename", "");
            return;
        }
        for act in roster.array("actions").unwrap_or(&[]) {
            if int_of(act, "id").map(|n| n as u32) == Some(declared_id) {
                if let Some(action) = str_of(act, "action") {
                    pets_host::emit_event("pets.settings.roster_action", action);
                }
                return;
            }
        }
    }
    if let Some(appearance) = layout.json.get("appearance") {
        for key_row in appearance.array("keys").unwrap_or(&[]) {
            if int_of(key_row, "id").map(|n| n as u32) != Some(declared_id) {
                continue;
            }
            match str_of(key_row, "action") {
                Some("capture") => {
                    settings::set_rebind_capture(true);
                    pets_host::emit_event("pets.settings.rebind_capture", "");
                }
                Some("restore_defaults") => {
                    settings::restore_default_keys();
                }
                Some("restore_legacy_f6") => {
                    settings::restore_legacy_f6();
                }
                _ => {}
            }
            return;
        }
    }
}

/// Script tick: create on first tick, poll open/focus/rows, defer destroy on shutdown.
pub fn poll() {
    if SHUTDOWN_DEFERRED.load(Ordering::Acquire) {
        if !CREATED.load(Ordering::Acquire) {
            return;
        }
        CREATED.store(false, Ordering::Release);
        let mut handles = handles_slot().lock().unwrap_or_else(|e| e.into_inner());
        gui::destroy_page(&mut handles);
        settings::close_transaction();
        return;
    }
    if !CREATED.load(Ordering::Acquire) {
        create();
        return;
    }
    let page_id = handles_slot().lock().unwrap_or_else(|e| e.into_inner()).page_id;
    if page_id == 0 {
        return;
    }
    let open = gui::is_open(page_id);
    if !open {
        if WAS_OPEN.swap(false, Ordering::AcqRel) {
            // Back / native close without Apply: roll back the whole Draft.
            cancel();
        }
        return;
    }
    WAS_OPEN.store(true, Ordering::Release);
    let layout = spec();
    if let Some(native_focus) = gui::focused_row(page_id) {
        if let Some(declared) = handles_slot().lock().unwrap_or_else(|e| e.into_inner()).declared_id(native_focus) {
            if LAST_FOCUS_LOG.swap(declared, Ordering::Relaxed) != declared {
                pets_host::log_line(&format!("gameui: focus row={declared}"));
            }
            let contract = classify_focus(declared, layout);
            *focus_slot().lock().unwrap_or_else(|e| e.into_inner()) = contract;
        }
    } else {
        *focus_slot().lock().unwrap_or_else(|e| e.into_inner()) = FocusContract::default();
        LAST_FOCUS_LOG.store(0, Ordering::Relaxed);
    }
    let rows = handles_slot().lock().unwrap_or_else(|e| e.into_inner()).rows.clone();
    for row in rows {
        if let Some((int_value, _float_value, changed)) = gui::poll_row(row.native_id) {
            if changed {
                handle_row_change(row.declared_id, int_value);
            }
        }
    }
}

/// Key capture routing while L2 owns input ( state machine consumes the key).
pub fn on_key(_vk: u32, _down: i32, _mods: u32) -> bool {
    gameui_active()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_drives_three_tabs_and_all_rows_from_manifest() {
        let layout = spec();
        assert_eq!(layout.tab_keys().len(), 3);
        let rows = layout.all_rows();
        let pet_count = rows.iter().filter(|r| r.tab == 0 && (1100..=1111).contains(&r.declared_id)).count();
        assert_eq!(pet_count, 12, "12 pet behavior rows, no dead 1112");
        assert!(rows.iter().any(|r| r.declared_id == 1112) == false);
        assert_eq!(rows.iter().filter(|r| r.tab == 1).count(), 14, "summary + 3 slots + 6 actions + rename + 3 history");
        assert_eq!(rows.iter().filter(|r| r.tab == 2).count(), 8, "preview + 4 categories + 3 keys");
        let first_tab_key = layout.tab_keys().first().and_then(Json::as_str).unwrap_or("settings_tab_pet");
        assert_eq!(first_tab_key, "settings_tab_pet");
        assert_eq!(tr(Language::Zh, first_tab_key), "宠物");
        assert_eq!(tr(Language::Zh, "settings_tab_pet"), "宠物");
        assert_eq!(tr(Language::Zh, "settings_tab_roster"), "名册");
        assert_eq!(tr(Language::Zh, "settings_tab_appearance"), "外观与按键");
    }

    #[test]
    fn pet_row_ranges_and_defaults_come_from_config() {
        let rows = spec().pet_rows();
        let whistle = rows.iter().find(|r| r.declared_id == 1108).unwrap();
        assert_eq!((whistle.int_min, whistle.int_max, whistle.int_step, whistle.int_default), (0, 100, 5, 50));
        assert_eq!(whistle.required_fields, &["settings_page_row_add", "settings_page_row_poll", "settings_page_row_set_visible_when"]);
    }

    #[test]
    fn focus_contract_routes_preview_rebind_rename_and_roster() {
        let layout = spec();
        assert_eq!(classify_focus(1300, layout).kind, "preview");
        assert_eq!(classify_focus(1301, layout).category, "harness");
        assert_eq!(classify_focus(1310, layout).kind, "rebind_capture");
        assert_eq!(classify_focus(1209, layout).kind, "rename");
        assert_eq!(classify_focus(1208, layout).action, "release");
        assert_eq!(classify_focus(1100, layout).kind, "setting");
        assert!(roster_action_exists("release"));
        assert!(!roster_action_exists("nonexistent"));
    }

    #[test]
    fn apply_and_cancel_rows_are_present_and_never_draw_stub_preview() {
        let rows = spec().all_rows();
        assert_eq!(int_of(&spec().json, "apply_row"), Some(1150));
        assert_eq!(int_of(&spec().json, "cancel_row"), Some(1151));
        assert!(rows.iter().any(|r| r.declared_id == 1150));
        assert!(rows.iter().any(|r| r.declared_id == 1151));
        assert_eq!(FocusContract::default().declared_row, 0);
    }

    #[test]
    fn shutdown_deferred_sets_flag_without_touching_page() {
        CREATED.store(false, Ordering::Release);
        shutdown_deferred();
        assert!(SHUTDOWN_DEFERRED.load(Ordering::Acquire));
        SHUTDOWN_DEFERRED.store(false, Ordering::Release);
    }
}
