//! GTA-VI-PETs — standalone companion-pet MOD packaged as a VISE ABI 1.10 `.asi` plugin.
//!
//! Exports `vise_plugin_init` / `vise_plugin_shutdown` (unmangled C symbols). All host
//! lifecycle, native dispatch, keyboard input, HUD drawing and pause-menu integration go
//! through `vise_host_api_v1` (including `invoke_native`; no ViceHook fiber-gated fallback).
//! There is no external F9-panel dependency and no private D3D11/DirectComposition window.

#![forbid(unsafe_op_in_unsafe_fn)]

mod companion;
mod gameui_page;
mod settings;

use std::ffi::{c_void, OsString};
use std::os::windows::ffi::OsStringExt;
use std::fs;
use std::path::Path;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock};

use pets_abi::{
    vise_draw_api_v1, vise_handle_t, vise_host_api_v1, vise_pause_command_v1,
    vise_pause_entry_desc_v1, vise_plugin_info_v1, vise_status_t, vise_str_view_t,
    VISE_ERR_ABI_MISMATCH, VISE_ERR_INVALID_ARG, VISE_OK, VISE_PAUSE_ENTRY_DESC_ICON_SIZE,
    VISE_PAUSE_ENTRY_FLAG_NONE, VISE_PAUSE_ICON_DEFAULT,
};
use pets_host::{draw, log_line, win};

const NAME: &[u8] = b"GTA-VI-PETs";
const VERSION: &[u8] = b"0.1.0";
const AUTHOR: &[u8] = b"GTA-VI-PETs";

const DLL_PROCESS_ATTACH: u32 = 1;

static PLUGIN_HMODULE: AtomicUsize = AtomicUsize::new(0);
static PLUGIN_DIR: OnceLock<PathBuf> = OnceLock::new();
static PAUSE_ENTRY: AtomicU64 = AtomicU64::new(0);
static TICK_HANDLE: AtomicU64 = AtomicU64::new(0);
static KEY_HANDLE: AtomicU64 = AtomicU64::new(0);
static HUD_HANDLE: AtomicU64 = AtomicU64::new(0);
static PAUSE_HANDLE: AtomicU64 = AtomicU64::new(0);
/// Key edges waiting for the script tick; `register_key` may run on the window thread.
static KEYS: Mutex<Vec<(u32, i32, u32)>> = Mutex::new(Vec::new());

fn pack_handle(h: vise_handle_t) -> u64 {
    ((h.generation as u64) << 32) | h.id as u64
}

pub(crate) fn unpack_handle(v: u64) -> vise_handle_t {
    vise_handle_t { id: v as u32, generation: (v >> 32) as u32 }
}

/// Resolve the plugin's own directory on the heap, outside the loader lock.
/// `DllMain` only records the module handle: a 64 KiB stack buffer there causes
/// STATUS_STACK_OVERFLOW in `_alloca_probe` on runners whose mod-load thread has
/// a small stack.
fn plugins_dir() -> PathBuf {
    if let Some(dir) = PLUGIN_DIR.get() {
        return dir.clone();
    }
    let mut buf = vec![0u16; 1024];
    let hmodule = PLUGIN_HMODULE.load(Ordering::Acquire) as *mut c_void;
    // SAFETY: `buf` is a writable heap buffer of `buf.len()` u16 values; `hmodule` is
    // the handle recorded at DLL_PROCESS_ATTACH.
    let n = unsafe { win::GetModuleFileNameW(hmodule, buf.as_mut_ptr(), buf.len() as u32) } as usize;
    let used = n.min(buf.len());
    let path = PathBuf::from(OsString::from_wide(&buf[..used]));
    let dir = path.parent().map(PathBuf::from).unwrap_or_default();
    let _ = PLUGIN_DIR.set(dir.clone());
    dir
}

/// One-time, non-destructive migration of saved pet state and settings from the old
/// the legacy `companion-pets` layout into the standalone `GTA-VI-PETs` layout.
fn migrate_legacy(dir: &Path) {
    let new_ini = dir.join("GTA-VI-PETs.ini");
    let old_ini = dir.join("companion-pets.ini");
    if !new_ini.exists() && old_ini.is_file() {
        match fs::copy(&old_ini, &new_ini) {
            Ok(_) => log_line("migrate: companion-pets.ini -> GTA-VI-PETs.ini"),
            Err(e) => log_line(&format!("migrate: INI copy failed: {e}")),
        }
    }
    let new_data = dir.join("GTA-VI-PETs");
    let old_data = dir.join("companion-pets");
    if !new_data.exists() && old_data.is_dir() {
        if fs::create_dir_all(&new_data).is_ok() {
            for name in ["pets.json", "bonding.dat"] {
                let src = old_data.join(name);
                let dst = new_data.join(name);
                if src.is_file() && !dst.exists() {
                    match fs::copy(&src, &dst) {
                        Ok(_) => log_line(&format!("migrate: companion-pets/{name} -> GTA-VI-PETs/{name}")),
                        Err(e) => log_line(&format!("migrate: {name} copy failed: {e}")),
                    }
                }
            }
        }
    }
}

