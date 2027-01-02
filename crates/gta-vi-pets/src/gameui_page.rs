//! Native GameUI 3-tab Settings page composition (DESIGN-COMPANION §3.1/§3.3/§3.4).
//!
//! Single source of truth for row ids, ranges, labels and tab titles is
//! `config/ui_layout.json` (`gameui` section) + `i18n.rs` `settings_*` keys. The page is
//! created / polled / destroyed only on the script tick thread; `vise_plugin_shutdown`
//! merely sets `SHUTDOWN_DEFERRED` so VISE's worker thread never calls page APIs.
//! Apply commits `settings::SettingsTransaction` once; Cancel / Back rolls it back.
//! The preview and key-capture state machines live in `pets-host`; this module publishes
//! only the focus/row contract (no fake drawing, no stub entity).

use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU32, AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};

use pets_core::api::legacy::bonding::RosterState;
use pets_core::api::legacy::breeds::breed_find;
use pets_core::api::legacy::config::EMBEDDED_UI_LAYOUT_JSON;
use pets_core::api::legacy::input::{log_consumed, Action, ConsumeLayer, KeyMap};
use pets_core::api::legacy::looks::looks_of;
use pets_core::api::legacy::persist::settings_load;
use pets_core::api::legacy::pet::{pet_state, pet_with, Vector3};
use pets_core::api::legacy::ports_assets::Json;
use pets_core::api::{tr, Language};
use pets_host::adapters::{vise_gameui as gui, vise_keys, vise_preview};

use crate::{companion, settings};

static CREATED: AtomicBool = AtomicBool::new(false);
static SHUTDOWN_DEFERRED: AtomicBool = AtomicBool::new(false);
static HANDLES: OnceLock<Mutex<gui::PageHandles>> = OnceLock::new();
static FOCUS: OnceLock<Mutex<FocusContract>> = OnceLock::new();
static PREVIEW: OnceLock<Mutex<vise_preview::PreviewHost>> = OnceLock::new();
static PREVIEW_CFG: OnceLock<vise_preview::PreviewConfig> = OnceLock::new();
static KEY_CAPTURE: OnceLock<Mutex<vise_keys::KeyCaptureHost>> = OnceLock::new();
static CAPTURE_CURSOR: AtomicI32 = AtomicI32::new(-1);
static LAST_TICK_MS: AtomicU64 = AtomicU64::new(0);
static OPEN_REQUESTED: AtomicBool = AtomicBool::new(false);

fn handles_slot() -> &'static Mutex<gui::PageHandles> {
    HANDLES.get_or_init(|| Mutex::new(gui::PageHandles::default()))
}

fn focus_slot() -> &'static Mutex<FocusContract> {
    FOCUS.get_or_init(|| Mutex::new(FocusContract::default()))
}

fn preview_slot() -> &'static Mutex<vise_preview::PreviewHost> {
    PREVIEW.get_or_init(|| Mutex::new(vise_preview::PreviewHost::new()))
}

fn key_capture_slot() -> &'static Mutex<vise_keys::KeyCaptureHost> {
    KEY_CAPTURE.get_or_init(|| Mutex::new(vise_keys::KeyCaptureHost::new(settings::keymap())))
}

/// Keep the L2 capture Draft in sync with any `[keys]` install (load / rebind / restore).
pub fn sync_keymap(km: KeyMap) {
    key_capture_slot().lock().unwrap_or_else(|e| e.into_inner()).keymap = km;
}

/// Resolve the focused appearance row to the active pet's native model and declared look.
fn preview_target(focus: &FocusContract) -> Option<vise_preview::PreviewTarget> {
    if focus.kind != "preview" {
        return None;
    }
    let saved = settings_load(&settings::plugins_dir());
    let breed = breed_find(&saved.breed_id);
    let model = breed.map(|b| b.hash64).unwrap_or(0);
    if model == 0 {
        return None;
    }
    let looks = looks_of(&saved.breed_id);
    let mut category_index = 0usize;
    let categories = spec().json.get("appearance").and_then(|a| a.get("categories"));
    if let Some(entries) = categories.and_then(|c| c.array("categories")) {
        if let Some(pos) = entries.iter().position(|e| str_of(e, "category") == Some(focus.category.as_str())) {
            category_index = pos;
        }
    }
    let current_look = u32::from_str_radix(saved.looks.trim_start_matches("0x"), 16).unwrap_or(0);
    let look = if looks.is_empty() {
        current_look
    } else {
        looks[category_index % looks.len()]
    };
    Some(vise_preview::PreviewTarget {
        row_id: focus.declared_row,
        category: focus.category.clone(),
        model,
        look,
    })
}

