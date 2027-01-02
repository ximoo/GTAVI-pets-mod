//! K9 companion facade around `pets_core`: init, enable/disable, per-frame tick/draw and
//! keyboard forwarding. All K9 runtime state lives in the [`K9Host`] behind a mutex.
//!
//! adds single-consumption priority dispatch for VISE `register_key` events and the L1
//! dual-protagonist floating context interaction menu state skeleton (rendering is ).

use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};

use pets_abi::limits::KEY_EVENT_QUEUE_MAX;
use pets_core::api::legacy::gamepad::{
    self, Device, GamepadConfig, GamepadState, NavAction, NavLayer,
};
use pets_core::api::legacy::input::{
    coexist_bound_vks, consume_layer, Action, ConsumeLayer, KeyEvent, KeyMap,
    LayerState, VK_DOWN, VK_ESCAPE, VK_PAD_A, VK_PAD_B, VK_PAD_DDOWN, VK_PAD_DUP, VK_RETURN,
    VK_UP,
};
use pets_core::api::ports::{GamepadPort, GamepadQuery};
use pets_core::api::legacy::i18n::Language;
use pets_core::api::legacy::interact_menu as im;
use pets_core::api::legacy::menu::{
    assemble_interaction_menu, interaction_menu_open_log, interaction_menu_select_log,
    take_rename_request, InteractionMenuState, PetAvatarSource,
};
#[cfg(test)]
use pets_core::api::legacy::menu::{Anchor, PartnerCharacter};
use pets_core::api::legacy::pet::{self, Host as CoreHost};
use pets_core::api::legacy::rename::RenameOrigin;
use pets_host::adapters::vise_gamepad;
use pets_host::adapters::vise_interact_menu as menu_adapter;
use pets_host::adapters::vise_list_menu::{self, ListEvent};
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

/// L1 floating context interaction menu state and last consuming layer.
struct Runtime {
    interaction_open: bool,
    interaction_state: Option<InteractionMenuState>,
    cursor: usize,
    last_layer: Option<ConsumeLayer>,
    open_requested: bool,
    avatar_source: PetAvatarSource,
    was_partner_present: bool,
    native_context_tried: bool,
}

impl Runtime {
    const fn new() -> Self {
        Self {
            interaction_open: false,
            interaction_state: None,
            cursor: 0,
            last_layer: None,
            open_requested: false,
            avatar_source: PetAvatarSource::Procedural,
            was_partner_present: false,
            native_context_tried: false,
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
        settings_page: crate::gameui_page::gameui_active(),
        ui_menu_open: pets_host::vise_menu_open(),
    }
}

fn queue_key(key: u32) {
    let mut keys = KEYS.lock().unwrap_or_else(|e| e.into_inner());
    if keys.len() < KEY_EVENT_QUEUE_MAX {
        keys.push(KeyEventQueue { key, was_down: false, is_up: false });
    }
}

/// Forward only gamepad key-up edges so `K9Host::on_event` clears the `self.pad` bit.
fn queue_pad_up(key: u32) {
    let mut keys = KEYS.lock().unwrap_or_else(|e| e.into_inner());
    if keys.len() < KEY_EVENT_QUEUE_MAX {
        keys.push(KeyEventQueue { key, was_down: true, is_up: true });
    }
}

/// Gamepad config loaded once from `config/gamepad.json` with embedded fallback.
fn gamepad_cfg() -> &'static GamepadConfig {
    static CFG: OnceLock<GamepadConfig> = OnceLock::new();
    CFG.get_or_init(|| {
        let fallback = GamepadConfig::embedded();
        let path = settings::plugins_dir().join("config").join("gamepad.json");
        match std::fs::read_to_string(&path) {
            Ok(text) => match GamepadConfig::parse(&text) {
                Ok(cfg) => cfg,
                Err(_) => {
                    log_line("config: fallback embedded schema=1 reason=gamepad_invalid");
                    fallback
                }
            },
            Err(_) => fallback,
        }
    })
}

/// Whether `vk` is one of the synthesized gamepad VKs (never a physical keyboard key).
pub fn is_pad_vk(vk: i32) -> bool {
    gamepad_cfg().is_pad_vk(vk)
}

/// Repeat interval for an analog-stick direction while the settings page is open, so holding
/// the stick steps a value at a readable rate instead of every script tick.
const STICK_NAV_REPEAT_MS: u64 = 300;

struct GamepadRuntime {
    cfg: &'static GamepadConfig,
    state: GamepadState,
    /// Stick-driven settings-page navigation: last emitted direction VK and next repeat time.
    stick_vk: i32,
    stick_next_ms: u64,
}

impl GamepadRuntime {
    fn new() -> Self {
        // Gamepad bindings live in the single runtime `KeyMap` (`[keys] action=vk,pad`),
        // never in a second table here.
        Self {
            cfg: gamepad_cfg(),
            state: GamepadState::default(),
            stick_vk: 0,
            stick_next_ms: 0,
        }
    }
}

fn gamepad_runtime() -> &'static Mutex<GamepadRuntime> {
    static GP: OnceLock<Mutex<GamepadRuntime>> = OnceLock::new();
    GP.get_or_init(|| Mutex::new(GamepadRuntime::new()))
}

/// One script-tick gamepad poll outcome, kept separate from native calls for offline tests.
#[derive(Default)]
struct GamepadPoll {
    logs: Vec<String>,
    down_edges: Vec<i32>,
    up_edges: Vec<i32>,
    interact_vks: Vec<i32>,
    /// Pad edges (D-Pad / A / B / stick / menu toggle) routed to the settings page key handler.
    settings_vks: Vec<i32>,
    capture_vks: Vec<i32>,
    pad_vks: Vec<i32>,
    cleared: bool,
    /// MenuToggle pad edge with no menu open: open the L1 interaction menu.
    open_l1: bool,
}

fn push_unique(out: &mut Vec<i32>, vk: i32) {
    if !out.contains(&vk) {
        out.push(vk);
    }
}

/// Single winning layer for one rising gamepad edge, in the same strict priority as
/// `input::consume_layer`: rebind capture > edit > L1 interaction menu > L2 settings page > L0.
/// A native UI menu blocks every layer except an active PETs capture/edit/settings layer; an
/// unmuted frame with no higher PETs layer belongs to L0 (which includes the host-tracked
/// coexist `PadX` hold, never dispatched as an action by this classifier).
fn pad_edge_owner(layers: &LayerState) -> Option<ConsumeLayer> {
    if layers.ui_menu_open && !(layers.rebind_capture || layers.editing || layers.settings_page) {
        return None;
    }
    if layers.rebind_capture {
        return Some(ConsumeLayer::RebindCapture);
    }
    if layers.editing {
        return Some(ConsumeLayer::Edit);
    }
    if layers.interact_menu {
        return Some(ConsumeLayer::InteractMenu);
    }
    if layers.settings_page {
        return Some(ConsumeLayer::SettingsPage);
    }
    Some(ConsumeLayer::L0)
}

