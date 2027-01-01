//! Standalone `GTA-VI-PETs.ini` settings, `[keys]` runtime KeyMap and the VISE pause-menu
//! pet settings page.
//!
//! The 14 rows are standalone companion-pets settings;
//! as a standalone MOD they live in GTA-VI-PETs' own pause-menu entry via VISE ABI 1.5.
//! `[keys]` is the single source of truth for runtime key bindings, loaded on `load()` and
//! atomically rewritten (`tmp -> rename`) on rebind / restore defaults.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};

use pets_core::api::legacy::input::{
    Action, ConsumeLayer, KeyMap, RebindError, VK_DELETE, VK_DOWN, VK_ESCAPE, VK_INSERT, VK_LEFT,
    VK_PAD_A, VK_PAD_B, VK_PAD_DDOWN, VK_PAD_DLEFT, VK_PAD_DRIGHT, VK_PAD_DUP, VK_RETURN, VK_RIGHT,
    VK_SPACE, VK_UP,
};
use pets_core::api::legacy::settings::{
    render_ini_full, SettingsApply, SettingsCancel, SettingsSnapshot, SettingsTransaction,
};
use pets_core::api::{tr, ui_layout, Language, UiLayout};
use pets_host::draw;
use pets_host::win;

use crate::companion;

static INI: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
static ENABLED: AtomicBool = AtomicBool::new(true);
static LANG_ZH: AtomicBool = AtomicBool::new(true);
/// Selected row on the standalone pause-menu settings page (`u32::MAX` = closed).
static CURSOR: AtomicU32 = AtomicU32::new(u32::MAX);
/// Deadline for swallowing the Esc/B edge that closes the settings page, so `on_tick` cannot
/// forward it to the K9 menu right after `on_pause_command` closed the page.
static BACK_SUPPRESS_UNTIL: AtomicU64 = AtomicU64::new(0);

#[cfg(test)]
/// Process-global INI, CURSOR and PAGE_TX state; serialize tests that drive them.
pub(crate) static TEST_LOCK: Mutex<()> = Mutex::new(());

/// Runtime key map (loaded from `[keys]`). `OnceLock` + `Mutex` keeps the static initialization
/// const-safe; `pets-core` receives a clone via `set_active_keymap`.
static KEYMAP: OnceLock<Mutex<KeyMap>> = OnceLock::new();
/// Draft/Snapshot transaction for the settings page (§3.4, `features::settings`).
static PAGE_TX: Mutex<Option<SettingsTransaction>> = Mutex::new(None);
static REBIND_CAPTURE: AtomicBool = AtomicBool::new(false);
static EDITING: AtomicBool = AtomicBool::new(false);
static CAPTURED_KEY: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(0);

pub const ROW_ENABLE: i32 = 1100;

const SECTION: &str = "pets";
const KEYS_SECTION: &str = "keys";

/// Versioned UI layout / theme manifest (`config/ui_layout.json`).
fn ui() -> &'static UiLayout {
    ui_layout()
}

fn lang_enum(zh: bool) -> Language {
    if zh { Language::Zh } else { Language::En }
}

pub fn title(zh: bool) -> &'static str {
    tr(lang_enum(zh), &ui().settings.title_key)
}

pub fn now_ms() -> u64 {
    // SAFETY: plain value query.
    unsafe { win::GetTickCount64() }
}

/// Swallow one Esc/B key edge while the post-close suppression window is active.
pub fn consume_back_edge(vk: u32) -> bool {
    if vk != VK_ESCAPE as u32 && vk != VK_PAD_B as u32 {
        return false;
    }
    let until = BACK_SUPPRESS_UNTIL.load(Ordering::Relaxed);
    if until == 0 {
        return false;
    }
    if until.wrapping_sub(now_ms()) <= ui().settings.back_suppress_ms {
        BACK_SUPPRESS_UNTIL.store(0, Ordering::Relaxed);
        return true;
    }
    false
}

fn wide(s: &str) -> Vec<u16> {
    win::wide(s)
}

pub fn set_ini_path(dir: &Path) {
    let _ = INI.set(dir.join("GTA-VI-PETs.ini"));
}

fn ini() -> PathBuf {
    INI.get().cloned().unwrap_or_else(|| PathBuf::from("GTA-VI-PETs.ini"))
}

/// Path of the active `GTA-VI-PETs.ini` (read by the settings-page tests).
#[allow(dead_code)]
pub fn ini_path() -> PathBuf {
    ini()
}

/// Directory holding the plugin INI and its `GTA-VI-PETs` save subfolder.
pub fn plugins_dir() -> PathBuf {
    ini().parent().map(Path::to_path_buf).unwrap_or_default()
}

fn keymap_slot() -> &'static Mutex<KeyMap> {
    KEYMAP.get_or_init(|| Mutex::new(KeyMap::default()))
}

/// Current runtime key map.
pub fn keymap() -> KeyMap {
    keymap_slot().lock().unwrap_or_else(|e| e.into_inner()).clone()
}

pub fn rebind_capture() -> bool {
    REBIND_CAPTURE.load(Ordering::Relaxed)
}

#[allow(dead_code)] // key-capture state machine
pub fn set_rebind_capture(on: bool) {
    REBIND_CAPTURE.store(on, Ordering::Relaxed);
}

pub fn editing() -> bool {
    EDITING.load(Ordering::Relaxed)
}

#[allow(dead_code)] // rename edit state
pub fn set_editing(on: bool) {
    EDITING.store(on, Ordering::Relaxed);
}

pub fn set_captured_key(vk: i32) {
    CAPTURED_KEY.store(vk.max(0), Ordering::Relaxed);
}

