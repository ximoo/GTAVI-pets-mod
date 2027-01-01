//! K9 companion facade around `pets_core`: init, enable/disable, per-frame tick/draw and
//! keyboard forwarding. All K9 runtime state lives in the [`K9Host`] behind a mutex.
//!
//! adds single-consumption priority dispatch for VISE `register_key` events and the L1
//! dual-protagonist floating context interaction menu state skeleton (rendering is ).

use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

use pets_abi::limits::KEY_EVENT_QUEUE_MAX;
use pets_core::api::legacy::input::{
    coexist_bound_vks, coexist_consume, consume_layer, Action, ConsumeLayer, KeyEvent, KeyMap,
    LayerState, VK_DOWN, VK_ESCAPE, VK_PAD_A, VK_PAD_B, VK_PAD_DDOWN, VK_PAD_DUP, VK_RETURN,
    VK_UP,
};
use pets_core::api::legacy::menu::{
    assemble_interaction_menu, interaction_menu_open_log, interaction_menu_select_log, Anchor,
    InteractionMenuState, PartnerCharacter, PetAvatarSource,
};
use pets_core::api::legacy::pet::{self, Host as CoreHost};
use pets_host::pet_host::K9Host;
use pets_host::log_line;

use crate::settings;

static STATE: Mutex<Option<K9Host>> = Mutex::new(None);
static ENABLED: AtomicBool = AtomicBool::new(false);

#[derive(Clone, Copy)]
struct KeyEventQueue {
    key: u32,
    was_down: bool,
    is_up: bool,
}

/// Keyboard edges waiting for the next tick. The VISE `register_key` callback may run on
/// the game window thread while a ViceHook spawn call has yielded the script fiber, so
/// `on_key` must never lock `STATE`; it queues here instead.
static KEYS: Mutex<Vec<KeyEventQueue>> = Mutex::new(Vec::new());

/// L1 interaction menu skeleton state and last consuming layer .
struct Runtime {
    interaction_open: bool,
    interaction_state: Option<InteractionMenuState>,
    cursor: usize,
    last_layer: Option<ConsumeLayer>,
}

impl Runtime {
    const fn new() -> Self {
        Self {
            interaction_open: false,
            interaction_state: None,
            cursor: 0,
            last_layer: None,
        }
    }
}

static RUNTIME: Mutex<Runtime> = Mutex::new(Runtime::new());

fn take_keys() -> Vec<KeyEventQueue> {
    std::mem::take(&mut *KEYS.lock().unwrap_or_else(|e| e.into_inner()))
}

fn with_host<R>(f: impl FnOnce(&mut K9Host) -> R) -> Option<R> {
    let mut guard = STATE.lock().unwrap_or_else(|e| e.into_inner());
    guard.as_mut().map(f)
}

fn layer_state(interaction_open: bool) -> LayerState {
    LayerState {
        rebind_capture: settings::rebind_capture(),
        editing: settings::editing(),
        interact_menu: interaction_open,
        settings_page: settings::page_open(),
        ui_menu_open: pets_host::vise_menu_open(),
    }
}

fn queue_key(key: u32) {
    let mut keys = KEYS.lock().unwrap_or_else(|e| e.into_inner());
    if keys.len() < KEY_EVENT_QUEUE_MAX {
        keys.push(KeyEventQueue { key, was_down: false, is_up: false });
    }
}

/// Construct the K9 host and load config/settings/overlay once.
pub fn init(plugins_dir: &Path) {
    let mut guard = STATE.lock().unwrap_or_else(|e| e.into_inner());
    if guard.is_some() {
        return;
    }
    let zh = pets_host::log_dir().is_some() && crate::settings::lang_zh();
    *guard = Some(K9Host::new(plugins_dir, zh));
}

/// Toggle K9 immediately (off clears pet/menu/HUD, on restores).
pub fn set_enabled(on: bool) {
    let was = ENABLED.swap(on, Ordering::Relaxed);
    if was == on {
        return;
    }
    let _ = with_host(|h| h.on_enabled_change(on));
    log_line(&format!("companion: K9 -> {}", if on { "ON" } else { "OFF" }));
}

pub fn enabled() -> bool {
    ENABLED.load(Ordering::Relaxed)
}