unsafe extern "system" fn on_tick(_user: *mut c_void, dt: f64) {
    let dt = dt.clamp(0.0, 0.25) as f32;
    gameui_page::poll();
    let keys = std::mem::take(&mut *KEYS.lock().unwrap_or_else(|e| e.into_inner()));
    for (vk, down, mods) in keys {
        let repeat = (mods & pets_abi::VISE_KEY_MOD_REPEAT) != 0;
        if gameui_page::gameui_active() {
            gameui_page::on_key(vk, down, mods);
            continue;
        }
        if !settings::on_key(vk, down, mods) && !repeat && !settings::consume_back_edge(vk) {
            companion::on_key(vk, down != 0, down == 0);
        }
    }
    let ui_open = gameui_page::gameui_active() || settings::page_open() || pets_host::vise_menu_open();
    companion::tick(ui_open, settings::lang_zh(), dt);
}

unsafe extern "system" fn on_key(_user: *mut c_void, vk: u32, down: i32, mods: u32) {
    let mut keys = KEYS.lock().unwrap_or_else(|e| e.into_inner());
    if keys.len() < pets_core::api::ui_layout().event_queue_max {
        keys.push((vk, down, mods));
    }
}

unsafe extern "system" fn on_hud(_user: *mut c_void, api: *const vise_draw_api_v1) {
    if api.is_null() {
        return;
    }
    // SAFETY: the draw table is borrowed for the duration of this callback (vise.h:139).
    let api = unsafe { &*api };
    let (w, h) = (api.viewport_width, api.viewport_height);
    draw::with_api(api, || {
        if settings::page_open() {
            settings::draw_page();
        } else {
            companion::draw(w, h);
        }
    });
}

unsafe extern "system" fn on_pause_select(_user: *mut c_void, entry: vise_handle_t) -> i32 {
    if entry.id == 0 {
        return 0;
    }
    PAUSE_ENTRY.store(pack_handle(entry), Ordering::Release);
    if gameui_page::gameui_active() {
        gameui_page::open();
    } else {
        settings::open_page();
        if let Some(h) = pets_host::host() {
            if let Some(active) = h.set_pause_page_active {
                // SAFETY: `entry` is the live handle passed by VISE for this selection.
                let _ = unsafe { active(h.ctx, entry, 1) };
            }
        }
        pets_host::emit_event("pets.settings.open", "");
    }
    1
}

unsafe extern "system" fn on_pause_command(
    _user: *mut c_void,
    entry: vise_handle_t,
    command: *const vise_pause_command_v1,
) -> i32 {
    if entry.id == 0 {
        return 0;
    }
    PAUSE_ENTRY.store(pack_handle(entry), Ordering::Release);
    if !settings::page_open() || command.is_null() {
        return 0;
    }
    // SAFETY: VISE borrows `command` for the duration of this synchronous callback.
    let kind = unsafe { (*command).kind };
    if kind != pets_abi::VISE_PAUSE_CMD_UNKNOWN {
        // Accept/A is handled by `register_key` while our page is up; pass anything else
        // back to VISE and the game so no pause soft-lock can develop.
        return 0;
    }
    // Back/B closes our settings page without unpausing or navigating the game's menus.
    if gameui_page::gameui_active() {
        gameui_page::cancel();
    } else {
        settings::close_page_ui();
    }
    1
}