#[allow(dead_code)] // Apply reads the captured key
pub fn take_captured_key() -> Option<i32> {
    let vk = CAPTURED_KEY.swap(0, Ordering::Relaxed);
    (vk > 0).then_some(vk)
}

/// Install a key map into both the settings page and `pets-core`'s active map.
fn install_keymap(km: KeyMap) {
    pets_core::api::legacy::input::set_active_keymap(km.clone());
    crate::gameui_page::sync_keymap(km.clone());
    *keymap_slot().lock().unwrap_or_else(|e| e.into_inner()) = km;
}

/// Rebind one action, rejecting reserved/conflicting keys and atomically writing `[keys]`.
#[allow(dead_code)] // tab 3 Apply
pub fn rebind(action: Action, vk: i32) -> Result<(), RebindError> {
    let mut km = keymap();
    let res = km.rebind(action, vk);
    match res {
        Ok(()) => {
            if write_keymap_atomic(&ini(), &km) {
                install_keymap(km);
                pets_host::log_line(&format!("keymap: rebound action={} vk={}", action.as_str(), vk));
            } else {
                pets_host::log_line(&format!("keymap: persist: write failed file={}", ini().display()));
                return Err(RebindError::Invalid);
            }
        }
        Err(e) => {
            pets_host::log_line(&format!(
                "keymap: rejected action={} vk={} reason={}",
                action.as_str(),
                vk,
                e.as_str()
            ));
        }
    }
    res
}

/// Restore all default bindings and atomically write `[keys]`.
#[allow(dead_code)] // "restore default keys" button
pub fn restore_default_keys() -> bool {
    let mut km = keymap();
    km.restore_defaults();
    if !write_keymap_atomic(&ini(), &km) {
        pets_host::log_line(&format!("keymap: persist: write failed file={}", ini().display()));
        return false;
    }
    install_keymap(km);
    pets_host::log_line("keymap: restored defaults");
    true
}

/// One-key restore of the 0.1.0 F6 panel binding (explicit opt-in past F6 reservation).
#[allow(dead_code)] // "restore 0.1.0 F6" option
pub fn restore_legacy_f6() -> bool {
    let mut km = keymap();
    km.restore_legacy_f6();
    if !write_keymap_atomic(&ini(), &km) {
        pets_host::log_line(&format!("keymap: persist: write failed file={}", ini().display()));
        return false;
    }
    let menu_vk = km.vk(Action::MenuToggle).unwrap_or_default();
    install_keymap(km);
    pets_host::log_line(&format!(
        "keymap: rebound action={} vk={}",
        Action::MenuToggle.as_str(),
        menu_vk
    ));
    true
}

/// Read the whole INI text (UTF-16LE with BOM, UTF-16BE or UTF-8/ANSI fallback).
pub fn read_ini_text(path: &Path) -> String {
    let Ok(bytes) = fs::read(path) else { return String::new() };
    if bytes.starts_with(&[0xFF, 0xFE]) {
        let units: Vec<u16> =
            bytes[2..].chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
        String::from_utf16_lossy(&units)
    } else if bytes.starts_with(&[0xFE, 0xFF]) {
        let units: Vec<u16> =
            bytes[2..].chunks_exact(2).map(|c| u16::from_be_bytes([c[0], c[1]])).collect();
        String::from_utf16_lossy(&units)
    } else {
        String::from_utf8_lossy(&bytes).into_owned()
    }
}

/// Replace (or append) the `[keys]` section body while preserving every other section.
pub fn replace_keys_section(text: &str, keys_body: &str) -> String {
    let mut out = String::with_capacity(text.len() + keys_body.len());
    let mut in_keys = false;
    let mut wrote = false;
    let mut line_start = 0usize;
    for (idx, ch) in text.char_indices() {
        if ch != '\n' {
            continue;
        }
        let line = text[line_start..idx].trim_end_matches('\r');
        let is_header = line.trim_start().starts_with('[') && line.trim_end().ends_with(']');
        if is_header {
            let name = line.trim().trim_start_matches('[').trim_end_matches(']').trim();
            if name.eq_ignore_ascii_case(KEYS_SECTION) {
                in_keys = true;
                if !wrote {
                    out.push_str(keys_body);
                    wrote = true;
                }
                line_start = idx + 1;
                continue;
            }
            in_keys = false;
        }
        if !in_keys {
            out.push_str(line);
            out.push('\n');
        }
        line_start = idx + 1;
    }
    let tail = text[line_start..].trim_end_matches('\r');
    if !tail.is_empty() && !tail.trim_start().starts_with('[') && !in_keys {
        out.push_str(tail);
        out.push('\n');
    }
    if !wrote {
        if !out.is_empty() && !out.ends_with('\n') {
            out.push('\n');
        }
        out.push_str(keys_body);
    }
    out
}

/// Atomic `tmp -> rename` write in UTF-16LE with BOM (matching `WritePrivateProfileStringW`).
pub fn write_ini_atomic(path: &Path, text: &str) -> bool {
    let mut tmp_name = path.as_os_str().to_os_string();
    tmp_name.push(".tmp");
    let tmp = PathBuf::from(tmp_name);
    let mut bytes = vec![0xFF, 0xFE];
    for u in text.encode_utf16() {
        bytes.extend_from_slice(&u.to_le_bytes());
    }
    if fs::write(&tmp, &bytes).is_err() {
        return false;
    }
    fs::rename(&tmp, path).is_ok()
}

/// Atomically write `km` into `[keys]`, preserving `[pets]` and all other INI sections.
pub fn write_keymap_atomic(path: &Path, km: &KeyMap) -> bool {
    let text = read_ini_text(path);
    let body = km.to_ini_lines();
    write_ini_atomic(path, &replace_keys_section(&text, &body))
}