/// Active pet or cached tamable target in range; both qualify for long-press coexistence.
fn coexist_target_present() -> bool {
    let st = pet::pet_state();
    if st.mode != pet::Mode::Dismissed && st.ped.valid() {
        return true;
    }
    pet::pet_with(|p| p.candidate.is_some())
}

/// Script-tick evaluation of `coexist_consume` over every currently bound coexist key.
/// Short presses never consume; only a qualifying hold logs `input: consumed by=l0 vk=<vk>`.
fn resolve_coexist_consume(
    hold_ms: u64,
    threshold_ms: u64,
    target_present: bool,
    layers: &LayerState,
    km: &KeyMap,
) -> Option<i32> {
    for vk in coexist_bound_vks(km) {
        let ev = KeyEvent { vk, down: true, repeat: false, mods: 0 };
        if coexist_consume(ev, hold_ms, threshold_ms, target_present, layers, km) {
            return Some(vk);
        }
    }
    None
}

/// Per-frame tick: `ui_open` when a VISE menu or our settings page is on screen.
pub fn tick(ui_open: bool, zh: bool, dt: f32) {
    let events = take_keys();
    let interaction_open = RUNTIME.lock().unwrap_or_else(|e| e.into_inner()).interaction_open;
    let layers = layer_state(interaction_open);
    let km = settings::keymap();
    let target_present = coexist_target_present();
    let consumed = with_host(|h| {
        for ev in events {
            h.on_event(ev.key, ev.was_down, ev.is_up);
        }
        h.tick(ui_open, zh, dt);
 // live path: `input.interact_held_ms` (K9Host::interact_held_ms) decides whether
        // E / PadX is consumed by L0 on this tick; short presses return to native interaction.
        let hold_ms = h.interact_held_ms();
        let threshold_ms = h.config_snapshot().wild_tame_hold_ms as u64;
        let vk = resolve_coexist_consume(hold_ms, threshold_ms, target_present, &layers, &km);
        if let Some(vk) = vk {
            h.on_event(vk as u32, false, false);
        }
        vk
    });
    if consumed.flatten().is_some() {
        RUNTIME.lock().unwrap_or_else(|e| e.into_inner()).last_layer = Some(ConsumeLayer::L0);
    }
}

/// Keyboard event from VISE `register_key`. Only queues the edge after single-consumption
/// priority resolution; coexist keys (`E` / `PadX`) are deferred to the script tick's
/// `coexist_consume` so short presses return to native interaction; never calls natives or
/// locks `STATE`.
pub fn on_key(key: u32, down: bool, up: bool) {
    if !down || up {
        return;
    }
    let ev = KeyEvent { vk: key as i32, down: true, repeat: false, mods: 0 };
    let mut rt = RUNTIME.lock().unwrap_or_else(|e| e.into_inner());
    let layers = layer_state(rt.interaction_open);
    let km = settings::keymap();
    let Some(layer) = consume_layer(ev, &layers, &km) else {
        return;
    };
    rt.last_layer = Some(layer);
    if layer == ConsumeLayer::RebindCapture || layer == ConsumeLayer::Edit {
        settings::set_captured_key(ev.vk);
    } else if layer == ConsumeLayer::InteractMenu {
        interact_menu_key(&mut rt, ev.vk, &km);
    } else if layer == ConsumeLayer::L0 {
        queue_key(key);
    }
}

fn interact_menu_key(rt: &mut Runtime, vk: i32, km: &KeyMap) {
    let close = km.vk(Action::MenuToggle) == Some(vk) || vk == VK_ESCAPE || vk == VK_PAD_B;
    if close {
        rt.interaction_open = false;
        rt.interaction_state = None;
        rt.cursor = 0;
        log_line("interact_menu: close");
        return;
    }
    let Some(st) = rt.interaction_state.as_ref() else { return };
    let rows = st.pet_rows.len();
    if rows == 0 {
        return;
    }
    if vk == VK_UP || vk == VK_PAD_DUP {
        rt.cursor = (rt.cursor + rows - 1) % rows;
    } else if vk == VK_DOWN || vk == VK_PAD_DDOWN {
        rt.cursor = (rt.cursor + 1) % rows;
    } else if vk == VK_RETURN || vk == VK_PAD_A {
        if let Some(row) = rt.interaction_state.as_ref().and_then(|s| s.pet_rows.get(rt.cursor)) {
            log_line(&interaction_menu_select_log(row));
            pets_host::emit_event("pets.interact_menu.select", row.action);
        }
    }
}