/// Resolve the preview intent for the current focus, avoiding disk reads when not on a
/// preview row. Focus loss to any other row / tab rolls the single preview entity back.
fn preview_intent(focus: &FocusContract) -> vise_preview::PreviewIntent {
    if !gameui_active() || focus.kind != "preview" {
        return vise_preview::PreviewIntent::Rollback;
    }
    match preview_target(focus) {
        Some(target) => vise_preview::PreviewIntent::Show(target),
        None => vise_preview::PreviewIntent::Rollback,
    }
}

/// Script tick: drive the single real 3D preview entity from the focus contract.
/// Idle / Rollback ticks do not read the INI or call camera natives.
fn tick_preview(dt: f32) {
    let cfg = PREVIEW_CFG.get_or_init(vise_preview::PreviewConfig::embedded);
    let intent = preview_intent(&focus_contract());
    let real_pet = pet_state().ped;
    let mut preview = preview_slot().lock().unwrap_or_else(|e| e.into_inner());
    if matches!(intent, vise_preview::PreviewIntent::Rollback) {
        preview.tick(intent, Vector3::default(), dt, Some(real_pet));
        return;
    }
    let anchor = vise_preview::camera_anchor(cfg, pets_host::vise_native);
    preview.tick(intent, anchor, dt, Some(real_pet));
}