fn ini_section_exists(p: &[u16], section: &str) -> bool {
    let mut buf = [0u16; 4096];
    // SAFETY: null section/key request the INI section-name list; `buf` is writable.
    let n = unsafe {
        win::GetPrivateProfileStringW(
            std::ptr::null(),
            std::ptr::null(),
            wide("").as_ptr(),
            buf.as_mut_ptr(),
            buf.len() as u32,
            p.as_ptr(),
        )
    } as usize;
    let mut name = Vec::new();
    for &u in &buf[..n.min(buf.len())] {
        if u == 0 {
            if String::from_utf16_lossy(&name).eq_ignore_ascii_case(section) {
                return true;
            }
            name.clear();
        } else {
            name.push(u);
        }
    }
    String::from_utf16_lossy(&name).eq_ignore_ascii_case(section)
}

/// Whether `[pets]` exists in `GTA-VI-PETs.ini` (queried via the section-name list).
fn has_pets_section(p: &[u16]) -> bool {
    ini_section_exists(p, SECTION)
}

/// Write the standalone `[pets]` defaults when the INI has no `[pets]` section (e.g. after
/// migrating a legacy `companion-pets.ini` that only had the K9 config keys).
fn ensure_defaults(p: &[u16]) {
    if has_pets_section(p) {
        return;
    }
    let s = wide(SECTION);
    // SAFETY: NUL-terminated UTF-16 literals and path.
    unsafe {
        win::WritePrivateProfileStringW(s.as_ptr(), wide("enabled").as_ptr(), wide("1").as_ptr(), p.as_ptr());
        win::WritePrivateProfileStringW(s.as_ptr(), wide("language").as_ptr(), wide("auto").as_ptr(), p.as_ptr());
    }
    pets_host::log_line("settings: [pets] defaults written (enabled=1 language=auto)");
}

/// Read `[keys]` entries for `legacy_f6` first, then every declared action.
/// `legacy_f6` must precede action bindings so `menu_toggle=117` survives a restart;
/// INI `reserved=` is ignored because the absolute reserved table is immutable.
fn read_keys_pairs(p: &[u16]) -> Vec<(String, String)> {
    let s = wide(KEYS_SECTION);
    let mut pairs = Vec::new();
    let mut names: Vec<String> = vec!["legacy_f6".to_string()];
    names.extend(Action::ALL.iter().map(|a| a.as_str().to_string()));
    for name in names {
        let mut buf = [0u16; 256];
        // SAFETY: writable buffer and NUL-terminated UTF-16 literals.
        let n = unsafe {
            win::GetPrivateProfileStringW(
                s.as_ptr(),
                wide(&name).as_ptr(),
                wide("").as_ptr(),
                buf.as_mut_ptr(),
                buf.len() as u32,
                p.as_ptr(),
            )
        };
        if n > 0 {
            pairs.push((name, String::from_utf16_lossy(&buf[..n as usize])));
        }
    }
    pairs
}

/// Load `[pets] enabled/language`, `[keys]` runtime KeyMap, creating defaults on first boot.
pub fn load() {
    let path = ini();
    let p = wide(&path.to_string_lossy());
    if !path.as_os_str().is_empty() {
        ensure_defaults(&p);
    }
    let s = wide(SECTION);
    let mut buf = [0u16; 64];
    // SAFETY: writable buffer and NUL-terminated UTF-16 literals.
    let n = unsafe {
        win::GetPrivateProfileStringW(
            s.as_ptr(),
            wide("language").as_ptr(),
            wide("auto").as_ptr(),
            buf.as_mut_ptr(),
            buf.len() as u32,
            p.as_ptr(),
        )
    };
    let lang = String::from_utf16_lossy(&buf[..n as usize]).to_ascii_lowercase();
    let zh = if lang == "zh" || lang == "en" {
        lang == "zh"
    } else {
        // SAFETY: plain value query.
        let lid = unsafe { win::GetUserDefaultUILanguage() };
        (lid & 0x03FF) == 0x0004
    };
    LANG_ZH.store(zh, Ordering::Relaxed);

    // SAFETY: NUL-terminated UTF-16 literals and path.
    let on = unsafe { win::GetPrivateProfileIntW(s.as_ptr(), wide("enabled").as_ptr(), 1, p.as_ptr()) } != 0;
    ENABLED.store(on, Ordering::Relaxed);

    let mut km = KeyMap::default();
    km.load_from_pairs(read_keys_pairs(&p));
    install_keymap(km.clone());
    if !path.as_os_str().is_empty() && !ini_section_exists(&p, KEYS_SECTION) {
        write_keymap_atomic(&path, &km);
    }
    pets_host::log_line(&format!(
        "settings: enabled={} language={} ini={}",
        if on { "on" } else { "off" },
        if zh { "zh" } else { "en" },
        path.display()
    ));
    pets_host::log_line(&format!(
        "keymap: loaded actions={} reserved={} coexist={} legacy_f6={}",
        Action::ALL.len(),
        km.reserved().len(),
        pets_core::api::legacy::input::COEXIST_VKS.len(),
        if km.legacy_f6() { 1 } else { 0 }
    ));
}

pub fn lang_zh() -> bool {
    LANG_ZH.load(Ordering::Relaxed)
}

pub fn enabled() -> bool {
    ENABLED.load(Ordering::Relaxed)
}

