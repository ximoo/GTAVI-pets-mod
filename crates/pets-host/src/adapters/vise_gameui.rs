//! VISE GameUI host adapter (DESIGN-COMPANION §3.3; DESIGN-0.2 §4.2).
//!
//! Obtains `vise_gameui_api_v1` through the public
//! `GetProcAddress(GetModuleHandleW("vise_core.dll"), "vise_core_get_gameui_api")`
//! entry point, then gates every late field individually with `pets_abi::has_field!`
//! (offset_of! + size_of_val). No table size is hardcoded and no absent field is called.
//! Creates / destroys / polls the 3-tab native Settings page on the script tick thread only.

use std::ffi::CString;
use std::sync::{Mutex, OnceLock};

use pets_abi::{
    gated_field_present, missing_gated_fields, vise_gameui_api_v1,
    vise_gameui_settings_row_desc_v1, VISE_GAMEUI_API_VERSION, VISE_OK,
    VISE_SETTINGS_ROW_ACTION, VISE_SETTINGS_ROW_BOOL, VISE_SETTINGS_ROW_INT,
};

use crate::{log_line, win};

/// Aligned local receive buffer for `vise_core_get_gameui_api(out_api, api_size)`.
#[repr(C, align(16))]
struct AlignedApi {
    bytes: [u8; std::mem::size_of::<vise_gameui_api_v1>()],
}

impl AlignedApi {
    fn new() -> Self {
        Self { bytes: [0u8; std::mem::size_of::<vise_gameui_api_v1>()] }
    }

    fn as_api(&self) -> &vise_gameui_api_v1 {
        // SAFETY: `bytes` is 16-byte aligned and the host filled at least `size` bytes;
        // the returned reference lives as long as the `'static` buffer holding it.
        unsafe { &*(self.bytes.as_ptr() as *const vise_gameui_api_v1) }
    }

    fn as_api_mut(&mut self) -> &mut vise_gameui_api_v1 {
        // SAFETY: `bytes` is 16-byte aligned and has `sizeof(vise_gameui_api_v1)` bytes.
        unsafe { &mut *(self.bytes.as_mut_ptr() as *mut vise_gameui_api_v1) }
    }
}

/// Cached, host-verified GameUI API status and per-field gate.
// SAFETY: the host GameUI table and its `ctx` are immutable for the plugin lifetime; all
// calls into the table are made on the script tick thread.
unsafe impl Sync for GameUiTable {}

pub struct GameUiTable {
    pub api: &'static vise_gameui_api_v1,
    pub status: String,
    pub absent: Vec<&'static str>,
}

impl GameUiTable {
    pub fn present(&self, name: &str) -> bool {
        !self.absent.contains(&name)
    }

    pub fn log_absent_fields(&self) {
        for name in &self.absent {
            log_absent_once(*name);
        }
    }

    pub fn probe_line(&self, ret: i32) -> String {
        format!(
            "gameui: probe ret={ret} size={} version={} available={} status={}",
            self.api.size, self.api.version, self.api.available, self.status
        )
    }
}

static TABLE: OnceLock<Option<&'static GameUiTable>> = OnceLock::new();

/// Emit `gameui: field absent <name>` at most once per field, even on a narrow table that
/// is polled every tick.
fn log_absent_once(name: &'static str) {
    static LOGGED: OnceLock<Mutex<std::collections::HashSet<&'static str>>> = OnceLock::new();
    let set = LOGGED.get_or_init(|| Mutex::new(std::collections::HashSet::new()));
    if set.lock().unwrap_or_else(|e| e.into_inner()).insert(name) {
        log_line(&format!("gameui: field absent {name}"));
    }
}

/// Pure validation of a filled GameUI table: version, availability and status text.
pub fn validate_table(api: &vise_gameui_api_v1) -> Result<String, String> {
    if api.version != VISE_GAMEUI_API_VERSION {
        return Err(format!("gameui: version mismatch {}", api.version));
    }
    if api.available == 0 {
        return Err("gameui: no verified surface".to_string());
    }
    let mut status = String::new();
    if pets_abi::has_field!(api, status) {
        if let Some(status_fn) = api.status {
            let mut ptr: *const u8 = std::ptr::null();
            // SAFETY: `api.ctx` is owned by the host and `ptr` is a valid out-parameter.
            let st = unsafe { status_fn(api.ctx, &mut ptr) };
            if st == VISE_OK && !ptr.is_null() {
                // SAFETY: the host documents `status` text as valid for the life of the table.
                status = unsafe { std::ffi::CStr::from_ptr(ptr as *const std::ffi::c_char) }
                    .to_string_lossy()
                    .into_owned();
            }
        }
    }
    Ok(status)
}