/// Assemble and open the L1 dual-protagonist floating context interaction menu skeleton.
/// Returns `None` when no active pet exists (no empty placeholder). owns rendering.
#[allow(dead_code)] // calls with live dual-protagonist / active_uid data after wiring
pub fn open_interaction_menu(
    partner_present: bool,
    partner_character: PartnerCharacter,
    pet_name: &str,
    uid: &str,
    avatar_source: PetAvatarSource,
    anchor: Anchor,
) -> Option<InteractionMenuState> {
    let state = assemble_interaction_menu(
        partner_present,
        partner_character,
        pet_name,
        uid,
        avatar_source,
        anchor,
    )?;
    let mut rt = RUNTIME.lock().unwrap_or_else(|e| e.into_inner());
    rt.interaction_open = true;
    rt.interaction_state = Some(state.clone());
    rt.cursor = 0;
    log_line(&interaction_menu_open_log(&state));
    Some(state)
}

pub fn close_interaction_menu() {
    let mut rt = RUNTIME.lock().unwrap_or_else(|e| e.into_inner());
    if rt.interaction_open {
        rt.interaction_open = false;
        rt.interaction_state = None;
        rt.cursor = 0;
        log_line("interact_menu: close");
    }
}

#[allow(dead_code)] // draw/cursor integration
pub fn interaction_menu_open() -> bool {
    RUNTIME.lock().unwrap_or_else(|e| e.into_inner()).interaction_open
}

#[allow(dead_code)] // draw integration
pub fn interaction_menu_state() -> Option<InteractionMenuState> {
    RUNTIME.lock().unwrap_or_else(|e| e.into_inner()).interaction_state.clone()
}

#[allow(dead_code)] // diagnostics / key-capture routing
pub fn last_consume_layer() -> Option<ConsumeLayer> {
    RUNTIME.lock().unwrap_or_else(|e| e.into_inner()).last_layer
}

/// Runtime key map access and rebind entry points (settings owns atomic INI persistence).
#[allow(dead_code)] // / settings tab 3
pub fn keymap() -> KeyMap {
    settings::keymap()
}

#[allow(dead_code)] // key capture Apply
pub fn rebind(action: Action, vk: i32) -> Result<(), pets_core::api::legacy::input::RebindError> {
    settings::rebind(action, vk)
}

#[allow(dead_code)] // "restore default keys" button
pub fn restore_default_keys() -> bool {
    settings::restore_default_keys()
}

#[allow(dead_code)] // "restore 0.1.0 F6" option
pub fn restore_legacy_f6() -> bool {
    settings::restore_legacy_f6()
}

/// Draw the K9 overlay (menu, HUD, prompt) over the game viewport.
pub fn draw(w: f32, h: f32) {
    let _ = with_host(|host| host.draw(w, h));
}

/// Release the K9 runtime with local-only cleanup; called from `vise_plugin_shutdown`,
/// where VISE `invoke_native` is unavailable (natives-abi-1.1.md §5.1/5.5).
pub fn shutdown() {
    let host = {
        let mut guard = STATE.lock().unwrap_or_else(|e| e.into_inner());
        guard.take()
    };
    if let Some(mut h) = host {
        h.shutdown_local();
        log_line("companion: K9 shutdown");
    }
    ENABLED.store(false, Ordering::Relaxed);
    close_interaction_menu();
}

// ---------------------------------------------------------------------------
// Standalone settings page surface
// ---------------------------------------------------------------------------

pub fn config_snapshot() -> pets_core::api::legacy::config::Config {
    with_host(|h| h.config_snapshot()).unwrap_or_default()
}

pub fn apply_config_key(key: &str, value: &str) -> bool {
    with_host(|h| h.apply_config_key(key, &value)).unwrap_or(false)
}

pub fn pet_look_step(dir: i32) {
    let _ = with_host(|h| h.pet_look_step_panel(dir));
}

pub fn pet_look_label() -> String {
    with_host(|h| h.pet_look_label()).unwrap_or_default()
}