pub fn set_enabled(on: bool) {
    ENABLED.store(on, Ordering::Relaxed);
    if let Some(tx) = PAGE_TX.lock().unwrap_or_else(|e| e.into_inner()).as_mut() {
        tx.set_enabled(on);
    }
    companion::set_enabled(on);
    let p = wide(&ini().to_string_lossy());
    let s = wide(SECTION);
    // SAFETY: NUL-terminated UTF-16 paths and section/key/value literals.
    unsafe {
        win::WritePrivateProfileStringW(
            s.as_ptr(),
            wide("enabled").as_ptr(),
            wide(if on { "1" } else { "0" }).as_ptr(),
            p.as_ptr(),
        );
    }
}

/// L2 native GameUI active: the self-drawn 14-row page and L1/L2 overlap are short-circuited.
pub(crate) fn l2_active() -> bool {
    crate::gameui_page::gameui_active()
}

/// Open a Draft/Snapshot transaction for the native 3-tab page (no disk write).
pub(crate) fn open_transaction() {
    *PAGE_TX.lock().unwrap_or_else(|e| e.into_inner()) = Some(SettingsTransaction::open(settings_snapshot()));
}

pub(crate) fn close_transaction() {
    let _ = PAGE_TX.lock().unwrap_or_else(|e| e.into_inner()).take();
}

/// Mutate only the Draft side; `enabled` is part of the same `[pets]` transaction.
pub(crate) fn draft_set(ini: &str, value: i32, is_bool: bool) {
    if let Some(tx) = PAGE_TX.lock().unwrap_or_else(|e| e.into_inner()).as_mut() {
        if ini == "enabled" {
            tx.set_enabled(value != 0);
        } else if is_bool {
            tx.set_bool(ini, value != 0);
        } else {
            tx.set_number(ini, value);
        }
    }
}

fn keymap_draft_pairs(km: &KeyMap) -> BTreeMap<String, u32> {
    km.to_ini_lines()
        .lines()
        .skip(1)
        .filter_map(|line| line.split_once('='))
        .map(|(action, val)| {
            let vk = val.split(',').next().and_then(|v| v.trim().parse::<u32>().ok()).unwrap_or_default();
            (action.to_string(), vk)
        })
        .collect()
}

/// Mutate only the Draft `[keys]` bindings (including `legacy_f6`); no disk write here.
pub(crate) fn draft_set_keymap(km: KeyMap) {
    if let Some(tx) = PAGE_TX.lock().unwrap_or_else(|e| e.into_inner()).as_mut() {
        tx.draft.keys = keymap_draft_pairs(&km);
    }
}

/// Tab 3 restore-defaults: stage defaults in Draft, applied on Apply and rolled back on Cancel.
pub(crate) fn draft_restore_default_keys() {
    draft_set_keymap(KeyMap::default());
}

/// Tab 3 one-key F6 restore: stage the opt-in in Draft, applied on Apply only.
pub(crate) fn draft_restore_legacy_f6() {
    let mut km = KeyMap::default();
    km.restore_legacy_f6();
    draft_set_keymap(km);
}

#[cfg(test)]
pub(crate) fn draft_keys() -> Option<BTreeMap<String, u32>> {
    PAGE_TX.lock().unwrap_or_else(|e| e.into_inner()).as_ref().map(|tx| tx.draft.keys.clone())
}

#[cfg(test)]
pub(crate) fn snapshot_keys() -> Option<BTreeMap<String, u32>> {
    PAGE_TX.lock().unwrap_or_else(|e| e.into_inner()).as_ref().map(|tx| tx.snapshot.keys.clone())
}

#[cfg(test)]
pub(crate) fn draft_value(ini: &str) -> Option<i32> {
    PAGE_TX.lock().unwrap_or_else(|e| e.into_inner()).as_ref().and_then(|tx| {
        if ini == "enabled" {
            Some(i32::from(tx.draft.enabled))
        } else {
            tx.draft.toggles.get(ini).map(|v| i32::from(*v))
                .or_else(|| tx.draft.numbers.get(ini).copied())
        }
    })
}

/// Committed `[pets]` value from live runtime state; used to initialize native row_desc.
pub(crate) fn committed_value(ini: &str) -> Option<i32> {
    if ini == "enabled" {
        return Some(i32::from(enabled()));
    }
    let c = companion::config_snapshot();
    match ini {
        "AttackLethal" => Some(i32::from(c.attack_lethal)),
        "AutoDefend" => Some(i32::from(c.auto_defend)),
        "RealFollow" => Some(i32::from(c.real_follow)),
        "AllowTruckBed" => Some(i32::from(c.allow_truck_bed)),
        "ShowHud" => Some(i32::from(c.show_hud)),
        "InvincibleDog" => Some(i32::from(c.invincible_dog)),
        "AllowEnteringInteriors" => Some(i32::from(c.allow_entering_interiors)),
        "WhistleVolume" => Some(c.whistle_volume),
        "SearchRadius" => Some(c.search_radius as i32),
        "RoamRadius" => Some(c.roam_radius as i32),
        "TeleportDistance" => Some(c.teleport_distance as i32),
        _ => None,
    }
}

/// Commit one Draft to `path`, syncing companion config and the runtime KeyMap.
/// A failed write leaves the transaction committed state untouched and never logs `applied`.
fn commit_to(tx: &mut SettingsTransaction, path: &Path) -> Option<SettingsApply> {
    let pending = render_ini_full(&tx.draft);
    if !write_ini_atomic(path, &pending) {
        pets_host::log_line(&format!("settings: apply write failed file={}", path.display()));
        return None;
    }
    let apply = tx.apply();
    for line in apply.ini.lines() {
        if line.starts_with('[') && line != "[pets]" {
            break;
        }
        if let Some((key, val)) = line.split_once('=') {
            if key == "enabled" || key == "language" {
                continue;
            }
            let _ = companion::apply_config_key(key, val);
        }
    }
    ENABLED.store(apply.enabled, Ordering::Relaxed);
    companion::set_enabled(apply.enabled);
    let lang = apply
        .ini
        .lines()
        .find_map(|line| line.strip_prefix("language="))
        .unwrap_or("auto")
        .to_ascii_lowercase();
    if lang == "zh" || lang == "en" {
        LANG_ZH.store(lang == "zh", Ordering::Relaxed);
        companion::apply_language(lang == "zh");
    }
    let pairs = apply
        .ini
        .lines()
        .skip_while(|line| !line.starts_with("[keys]"))
        .skip(1)
        .filter_map(|line| line.split_once('='))
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect::<Vec<_>>();
    let mut km = KeyMap::default();
    km.load_from_pairs(pairs);
    install_keymap(km);
    Some(apply)
}