fn build_table(buf: &'static AlignedApi) -> Option<&'static GameUiTable> {
    let api = buf.as_api();
    let status = validate_table(api).ok()?;
    let absent = missing_gated_fields(api);
    let table = Box::leak(Box::new(GameUiTable { api, status, absent }));
    Some(table)
}

/// Probe `vise_core.dll` once during `vise_plugin_init`. Caches only the table pointer and
/// status text; creating / destroying pages is deferred to the script tick thread.
pub fn probe() -> Option<&'static GameUiTable> {
    TABLE
        .get_or_init(|| {
            let module_name = win::wide("vise_core.dll");
            let proc_name = b"vise_core_get_gameui_api\0";
            // SAFETY: kernel32 module / proc queries on static NUL-terminated names.
            let (module, proc) = unsafe {
                let module = win::GetModuleHandleW(module_name.as_ptr());
                let proc = if module.is_null() {
                    std::ptr::null()
                } else {
                    win::GetProcAddress(module, proc_name.as_ptr())
                };
                (module, proc)
            };
            if module.is_null() || proc.is_null() {
                log_line("gameui: probe ret=0 size=0 version=0 available=0 status=vise_core_get_gameui_api missing");
                return None;
            }
            let mut buf = Box::new(AlignedApi::new());
            buf.as_api_mut().size = std::mem::size_of::<vise_gameui_api_v1>() as u32;
            let out = Box::leak(buf);
            type GetApiFn = unsafe extern "system" fn(*mut std::ffi::c_void, u32) -> i32;
            // SAFETY: `vise_core_get_gameui_api` writes into our 16-byte-aligned buffer of
            // `sizeof(vise_gameui_api_v1)` bytes and `api_size` matches that buffer length.
            let ret = unsafe {
                let f: GetApiFn = std::mem::transmute(proc);
                f(out.bytes.as_mut_ptr() as *mut std::ffi::c_void, out.bytes.len() as u32)
            };
            let table = if ret == 1 { build_table(out) } else { None };
            if let Some(t) = table {
                log_line(&t.probe_line(ret));
                t.log_absent_fields();
            } else {
                let api = out.as_api();
                log_line(&format!(
                    "gameui: probe ret={ret} size={} version={} available={} status=unavailable",
                    api.size, api.version, api.available
                ));
                for name in missing_gated_fields(api) {
                    log_absent_once(name);
                }
            }
            table
        });
    TABLE.get().copied().flatten()
}

/// Cached GameUI availability after `probe()`.
pub fn active() -> bool {
    TABLE.get().and_then(|t| t.as_ref()).is_some()
}

/// One native row created by `settings_page_row_add`.
#[derive(Clone, Debug)]
pub struct NativeRow {
    pub declared_id: u32,
    pub native_id: u32,
    pub tab: usize,
}

/// All host handles for the 3-tab native Settings page.
#[derive(Clone, Debug, Default)]
pub struct PageHandles {
    pub page_id: u32,
    pub tabs: Vec<u32>,
    pub sections: Vec<u32>,
    pub rows: Vec<NativeRow>,
    pub pause_row: u32,
}

impl PageHandles {
    pub fn is_valid(&self) -> bool {
        self.page_id != 0 && self.tabs.len() == 3 && self.sections.len() == 3
    }

    pub fn declared_id(&self, native_id: u32) -> Option<u32> {
        self.rows.iter().find(|r| r.native_id == native_id).map(|r| r.declared_id)
    }

    pub fn native_id(&self, declared_id: u32) -> Option<u32> {
        self.rows.iter().find(|r| r.declared_id == declared_id).map(|r| r.native_id)
    }
}

fn cstr(s: &str) -> Option<CString> {
    CString::new(s).ok()
}

/// Row descriptor builder: every field required by the row is size-gated first.
pub fn row_desc(
    table: &GameUiTable,
    kind: u32,
    label: *const u8,
    help: *const u8,
    int_value: i32,
    int_min: i32,
    int_max: i32,
    int_step: i32,
    int_default: i32,
) -> Option<vise_gameui_settings_row_desc_v1> {
    if !table.present("settings_page_row_add") {
        return None;
    }
    Some(vise_gameui_settings_row_desc_v1 {
        size: std::mem::size_of::<vise_gameui_settings_row_desc_v1>() as u32,
        kind,
        label,
        help,
        int_value,
        int_min,
        int_max,
        int_step,
        int_default,
        float_value: 0.0,
        float_min: 0.0,
        float_max: 0.0,
        float_step: 0.0,
        float_default: 0.0,
        options: std::ptr::null(),
        option_count: 0,
        flags: 0,
    })
}