pub fn pet_look_position() -> (i32, i32) {
    with_host(|h| h.pet_look_position()).unwrap_or((-1, 0))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn interaction_menu_skeleton_open_select_close() {
        close_interaction_menu();
        let st = open_interaction_menu(
            true,
            PartnerCharacter::Jason,
            "Chop",
            "uid-7",
            PetAvatarSource::Native,
            Anchor { x: 0.5, y: 0.4, visible: true },
        )
        .expect("active pet assembles L1 skeleton");
        assert!(interaction_menu_open());
        assert_eq!(interaction_menu_state(), Some(st));
        assert!(on_key_result_is_interact_menu(VK_DOWN));
        assert!(interaction_menu_open());
        assert!(on_key_result_is_interact_menu(VK_RETURN));
        assert!(on_key_result_is_interact_menu(VK_ESCAPE));
        assert!(!interaction_menu_open());
        assert_eq!(interaction_menu_state(), None);
    }

    fn on_key_result_is_interact_menu(vk: i32) -> bool {
        on_key(vk as u32, true, false);
        last_consume_layer() == Some(ConsumeLayer::InteractMenu)
    }

    #[test]
    fn coexist_live_path_short_press_native_long_press_consumed_menu_yields() {
        use pets_core::api::legacy::input::{coexist_consume, COEXIST_VKS, VK_E, VK_PAD_X};

        close_interaction_menu();
        settings::close_page();
        {
            let mut rt = RUNTIME.lock().unwrap_or_else(|e| e.into_inner());
            rt.last_layer = None;
        }
        let km = settings::keymap();
        let layers = layer_state(false);
        assert_eq!(coexist_bound_vks(&km), COEXIST_VKS);

        // Short E / PadX key-down edge: no L0 consumption, nothing queued for K9Host.
        on_key(VK_E as u32, true, false);
        on_key(VK_PAD_X as u32, true, false);
        assert_ne!(last_consume_layer(), Some(ConsumeLayer::L0));
        assert_eq!(consume_layer(
            KeyEvent { vk: VK_E, down: true, repeat: false, mods: 0 },
            &layers,
            &km
        ), None);
        assert!(KEYS.lock().unwrap_or_else(|e| e.into_inner()).is_empty());
        assert_eq!(resolve_coexist_consume(200, 900, true, &layers, &km), None);

        // Long press with an active/cached target consumes E; with no target returns to native.
        assert_eq!(resolve_coexist_consume(950, 900, true, &layers, &km), Some(VK_E));
        assert_eq!(resolve_coexist_consume(950, 900, false, &layers, &km), None);
        assert!(coexist_consume(
            KeyEvent { vk: VK_PAD_X, down: true, repeat: false, mods: 0 },
            950,
            900,
            true,
            &layers,
            &km
        ));
        // Rebound coexist keys follow the coexist path, never raw L0 key-down consumption.
        let mut rebound = KeyMap::default();
        rebound.rebind(Action::BondRevive, b'K' as i32).unwrap();
        assert!(coexist_bound_vks(&rebound).contains(&(b'K' as i32)));
        assert_eq!(
            consume_layer(
                KeyEvent { vk: b'K' as i32, down: true, repeat: false, mods: 0 },
                &layers,
                &rebound
            ),
            None
        );

        // Native UI menu or L1 interaction menu yields to the game.
        let ui = LayerState { ui_menu_open: true, ..layers };
        assert_eq!(resolve_coexist_consume(950, 900, true, &ui, &km), None);
        let interact = LayerState { interact_menu: true, ..layers };
        assert_eq!(resolve_coexist_consume(950, 900, true, &interact, &km), None);
        // Capturing/settings layers still own their own keys.
        let settings = LayerState { settings_page: true, ..layers };
        assert_eq!(
            consume_layer(
                KeyEvent { vk: VK_E, down: true, repeat: false, mods: 0 },
                &settings,
                &km
            ),
            Some(ConsumeLayer::SettingsPage)
        );
        // Script tick runs the live path without panicking when no host is initialized.
        tick(false, true, 0.016);
    }

    #[test]
    fn native_ui_menu_blocks_l0_and_l1_via_layer_state() {
        let km = settings::keymap();
        let ui = LayerState { ui_menu_open: true, ..Default::default() };
        let ev = KeyEvent { vk: km.vk(Action::MenuToggle).unwrap(), down: true, repeat: false, mods: 0 };
        assert_eq!(consume_layer(ev, &ui, &km), None);
        let l0 = KeyEvent { vk: km.vk(Action::SummonOrDismiss).unwrap(), down: true, repeat: false, mods: 0 };
        assert_eq!(consume_layer(l0, &ui, &km), None);
    }
}