/// Script-tick polling of declared `PAD::*` queries. Never called from `on_key` or `on_hud`.
///
/// Edges come from `PAD::IS_CONTROL_PRESSED` sampled every tick and compared with the previous
/// tick, never from `PAD::IS_CONTROL_JUST_PRESSED` (true only on the game frame of the press,
/// which a script tick can miss — `VISE CHANGELOG.md:537`). `PAD::IS_USING_KEYBOARD_AND_MOUSE`
/// is a constant-0 stub in 1.0.2.1, so the active device is derived from input activity: a
/// keyboard event within `keyboard_attribution_ms` owns the tick, any pressed control action
/// marks the gamepad.
fn poll_gamepad(
    port: &dyn GamepadPort,
    layers: &LayerState,
    km: &KeyMap,
    now_ms: u64,
    ui_open: bool,
    foreground: bool,
    rows: usize,
) -> GamepadPoll {
    let mut out = GamepadPoll::default();
    let mut rt = gamepad_runtime().lock().unwrap_or_else(|e| e.into_inner());
    out.pad_vks = rt.cfg.buttons.iter().map(|b| b.pad_vk).collect();
    // The settings page lives inside `ui_open`, but its D-Pad / A / B / stick navigation must
    // keep polling; only the VISE pause menu (`ui_menu_open`), a non-settings `ui_open` overlay,
    // or an unfocused game window silences the pad and clears held state.
    let muted = !foreground || layers.ui_menu_open || (ui_open && !layers.settings_page);

    if muted {
        let reason = if !foreground {
            "focus_lost"
        } else if layers.ui_menu_open {
            "ui_menu"
        } else {
            "pause"
        };
        let held = rt.state.clear(reason);
        rt.stick_vk = 0;
        rt.stick_next_ms = 0;
        if !held.is_empty() {
            out.up_edges.extend(held);
            out.cleared = true;
            out.logs.push(format!("gamepad: cleared reason={reason}"));
        }
        return out;
    }

    let keyboard_owns = rt.state.keyboard_recent(now_ms, rt.cfg.keyboard_attribution_ms);
    let mut pressed_now: Vec<(i32, bool)> = Vec::with_capacity(rt.cfg.buttons.len());
    let mut any_pressed = false;
    for b in &rt.cfg.buttons {
        let pressed = port.control(&b.button, GamepadQuery::Pressed).unwrap_or(false);
        any_pressed |= pressed;
        pressed_now.push((b.pad_vk, pressed));
    }

    // `PAD::IS_USING_KEYBOARD_AND_MOUSE` is a constant-0 stub in 1.0.2.1: the production port
    // returns `None` and the active device is derived from input activity.
    let device = match port.using_keyboard_and_mouse() {
        Some(using_km) => Device::from_keyboard_mouse(using_km, rt.cfg.keyboard_when_true),
        None if keyboard_owns => Device::Keyboard,
        None if any_pressed => Device::Gamepad,
        None => rt.state.device,
    };
    if let Some(line) = rt.state.set_device(device) {
        out.logs.push(line);
        if device == Device::Gamepad {
            out.logs.push(rt.cfg.load_log());
        }
    }
    if !rt.state.device_logged {
        out.logs.push(rt.state.first_device_log());
    }

    if device != Device::Gamepad {
        let reason = if keyboard_owns { "keyboard" } else { "device_keyboard" };
        let held = rt.state.clear(reason);
        rt.stick_vk = 0;
        rt.stick_next_ms = 0;
        if !held.is_empty() {
            out.up_edges.extend(held);
            out.cleared = true;
            out.logs.push(format!("gamepad: cleared reason={reason}"));
        }
        return out;
    }

    let menu_pad = km.pad(Action::MenuToggle);
    for (vk, pressed) in pressed_now {
        if pressed {
            if rt.state.press(vk, now_ms) {
                let nav = rt
                    .cfg
                    .button_by_vk(vk)
                    .and_then(|b| NavAction::from_nav(&b.nav));
                // Each rising pad edge has exactly one winning layer; only L0-owned edges are
                // forwarded to K9Host (`down_edges`). Navigation edges go only to the winning
                // settings / interact-menu layer, never to both. `consume_pad_edge` is used
                // solely to attribute the poll log line.
                let owner = pad_edge_owner(layers);
                if let Some((action, _)) = gamepad::consume_pad_edge(vk, km, layers) {
                    out.logs.push(gamepad::poll_log(action, vk, true));
                }
                match owner {
                    Some(ConsumeLayer::RebindCapture) | Some(ConsumeLayer::Edit) => {
                        push_unique(&mut out.capture_vks, vk);
                    }
                    Some(ConsumeLayer::InteractMenu) => {
                        if menu_pad == Some(vk) || nav.is_some() {
                            push_unique(&mut out.interact_vks, vk);
                        }
                    }
                    Some(ConsumeLayer::SettingsPage) => {
                        if menu_pad == Some(vk) || nav.is_some() {
                            push_unique(&mut out.settings_vks, vk);
                        }
                    }
                    Some(ConsumeLayer::L0) => {
                        // The pad MenuToggle follows the keyboard `MenuToggle` routing exactly:
                        // it opens L1 and never reaches the K9 overlay menu toggle in
                        // `input_tick`.
                        if menu_pad == Some(vk) {
                            out.open_l1 = true;
                        } else {
                            out.down_edges.push(vk);
                        }
                    }
                    None => {}
                }
                if let Some(nav) = nav {
                    let focus = rt.state.nav_step(nav, rows);
                    if rows > 0 || rt.state.layer == NavLayer::Preview {
                        out.logs.push(gamepad::nav_log(rt.state.layer, focus));
                    }
                }
            }
        } else if rt.state.release(vk) {
            if menu_pad != Some(vk) {
                out.up_edges.push(vk);
            }
            if let Some((action, _)) = gamepad::consume_pad_edge(vk, km, layers) {
                out.logs.push(gamepad::poll_log(action, vk, false));
            }
        }
    }

    if layers.settings_page || rt.state.layer == NavLayer::Preview {
        let dx = port.axis("LX").unwrap_or(0.0);
        let dy = port.axis("LY").unwrap_or(0.0);
        let (dx, dy) = gamepad::axis_delta(dx, dy, rt.cfg);
        if dx != 0.0 || dy != 0.0 {
            let cfg = rt.cfg;
            rt.state.apply_axis(dx, dy, cfg);
            out.logs.push(gamepad::nav_log(NavLayer::Preview, rt.state.focus));
        }
        // Settings page stick: emit the matching D-Pad VK once per press and on a fixed repeat.
        if layers.settings_page {
            match gamepad::stick_nav_vk(dx, dy) {
                Some(vk) => {
                    if vk != rt.stick_vk || now_ms >= rt.stick_next_ms {
                        push_unique(&mut out.settings_vks, vk);
                        rt.stick_vk = vk;
                        rt.stick_next_ms = now_ms.saturating_add(STICK_NAV_REPEAT_MS);
                    }
                }
                None => {
                    rt.stick_vk = 0;
                    rt.stick_next_ms = 0;
                }
            }
        }
    }
    out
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

/// Push a runtime language switch into the live K9 host.
pub fn apply_language(zh: bool) {
    with_host(|h| h.apply_language(zh));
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
/// Short presses never consume; a qualifying hold logs `input: consumed by=l0 vk=<vk>` once
/// per hold through per-key `GamepadState` timing, never on every subsequent tick.
fn resolve_coexist_consume(
    hold_ms: u64,
    threshold_ms: u64,
    target_present: bool,
    layers: &LayerState,
    km: &KeyMap,
    state: &mut GamepadState,
    now_ms: u64,
) -> Option<i32> {
    for vk in coexist_bound_vks(km) {
        if state.coexist_once(vk, now_ms, hold_ms, threshold_ms, target_present, layers, km) {
            return Some(vk);
        }
    }
    None
}

/// Snapshot of the live active companion used by the floating context panel.
/// `BondedPet.name` in the roster is the single truth for the displayed free-form name.
pub(crate) fn active_pet_snapshot() -> (String, String, String, u8) {
    pet::pet_with(|p| {
        let entry = p.roster.active().cloned();
        let name = entry.as_ref().map(|e| e.name.clone()).unwrap_or_else(|| p.name().to_string());
        // A live companion can outlive its roster identity (e.g. the previous pet was
        // released and the configured breed was summoned again). The L1 menu must still
        // open for it, so fall back to any remaining uid and finally to a stable marker
        // while the ped is alive.
        let uid = entry
            .as_ref()
            .map(|e| e.uid.clone())
            .filter(|u| !u.is_empty())
            .or_else(|| (!p.st.uid.is_empty()).then(|| p.st.uid.clone()))
            .or_else(|| (!p.roster.active_uid.is_empty()).then(|| p.roster.active_uid.clone()))
            .unwrap_or_else(|| {
                if p.st.ped.valid() {
                    "companion-live".to_string()
                } else {
                    String::new()
                }
            });
        let species = entry.as_ref().map(|e| e.species.clone()).unwrap_or_else(|| p.settings.species.clone());
        let bond_level = entry.as_ref().map(|e| e.bond_level).unwrap_or(p.st.bond_level);
        (name, uid, species, bond_level)
    })
}

/// Script-tick refresh of the L1 floating context menu: dual-protagonist probe, screen
/// projection anchor, live pet name/uid and optional native-context experiment.
fn refresh_interaction_menu() {
    let l = im::layout();
    let (name, uid, species, _) = active_pet_snapshot();
    let (interaction_open, open_requested, was_partner_present, native_context_tried) = {
        let rt = RUNTIME.lock().unwrap_or_else(|e| e.into_inner());
        (rt.interaction_open, rt.open_requested, rt.was_partner_present, rt.native_context_tried)
    };
    // Keep native probing off the tick when the panel is closed, except for the cheap
    // presence check that arms auto-open and the full projection probe on actual opening.
    let presence = (!interaction_open && !open_requested && l.auto_open)
        .then(menu_adapter::probe_partner_presence);
    let rising_partner = presence.as_ref().is_some_and(|p| p.partner_present) && !was_partner_present;
    let full_probe = interaction_open || open_requested || rising_partner;
    let probe = if full_probe {
        menu_adapter::probe_partner(&species)
    } else {
        presence.unwrap_or_default()
    };

    let mut rt = RUNTIME.lock().unwrap_or_else(|e| e.into_inner());
    if full_probe && probe.partner_present && !native_context_tried {
        rt.native_context_tried = true;
        let _ = menu_adapter::native_context_probe(probe.ped_a, probe.ped_b);
    }
    let rising_partner = probe.partner_present && !rt.was_partner_present;
    rt.was_partner_present = probe.partner_present;

    let has_pet = !name.is_empty() && !uid.is_empty();
    let should_open = has_pet
        && (rt.open_requested
            || (l.auto_open
                && rising_partner
                && !crate::gameui_page::gameui_active()
                && !settings::rebind_capture()));
    if rt.open_requested && !has_pet {
        rt.open_requested = false;
        log_line(&format!(
            "interact_menu: open skipped reason=no_pet name='{name}' uid='{uid}'"
        ));
    }
    if !has_pet && rt.interaction_open {
        rt.interaction_open = false;
        rt.interaction_state = None;
        rt.cursor = 0;
        vise_list_menu::close();
        log_line("interact_menu: close");
    }
    if should_open {
        rt.open_requested = false;
        let avatar_source = if l.avatar.native_icon_file.is_empty() {
            PetAvatarSource::Procedural
        } else {
            PetAvatarSource::Native
        };
        let rgba = im::emblem_rgba(l, &species);
        let ok = !rgba.is_empty();
        rt.avatar_source = avatar_source;
        if let Some(state) = assemble_interaction_menu(
            probe.partner_present,
            probe.partner_character,
            &name,
            &uid,
            avatar_source,
            probe.anchor,
        ) {
            // Assign directly on the held guard: calling `open_interaction_menu` here would
            // re-lock the non-reentrant `RUNTIME` mutex and deadlock the script tick.
            rt.interaction_open = true;
            rt.interaction_state = Some(state.clone());
            rt.cursor = 0;
            log_line(&interaction_menu_open_log(&state));
            im::avatar_log(avatar_source, ok);
            open_native_list_menu(&state);
        } else {
            log_line(&format!(
                "interact_menu: open skipped reason=assemble_none partner_present={} name='{name}' uid='{uid}'",
                probe.partner_present as i32
            ));
        }
    } else if rt.interaction_open {
        rt.interaction_state = assemble_interaction_menu(
            probe.partner_present,
            probe.partner_character,
            &name,
            &uid,
            rt.avatar_source,
            probe.anchor,
        );
        if rt.interaction_state.is_none() {
            rt.interaction_open = false;
            rt.cursor = 0;
            vise_list_menu::close();
            log_line("interact_menu: close");
        }
    }
}

/// Open the game's own vertical list menu with the nested pet options. Rows use the same
/// localized labels as the assembled L1 state; row i maps 1:1 to `state.pet_rows[i]`.
fn open_native_list_menu(state: &InteractionMenuState) {
    let l = im::layout();
    let lang = if settings::lang_zh() { Language::Zh } else { Language::En };
    let rows: Vec<(String, bool)> = state
        .pet_rows
        .iter()
        .map(|row| (im::row_label(l, lang, row), true))
        .collect();
    if !vise_list_menu::open(&rows, 0) {
        log_line("interact_menu: native list menu unavailable (no fallback panel)");
    }
}

/// Route one native list-menu outcome into the L1 runtime.
fn handle_list_event(event: ListEvent) {
    match event {
        ListEvent::Blocked(row) => {
            let label = RUNTIME
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .interaction_state
                .as_ref()
                .and_then(|s| s.pet_rows.get(row))
                .map(|r| r.action)
                .unwrap_or("none");
            log_line(&format!("interact_menu: blocked row={row} action={label}"));
        }
        ListEvent::Back(_) => {
            let mut rt = RUNTIME.lock().unwrap_or_else(|e| e.into_inner());
            if rt.interaction_open {
                rt.interaction_open = false;
                rt.interaction_state = None;
                rt.cursor = 0;
                log_line("interact_menu: close");
            }
        }
        ListEvent::Picked(row) => {
            let km = settings::keymap();
            let mut rt = RUNTIME.lock().unwrap_or_else(|e| e.into_inner());
            let Some(pet_row) = rt
                .interaction_state
                .as_ref()
                .and_then(|s| s.pet_rows.get(row))
                .copied()
            else {
                return;
            };
            rt.cursor = row;
            log_line(&interaction_menu_select_log(&pet_row));
            pets_host::emit_event("pets.interact_menu.select", pet_row.action);
            dispatch_row_action(&mut rt, pet_row.action, &km);
        }
    }
}

/// Per-frame tick: `ui_open` when a VISE menu or our settings page is on screen.
pub fn tick(ui_open: bool, zh: bool, dt: f32) {
    if take_rename_request() {
        let (name, uid, _, _) = active_pet_snapshot();
        crate::begin_rename(RenameOrigin::Menu, &uid, &name);
        settings::set_editing(true);
    }
    refresh_interaction_menu();
    if let Some(ev) = vise_list_menu::update() {
        handle_list_event(ev);
    }
    let events = take_keys();
    let interaction_open = RUNTIME.lock().unwrap_or_else(|e| e.into_inner()).interaction_open;
    let layers = layer_state(interaction_open);
    let km = settings::keymap();
    let target_present = coexist_target_present();
    let now_ms = settings::now_ms();
    let rows = interaction_menu_state().map(|s| s.pet_rows.len()).unwrap_or_default();
    // Script-tick-only `PAD::*` polling; never invoked from `on_key` / `register_hud`.
    let adapter = vise_gamepad::GamepadAdapter::from_config(gamepad_cfg().clone());
    let poll = with_host(|h| {
        let fg = pets_core::api::legacy::platform::overlay_game_foreground(h);
        poll_gamepad(&adapter, &layers, &km, now_ms, ui_open, fg, rows)
    })
    .unwrap_or_default();
    for line in &poll.logs {
        log_line(line);
    }
    {
        let mut rt = RUNTIME.lock().unwrap_or_else(|e| e.into_inner());
        for vk in &poll.interact_vks {
            interact_menu_key(&mut rt, *vk, &km);
        }
        for vk in &poll.capture_vks {
            settings::set_captured_key(*vk);
        }
        // Pad MenuToggle edge mirrors the keyboard path: request L1 (assembled on the next
        // refresh because dual-protagonist detection calls natives).
        if poll.open_l1 && !rt.interaction_open {
            rt.open_requested = true;
            rt.last_layer = Some(ConsumeLayer::InteractMenu);
            log_line("interact_menu: toggle requested pad");
        }
    }
    // Pad navigation of the native GameUI settings page is owned by the game page itself;
    // `poll.settings_vks` stays informational for the device/nav log only.
    let consumed = with_host(|h| {
        for ev in events {
            h.on_event(ev.key, ev.was_down, ev.is_up);
        }
        if poll.cleared {
            vise_gamepad::clear_host_pad(h, &poll.pad_vks);
        } else {
            for &vk in &poll.down_edges {
                vise_gamepad::emit_host_pad_edge(h, vk, true);
            }
            for &vk in &poll.up_edges {
                vise_gamepad::emit_host_pad_edge(h, vk, false);
            }
        }
        h.tick(ui_open, zh, dt);
        // `input.interact_held_ms` decides whether E / PadX is consumed by L0 on this
        // tick; the pad bit was already set by the real down edge, so no synthetic
        // permanent pad-down is emitted here (clears pad-held state on key-up).
        let hold_ms = h.interact_held_ms();
        let threshold_ms = h.config_snapshot().wild_tame_hold_ms as u64;
        let mut gp = gamepad_runtime().lock().unwrap_or_else(|e| e.into_inner());
        resolve_coexist_consume(
            hold_ms,
            threshold_ms,
            target_present,
            &layers,
            &km,
            &mut gp.state,
            now_ms,
        )
    });
    if consumed.is_some() {
        RUNTIME.lock().unwrap_or_else(|e| e.into_inner()).last_layer = Some(ConsumeLayer::L0);
    }
}

/// Keyboard event from VISE `register_key`. Only queues the edge after single-consumption
/// priority resolution; coexist keys (`E` / `PadX`) are deferred to the script tick's
/// `coexist_consume` so short presses return to native interaction; never calls natives or
/// locks `STATE`.
pub fn on_key(key: u32, down: bool, up: bool) {
    let cfg = gamepad_cfg();
    let vk = key as i32;
    // Last-input-device tracking: this callback only carries keyboard events, so the gamepad
    // poll attributes control reads near it to the keyboard instead of a pad press.
    gamepad_runtime()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .state
        .note_keyboard(settings::now_ms());
    if up {
        // Pad key-up must reach K9Host so `self.pad` bits and hold timers clear; all other
        // key-up events remain owned by the native game.
        if cfg.is_pad_vk(vk) {
            queue_pad_up(key);
        }
        gamepad_runtime().lock().unwrap_or_else(|e| e.into_inner()).state.release(vk);
        return;
    }
    if !down {
        return;
    }
    if coexist_bound_vks(&settings::keymap()).contains(&vk) {
        gamepad_runtime()
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .state
            .press(vk, settings::now_ms());
    }
    let ev = KeyEvent { vk, down: true, repeat: false, mods: 0 };
    let mut rt = RUNTIME.lock().unwrap_or_else(|e| e.into_inner());
    let layers = layer_state(rt.interaction_open);
    let km = settings::keymap();
    let layer = match consume_layer(ev, &layers, &km) {
        Some(layer) => layer,
        None => {
            // L1 opens on the configurable menu key; deferred to the script tick because
            // dual-protagonist detection calls natives.
            if !rt.interaction_open
                && !layers.ui_menu_open
                && !layers.settings_page
                && !layers.rebind_capture
                && !layers.editing
                && km.vk(Action::MenuToggle) == Some(ev.vk)
            {
                rt.open_requested = true;
                rt.last_layer = Some(ConsumeLayer::InteractMenu);
                log_line(&format!("interact_menu: toggle requested vk={}", ev.vk));
            }
            return;
        }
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

/// Dispatch a chosen nested row through the live pet commands / rename editor. Rows whose
/// owning feature is still declarative-only (递枪 / 拿包 / 销赃带回) emit the selection
/// event and close the menu without claiming a fake result.
fn dispatch_row_action(rt: &mut Runtime, action: &str, _km: &KeyMap) {
    match action {
        "pet_summon_or_release" => {
            let _ = with_host(|h| pet::pet_summon_or_dismiss(h));
        }
        "pet_cmd_follow" => {
            let _ = with_host(|h| pet::pet_cmd_follow(h));
        }
        "pet_play" => {
            let _ = with_host(|h| pet::pet_cmd_play(h));
        }
        "interact_handover_weapon" => {
            let _ = with_host(|h| {
                h.live_action(pets_host::adapters::live::LiveAction::HandoverWeapon)
            });
        }
        "interact_carry_bag" => {
            let _ = with_host(|h| h.live_action(pets_host::adapters::live::LiveAction::CarryBag));
        }
        "interact_contraband_bring" => {
            let _ = with_host(|h| {
                h.live_action(pets_host::adapters::live::LiveAction::ContrabandBring)
            });
        }
        "pet_stable" => {
            let _ = with_host(|h| pet::pet_toggle_home(h));
        }
        "pet_outfit_preview" => {
            pet_look_step(1);
            log_line("interact_menu: outfit step next");
        }
        "pet_release" => {
            let ok = with_host(|h| pet::pet_release_active(h)).unwrap_or(false);
            log_line(&format!("interact_menu: release ok={}", ok as i32));
        }
        "pet_rename" => {
            if let Some(avatar) = rt.interaction_state.as_ref().and_then(|s| s.pet_avatar.as_ref()) {
                crate::begin_rename(RenameOrigin::L1Roster, &avatar.uid, &avatar.name);
                settings::set_editing(true);
            }
        }
        _ => {}
    }
    rt.interaction_open = false;
    rt.interaction_state = None;
    rt.cursor = 0;
    vise_list_menu::close();
    log_line("interact_menu: close");
}

fn interact_menu_key(rt: &mut Runtime, vk: i32, km: &KeyMap) {
    let close = km.vk(Action::MenuToggle) == Some(vk)
        || km.pad(Action::MenuToggle) == Some(vk)
        || vk == VK_ESCAPE
        || vk == VK_PAD_B;
    if close {
        if rt.interaction_open || vise_list_menu::is_open() {
            rt.interaction_open = false;
            rt.interaction_state = None;
            rt.cursor = 0;
            vise_list_menu::close();
            log_line("interact_menu: close");
        }
        return;
    }
    let Some(st) = rt.interaction_state.as_ref() else { return };
    // While the native list menu is on screen it owns Up/Down/A; its buttons are polled from
    // `vise_list_menu::update` on the tick, so keyboard/pad edges must not act a second time.
    if vise_list_menu::is_open() {
        return;
    }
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
            dispatch_row_action(rt, row.action, km);
        }
    }
}

/// Assemble and open the L1 dual-protagonist floating context interaction menu.
/// Returns `None` when no active pet exists (no empty placeholder).
/// Test-only: the live tick opens the panel inline while holding `RUNTIME`, because
/// calling this function from inside that guard would self-deadlock on the mutex.
#[cfg(test)]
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
        vise_list_menu::close();
        log_line("interact_menu: close");
    }
}