/// Call a gated GameUI function pointer; returns `false` without calling when absent.
macro_rules! gated_call {
    ($table:expr, $field:ident, $call:expr) => {{
        if !pets_abi::has_field!($table.api, $field) {
            log_absent_once(stringify!($field));
            false
        } else {
            match $table.api.$field {
                Some(f) => $call(f) == VISE_OK,
                None => {
                    log_absent_once(stringify!($field));
                    false
                }
            }
        }
    }};
}

/// Build the 3-tab native Settings page on the script tick thread.
/// Labels come from `i18n.rs` `settings_*` keys; row ids / ranges come from `config/ui_layout.json`.
pub fn create_page(title: &str, tab_labels: &[&str; 3], section_labels: &[&str; 3], rows: &[PageRowSpec], zh: bool) -> PageHandles {
    let _ = zh;
    let mut out = PageHandles::default();
    let Some(table) = TABLE.get().and_then(|t| t.as_ref()) else {
        log_line("gameui: page create skipped (GameUI unavailable)");
        return out;
    };
    let title_c = match cstr(title) { Some(v) => v, None => return out };
    let mut page_id = 0u32;
    let ok = gated_call!(table, settings_page_create, |f: unsafe extern "system" fn(*mut std::ffi::c_void, *const u8, *mut u32) -> i32| {
        // SAFETY: script tick; `title_c` lives for the synchronous call.
        unsafe { f(table.api.ctx, title_c.as_ptr() as *const u8, &mut page_id) }
    });
    if !ok || page_id == 0 {
        log_line("gameui: page create failed");
        return out;
    }
    out.page_id = page_id;
    for idx in 0..3 {
        let label = match cstr(tab_labels[idx]) { Some(v) => v, None => return out };
        let mut tab_id = 0u32;
        let ok = gated_call!(table, settings_page_tab_add, |f: unsafe extern "system" fn(*mut std::ffi::c_void, u32, *const u8, *mut u32) -> i32| {
            // SAFETY: script tick; live `label` and `page_id` from create above.
            unsafe { f(table.api.ctx, page_id, label.as_ptr() as *const u8, &mut tab_id) }
        });
        if !ok || tab_id == 0 {
            log_line(&format!("gameui: tab add failed index={idx}"));
            continue;
        }
        out.tabs.push(tab_id);
        let sec_label = match cstr(section_labels[idx]) { Some(v) => v, None => return out };
        let mut sec_id = 0u32;
        let ok = gated_call!(table, settings_page_section_add, |f: unsafe extern "system" fn(*mut std::ffi::c_void, u32, *const u8, *mut u32) -> i32| {
            // SAFETY: script tick; live `sec_label` and `tab_id`.
            unsafe { f(table.api.ctx, tab_id, sec_label.as_ptr() as *const u8, &mut sec_id) }
        });
        if !ok || sec_id == 0 {
            log_line(&format!("gameui: section add failed tab={tab_id}"));
            continue;
        }
        out.sections.push(sec_id);
    }
    if out.tabs.len() != 3 || out.sections.len() != 3 {
        return out;
    }
    for spec in rows {
        if spec.required_fields.iter().any(|f| !table.present(f)) {
            for f in spec.required_fields {
                if !table.present(f) {
                    log_absent_once(*f);
                }
            }
            continue;
        }
        let kind = match spec.kind.as_str() {
            "bool" => VISE_SETTINGS_ROW_BOOL,
            "int" => VISE_SETTINGS_ROW_INT,
            _ => VISE_SETTINGS_ROW_ACTION,
        };
        let (label, help) = match (cstr(&spec.label), cstr(&spec.help)) {
            (Some(l), Some(h)) => (l, h),
            _ => continue,
        };
        let desc = match row_desc(
            table, kind, label.as_ptr() as *const u8, help.as_ptr() as *const u8,
            spec.int_value, spec.int_min, spec.int_max, spec.int_step, spec.int_default,
        ) {
            Some(d) => d,
            None => continue,
        };
        let section_id = out.sections[spec.tab];
        let mut native_id = 0u32;
        let ok = gated_call!(table, settings_page_row_add, |f: unsafe extern "system" fn(*mut std::ffi::c_void, u32, *const std::ffi::c_void, *mut u32) -> i32| {
            // SAFETY: script tick; `desc`, `label`, `help` stay alive across the synchronous call.
            unsafe { f(table.api.ctx, section_id, &desc as *const _ as *const std::ffi::c_void, &mut native_id) }
        });
        if ok && native_id != 0 {
            out.rows.push(NativeRow { declared_id: spec.declared_id, native_id, tab: spec.tab });
            log_line(&format!(
                "gameui: row add id={} kind={} label={} init={}",
                spec.declared_id, kind, spec.label, spec.int_value
            ));
        }
    }
    if let Some(controller) = out.native_id(1100) {
        if let Some(dependent) = out.native_id(1108) {
            set_visible_when(dependent, controller, 1, 1);
        }
    }
    out
}