/// VISE plugin entry (`VISE_PLUGIN_ENTRY`, vise.h:718).
#[no_mangle]
pub unsafe extern "system" fn vise_plugin_init(
    host: *const vise_host_api_v1,
    info: *mut vise_plugin_info_v1,
) -> vise_status_t {
    if host.is_null() || info.is_null() {
        return VISE_ERR_INVALID_ARG;
    }
    // SAFETY: VISE owns both pointers for the duration of the call.
    let host_ref = unsafe { &*host };
    pets_core::api::set_logger(log_line);
    let dir = plugins_dir();
    pets_host::open_log(&dir);
    settings::set_ini_path(&dir);
    migrate_legacy(&dir);
    let cfg = pets_core::api::load_config(&dir);
    log_line(&format!("api: version={} stable_facade=1", pets_core::api::ApiVersion::CURRENT));
    let assets = pets_host::assets::init(&dir, "0.1.0");
    log_line(&format!(
        "assets: wired catalog={} outfits={}",
        pets_core::api::ports::AssetProvider::catalog(assets).len(),
        pets_host::assets::outfit_catalog()
            .map(|v| pets_core::api::ports::OutfitCatalogPort::entries(&v, "").len())
            .unwrap_or_default()
    ));
    settings::load();
    gameui_page::probe();
    if !pets_host::init_host(host) {
        let msg = format!(
            "host ABI {}.{} rejected (need {}.{})",
            host_ref.abi_major, host_ref.abi_minor,
            pets_abi::VISE_ABI_MAJOR, pets_abi::VISE_ABI_MINOR
        );
        log_line(&msg);
        if let Some(log) = host_ref.log {
            let full = format!("[GTA-VI-PETs] {msg}");
            // SAFETY: `full` is a live UTF-8 buffer for the synchronous host log call.
            unsafe { log(host_ref.ctx, pets_abi::VISE_LOG_ERROR, vise_str_view_t::from_str(&full)) };
        }
        return VISE_ERR_ABI_MISMATCH;
    }
    log_line(&format!(
        "GTA-VI-PETs {} starting (host ABI {}.{})",
        String::from_utf8_lossy(VERSION),
        host_ref.abi_major,
        host_ref.abi_minor
    ));
    // SAFETY: `info` is a live writable struct supplied by VISE.
    let info = unsafe { &mut *info };
    info.size = std::mem::size_of::<vise_plugin_info_v1>() as u32;
    info.abi_major = pets_abi::VISE_ABI_MAJOR;
    info.abi_minor = host_ref.abi_minor.min(pets_abi::VISE_ABI_MINOR);
    info.name = vise_str_view_t::from_bytes(NAME);
    info.version = vise_str_view_t::from_bytes(VERSION);
    info.author = vise_str_view_t::from_bytes(AUTHOR);

    // `Disable=1` in GTA-VI-PETs.ini is an explicit kill switch: nothing is initialized.
    if cfg.disabled {
        log_line("kill switch: Disable=1 in GTA-VI-PETs.ini — companion init skipped");
        return VISE_OK;
    }
    companion::init(&dir);
    companion::set_enabled(settings::enabled());

    let h = pets_host::host().expect("host bound above");
    if pets_host::has_cap(pets_host::CAP_SCRIPT_TICK) {
        if let Some(register_tick) = h.register_tick {
            let mut handle = vise_handle_t::default();
            // SAFETY: `on_tick` runs on the script tick thread; no borrowed pointers.
            if unsafe { register_tick(h.ctx, on_tick, std::ptr::null_mut(), &mut handle) } == VISE_OK {
                TICK_HANDLE.store(pack_handle(handle), Ordering::Release);
            }
        }
    }
    if pets_host::has_cap(pets_host::CAP_KEYBOARD) {
        if let Some(register_key) = h.register_key {
            let mut handle = vise_handle_t::default();
            // SAFETY: key callback only queues into `KEYS`, never calls natives or locks K9 state.
            if unsafe { register_key(h.ctx, on_key, std::ptr::null_mut(), &mut handle) } == VISE_OK {
                KEY_HANDLE.store(pack_handle(handle), Ordering::Release);
            }
        }
    }
    if pets_host::has_cap(pets_host::CAP_OVERLAY_DRAW) {
        if let Some(register_hud) = h.register_hud {
            let mut handle = vise_handle_t::default();
            // SAFETY: HUD callback only draws within `draw::with_api`; no natives invoked.
            if unsafe { register_hud(h.ctx, on_hud, std::ptr::null_mut(), &mut handle) } == VISE_OK {
                HUD_HANDLE.store(pack_handle(handle), Ordering::Release);
            }
        }
    }
    if pets_host::has_cap(pets_host::CAP_PAUSE_MENU) {
        if let Some(register_pause_entry) = h.register_pause_entry {
            let desc = vise_pause_entry_desc_v1 {
                size: VISE_PAUSE_ENTRY_DESC_ICON_SIZE,
                flags: VISE_PAUSE_ENTRY_FLAG_NONE,
                label: vise_str_view_t::from_bytes(settings::title(settings::lang_zh()).as_bytes()),
                on_select: Some(on_pause_select),
                on_command: Some(on_pause_command),
                user: std::ptr::null_mut(),
                icon_kind: VISE_PAUSE_ICON_DEFAULT,
                icon_index: 0,
                icon_key: 0,
            };
            let mut handle = vise_handle_t::default();
            // SAFETY: the descriptor's label/function pointers are `'static`.
            if unsafe { register_pause_entry(h.ctx, &desc, &mut handle) } == VISE_OK {
                PAUSE_HANDLE.store(pack_handle(handle), Ordering::Release);
            }
        }
    }
    log_line(&format!(
        "GTA-VI-PETs ready: caps={:#x} tick={} key={} hud={} pause={}",
        pets_host::caps(),
        TICK_HANDLE.load(Ordering::Relaxed) != 0,
        KEY_HANDLE.load(Ordering::Relaxed) != 0,
        HUD_HANDLE.load(Ordering::Relaxed) != 0,
        PAUSE_HANDLE.load(Ordering::Relaxed) != 0,
    ));
    VISE_OK
}