pub fn interaction_menu_open() -> bool {
    RUNTIME.lock().unwrap_or_else(|e| e.into_inner()).interaction_open
}

pub fn interaction_menu_state() -> Option<InteractionMenuState> {
    RUNTIME.lock().unwrap_or_else(|e| e.into_inner()).interaction_state.clone()
}

#[cfg(test)]
pub fn last_consume_layer() -> Option<ConsumeLayer> {
    RUNTIME.lock().unwrap_or_else(|e| e.into_inner()).last_layer
}

/// L1 is rendered by the game's own vertical list menu; there is no self-drawn overlay panel.
/// Kept so the HUD callback has one stable entry point and no stale draw call is left behind.
pub fn draw_interaction(_api: &pets_abi::vise_draw_api_v1, _lang: Language) {}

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
    // Shutdown runs off the script tick where natives are unavailable; VISE restores lent
    // labels and closes the list itself, so only our local mirror is cleared.
    vise_list_menu::close_local();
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

#[allow(dead_code)] // native Settings page look rows read this snapshot
pub fn pet_look_label() -> String {
    with_host(|h| h.pet_look_label()).unwrap_or_default()
}

#[allow(dead_code)] // native Settings page look rows read this snapshot
pub fn pet_look_position() -> (i32, i32) {
    with_host(|h| h.pet_look_position()).unwrap_or((-1, 0))
}