/// One row declaration consumed by `create_page`.
#[derive(Clone, Debug)]
pub struct PageRowSpec {
    pub declared_id: u32,
    pub tab: usize,
    pub kind: String,
    pub label: String,
    pub help: String,
    pub ini: String,
    pub int_value: i32,
    pub int_min: i32,
    pub int_max: i32,
    pub int_step: i32,
    pub int_default: i32,
    pub required_fields: &'static [&'static str],
}

/// Destroy the native Settings page; must run on the script tick thread.
pub fn destroy_page(handles: &mut PageHandles) {
    let Some(table) = TABLE.get().and_then(|t| t.as_ref()) else { return };
    if handles.pause_row != 0 {
        pause_row_remove(handles.pause_row);
        handles.pause_row = 0;
    }
    let page_id = std::mem::take(&mut handles.page_id);
    if page_id == 0 {
        return;
    }
    gated_call!(table, settings_page_destroy, |f: unsafe extern "system" fn(*mut std::ffi::c_void, u32) -> i32| {
        // SAFETY: script tick, live `page_id`.
        unsafe { f(table.api.ctx, page_id) }
    });
    handles.tabs.clear();
    handles.sections.clear();
    handles.rows.clear();
    log_line("gameui: page destroyed st=0");
}

pub fn pause_row_add(label: &str) -> Option<u32> {
    let table = TABLE.get().and_then(|t| t.as_ref())?;
    let label_c = cstr(label)?;
    let mut id = 0u32;
    let ok = gated_call!(table, pause_row_add, |f: unsafe extern "system" fn(*mut std::ffi::c_void, *const u8, *mut u32) -> i32| {
        // SAFETY: script tick; live `label_c`.
        unsafe { f(table.api.ctx, label_c.as_ptr() as *const u8, &mut id) }
    });
    (ok && id != 0).then_some(id)
}

pub fn pause_row_remove(id: u32) {
    if id == 0 { return; }
    if let Some(table) = TABLE.get().and_then(|t| t.as_ref()) {
        gated_call!(table, pause_row_remove, |f: unsafe extern "system" fn(*mut std::ffi::c_void, u32) -> i32| {
            // SAFETY: `id` came from `pause_row_add`.
            unsafe { f(table.api.ctx, id) }
        });
    }
}

pub fn open_page(page_id: u32) -> bool {
    let Some(table) = TABLE.get().and_then(|t| t.as_ref()) else { return false };
    gated_call!(table, settings_page_open, |f: unsafe extern "system" fn(*mut std::ffi::c_void, u32) -> i32| {
        // SAFETY: script tick; live `page_id`.
        unsafe { f(table.api.ctx, page_id) }
    })
}

pub fn is_open(page_id: u32) -> bool {
    let Some(table) = TABLE.get().and_then(|t| t.as_ref()) else { return false };
    if !pets_abi::has_field!(table.api, settings_page_is_open) {
        log_absent_once("settings_page_is_open");
        return false;
    }
    let Some(f) = table.api.settings_page_is_open else { return false };
    let mut open = 0i32;
    // SAFETY: script tick; out-scalar `open`.
    let st = unsafe { f(table.api.ctx, page_id, &mut open) };
    st == VISE_OK && open != 0
}

pub fn focused_row(page_id: u32) -> Option<u32> {
    let table = TABLE.get().and_then(|t| t.as_ref())?;
    if !pets_abi::has_field!(table.api, settings_page_get_focused_row) {
        log_absent_once("settings_page_get_focused_row");
        return None;
    }
    let f = table.api.settings_page_get_focused_row?;
    let mut row = 0u32;
    // SAFETY: script tick; out-scalar `row`.
    let st = unsafe { f(table.api.ctx, page_id, &mut row) };
    (st == VISE_OK && row != 0).then_some(row)
}