/// Apply the Draft once: fixed-order companion apply + single atomic full INI overwrite.
pub(crate) fn apply_transaction() -> Option<SettingsApply> {
    let mut guard = PAGE_TX.lock().unwrap_or_else(|e| e.into_inner());
    commit_to(guard.as_mut()?, &ini())
}

/// Committed value of one `[pets]` key, used to restore native rows on Cancel / Back.
pub(crate) fn snapshot_value(ini: &str) -> Option<i32> {
    let guard = PAGE_TX.lock().unwrap_or_else(|e| e.into_inner());
    let Some(tx) = guard.as_ref() else { return committed_value(ini) };
    if ini == "enabled" {
        return Some(i32::from(tx.snapshot.enabled));
    }
    tx.snapshot.toggles.get(ini).map(|v| i32::from(*v))
        .or_else(|| tx.snapshot.numbers.get(ini).copied())
        .or_else(|| committed_value(ini))
}

/// Cancel / Back: discard Draft, restore Snapshot, no disk write.
pub(crate) fn cancel_transaction() -> Option<SettingsCancel> {
    let mut guard = PAGE_TX.lock().unwrap_or_else(|e| e.into_inner());
    guard.as_mut().map(|tx| tx.cancel())
}

pub fn page_open() -> bool {
    !l2_active() && CURSOR.load(Ordering::Relaxed) != u32::MAX
}

pub fn close_page() {
    CURSOR.store(u32::MAX, Ordering::Relaxed);
    let _ = PAGE_TX.lock().unwrap_or_else(|e| e.into_inner()).take();
}

pub fn open_page() {
    if crate::gameui_page::try_open() {
        return;
    }
    CURSOR.store(0, Ordering::Relaxed);
    *PAGE_TX.lock().unwrap_or_else(|e| e.into_inner()) = Some(SettingsTransaction::open(settings_snapshot()));
}

/// Frozen `[pets]` + `[keys]` snapshot used to open the Draft/Snapshot transaction.
fn settings_snapshot() -> SettingsSnapshot {
    let c = companion::config_snapshot();
    let km = keymap();
    SettingsSnapshot {
        enabled: enabled(),
        language: if lang_zh() { "zh" } else { "en" }.to_string(),
        toggles: [
            ("AttackLethal", c.attack_lethal),
            ("AutoDefend", c.auto_defend),
            ("RealFollow", c.real_follow),
            ("AllowTruckBed", c.allow_truck_bed),
            ("ShowHud", c.show_hud),
            ("InvincibleDog", c.invincible_dog),
            ("AllowEnteringInteriors", c.allow_entering_interiors),
        ]
        .into_iter()
        .map(|(k, v)| (k.to_string(), v))
        .collect(),
        numbers: [
            ("WhistleVolume", c.whistle_volume),
            ("SearchRadius", c.search_radius as i32),
            ("RoamRadius", c.roam_radius as i32),
            ("TeleportDistance", c.teleport_distance as i32),
        ]
        .into_iter()
        .map(|(k, v)| (k.to_string(), v))
        .collect(),
        keys: {
            let mut keys: BTreeMap<String, u32> = Action::ALL
                .iter()
                .filter_map(|a| km.vk(*a).map(|vk| (a.as_str().to_string(), u32::try_from(vk).unwrap_or_default())))
                .collect();
            if km.legacy_f6() {
                keys.insert("legacy_f6".to_string(), 1);
            }
            keys
        },
    }
}

/// Close the settings page and hand VISE's pause router back to our pause entry.
pub fn close_page_ui() {
    close_page();
    BACK_SUPPRESS_UNTIL.store(now_ms().wrapping_add(ui().settings.back_suppress_ms), Ordering::Relaxed);
    if let Some(h) = pets_host::host() {
        if let (Some(active), Some(ret)) = (h.set_pause_page_active, h.return_to_pause_entry) {
            let entry = crate::unpack_handle(crate::PAUSE_ENTRY.load(Ordering::Acquire));
            if entry.id != 0 {
                // SAFETY: handles come from VISE's pause-entry registration.
                unsafe {
                    let _ = active(h.ctx, entry, 0);
                    let _ = ret(h.ctx, entry);
                }
            }
        }
    }
    pets_host::emit_event("pets.settings.close", "");
}

fn labels(zh: bool) -> Vec<&'static str> {
    let lang = lang_enum(zh);
    ui().settings.labels.iter().map(|key| tr(lang, key)).collect()
}

fn fmt_num(v: f64) -> String {
    if (v - v.round()).abs() < 0.05 {
        format!("{:.0}", v.round())
    } else {
        format!("{:.1}", v)
    }
}