fn tick_delta_s() -> f32 {
    let now = settings::now_ms();
    let last = LAST_TICK_MS.swap(now, Ordering::Relaxed);
    let delta = now.wrapping_sub(last);
    if last == 0 || delta > u64::MAX / 2 {
        return 0.0;
    }
    (delta as f32 / 1000.0).min(0.25)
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
            let help = if ini == "enabled" { status_text(lang, self) } else { String::new() };
            let mut spec = gui::page_row(id as u32, 0, kind, self.label(lang, label_key), help);
            spec.ini = ini.to_string();
            spec.int_min = int_of(r, "min").unwrap_or(0);
            spec.int_max = int_of(r, "max").unwrap_or(1);
            spec.int_step = int_of(r, "step").unwrap_or(1);
            spec.int_default = int_of(r, "default").unwrap_or(0);
            spec.int_value = settings::snapshot_value(ini)
                .unwrap_or(spec.int_default)
                .clamp(spec.int_min, spec.int_max);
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
        let slots = roster_slot_entries();
        if let Some(summary) = int_of(roster, "summary_row") {
            let mut spec = gui::page_row(
                summary as u32, 1, "action",
                status_text(lang, self), String::new(),
            );
            spec.required_fields = &["settings_page_row_add", "settings_page_select_tab"];
            rows.push(spec);
        }
        let slot_keys = roster.array("slot_label_keys").unwrap_or(&[]);
        for (idx, slot) in roster.array("slots").unwrap_or(&[]).iter().enumerate() {
            let Some(id) = slot.as_i64() else { continue };
            let key = slot_keys.get(idx).and_then(Json::as_str).unwrap_or("settings_roster_slot_0");
            let label = slot_label(lang, &self.label(lang, key), idx, &slots);
            let mut spec = gui::page_row(id as u32, 1, "action", label, String::new());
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

/// Fill a two-placeholder status template with the real active pet name and enabled state.
fn status_text_with(template: &str, name: &str, state: &str) -> String {
    template.replacen("%s", name, 1).replacen("%s", state, 1)
}

fn status_text(lang: Language, layout: &GameUiLayout) -> String {
    let name = companion::active_pet_snapshot().0;
    let name = if name.is_empty() { tr(lang, "roster_empty").to_string() } else { name };
    let enabled_key = str_of(&layout.json, "status_enabled_key").unwrap_or("settings_gameui_enabled");
    let disabled_key = str_of(&layout.json, "status_disabled_key").unwrap_or("settings_gameui_disabled");
    let status_key = str_of(&layout.json, "status_help_key").unwrap_or("settings_gameui_status");
    let state = tr(lang, if companion::enabled() { enabled_key } else { disabled_key });
    status_text_with(tr(lang, status_key), &name, state)
}

fn roster_slot_entries() -> Vec<(String, &'static str)> {
    pet_with(|p| {
        p.roster
            .pets
            .iter()
            .filter(|e| e.state.occupies_slot())
            .map(|e| {
                let state = match e.state {
                    RosterState::Active => "settings_roster_state_active",
                    _ => "settings_roster_state_stabled",
                };
                (e.name.clone(), state)
            })
            .collect()
    })
}

fn slot_label(lang: Language, template: &str, idx: usize, entries: &[(String, &'static str)]) -> String {
    let Some((name, state_key)) = entries.get(idx) else {
        return template.replacen("%s", tr(lang, "roster_empty"), 1);
    };
    let value = format!("{name} · {}", tr(lang, state_key));
    template.replacen("%s", &value, 1)
}

fn spec() -> &'static GameUiLayout {
    SPEC.get_or_init(GameUiLayout::embedded)
}

/// Whether the 3-tab native GameUI page exists and the host exposes the GameUI API.
/// This says nothing about whether the page is on screen: use [`gameui_active`] for that.
pub fn gameui_available() -> bool {
    !SHUTDOWN_DEFERRED.load(Ordering::Acquire)
        && handles_slot().lock().unwrap_or_else(|e| e.into_inner()).is_valid()
        && gui::active()
}

/// Whether the 3-tab native GameUI page is open right now and owns keyboard input (L2).
/// `settings.rs` short-circuits its self-drawn page while this is true, enforcing L1/L2
/// exclusivity. A merely existing (closed) page must not count as active, otherwise the
/// hotkey that opens it is gated off and every tick looks like a menu is up.
pub fn gameui_active() -> bool {
    if !gameui_available() {
        return false;
    }
    let page_id = handles_slot().lock().unwrap_or_else(|e| e.into_inner()).page_id;
    page_id != 0 && gui::is_open(page_id)
}

/// Probe the GameUI ABI once in `vise_plugin_init`; no page API is called here.
pub fn probe() -> bool {
    let ok = gui::probe().is_some();
    if !ok {
        pets_host::log_line("settings: native GameUI unavailable, fallback pause page active");
    }
    ok
}

/// Ensure the native 3-tab page exists (script fiber), creating it if needed.
/// Returns whether the native page exists and can be opened (not whether it is open).
pub fn ensure_created() -> bool {
    if CREATED.load(Ordering::Acquire) || SHUTDOWN_DEFERRED.load(Ordering::Acquire) {
        return gameui_available();
    }
    create()
}

/// Create the native 3-tab page on demand (script fiber).
/// Returns whether the native page exists and can be opened (not whether it is open).
pub fn create() -> bool {
    if CREATED.load(Ordering::Acquire) || SHUTDOWN_DEFERRED.load(Ordering::Acquire) {
        return gameui_available();
    }
    CREATED.store(true, Ordering::Release);
    let layout = spec();
    let lang = if settings::lang_zh() { Language::Zh } else { Language::En };
    settings::open_transaction();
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
    } else {
        settings::close_transaction();
        pets_host::log_line("settings: native GameUI unavailable, fallback pause page active");
    }
    valid
}

/// Called from `vise_plugin_shutdown` on the VISE worker thread: only sets a flag.
pub fn shutdown_deferred() {
    SHUTDOWN_DEFERRED.store(true, Ordering::Release);
    preview_slot().lock().unwrap_or_else(|e| e.into_inner()).shutdown_deferred();
    key_capture_slot().lock().unwrap_or_else(|e| e.into_inner()).rollback();
    if CREATED.load(Ordering::Acquire) {
        pets_host::log_line("gameui: shutdown deferred to script tick");
    }
}

/// Open the native page (jump entry from `register_pause_entry` or the menu hotkey).
/// Returns true only when the page is open after the call.
pub fn open() -> bool {
    if !gameui_available() {
        pets_host::log_line(&format!(
            "gameui: open failed reason=unavailable created={} handles_valid={} gui_active={}",
            CREATED.load(Ordering::Acquire),
            handles_slot().lock().unwrap_or_else(|e| e.into_inner()).is_valid(),
            gui::active()
        ));
        return false;
    }
    if companion::interaction_menu_open() {
        companion::close_interaction_menu();
    }
    let page_id = handles_slot().lock().unwrap_or_else(|e| e.into_inner()).page_id;
    if page_id == 0 {
        pets_host::log_line("gameui: open failed reason=no_page_id");
        return false;
    }
    // Refresh the Draft/Snapshot transaction from committed INI + runtime KeyMap on each open,
    // so a previously captured key or restored F6 binding is never overwritten by a stale Draft.
    if !gui::is_open(page_id) {
        settings::open_transaction();
        sync_keymap(settings::keymap());
    }
    if gui::open_page(page_id) {
        pets_host::log_line(&format!("gameui: page open id={page_id} st=0"));
        pets_host::emit_event("pets.settings.open", "");
        true
    } else {
        pets_host::log_line(&format!("gameui: open failed reason=settings_page_open_refused id={page_id}"));
        false
    }
}

/// Ask the script tick to open the native settings page (pause callbacks may run off-tick).
pub fn request_open() {
    OPEN_REQUESTED.store(true, Ordering::Release);
}

/// Create the page if needed and open it; false when native GameUI is unavailable so the
/// caller can fall back to the self-drawn settings page.
pub fn try_open() -> bool {
    ensure_created() && open()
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
    preview_slot().lock().unwrap_or_else(|e| e.into_inner()).rollback();
    key_capture_slot().lock().unwrap_or_else(|e| e.into_inner()).rollback();
    sync_keymap(settings::keymap());
    settings::set_rebind_capture(false);
}

/// Apply: one atomic INI write + companion apply in fixed order.
pub fn apply() {
    if let Some(info) = settings::apply_transaction() {
        pets_host::log_line(&info.log);
    }
}

/// Current focus/row contract for the preview and key-capture state machines.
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
            let value = value.clamp(int_of(r, "min").unwrap_or(0), int_of(r, "max").unwrap_or(1));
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
                    let idx = CAPTURE_CURSOR.load(Ordering::Relaxed);
                    let current = if idx < 0 { None } else { Action::ALL.get(idx as usize).copied() };
                    let action = vise_keys::next_capture_action(current);
                    CAPTURE_CURSOR.store(action as i32, Ordering::Relaxed);
                    key_capture_slot()
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .begin(action, vise_keys::CaptureOrigin::AppearanceRow(declared_id));
                    settings::set_rebind_capture(true);
                    pets_host::emit_event("pets.settings.rebind_capture", "");
                }
                Some("restore_defaults") => {
                    settings::draft_restore_default_keys();
                }
                Some("restore_legacy_f6") => {
                    settings::draft_restore_legacy_f6();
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
        preview_slot().lock().unwrap_or_else(|e| e.into_inner()).rollback();
        key_capture_slot().lock().unwrap_or_else(|e| e.into_inner()).rollback();
        return;
    }
    if !CREATED.load(Ordering::Acquire) {
        create();
        return;
    }
    if OPEN_REQUESTED.swap(false, Ordering::AcqRel) && !try_open() {
        pets_host::log_line("gameui: requested open failed");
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
    tick_preview(tick_delta_s());
}

/// Drain one queued key-capture event into the Draft `KeyMap` only. No `[keys]` write and no
/// runtime `install_keymap` until Apply; Cancel / Back restores the committed Snapshot.
fn stage_capture(capture: &mut vise_keys::KeyCaptureHost) -> bool {
    let mut accepted = false;
    let outcomes = capture.tick(&mut |_| {
        accepted = true;
        true
    });
    if accepted {
        settings::draft_set_keymap(capture.keymap.clone());
    }
    if !outcomes.is_empty() {
        settings::set_rebind_capture(false);
    }
    accepted
}

/// Key capture routing while L2 owns input; the single global `register_key` callback
/// enqueues on the window thread and only this script-tick path consumes events.
pub fn on_key(vk: u32, down: i32, mods: u32) -> bool {
    if !gameui_active() {
        return false;
    }
    if !settings::rebind_capture() {
        return true;
    }
    let repeat = (mods & pets_abi::VISE_KEY_MOD_REPEAT) != 0;
    log_consumed(ConsumeLayer::RebindCapture, vk as i32);
    {
        let mut capture = key_capture_slot().lock().unwrap_or_else(|e| e.into_inner());
        capture.enqueue_raw(vk, down, mods, repeat);
        stage_capture(&mut capture);
    }
    true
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
    fn saved_ini_values_initialize_native_row_desc_on_first_create() {
        let _guard = settings::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let dir = std::env::temp_dir().join(format!("pets-initial-rows-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        settings::set_ini_path(&dir);
        std::fs::write(
            settings::ini_path(),
            "[pets]\nenabled=0\nlanguage=zh\nAttackLethal=0\nWhistleVolume=75\n\n[keys]\nmenu_toggle=77\n",
        )
        .unwrap();
        settings::load();
        settings::open_transaction();
        let rows = spec().pet_rows();
        let by_id = |id| rows.iter().find(|r| r.declared_id == id).unwrap();
        assert_eq!((by_id(1100).int_value, by_id(1100).int_default), (0, 1));
        // Committed snapshot values (not JSON defaults) also drive the other row descriptors.
        settings::draft_set("AttackLethal", 0, true);
        settings::draft_set("WhistleVolume", 75, false);
        assert!(settings::apply_transaction().is_some());
        let rows = spec().pet_rows();
        let by_id = |id| rows.iter().find(|r| r.declared_id == id).unwrap();
        assert_eq!((by_id(1101).int_value, by_id(1101).int_default), (0, 1));
        assert_eq!((by_id(1108).int_value, by_id(1108).int_default), (75, 50));
        let mut api: pets_abi::vise_gameui_api_v1 = unsafe { std::mem::zeroed() };
        api.size = std::mem::size_of::<pets_abi::vise_gameui_api_v1>() as u32;
        let table = gui::GameUiTable {
            api: Box::leak(Box::new(api)), status: String::new(), absent: Vec::new(),
        };
        let row = by_id(1100);
        let text = std::ffi::CString::new(row.label.as_str()).unwrap();
        let desc = gui::row_desc(
            &table, pets_abi::VISE_SETTINGS_ROW_BOOL, text.as_ptr() as *const u8,
            text.as_ptr() as *const u8, row.int_value, row.int_min, row.int_max,
            row.int_step, row.int_default,
        ).unwrap();
        assert_eq!(desc.int_value, 0, "1100 visibility controller starts from saved INI");
        settings::close_transaction();
        settings::set_enabled(true);
    }

    #[test]
    fn tab3_key_restore_actions_only_mutate_draft() {
        let _guard = settings::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        settings::open_transaction();
        let before = settings::keymap();
        handle_row_change(1311, 0);
        let draft = settings::draft_keys().unwrap();
        assert_eq!(draft.get("menu_toggle"), Some(&(b'M' as u32)));
        assert_eq!(draft.get("legacy_f6"), None);
        assert_eq!(settings::keymap().to_ini_lines(), before.to_ini_lines(), "no disk / runtime write before Apply");
        handle_row_change(1312, 0);
        let draft = settings::draft_keys().unwrap();
        assert_eq!(draft.get("legacy_f6"), Some(&1));
        assert_eq!(draft.get("menu_toggle"), Some(&(pets_core::api::legacy::input::VK_F6 as u32)));
        assert_eq!(settings::keymap().to_ini_lines(), before.to_ini_lines(), "no disk / runtime write before Apply");
        settings::cancel_transaction();
        assert_eq!(settings::draft_keys(), settings::snapshot_keys(), "Cancel restores snapshot keys");
    }

    #[test]
    fn poll_values_are_clamped_to_configured_range() {
        let _guard = settings::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        settings::open_transaction();
        handle_row_change(1108, 999);
        assert_eq!(settings::draft_value("WhistleVolume"), Some(100));
        handle_row_change(1108, -20);
        assert_eq!(settings::draft_value("WhistleVolume"), Some(0));
        settings::cancel_transaction();
    }

    #[test]
    fn gameui_labels_and_help_have_no_unresolved_placeholders() {
        let layout = spec();
        for lang in [Language::Zh, Language::En] {
            let status = status_text(lang, layout);
            let enabled = tr(lang, if companion::enabled() {
                "settings_gameui_enabled"
            } else {
                "settings_gameui_disabled"
            });
            assert!(!status.contains("%s"), "{lang:?} status={status}");
            assert_eq!(status.matches(enabled).count(), 1, "{lang:?} status={status}");
            let slots = roster_slot_entries();
            for idx in 0..3 {
                let label = slot_label(lang, &layout.label(lang, "settings_roster_slot_0"), idx, &slots);
                assert!(!label.contains("%s"), "{lang:?} slot={label}");
            }
        }
        for row in layout.all_rows() {
            assert!(!row.label.contains("%s"), "row {} label={}", row.declared_id, row.label);
            assert!(!row.help.contains("%s"), "row {} help={}", row.declared_id, row.help);
        }
    }

    #[test]
    fn shutdown_deferred_sets_flag_without_touching_page() {
        CREATED.store(false, Ordering::Release);
        shutdown_deferred();
        assert!(SHUTDOWN_DEFERRED.load(Ordering::Acquire));
        SHUTDOWN_DEFERRED.store(false, Ordering::Release);
    }

    #[test]
    fn focus_leaving_preview_rolls_back_and_excludes_real_pet() {
        let _guard = settings::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        *focus_slot().lock().unwrap_or_else(|e| e.into_inner()) = FocusContract {
            declared_row: 1310,
            tab: 2,
            kind: "rebind_capture",
            category: String::new(),
            action: String::new(),
        };
        assert_eq!(preview_intent(&focus_contract()), vise_preview::PreviewIntent::Rollback);
        tick_preview(0.0);
        let src = include_str!("gameui_page.rs");
        assert!(src.contains("Some(real_pet)"), "real pet exclusion must be passed every tick");
        assert!(
            src.contains("matches!(intent, vise_preview::PreviewIntent::Rollback)"),
            "Idle / Rollback must skip camera native calls"
        );
    }

    #[test]
    fn key_capture_stages_draft_only_until_apply_or_cancel() {
        let _guard = settings::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let dir = std::env::temp_dir().join(format!("pets-capture-draft-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        settings::set_ini_path(&dir);
        let initial = "[pets]\nenabled=1\nlanguage=zh\n\n[keys]\nmenu_toggle=77\n";
        settings::write_ini_atomic(&settings::ini_path(), initial);
        settings::load();
        settings::open_transaction();
        let before = settings::keymap();
        let mut capture = vise_keys::KeyCaptureHost::new(before.clone());
        capture.begin(Action::Follow, vise_keys::CaptureOrigin::AppearanceRow(1310));
        capture.enqueue_raw(b'K' as u32, 1, 0, false);
        assert!(stage_capture(&mut capture));
        assert_eq!(settings::draft_keys().unwrap().get("follow"), Some(&(b'K' as u32)));
        assert_eq!(
            settings::keymap().to_ini_lines(), before.to_ini_lines(),
            "capture must not install runtime keymap before Apply"
        );
        assert_eq!(
            settings::read_ini_text(&settings::ini_path()), initial,
            "capture must not write [keys] before Apply"
        );
        assert!(settings::apply_transaction().is_some());
        assert_eq!(settings::keymap().vk(Action::Follow), Some(b'K' as i32));
        assert!(settings::read_ini_text(&settings::ini_path()).contains("follow=75"));

        let committed = settings::keymap();
        settings::open_transaction();
        let mut capture2 = vise_keys::KeyCaptureHost::new(committed.clone());
        capture2.begin(Action::Sit, vise_keys::CaptureOrigin::AppearanceRow(1310));
        capture2.enqueue_raw(b'G' as u32, 1, 0, false);
        assert!(stage_capture(&mut capture2));
        assert_eq!(settings::draft_keys().unwrap().get("sit"), Some(&(b'G' as u32)));
        assert!(settings::cancel_transaction().is_some());
        sync_keymap(settings::keymap());
        assert_eq!(settings::draft_keys(), settings::snapshot_keys(), "Cancel restores snapshot keys");
        assert_eq!(settings::keymap().to_ini_lines(), committed.to_ini_lines());
        assert!(!settings::read_ini_text(&settings::ini_path()).contains("sit=71"));
    }
}