pub fn select_tab(page_id: u32, tab_id: u32) -> bool {
    let Some(table) = TABLE.get().and_then(|t| t.as_ref()) else { return false };
    gated_call!(table, settings_page_select_tab, |f: unsafe extern "system" fn(*mut std::ffi::c_void, u32, u32) -> i32| {
        // SAFETY: script tick; live handles.
        unsafe { f(table.api.ctx, page_id, tab_id) }
    })
}

pub fn poll_row(native_id: u32) -> Option<(i32, f32, bool)> {
    let table = TABLE.get().and_then(|t| t.as_ref())?;
    if !pets_abi::has_field!(table.api, settings_page_row_poll) {
        log_absent_once("settings_page_row_poll");
        return None;
    }
    let f = table.api.settings_page_row_poll?;
    let mut int_value = 0i32;
    let mut float_value = 0.0f32;
    let mut changed = 0i32;
    // SAFETY: script tick; three out-scalars on the stack.
    let st = unsafe { f(table.api.ctx, native_id, &mut int_value, &mut float_value, &mut changed) };
    (st == VISE_OK).then_some((int_value, float_value, changed != 0))
}

pub fn set_help(native_id: u32, help: &str) -> bool {
    let Some(table) = TABLE.get().and_then(|t| t.as_ref()) else { return false };
    let help_c = match cstr(help) { Some(v) => v, None => return false };
    gated_call!(table, settings_page_row_set_help, |f: unsafe extern "system" fn(*mut std::ffi::c_void, u32, *const u8) -> i32| {
        // SAFETY: script tick; live `help_c`.
        unsafe { f(table.api.ctx, native_id, help_c.as_ptr() as *const u8) }
    })
}

pub fn set_int(native_id: u32, value: i32) -> bool {
    let Some(table) = TABLE.get().and_then(|t| t.as_ref()) else { return false };
    gated_call!(table, settings_page_row_set_int, |f: unsafe extern "system" fn(*mut std::ffi::c_void, u32, i32) -> i32| {
        // SAFETY: script tick; live row id.
        unsafe { f(table.api.ctx, native_id, value) }
    })
}

pub fn set_visible_when(row_id: u32, controller_id: u32, min: i32, max: i32) -> bool {
    let Some(table) = TABLE.get().and_then(|t| t.as_ref()) else { return false };
    gated_call!(table, settings_page_row_set_visible_when, |f: unsafe extern "system" fn(*mut std::ffi::c_void, u32, u32, i32, i32) -> i32| {
        // SAFETY: script tick; live row ids.
        unsafe { f(table.api.ctx, row_id, controller_id, min, max) }
    })
}

pub fn text_key(text: &str) -> Option<u32> {
    let table = TABLE.get().and_then(|t| t.as_ref())?;
    if !pets_abi::has_field!(table.api, text_key) {
        log_absent_once("text_key");
        return None;
    }
    let f = table.api.text_key?;
    let text_c = cstr(text)?;
    let mut hash = 0u32;
    // SAFETY: script tick; live `text_c` and out-scalar.
    let st = unsafe { f(table.api.ctx, text_c.as_ptr() as *const u8, &mut hash) };
    (st == VISE_OK && hash != 0).then_some(hash)
}

pub fn text_set(hash: u32, text: &str) -> bool {
    let Some(table) = TABLE.get().and_then(|t| t.as_ref()) else { return false };
    let text_c = match cstr(text) { Some(v) => v, None => return false };
    gated_call!(table, text_set, |f: unsafe extern "system" fn(*mut std::ffi::c_void, u32, *const u8) -> i32| {
        // SAFETY: script tick; live `text_c`.
        unsafe { f(table.api.ctx, hash, text_c.as_ptr() as *const u8) }
    })
}

/// Prepare a default page-row declaration for tests and callers.
pub fn page_row(
    declared_id: u32,
    tab: usize,
    kind: &str,
    label: String,
    help: String,
) -> PageRowSpec {
    PageRowSpec {
        declared_id,
        tab,
        kind: kind.to_string(),
        label,
        help,
        ini: String::new(),
        int_value: 0,
        int_min: 0,
        int_max: 1,
        int_step: 1,
        int_default: 0,
        required_fields: &[],
    }
}