fn row_value(id: i32, zh: bool) -> String {
    if id == ROW_ENABLE {
        return onoff_label(companion::enabled(), zh);
    }
    if id == 1112 {
        let key = if companion::enabled() {
            &ui().settings.on_key
        } else {
            &ui().settings.off_key
        };
        return tr(lang_enum(zh), key).to_string();
    }
    if id == 1113 {
        let label = companion::pet_look_label();
        if !label.is_empty() {
            return label;
        }
        let (idx, count) = companion::pet_look_position();
        return format!("{}/{}", idx.max(0), count.max(0));
    }
    let c = companion::config_snapshot();
    match id {
        1101 => onoff_label(c.attack_lethal, zh),
        1102 => onoff_label(c.auto_defend, zh),
        1103 => onoff_label(c.real_follow, zh),
        1104 => onoff_label(c.allow_truck_bed, zh),
        1105 => onoff_label(c.show_hud, zh),
        1106 => onoff_label(c.invincible_dog, zh),
        1107 => onoff_label(c.allow_entering_interiors, zh),
        1108 => fmt_num(c.whistle_volume as f64),
        1109 => fmt_num(c.search_radius as f64),
        1110 => fmt_num(c.roam_radius as f64),
        1111 => fmt_num(c.teleport_distance as f64),
        _ => String::new(),
    }
}

/// Human-readable ON/OFF label for the settings page (`settings_on` / `settings_off`).
fn onoff_label(on: bool, zh: bool) -> String {
    tr(lang_enum(zh), if on { "settings_on" } else { "settings_off" }).to_string()
}

fn onoff(on: bool) -> String {
    if on { "1".to_string() } else { "0".to_string() }
}

fn stepped(cur: f64, delta: i32, step: f64, lo: f64, hi: f64) -> String {
    fmt_num((cur + delta as f64 * step).clamp(lo, hi))
}

fn adjust(row: i32, delta: i32) {
    if row == ROW_ENABLE {
        set_enabled(!companion::enabled());
        return;
    }
    if row == 1113 {
        companion::pet_look_step(delta.signum());
        return;
    }
    let c = companion::config_snapshot();
    let (key, value) = match row {
        1101 => ("AttackLethal", onoff(!c.attack_lethal)),
        1102 => ("AutoDefend", onoff(!c.auto_defend)),
        1103 => ("RealFollow", onoff(!c.real_follow)),
        1104 => ("AllowTruckBed", onoff(!c.allow_truck_bed)),
        1105 => ("ShowHud", onoff(!c.show_hud)),
        1106 => ("InvincibleDog", onoff(!c.invincible_dog)),
        1107 => ("AllowEnteringInteriors", onoff(!c.allow_entering_interiors)),
        1108 => ("WhistleVolume", stepped(c.whistle_volume as f64, delta, 5.0, 0.0, 100.0)),
        1109 => ("SearchRadius", stepped(c.search_radius as f64, delta, 5.0, 5.0, 50.0)),
        1110 => ("RoamRadius", stepped(c.roam_radius as f64, delta, 1.0, 2.0, 20.0)),
        1111 => ("TeleportDistance", stepped(c.teleport_distance as f64, delta, 5.0, 10.0, 150.0)),
        _ => return,
    };
    if let Some(tx) = PAGE_TX.lock().unwrap_or_else(|e| e.into_inner()).as_mut() {
        if let Ok(num) = value.parse::<i32>() {
            tx.set_number(key, num);
        } else {
            tx.set_bool(key, value == "1");
        }
    }
    companion::apply_config_key(key, &value);
}

/// Handle a game-window key event while the standalone settings page is open.
/// Returns `true` when the key was consumed; exactly one branch consumes a given key.
/// Insert is reserved (settings-page adopt slot, never left adjust); Delete is unbound (never
/// right adjust and never release); Enter / Space / PadA are consumed once (no double dispatch).
pub fn on_key(vk: u32, down: i32, mods: u32) -> bool {
    if l2_active() {
        return false;
    }
    if !page_open() || down == 0 || (mods & pets_abi::VISE_KEY_MOD_REPEAT) != 0 {
        return page_open();
    }
    let code = vk as i32;
    let cur = CURSOR.load(Ordering::Relaxed) as usize;
    let row_count = ui().settings.row_count;
    // The same MenuToggle key that opens this page closes it again (toggle), matching the
    // L1 interaction menu. Esc / B also close and hand control back to the pause entry.
    let km = keymap();
    if code == km.vk(pets_core::api::legacy::input::Action::MenuToggle).unwrap_or_default()
        || km.pad(pets_core::api::legacy::input::Action::MenuToggle) == Some(code)
    {
        close_page_ui();
        pets_core::api::legacy::input::log_consumed(ConsumeLayer::SettingsPage, code);
        return true;
    }
    match code {
        VK_ESCAPE | VK_PAD_B => close_page_ui(),
        VK_UP | VK_PAD_DUP => CURSOR.store(((cur + row_count - 1) % row_count) as u32, Ordering::Relaxed),
        VK_DOWN | VK_PAD_DDOWN => CURSOR.store(((cur + 1) % row_count) as u32, Ordering::Relaxed),
        VK_LEFT | VK_PAD_DLEFT => adjust(ROW_ENABLE + cur as i32, -1),
        VK_RIGHT | VK_PAD_DRIGHT | VK_RETURN | VK_SPACE | VK_PAD_A => {
            adjust(ROW_ENABLE + cur as i32, 1)
        }
        VK_INSERT => {
            // Reserved: consumed by the settings page only, never forwarded as a left adjust.
            pets_host::emit_event("pets.settings.insert", "");
        }
        VK_DELETE => {
            // Reserved and unbound by default; consumed here so it can never reach L0 release.
            pets_host::emit_event("pets.settings.delete_ignored", "");
        }
        _ => return false,
    }
    pets_core::api::legacy::input::log_consumed(ConsumeLayer::SettingsPage, code);
    true
}