/// Optional VISE shutdown entry (`VISE_PLUGIN_SHUTDOWN`, vise.h:721).
#[no_mangle]
pub unsafe extern "system" fn vise_plugin_shutdown(_host: *const vise_host_api_v1) {
    gameui_page::shutdown_deferred();
    settings::close_page();
    if let Some(h) = pets_host::host() {
        let unreg = [
            (h.unregister_pause_entry, PAUSE_HANDLE.swap(0, Ordering::AcqRel)),
            (h.unregister_hud, HUD_HANDLE.swap(0, Ordering::AcqRel)),
            (h.unregister_key, KEY_HANDLE.swap(0, Ordering::AcqRel)),
            (h.unregister_tick, TICK_HANDLE.swap(0, Ordering::AcqRel)),
        ];
        for (f, packed) in unreg {
            if packed != 0 {
                if let Some(f) = f {
                    // SAFETY: handles were produced by the matching registration calls.
                    unsafe { let _ = f(h.ctx, unpack_handle(packed)); }
                }
            }
        }
    }
    PAUSE_ENTRY.store(0, Ordering::Release);
    companion::shutdown();
    log_line("GTA-VI-PETs shutdown");
    pets_host::shutdown_host();
}

#[no_mangle]
pub extern "system" fn DllMain(hmodule: *mut c_void, reason: u32, _reserved: *mut c_void) -> i32 {
    if reason == DLL_PROCESS_ATTACH {
        PLUGIN_HMODULE.store(hmodule as usize, Ordering::Release);
        // SAFETY: standard loader bookkeeping; no locks, heap, I/O or large stack frames
        // under the loader lock. Path resolution happens later in `vise_plugin_init`.
        unsafe { let _ = win::DisableThreadLibraryCalls(hmodule); }
    }
    1
}

#[cfg(test)]
mod tests {
    use super::{plugins_dir, DllMain, DLL_PROCESS_ATTACH, PLUGIN_DIR, PLUGIN_HMODULE};
    use std::sync::atomic::Ordering;

    #[test]
    fn dllmain_does_not_resolve_paths_under_loader_lock() {
        let h = 0x1800_0000usize as *mut std::ffi::c_void;
        assert_eq!(DllMain(h, DLL_PROCESS_ATTACH, std::ptr::null_mut()), 1);
        assert_eq!(PLUGIN_HMODULE.load(Ordering::Acquire), h as usize);
        assert!(PLUGIN_DIR.get().is_none());
        let _ = plugins_dir();
    }

    #[test]
    fn composition_root_uses_only_the_stable_domain_facade() {
        let sources = [
            include_str!("lib.rs"),
            include_str!("companion.rs"),
            include_str!("settings.rs"),
            include_str!("gameui_page.rs"),
        ];
        let prefix = "pets_core::";
        let mut modules = Vec::new();
        for src in sources {
            // Scan production code only, excluding this test module's literals.
            let src = src.split("#[cfg(test)]").next().unwrap_or(src);
            for (at, _) in src.match_indices(prefix) {
                let tail = &src[at + prefix.len()..];
                let ident: String = tail
                    .chars()
                    .take_while(|c| c.is_alphanumeric() || *c == '_')
                    .collect();
                modules.push(ident);
            }
        }
        assert!(!modules.is_empty());
        assert!(
            modules.iter().all(|m| m == "api"),
            "composition root referenced internal domain modules: {modules:?}"
        );
    }

    #[test]
    fn pe_exports_remain_exactly_the_three_vise_entry_points() {
        let src = include_str!("lib.rs");
        let mut exports = Vec::new();
        for line in src.lines() {
            if line.contains("#[no_mangle]") {
                continue;
            }
            if let Some(rest) = line.strip_prefix("pub unsafe extern \"system\" fn ") {
                exports.push(rest.split('(').next().unwrap_or("").trim().to_owned());
            } else if let Some(rest) = line.strip_prefix("pub extern \"system\" fn ") {
                exports.push(rest.split('(').next().unwrap_or("").trim().to_owned());
            }
        }
        exports.sort();
        assert_eq!(
            exports,
            vec!["DllMain", "vise_plugin_init", "vise_plugin_shutdown"]
        );
    }
}