#[cfg(test)]
mod tests {
    use super::*;

    static RUNTIME_TEST_LOCK: Mutex<()> = Mutex::new(());

    #[test]
    fn interaction_menu_skeleton_open_select_close() {
        let _guard = RUNTIME_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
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
    fn nested_rename_row_enters_free_form_editor() {
        let _guard = RUNTIME_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let _ui_guard = crate::rename_ui::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        crate::rename_ui::reset_for_test();
        settings::set_editing(false);
        let mut rt = Runtime::new();
        rt.interaction_open = true;
        rt.interaction_state = assemble_interaction_menu(
            true,
            PartnerCharacter::Lucia,
            "Buddy",
            "uid-9",
            PetAvatarSource::Procedural,
            Anchor { x: 0.5, y: 0.4, visible: true },
        );
        let km = settings::keymap();
        dispatch_row_action(&mut rt, "pet_rename", &km);
        assert!(!rt.interaction_open, "menu closes when rename editor takes over");
        assert!(crate::rename_ui::editing(), "free-form editor is active");
        assert!(settings::editing(), "hotkey gating matches editor state");
        crate::rename_ui::reset_for_test();
        settings::set_editing(false);
    }

    #[test]
    fn coexist_live_path_short_press_native_long_press_consumed_menu_yields() {
        use pets_core::api::legacy::input::{coexist_consume, COEXIST_VKS, VK_E, VK_PAD_X};

        let _guard = RUNTIME_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let _ui_guard = crate::rename_ui::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        close_interaction_menu();
        {
            let mut rt = RUNTIME.lock().unwrap_or_else(|e| e.into_inner());
            rt.last_layer = None;
        }
        // Isolate keymap and layer flags from concurrent global settings state.
        let km = KeyMap::default();
        let layers = LayerState::default();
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
        let mut state = GamepadState::default();
        state.press(VK_E, 1000);
        state.press(VK_PAD_X, 1000);
        assert_eq!(resolve_coexist_consume(200, 900, true, &layers, &km, &mut state, 1000), None);

        // Long press with an active/cached target consumes E once per hold; no repeated consume.
        assert_eq!(resolve_coexist_consume(950, 900, true, &layers, &km, &mut state, 1950), Some(VK_E));
        // Each coexist key consumes once per hold; a still-held PadX fires on its own timing.
        assert_eq!(resolve_coexist_consume(1100, 900, true, &layers, &km, &mut state, 2100), Some(VK_PAD_X));
        assert_eq!(resolve_coexist_consume(1100, 900, true, &layers, &km, &mut state, 2200), None);
        state.release(VK_E);
        state.release(VK_PAD_X);
        state.press(VK_E, 3000);
        assert_eq!(resolve_coexist_consume(950, 900, false, &layers, &km, &mut state, 3950), None);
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
        assert_eq!(resolve_coexist_consume(950, 900, true, &ui, &km, &mut state, 4000), None);
        let interact = LayerState { interact_menu: true, ..layers };
        assert_eq!(resolve_coexist_consume(950, 900, true, &interact, &km, &mut state, 4100), None);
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

    #[test]
    fn pad_up_is_forwarded_while_keyboard_up_is_dropped() {
        let _guard = RUNTIME_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        KEYS.lock().unwrap_or_else(|e| e.into_inner()).clear();
        let cfg = gamepad_cfg();
        let pad = cfg.button("X").unwrap().pad_vk;
        on_key(pad as u32, true, true);
        on_key(VK_RETURN as u32, true, true);
        let queued = take_keys();
        assert_eq!(queued.len(), 1, "only pad-up reaches K9Host");
        assert_eq!(queued[0].key, pad as u32);
        assert!(queued[0].is_up);
    }

    struct PollingPort {
        device: Option<bool>,
        pressed: bool,
        axis_x: f32,
        axis_y: f32,
    }

    impl GamepadPort for PollingPort {
        fn using_keyboard_and_mouse(&self) -> Option<bool> {
            self.device
        }
        fn control(&self, _button: &str, _query: GamepadQuery) -> Option<bool> {
            Some(self.pressed)
        }
        fn axis(&self, axis: &str) -> Option<f32> {
            if axis == "LX" { Some(self.axis_x) } else { Some(self.axis_y) }
        }
        fn set_prompt_action(&self, _button: &str, _action_key: &str) -> bool {
            false
        }
    }

    /// Port that answers per button name so one button can be held at a time.
    struct NamedPort {
        down: Vec<String>,
    }

    impl GamepadPort for NamedPort {
        fn using_keyboard_and_mouse(&self) -> Option<bool> {
            None // production path: device comes from input activity
        }
        fn control(&self, button: &str, query: GamepadQuery) -> Option<bool> {
            if query != GamepadQuery::Pressed {
                return None; // edges are derived from Pressed, never from JustPressed
            }
            Some(self.down.iter().any(|b| b == button))
        }
        fn axis(&self, _axis: &str) -> Option<f32> {
            Some(0.0)
        }
        fn set_prompt_action(&self, _button: &str, _action_key: &str) -> bool {
            false
        }
    }

    #[test]
    fn script_tick_poll_emits_device_poll_and_nav_logs() {
        let _guard = RUNTIME_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        {
            let mut gp = gamepad_runtime().lock().unwrap_or_else(|e| e.into_inner());
            gp.state = GamepadState::default();
            gp.state.device = Device::Keyboard;
        }
        let port = PollingPort {
            device: Some(false),
            pressed: true,
            axis_x: 0.75,
            axis_y: 0.0,
        };
        let km = settings::keymap();
        let layers = LayerState { settings_page: true, ..Default::default() };
        let poll = poll_gamepad(&port, &layers, &km, 1000, false, true, 5);
        assert!(poll.logs.iter().any(|l| l == "input: device=gamepad active=1"));
        assert!(poll.logs.iter().any(|l| l.starts_with("gamepad: poll action=")));
        assert!(poll.logs.iter().any(|l| l.starts_with("gamepad: nav layer=")));
        assert!(!poll.settings_vks.is_empty(), "settings layer owns the pad edges");
        assert!(poll.down_edges.is_empty(), "L2 edges must not leak to L0");
    }

    #[test]
    fn pause_focus_and_keyboard_device_clear_held_pad_state() {
        let _guard = RUNTIME_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let cfg = gamepad_cfg();
        let pad = cfg.button("X").unwrap().pad_vk;
        {
            let mut gp = gamepad_runtime().lock().unwrap_or_else(|e| e.into_inner());
            gp.state = GamepadState::default();
            gp.state.device = Device::Gamepad;
            gp.state.press(pad, 1000);
        }
        let port = PollingPort { device: Some(true), pressed: false, axis_x: 0.0, axis_y: 0.0 };
        let km = settings::keymap();
        let poll = poll_gamepad(&port, &LayerState::default(), &km, 1100, false, true, 0);
        assert!(poll.cleared);
        assert!(poll.up_edges.contains(&pad));
        assert!(poll.logs.iter().any(|l| l.starts_with("gamepad: cleared reason=")));

        // Focus loss also clears hold and tells the host to release pad bits.
        {
            let mut gp = gamepad_runtime().lock().unwrap_or_else(|e| e.into_inner());
            gp.state.device = Device::Gamepad;
            gp.state.press(pad, 2000);
        }
        let poll = poll_gamepad(&port, &LayerState::default(), &km, 2100, false, false, 0);
        assert!(poll.cleared);
        assert!(poll.logs.iter().any(|l| l.contains("reason=focus_lost")));
    }

    #[test]
    fn activity_derived_device_emits_edges_and_keyboard_owns_attribution() {
        let _guard = RUNTIME_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        {
            let mut gp = gamepad_runtime().lock().unwrap_or_else(|e| e.into_inner());
            gp.state = GamepadState::default();
        }
        let km = settings::keymap();
        let layers = LayerState::default();
        // No native device answer: an idle tick logs the keyboard once and emits no edge.
        let idle = NamedPort { down: Vec::new() };
        let poll = poll_gamepad(&idle, &layers, &km, 10_000, false, true, 0);
        assert!(poll.logs.iter().any(|l| l == "input: device=keyboard active=0"));
        assert!(poll.down_edges.is_empty());
        // A pressed control action marks the gamepad, logs the change and raises a down edge.
        let y = gamepad_cfg().button("Y").unwrap().button.clone();
        let held = NamedPort { down: vec![y.clone()] };
        let poll = poll_gamepad(&held, &layers, &km, 10_100, false, true, 0);
        assert!(poll.logs.iter().any(|l| l == "input: device=gamepad active=1"));
        assert_eq!(poll.down_edges, vec![gamepad_cfg().button("Y").unwrap().pad_vk]);
        // Releasing raises an up edge.
        let poll = poll_gamepad(&idle, &layers, &km, 10_200, false, true, 0);
        assert_eq!(poll.up_edges, vec![gamepad_cfg().button("Y").unwrap().pad_vk]);
        // Holding again, then a keyboard event inside the attribution window owns the tick:
        // the pad read is not a gamepad press and the held state is cleared.
        let poll = poll_gamepad(&held, &layers, &km, 10_300, false, true, 0);
        assert!(poll.down_edges.contains(&gamepad_cfg().button("Y").unwrap().pad_vk));
        gamepad_runtime().lock().unwrap_or_else(|e| e.into_inner()).state.note_keyboard(10_350);
        let poll = poll_gamepad(&held, &layers, &km, 10_400, false, true, 0);
        assert!(poll.cleared);
        assert!(poll.logs.iter().any(|l| l == "input: device=keyboard active=0"));
        assert!(poll.logs.iter().any(|l| l.contains("reason=keyboard")));
        assert!(poll.down_edges.is_empty());
        // Outside the window the same held button is a gamepad press again.
        let poll = poll_gamepad(&held, &layers, &km, 10_900, false, true, 0);
        assert!(poll.logs.iter().any(|l| l == "input: device=gamepad active=1"));
        assert!(poll.down_edges.contains(&gamepad_cfg().button("Y").unwrap().pad_vk));
    }

    #[test]
    fn l1_menu_routes_dpad_and_confirm_back_pad_edges() {
        let _guard = RUNTIME_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        {
            let mut gp = gamepad_runtime().lock().unwrap_or_else(|e| e.into_inner());
            gp.state = GamepadState::default();
            gp.state.device = Device::Gamepad;
        }
        let km = settings::keymap();
        let layers = LayerState { interact_menu: true, ..Default::default() };
        let a = gamepad_cfg().button("A").unwrap().button.clone();
        let down_btn = gamepad_cfg().button("DPAD_DOWN").unwrap().button.clone();
        let port = NamedPort { down: vec![a.clone(), down_btn.clone()] };
        let poll = poll_gamepad(&port, &layers, &km, 20_000, false, true, 4);
        assert!(poll.interact_vks.contains(&gamepad_cfg().button("A").unwrap().pad_vk));
        assert!(poll.interact_vks.contains(&gamepad_cfg().button("DPAD_DOWN").unwrap().pad_vk));
        assert!(poll.logs.iter().any(|l| l.starts_with("gamepad: nav layer=")));
        // Rising edge only once while held.
        let poll = poll_gamepad(&port, &layers, &km, 20_050, false, true, 4);
        assert!(poll.interact_vks.is_empty());
        assert!(poll.down_edges.is_empty());
    }

    #[test]
    fn on_key_notes_keyboard_activity_for_device_tracking() {
        let _guard = RUNTIME_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        gamepad_runtime().lock().unwrap_or_else(|e| e.into_inner()).state.last_keyboard_ms = 0;
        on_key(VK_RETURN as u32, true, false);
        assert_ne!(
            gamepad_runtime().lock().unwrap_or_else(|e| e.into_inner()).state.last_keyboard_ms,
            0
        );
    }

    struct StickPort {
        x: f32,
        y: f32,
    }

    impl GamepadPort for StickPort {
        fn using_keyboard_and_mouse(&self) -> Option<bool> {
            None
        }
        fn control(&self, _button: &str, _query: GamepadQuery) -> Option<bool> {
            Some(false)
        }
        fn axis(&self, axis: &str) -> Option<f32> {
            Some(if axis == "LX" { self.x } else { self.y })
        }
        fn set_prompt_action(&self, _button: &str, _action_key: &str) -> bool {
            false
        }
    }

    fn reset_gamepad_state() {
        let mut gp = gamepad_runtime().lock().unwrap_or_else(|e| e.into_inner());
        gp.state = GamepadState::default();
        gp.state.device = Device::Gamepad;
        gp.stick_vk = 0;
        gp.stick_next_ms = 0;
    }

    #[test]
    fn settings_page_pad_dpad_confirm_back_and_stick_stay_live() {
        let _guard = RUNTIME_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        reset_gamepad_state();
        let km = settings::keymap();
        let layers = LayerState { settings_page: true, ..Default::default() };
        let b = |name: &str| gamepad_cfg().button(name).unwrap().button.clone();
        let vk = |name: &str| gamepad_cfg().button(name).unwrap().pad_vk;
        let port = NamedPort { down: vec![b("DPAD_DOWN"), b("A"), b("B")] };
        // `ui_open` is true while the settings page is on screen: polling must not be muted.
        let poll = poll_gamepad(&port, &layers, &km, 30_000, true, true, 0);
        assert!(!poll.cleared);
        assert!(poll.settings_vks.contains(&vk("DPAD_DOWN")));
        assert!(poll.settings_vks.contains(&vk("A")));
        assert!(poll.settings_vks.contains(&vk("B")));
        // Navigation edges belong to the single winning settings layer only: never L0/L1.
        assert!(!poll.down_edges.contains(&vk("DPAD_DOWN")));
        assert!(!poll.down_edges.contains(&vk("A")));
        assert!(poll.interact_vks.is_empty());
        assert!(poll.down_edges.is_empty());

        // Stick direction is routed as its D-Pad VK once per press and on a fixed repeat.
        let right = pets_core::api::legacy::input::VK_PAD_DRIGHT;
        let stick = StickPort { x: 0.8, y: 0.0 };
        let poll = poll_gamepad(&stick, &layers, &km, 31_000, true, true, 0);
        assert!(poll.settings_vks.contains(&right));
        let poll = poll_gamepad(&stick, &layers, &km, 31_050, true, true, 0);
        assert!(poll.settings_vks.is_empty(), "no per-tick stick spam");
        let poll =
            poll_gamepad(&stick, &layers, &km, 31_000 + STICK_NAV_REPEAT_MS, true, true, 0);
        assert!(poll.settings_vks.contains(&right));

        // The VISE pause menu still mutes the pad and clears held state.
        let poll = poll_gamepad(&port, &layers, &km, 31_900, true, true, 0);
        assert!(!poll.cleared && !poll.settings_vks.is_empty(), "buttons are held again");
        let ui = LayerState { ui_menu_open: true, ..layers };
        let poll = poll_gamepad(&port, &ui, &km, 32_000, true, true, 0);
        assert!(poll.cleared);
        assert!(poll.settings_vks.is_empty());
        assert!(poll.down_edges.is_empty());
    }

    #[test]
    fn pad_menu_toggle_opens_and_closes_l1_like_the_keyboard_key() {
        let _guard = RUNTIME_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        reset_gamepad_state();
        let km = settings::keymap();
        let lb = km.pad(Action::MenuToggle).expect("MenuToggle has the config default pad (LB)");
        assert_eq!(lb, gamepad_cfg().button("LB").unwrap().pad_vk);
        let lb_btn = gamepad_cfg().button("LB").unwrap().button.clone();
        let idle = NamedPort { down: Vec::new() };
        // No menu open: the pad MenuToggle asks the tick to open L1.
        let port = NamedPort { down: vec![lb_btn.clone()] };
        let poll = poll_gamepad(&port, &LayerState::default(), &km, 40_000, false, true, 0);
        assert!(poll.open_l1);
        assert!(
            !poll.down_edges.contains(&lb),
            "MenuToggle pad must not reach the K9 overlay menu toggle"
        );
        // Held: no repeated open request; released: no stray host up edge.
        let poll = poll_gamepad(&port, &LayerState::default(), &km, 40_050, false, true, 0);
        assert!(!poll.open_l1);
        let poll = poll_gamepad(&idle, &LayerState::default(), &km, 40_100, false, true, 0);
        assert!(!poll.up_edges.contains(&lb));
        // L1 open: the same pad button is routed to `interact_menu_key` (closes L1).
        let l1 = LayerState { interact_menu: true, ..Default::default() };
        let poll = poll_gamepad(&port, &l1, &km, 40_200, false, true, 0);
        assert!(poll.interact_vks.contains(&lb));
        assert!(!poll.open_l1);
    }

    #[test]
    fn l1_open_pad_y_x_rb_never_leaks_to_l0_host() {
        let _guard = RUNTIME_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        reset_gamepad_state();
        let km = settings::keymap();
        let layers = LayerState { interact_menu: true, ..Default::default() };
        let b = |name: &str| gamepad_cfg().button(name).unwrap().button.clone();
        let port = NamedPort { down: vec![b("Y"), b("X"), b("RB")] };
        let poll = poll_gamepad(&port, &layers, &km, 50_000, false, true, 4);
        assert!(
            poll.down_edges.is_empty(),
            "L1 owns every non-nav edge: no L0 host dispatch for Y/X/RB"
        );
        assert!(poll.interact_vks.is_empty(), "non-nav buttons are not L1 menu actions");
        assert!(poll.settings_vks.is_empty());
        let idle = NamedPort { down: Vec::new() };
        let poll = poll_gamepad(&idle, &layers, &km, 50_100, false, true, 4);
        assert!(poll.down_edges.is_empty());
    }

    #[test]
    fn edit_state_consumes_pad_y_x_and_rebind_beats_all_layers() {
        let _guard = RUNTIME_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        reset_gamepad_state();
        let km = settings::keymap();
        let b = |name: &str| gamepad_cfg().button(name).unwrap().button.clone();
        let vk = |name: &str| gamepad_cfg().button(name).unwrap().pad_vk;
        let port = NamedPort { down: vec![b("Y"), b("X")] };
        // Editing the pet name: Y/X are consumed by the edit layer, never L0.
        let editing = LayerState { editing: true, ..Default::default() };
        let poll = poll_gamepad(&port, &editing, &km, 51_000, false, true, 0);
        assert!(poll.down_edges.is_empty(), "edit state blocks L0 hotkeys");
        assert!(poll.interact_vks.is_empty());
        assert!(poll.settings_vks.is_empty());
        assert!(poll.capture_vks.contains(&vk("Y")));
        assert!(poll.capture_vks.contains(&vk("X")));
        assert!(!poll.open_l1);

        let idle = NamedPort { down: Vec::new() };
        let _ = poll_gamepad(&idle, &editing, &km, 51_050, false, true, 0);
        // Strict priority: rebind capture wins over edit > L1 > L2 and L0.
        let all = LayerState {
            rebind_capture: true,
            editing: true,
            interact_menu: true,
            settings_page: true,
            ..Default::default()
        };
        let poll = poll_gamepad(&port, &all, &km, 51_100, false, true, 0);
        assert!(poll.capture_vks.contains(&vk("Y")) && poll.capture_vks.contains(&vk("X")));
        assert!(poll.interact_vks.is_empty());
        assert!(poll.settings_vks.is_empty());
        assert!(poll.down_edges.is_empty());
    }

    #[test]
    fn l2_settings_pad_a_routes_only_to_settings_not_l1_or_l0() {
        let _guard = RUNTIME_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        reset_gamepad_state();
        let km = settings::keymap();
        let b = |name: &str| gamepad_cfg().button(name).unwrap().button.clone();
        let vk = |name: &str| gamepad_cfg().button(name).unwrap().pad_vk;
        let port = NamedPort { down: vec![b("A"), b("DPAD_DOWN")] };
        let settings = LayerState { settings_page: true, ..Default::default() };
        let poll = poll_gamepad(&port, &settings, &km, 52_000, true, true, 14);
        assert!(poll.settings_vks.contains(&vk("A")));
        assert!(poll.settings_vks.contains(&vk("DPAD_DOWN")));
        assert!(poll.interact_vks.is_empty(), "A must not reach L1 menu dispatch");
        assert!(poll.down_edges.is_empty(), "settings nav must not leak to L0");
        let idle = NamedPort { down: Vec::new() };
        let _ = poll_gamepad(&idle, &settings, &km, 52_050, true, true, 14);

        // Overlapping layers: one winner only, per L1 > L2 priority (never both).
        let both = LayerState { interact_menu: true, settings_page: true, ..Default::default() };
        let poll = poll_gamepad(&port, &both, &km, 52_100, false, true, 14);
        assert!(poll.interact_vks.contains(&vk("A")));
        assert!(poll.interact_vks.contains(&vk("DPAD_DOWN")));
        assert!(poll.settings_vks.is_empty(), "nav edge goes to exactly one layer");
        assert!(poll.down_edges.is_empty());
    }

    #[test]
    fn l1_menu_navigates_and_closes_with_pad_edges() {
        let _guard = RUNTIME_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        close_interaction_menu();
        let km = KeyMap::default();
        let st = open_interaction_menu(
            true,
            PartnerCharacter::Jason,
            "Chop",
            "uid-7",
            PetAvatarSource::Native,
            Anchor { x: 0.5, y: 0.4, visible: true },
        )
        .expect("active pet assembles L1");
        let rows = st.pet_rows.len();
        assert!(rows > 0);
        let mut rt = RUNTIME.lock().unwrap_or_else(|e| e.into_inner());
        interact_menu_key(&mut rt, VK_PAD_DDOWN, &km);
        assert_eq!(rt.cursor, 1 % rows);
        interact_menu_key(&mut rt, VK_PAD_DUP, &km);
        assert_eq!(rt.cursor, 0);
        // B (pad back) closes L1.
        interact_menu_key(&mut rt, VK_PAD_B, &km);
        assert!(!rt.interaction_open);
        drop(rt);
        // Pad MenuToggle also closes L1 (same routing as the keyboard MenuToggle key).
        let _ = open_interaction_menu(
            true,
            PartnerCharacter::Jason,
            "Chop",
            "uid-7",
            PetAvatarSource::Native,
            Anchor { x: 0.5, y: 0.4, visible: true },
        )
        .unwrap();
        let mut rt = RUNTIME.lock().unwrap_or_else(|e| e.into_inner());
        let lb = km.pad(Action::MenuToggle).unwrap();
        interact_menu_key(&mut rt, lb, &km);
        assert!(!rt.interaction_open);
        assert_eq!(rt.interaction_state, None);
    }
}