/// Draw the standalone pet settings page on VISE's HUD surface (normalized coordinates).
pub fn draw_page() {
    if l2_active() || !page_open() {
        return;
    }
    let zh = lang_zh();
    let labels = labels(zh);
    let cur = CURSOR.load(Ordering::Relaxed) as usize;
    let ui = ui();
    let c = &ui.colors;
    let g = &ui.geometry;

    draw::rect(g.scrim[0], g.scrim[1], g.scrim[2], g.scrim[3], c.scrim);
    draw::rect(g.frame[0], g.frame[1], g.frame[2], g.frame[3], c.pink);
    draw::rect(g.frame_inner[0], g.frame_inner[1], g.frame_inner[2], g.frame_inner[3], c.bg);
    draw::text(title(zh), g.title[0], g.title[1], g.title[2], c.text, 0, 0);
    draw::rect(g.rule[0], g.rule[1], g.rule[2], g.rule[3], c.cyan);

    for (i, label) in labels.iter().enumerate() {
        let y = g.row_y0 + i as f32 * g.row_step;
        let sel = i == cur;
        draw::rect(g.row_x, y, g.row_w, g.row_h, if sel { c.selection } else { c.card });
        if sel {
            draw::rect(
                g.selection_x,
                y + g.selection_y_offset,
                g.selection_w,
                g.selection_h,
                c.pink,
            );
        }
        let id = ROW_ENABLE + i as i32;
        draw::text(label, g.label_x, y + g.row_text_y_offset, g.row_font, c.text, 0, 0);
        draw::text(
            &row_value(id, zh),
            g.value_x,
            y + g.row_text_y_offset,
            g.row_font,
            if sel { c.cyan } else { c.dim },
            2,
            0,
        );
    }
    draw::text(
        tr(lang_enum(zh), &ui.settings.hint_key),
        g.hint[0],
        g.hint[1],
        g.hint[2],
        c.dim,
        0,
        0,
    );
}

#[cfg(test)]
mod tests {
    use super::*;


    #[test]
    fn page_open_uses_draft_snapshot_transaction() {
        let _guard = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        open_page();
        {
            let guard = PAGE_TX.lock().unwrap_or_else(|e| e.into_inner());
            let tx = guard.as_ref().expect("transaction open");
            assert_eq!(tx.changed(), 0, "snapshot and draft start equal");
            assert!(tx.snapshot.keys.len() >= Action::ALL.len() - 1);
        }
        set_enabled(!enabled());
        assert_eq!(
            PAGE_TX.lock().unwrap_or_else(|e| e.into_inner()).as_ref().unwrap().changed(),
            1
        );
        set_enabled(!enabled());
        close_page();
        assert!(PAGE_TX.lock().unwrap_or_else(|e| e.into_inner()).is_none());
    }

    #[test]
    fn close_page_ui_suppresses_only_one_back_edge() {
        let _guard = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        close_page_ui();
        assert!(!page_open());
        assert!(!consume_back_edge(VK_UP as u32), "arrow keys are not back edges");
        assert!(consume_back_edge(VK_ESCAPE as u32), "Esc right after close is swallowed");
        assert!(!consume_back_edge(VK_ESCAPE as u32), "the next Esc is not swallowed");
        close_page_ui();
        assert!(consume_back_edge(VK_PAD_B as u32), "B right after close is swallowed");
        assert!(!consume_back_edge(VK_PAD_B as u32));
        close_page();
    }

    #[test]
    fn replace_keys_section_preserves_other_sections() {
        let text = "[pets]\nenabled=1\nlanguage=zh\n\n[keys]\nmenu_toggle=77\n\n[other]\nx=1\n";
        let updated = replace_keys_section(text, "[keys]\nmenu_toggle=109\n");
        assert_eq!(
            updated,
            "[pets]\nenabled=1\nlanguage=zh\n\n[keys]\nmenu_toggle=109\n[other]\nx=1\n"
        );
        let appended = replace_keys_section("[pets]\nenabled=1\n", "[keys]\nmenu_toggle=109\n");
        assert_eq!(appended, "[pets]\nenabled=1\n[keys]\nmenu_toggle=109\n");
    }

    #[test]
    fn keymap_roundtrip_and_conflict_restore() {
        let mut km = KeyMap::default();
        assert_eq!(km.rebind(Action::Follow, b'K' as i32), Ok(()));
        assert_eq!(km.rebind(Action::Sit, b'K' as i32), Err(RebindError::Conflict(Action::Follow)));
        assert_eq!(km.rebind(Action::Sit, pets_core::api::legacy::input::VK_F9), Err(RebindError::Reserved));
        let mut loaded = KeyMap::default();
        loaded.load_from_pairs(
            km.to_ini_lines()
                .lines()
                .skip(1)
                .map(|l| l.split_once('=').unwrap())
                .map(|(k, v)| (k.to_string(), v.to_string())),
        );
        assert_eq!(loaded.vk(Action::Follow), Some(b'K' as i32));
        assert_eq!(loaded.vk(Action::BondRevive), Some(pets_core::api::legacy::input::VK_E));
        assert_eq!(loaded.vk(Action::WildCalm), Some(pets_core::api::legacy::input::VK_E));
        loaded.restore_defaults();
        assert_eq!(loaded.vk(Action::Follow), Some(pets_core::api::legacy::input::VK_NUMPAD1));
    }