/// Host-side per-field gate check used by tests (mirrors `pets_abi::gated_field_present`).
pub fn field_present(api: &vise_gameui_api_v1, name: &str) -> bool {
    gated_field_present(api, name)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn zeroed_api() -> vise_gameui_api_v1 {
        // SAFETY: all fields of `vise_gameui_api_v1` accept an all-zero bit pattern.
        unsafe { std::mem::zeroed() }
    }

    #[test]
    fn validate_table_checks_version_and_availability_via_size_gate() {
        let mut api = zeroed_api();
        api.size = std::mem::size_of::<vise_gameui_api_v1>() as u32;
        assert!(validate_table(&api).is_err(), "available=0 must be rejected");
        api.version = VISE_GAMEUI_API_VERSION;
        api.available = 1;
        assert_eq!(validate_table(&api), Ok(String::new()));
        api.version += 1;
        assert!(validate_table(&api).is_err(), "wrong version must be rejected");
    }

    #[test]
    fn short_table_reports_absent_fields_and_never_calls_them() {
        let mut api = zeroed_api();
        let end = std::mem::offset_of!(vise_gameui_api_v1, status)
            + std::mem::size_of_val(&api.status);
        api.size = end as u32;
        api.version = VISE_GAMEUI_API_VERSION;
        api.available = 1;
        assert_eq!(validate_table(&api), Ok(String::new()), "status field present");
        assert!(!field_present(&api, "settings_page_create"));
        assert!(!field_present(&api, "settings_page_get_focused_row"));
        assert!(!field_present(&api, "settings_page_row_set_visible_when"));
        assert!(!field_present(&api, "text_set"));
        assert!(!field_present(&api, "text_key"));
        assert_eq!(missing_gated_fields(&api).len(), pets_abi::GAMEUI_REQUIRED_FIELDS.len() - 1);
    }

    #[test]
    fn full_table_has_every_gated_field() {
        let mut api = zeroed_api();
        api.size = std::mem::size_of::<vise_gameui_api_v1>() as u32;
        assert!(missing_gated_fields(&api).is_empty());
        assert!(pets_abi::has_field!(api, settings_page_select_tab));
        assert!(field_present(&api, "text_set"));
    }

    #[test]
    fn native_row_id_mapping_roundtrips() {
        let h = PageHandles {
            page_id: 7,
            tabs: vec![1, 2, 3],
            sections: vec![4, 5, 6],
            rows: vec![
                NativeRow { declared_id: 1100, native_id: 42, tab: 0 },
                NativeRow { declared_id: 1300, native_id: 99, tab: 2 },
            ],
            pause_row: 0,
        };
        assert!(h.is_valid());
        assert_eq!(h.declared_id(42), Some(1100));
        assert_eq!(h.native_id(1300), Some(99));
        assert_eq!(h.native_id(9999), None);
    }

    #[test]
    fn row_desc_carries_saved_initial_value() {
        let mut api = zeroed_api();
        api.size = std::mem::size_of::<vise_gameui_api_v1>() as u32;
        api.version = VISE_GAMEUI_API_VERSION;
        api.available = 1;
        let api: &'static vise_gameui_api_v1 = Box::leak(Box::new(api));
        let table = GameUiTable { api, status: String::new(), absent: Vec::new() };
        let text = cstr("Enable pet").unwrap();
        let desc = row_desc(
            &table, VISE_SETTINGS_ROW_BOOL, text.as_ptr() as *const u8,
            text.as_ptr() as *const u8, 0, 0, 1, 1, 1,
        ).expect("full table allows row_desc");
        assert_eq!(desc.int_value, 0, "saved 0 must reach row_desc, not default 1");
        assert_eq!(desc.int_default, 1);
    }

    #[test]
    fn field_absent_log_is_deduplicated() {
        let dir = std::env::temp_dir().join(format!("pets-gui-log-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        crate::open_log(&dir);
        let probe = "settings_page_row_poll_dedup_probe";
        log_absent_once(probe);
        log_absent_once(probe);
        let text = std::fs::read_to_string(dir.join("GTA-VI-PETs.log")).unwrap_or_default();
        assert_eq!(text.matches(&format!("gameui: field absent {probe}")).count(), 1);
    }

    #[test]
    fn aligned_buffer_size_is_derived_from_struct() {
        let buf = AlignedApi::new();
        assert_eq!(buf.bytes.len(), std::mem::size_of::<vise_gameui_api_v1>());
        assert_eq!(std::mem::align_of::<AlignedApi>(), 16);
    }
}