    #[test]
    fn legacy_f6_restore_write_and_reload_keeps_f6_and_absolute_reserved() {
        let path = std::env::temp_dir().join(format!(
            "pets-r005-legacy-f6-{}.ini",
            std::process::id()
        ));
        let mut km = KeyMap::default();
        km.restore_legacy_f6();
        assert!(write_keymap_atomic(&path, &km));
        // An adversarial `reserved=1` line in the same section must not unlock F6/F9/Insert/Q.
        let text = read_ini_text(&path);
        let poisoned = replace_keys_section(&text, &format!("{}reserved=1\n", km.to_ini_lines()));
        assert!(write_ini_atomic(&path, &poisoned));

        let p = wide(&path.to_string_lossy());
        let pairs = read_keys_pairs(&p);
        assert_eq!(pairs.first().map(|(k, _)| k.as_str()), Some("legacy_f6"));
        let mut reloaded = KeyMap::default();
        reloaded.load_from_pairs(pairs);
        assert!(reloaded.legacy_f6());
        assert_eq!(reloaded.vk(Action::MenuToggle), Some(pets_core::api::legacy::input::VK_F6));
        for &vk in pets_core::api::legacy::input::DEFAULT_RESERVED_VKS {
            assert!(reloaded.reserved().contains(&vk), "reserved vk={vk} lost");
        }
        assert_eq!(
            reloaded.rebind(Action::Follow, pets_core::api::legacy::input::VK_F9),
            Err(RebindError::Reserved)
        );
        let _ = fs::remove_file(&path);
    }

    #[test]
    fn settings_on_key_consumes_pad_dpad_confirm_back_and_pad_menu_toggle() {
        let _guard = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        open_page();
        CURSOR.store(0, Ordering::Relaxed);
        assert!(on_key(VK_PAD_DDOWN as u32, 1, 0), "D-Pad down navigates rows");
        assert_eq!(CURSOR.load(Ordering::Relaxed), 1);
        assert!(on_key(VK_PAD_DUP as u32, 1, 0), "D-Pad up navigates rows");
        assert_eq!(CURSOR.load(Ordering::Relaxed), 0);
        assert!(on_key(VK_PAD_A as u32, 1, 0), "Pad A confirms/adjusts the row");
        let lb = keymap()
            .pad(pets_core::api::legacy::input::Action::MenuToggle)
            .expect("MenuToggle has a default pad");
        assert!(on_key(lb as u32, 1, 0), "pad MenuToggle toggles the page closed");
        assert!(!page_open());
        close_page();
    }

    #[test]
    fn settings_on_key_rejects_insert_delete_as_left_right_and_enter_once() {
        let _guard = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        open_page();
        CURSOR.store(8, Ordering::Relaxed); // Whistle volume (number row)
        let before = companion::config_snapshot().whistle_volume;
        assert!(on_key(VK_INSERT as u32, 1, 0));
        assert_eq!(companion::config_snapshot().whistle_volume, before, "Insert must not adjust left");
        assert!(on_key(VK_DELETE as u32, 1, 0));
        assert_eq!(companion::config_snapshot().whistle_volume, before, "Delete must not adjust right");
        assert!(on_key(VK_RETURN as u32, 1, 0), "Enter is consumed once by settings page");
        assert!(on_key(VK_PAD_A as u32, 1, 0), "PadA is consumed once by settings page");
        assert!(on_key(VK_RETURN as u32, 1, pets_abi::VISE_KEY_MOD_REPEAT), "repeat is ignored");
        close_page();
    }

    #[test]
    fn apply_preserves_legacy_f6_and_installs_captured_draft_keymap() {
        let _guard = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let dir = std::env::temp_dir().join(format!("pets-apply-keymap-{}", std::process::id()));
        let _ = fs::create_dir_all(&dir);
        set_ini_path(&dir);
        write_ini_atomic(
            &ini_path(),
            "[pets]\nenabled=1\nlanguage=zh\n\n[keys]\nlegacy_f6=1\nmenu_toggle=117\n",
        );
        load();
        assert!(keymap().legacy_f6());
        assert_eq!(keymap().vk(Action::MenuToggle), Some(pets_core::api::legacy::input::VK_F6));
        open_transaction();
        let mut captured = keymap();
        assert_eq!(captured.rebind(Action::Follow, b'K' as i32), Ok(()));
        draft_set_keymap(captured);
        let apply = apply_transaction().expect("apply writes full INI");
        assert!(apply.ini.contains("legacy_f6=1\n"));
        assert!(apply.ini.contains("menu_toggle=117\n"));
        assert!(apply.ini.contains(&format!("follow={}\n", b'K' as i32)));
        assert_eq!(keymap().vk(Action::Follow), Some(b'K' as i32));
        assert!(keymap().legacy_f6());
        let text = read_ini_text(&ini_path());
        assert!(text.contains("legacy_f6=1"));
        assert!(text.contains("menu_toggle=117"));
        close_page();
    }

    #[test]
    fn apply_write_failure_does_not_log_applied_or_commit_snapshot() {
        let _guard = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let dir = std::env::temp_dir().join(format!("pets-apply-fail-{}", std::process::id()));
        let _ = fs::create_dir_all(&dir);
        let bad = dir.join("missing_subdir").join("GTA-VI-PETs.ini");
        *PAGE_TX.lock().unwrap_or_else(|e| e.into_inner()) =
            Some(SettingsTransaction::open(settings_snapshot()));
        let before = keymap();
        let mut tx = PAGE_TX.lock().unwrap_or_else(|e| e.into_inner()).take().unwrap();
        let flip = if tx.snapshot.keys.get("legacy_f6").copied() == Some(1) { 0 } else { 1 };
        tx.draft.keys.insert("legacy_f6".into(), flip);
        assert!(tx.changed() >= 1);
        assert!(commit_to(&mut tx, &bad).is_none());
        assert!(tx.changed() >= 1, "draft must not be committed on write failure");
        assert_eq!(keymap().to_ini_lines(), before.to_ini_lines(), "runtime keymap must not change on write failure");
    }
}
