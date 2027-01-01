//! Platform shim for Companion Pets.
//!
//! Replaces the upstream support layer (MinHook invoker, DirectX overlay thread, GDI+ HUD painter,
//! pattern-based ped spawn, watchdog) with the host's natives, spawn and overlay primitives. All
//! window, draw and spawn calls go through [`Host`], whose methods default to quiet safe values so
//! the overlay painting, toast/menu layout and spawn queue can be driven from a recording fake.

use std::ffi::c_void;
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use crate::config::Config;
use crate::hud::{
    hud_anim_apply, hud_anim_tick, hud_bar_wanted, hud_panel_opacity, hud_place, HudAnim, HudState,
    HudSniff, ToastKind,
};
use crate::i18n::tr;
use crate::natives::{Host as NativeHost, NativeRet};
use crate::pet::{drug_display as pet_drug_display, pet_settings, Ped, SpawnKind, SpawnTick, Vector3};

pub use crate::natives::{
    push_bool, push_entity, push_f32, push_i32, push_ptr, push_u32, push_vec3, ret_bool, ret_entity,
    ret_f32, ret_i32, ret_vec3,
};

// ---------------------------------------------------------------------------
// Theme colors
// ---------------------------------------------------------------------------

pub mod theme {
    pub const K_PINK: u32 = 0xFF2D7A;
    pub const K_CYAN: u32 = 0x24E4FF;
    pub const K_TOAST_BG: u32 = 0x0B1020;
    pub const K_TEXT: u32 = 0xF2F5FF;
    pub const K_DIM: u32 = 0x9AA6C4;
    pub const K_VALUE: u32 = 0xBFD3E8;
    pub const K_DANGER: u32 = 0xFF5C4E;
    pub const K_WARN: u32 = 0xFFD166;
    pub const K_GOOD: u32 = 0x7BE495;
    pub const K_TRACK: u32 = 0x28324D;
}

use theme::{K_CYAN, K_DANGER, K_DIM, K_GOOD, K_PINK, K_TEXT, K_TOAST_BG, K_TRACK, K_VALUE, K_WARN};

// ---------------------------------------------------------------------------
// Log
// ---------------------------------------------------------------------------

static LOG_DIR: Mutex<Option<PathBuf>> = Mutex::new(None);

/// `log_init(dll_dir)`.
pub fn log_init(dir: &Path) {
    *LOG_DIR.lock().unwrap_or_else(|e| e.into_inner()) = Some(dir.to_path_buf());
}

/// `dll_directory()`.
pub fn dll_directory() -> PathBuf {
    LOG_DIR
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone()
        .unwrap_or_default()
}

/// `logf(fmt, ...)`: one line under the `k9:` tag.
pub fn logf(args: fmt::Arguments<'_>) {
    crate::log(&format!("k9: {args}"));
}

/// `logi(fmt, ...)`: same sink as [`logf`].
pub fn logi(args: fmt::Arguments<'_>) {
    logf(args);
}

/// `logfw(prefix, wmsg)`.
pub fn logfw(prefix: &str, msg: &str) {
    crate::log(&format!("k9: {prefix}{msg}"));
}

/// `log_flush_sync()`.
pub fn log_flush_sync() {}

/// `log_install_crash_handlers()`.
pub fn log_install_crash_handlers() {}

// ---------------------------------------------------------------------------
// Host
// ---------------------------------------------------------------------------

/// `HWND`.
pub type Hwnd = *mut c_void;

/// Window, drawing and spawn primitives. Every method has a quiet default.
pub trait Host {
    /// `GetTickCount64()`.
    fn now_ms(&mut self) -> u64 {
        0
    }
    /// `GetCurrentProcessId()`.
    fn current_process_id(&mut self) -> u32 {
        0
    }
    /// The game's top-level window, or null.
    fn game_window(&mut self) -> Hwnd {
        std::ptr::null_mut()
    }
    /// `GetForegroundWindow()`.
    fn foreground_window(&mut self) -> Hwnd {
        std::ptr::null_mut()
    }
    /// `IsWindowVisible(h)`.
    fn is_window_visible(&mut self, _h: Hwnd) -> bool {
        false
    }
    /// `GetWindowThreadProcessId(h, &pid)`.
    fn window_process_id(&mut self, _h: Hwnd) -> u32 {
        0
    }
    /// `drawRect`: normalized coordinates and packed RGBA.
    fn draw_rect(&mut self, _x: f32, _y: f32, _w: f32, _h: f32, _rgba: u32) {}
    /// `drawPoly`: normalized filled polygon from a flat `x, y` list.
    fn draw_poly(&mut self, _xy: &[f32], _rgba: u32) {}
    /// `drawTextFont`: normalized position and relative size.
    fn draw_text_font(
        &mut self,
        _utf8: &str,
        _x: f32,
        _y: f32,
        _size: f32,
        _rgba: u32,
        _align: i32,
        _font: i32,
    ) {
    }
    /// `spawnPed(modelKey, pos, heading, &ped)`.
    fn spawn_ped(&mut self, _model: u64, _pos: Vector3, _heading: f32) -> Option<Ped> {
        None
    }
    /// `giveWeapon(ped, weaponKey)`.
    fn give_weapon(&mut self, _ped: Ped, _weapon: u32) -> bool {
        false
    }
}

// ---------------------------------------------------------------------------
// Pure helpers
// ---------------------------------------------------------------------------

/// `cp::rgba`: pack 0xRRGGBB and alpha (0..=1) into 0xRRGGBBAA.
pub fn rgba(rgb: u32, alpha: f32) -> u32 {
    let a = (alpha.clamp(0.0, 1.0) * 255.0 + 0.5) as i32 as u32;
    ((rgb & 0x00FF_FFFF) << 8) | a
}

/// `cp::text_estimate`: rough pixel width of UTF-8 text at `size`.
pub fn text_estimate(s: &str, size: f32) -> f32 {
    let bytes = s.as_bytes();
    let mut w = 0.0f32;
    let mut i = 0usize;
    while i < bytes.len() {
        let c = bytes[i];
        if c < 0x80 {
            w += size * 0.56;
            i += 1;
        } else if (c & 0xE0) == 0xC0 {
            w += size;
            i += 2;
        } else if (c & 0xF0) == 0xE0 {
            w += size;
            i += 3;
        } else {
            w += size;
            i += 4;
        }
    }
    w
}

/// Left edge colour of a toast.
pub fn toast_edge_color(kind: ToastKind) -> u32 {
    match kind {
        ToastKind::Danger => K_DANGER,
        ToastKind::Drugs => K_GOOD,
        ToastKind::Normal => K_CYAN,
    }
}

/// Colour of the health bar fill for a fraction in 0..=1.
pub fn health_bar_color(frac: f32) -> u32 {
    if frac > 0.5 {
        K_GOOD
    } else if frac > 0.25 {
        K_WARN
    } else {
        K_DANGER
    }
}

/// `cp::kGameWindowMinW` / `cp::kGameWindowMinH`.
pub const K_GAME_WINDOW_MIN_W: i32 = 640;
pub const K_GAME_WINDOW_MIN_H: i32 = 360;

/// One `EnumWindows` candidate check from `game_window()`.
pub fn window_is_game_candidate(
    pid: u32,
    self_pid: u32,
    visible: bool,
    client_w: i32,
    client_h: i32,
) -> bool {
    pid == self_pid
        && visible
        && client_w >= K_GAME_WINDOW_MIN_W
        && client_h >= K_GAME_WINDOW_MIN_H
}

// ---------------------------------------------------------------------------
// Overlay state (script thread)
// ---------------------------------------------------------------------------

/// `cp::kToastMs`: default toast duration.
pub const K_TOAST_MS: i32 = 2800;

/// The overlay's shared state: toast, HUD snapshot and animation, menu, visibility.
#[derive(Clone, Debug, PartialEq)]
pub struct Overlay {
    pub toast_text: String,
    pub toast_kind: ToastKind,
    pub toast_until: u64,
    pub hud_state: HudState,
    pub hud_anim: HudAnim,
    pub hud_anim_last: u64,
    pub hud_enabled: bool,
    pub hud_pos: i32,
    pub visibility: i32,
    pub menu_shown: bool,
    pub menu_lines: Vec<String>,
    pub menu_cursor: i32,
    pub menu_title: String,
    pub menu_on_word: String,
    pub menu_off_word: String,
    pub running: bool,
}

impl Default for Overlay {
    fn default() -> Self {
        Self {
            toast_text: String::new(),
            toast_kind: ToastKind::Normal,
            toast_until: 0,
            hud_state: HudState::default(),
            hud_anim: HudAnim::default(),
            hud_anim_last: 0,
            hud_enabled: true,
            hud_pos: 5,
            visibility: 0,
            menu_shown: false,
            menu_lines: Vec::new(),
            menu_cursor: 0,
            menu_title: String::new(),
            menu_on_word: String::new(),
            menu_off_word: String::new(),
            running: false,
        }
    }
}

impl Overlay {
    pub fn new() -> Self {
        Self::default()
    }
}

pub fn overlay_start(ov: &mut Overlay) {
    ov.running = true;
}

pub fn overlay_stop(ov: &mut Overlay) {
    ov.running = false;
}

pub fn overlay_toast(ov: &mut Overlay, host: &mut dyn Host, utf8: &str, ms: i32) {
    overlay_toast_kind(ov, host, utf8, ToastKind::Normal, ms);
}

pub fn overlay_toast_kind(ov: &mut Overlay, host: &mut dyn Host, utf8: &str, kind: ToastKind, ms: i32) {
    let now = host.now_ms();
    ov.toast_text = utf8.to_string();
    ov.toast_kind = kind;
    ov.toast_until = now + if ms > 0 { ms as u64 } else { K_TOAST_MS as u64 };
}

pub fn overlay_set_menu_lines(ov: &mut Overlay, lines: &[String], _icons: &[i32], cursor: i32) {
    ov.menu_lines = lines.to_vec();
    ov.menu_cursor = cursor;
}

pub fn overlay_set_menu_words(
    ov: &mut Overlay,
    title: Option<&str>,
    on_word: Option<&str>,
    off_word: Option<&str>,
) {
    if let Some(t) = title {
        ov.menu_title = t.to_string();
    }
    if let Some(w) = on_word {
        ov.menu_on_word = w.to_string();
    }
    if let Some(w) = off_word {
        ov.menu_off_word = w.to_string();
    }
}

pub fn overlay_set_hud_state(ov: &mut Overlay, s: &HudState) {
    ov.hud_state = s.clone();
}

pub fn overlay_set_visibility(ov: &mut Overlay, v: i32) {
    ov.visibility = v;
}

pub fn overlay_show_menu(ov: &mut Overlay, on: bool) {
    ov.menu_shown = on;
}

pub fn overlay_set_hud_enabled(ov: &mut Overlay, on: bool) {
    ov.hud_enabled = on;
}

pub fn overlay_set_hud_pos(ov: &mut Overlay, pos: i32) {
    ov.hud_pos = if pos < 0 || pos > 5 { 5 } else { pos };
}

pub fn overlay_game_ready(host: &mut dyn Host) -> bool {
    !host.game_window().is_null()
}

pub fn overlay_game_hwnd(host: &mut dyn Host) -> Hwnd {
    host.game_window()
}

pub fn overlay_game_foreground(host: &mut dyn Host) -> bool {
    let fg = host.foreground_window();
    if fg.is_null() || !host.is_window_visible(fg) {
        return false;
    }
    host.window_process_id(fg) == host.current_process_id()
}

// ---------------------------------------------------------------------------
// Painting
// ---------------------------------------------------------------------------

struct Paint<'a> {
    host: &'a mut dyn Host,
    w: f32,
    h: f32,
    u: f32,
}

impl Paint<'_> {
    fn rect(&mut self, x: f32, y: f32, rw: f32, rh: f32, color: u32) {
        self.host.draw_rect(x / self.w, y / self.h, rw / self.w, rh / self.h, color);
    }

    fn text(&mut self, utf8: &str, x: f32, y: f32, px: f32, color: u32, align: i32, font: i32) {
        if utf8.is_empty() {
            return;
        }
        self.host.draw_text_font(utf8, x / self.w, y / self.h, px / self.h, color, align, font);
    }
}

fn paint_hud(p: &mut Paint, ov: &Overlay, now: u64) {
    let s = &ov.hud_state;
    let toast_live = now < ov.toast_until;
    let opacity = hud_panel_opacity(ov.visibility, &ov.hud_anim, toast_live, now);
    if !s.present || !ov.hud_enabled || opacity <= 0.01 {
        return;
    }

    let u = p.u;
    let sniff = s.sniff != HudSniff::None;
    let bar = hud_bar_wanted(&ov.hud_anim, now);
    let pw = 340.0 * u;
    let mut ph = 70.0 * u;
    if sniff {
        ph += 26.0 * u;
    }
    if bar {
        ph += 20.0 * u;
    }
    let r = hud_place(
        ov.hud_pos,
        p.w as i32,
        p.h as i32,
        pw as i32,
        ph as i32,
        u,
        false,
    );
    let x = r.x as f32;
    let y = r.y as f32;
    let w = r.w as f32;
    let h = r.h as f32;

    p.rect(x, y, w, h, rgba(K_TOAST_BG, 0.80 * opacity));
    p.rect(x, y, 4.0 * u, h, rgba(K_PINK, 0.95 * opacity));
    p.text(&s.name, x + 14.0 * u, y + 8.0 * u, 19.0 * u, rgba(K_TEXT, opacity), 0, 0);
    p.text(
        &s.mode_label,
        x + 14.0 * u,
        y + 34.0 * u,
        15.0 * u,
        rgba(K_CYAN, opacity),
        0,
        0,
    );
    p.text(
        &s.stance_label,
        x + w - 12.0 * u,
        y + 34.0 * u,
        14.0 * u,
        rgba(K_VALUE, opacity),
        2,
        0,
    );

    let ly = y + 56.0 * u;
    if s.lethal || s.hurt {
        let line = if s.hurt {
            if s.lethal {
                format!("{}  {}", s.hurt_label, s.tackle_label)
            } else {
                s.hurt_label.clone()
            }
        } else {
            s.tackle_label.clone()
        };
        p.text(
            &line,
            x + 14.0 * u,
            ly,
            14.0 * u,
            rgba(if s.lethal { K_DANGER } else { K_WARN }, opacity),
            0,
            0,
        );
    }
    if sniff {
        let mut line = s.sniff_label.clone();
        if s.sniff_m > 0.5 {
            line.push_str(&format!(" {:.0} m", s.sniff_m));
        }
        if !s.drug.is_empty() {
            line.push_str(" · ");
            line.push_str(&s.drug);
        }
        p.text(
            &line,
            x + 14.0 * u,
            ly + 18.0 * u,
            14.0 * u,
            rgba(K_GOOD, opacity),
            0,
            0,
        );
    }
    if bar {
        let by = y + h - 10.0 * u;
        let bw = w - 28.0 * u;
        p.rect(x + 14.0 * u, by, bw, 4.0 * u, rgba(K_TRACK, opacity));
        let frac = ov.hud_anim.shown.health.clamp(0.0, 1.0);
        p.rect(
            x + 14.0 * u,
            by,
            bw * frac,
            4.0 * u,
            rgba(health_bar_color(frac), opacity),
        );
    }
}

fn paint_toast(p: &mut Paint, ov: &Overlay, now: u64) {
    if now >= ov.toast_until || ov.toast_text.is_empty() {
        return;
    }
    let u = p.u;
    let size = 19.0 * u;
    let est = text_estimate(&ov.toast_text, size);
    let tw = (est + 48.0 * u).max(260.0 * u).min(p.w - 60.0 * u);
    let th = 46.0 * u;
    let x = (p.w - tw) * 0.5;
    let y = p.h - 190.0 * u;
    let edge = toast_edge_color(ov.toast_kind);
    p.rect(x, y, tw, th, rgba(K_TOAST_BG, 0.88));
    p.rect(x, y, 5.0 * u, th, rgba(edge, 1.0));
    p.text(
        &ov.toast_text,
        x + tw * 0.5,
        y + 10.0 * u,
        size,
        rgba(K_TEXT, 1.0),
        1,
        0,
    );
}

fn paint_menu(p: &mut Paint, ov: &Overlay) {
    if !ov.menu_shown || ov.menu_lines.is_empty() {
        return;
    }
    let u = p.u;
    let n = ov.menu_lines.len() as i32;
    let mw = 620.0 * u;
    let head = 58.0 * u;
    let row_h = 42.0 * u;
    let foot = 40.0 * u;
    let mh = head + n as f32 * row_h + foot;
    let x = (p.w - mw) * 0.5;
    let y = (40.0 * u).max((p.h - mh) * 0.35);

    p.rect(x, y, mw, mh, rgba(K_TOAST_BG, 0.92));
    p.rect(x, y, mw, 4.0 * u, rgba(K_PINK, 0.95));
    let lang = pet_settings().lang_enum();
    let title = if ov.menu_title.is_empty() {
        tr(lang, "hud_menu_title")
    } else {
        ov.menu_title.as_str()
    };
    p.text(title, x + 22.0 * u, y + 14.0 * u, 22.0 * u, rgba(K_TEXT, 1.0), 0, 0);
    let limit = n.min(24);
    for i in 0..limit {
        let ry = y + head + i as f32 * row_h;
        let sel = i == ov.menu_cursor;
        if sel {
            p.rect(
                x + 8.0 * u,
                ry,
                mw - 16.0 * u,
                row_h - 4.0 * u,
                rgba(K_PINK, 0.22),
            );
            p.rect(
                x + 8.0 * u,
                ry,
                4.0 * u,
                row_h - 4.0 * u,
                rgba(K_PINK, 0.95),
            );
        }
        p.text(
            &ov.menu_lines[i as usize],
            x + 26.0 * u,
            ry + 8.0 * u,
            18.0 * u,
            rgba(if sel { K_TEXT } else { K_VALUE }, 1.0),
            0,
            0,
        );
    }
    let lang = pet_settings().lang_enum();
    let hint = tr(lang, "menu_hint");
    p.text(
        hint,
        x + mw * 0.5,
        y + mh - 32.0 * u,
        14.0 * u,
        rgba(K_DIM, 1.0),
        1,
        0,
    );
}

pub fn overlay_paint(ov: &mut Overlay, host: &mut dyn Host, w: f32, h: f32) {
    if w < 2.0 || h < 2.0 {
        return;
    }
    let now = host.now_ms();
    if ov.hud_anim_last == 0 {
        ov.hud_anim_last = now;
    }
    let dt = now.saturating_sub(ov.hud_anim_last).min(100) as u32;
    ov.hud_anim_last = now;
    hud_anim_apply(&mut ov.hud_anim, &ov.hud_state, now);
    hud_anim_tick(&mut ov.hud_anim, now, dt);

    let u = h / 1440.0;
    let mut p = Paint { host, w, h, u };
    if ov.visibility < 2 {
        paint_hud(&mut p, ov, now);
    }
    paint_menu(&mut p, ov);
    if ov.visibility < 2 {
        paint_toast(&mut p, ov, now);
    }
}

// ---------------------------------------------------------------------------
// Invoker shim (ViceHook natives)
// ---------------------------------------------------------------------------

/// `cp::kNativeSkipped`: the native does not exist, so the call was skipped.
pub const K_NATIVE_SKIPPED: u32 = 0xFFFF_FFFF;

/// `cp::NativeContext`: raw argument / result pointers for a script handler.
pub struct NativeContext {
    pub args: *mut u64,
    pub ret: *mut u64,
    pub argc: i32,
    pub retc: i32,
}

/// `cp::NativeHandler`.
pub type NativeHandler = fn(&mut NativeContext);

/// `cp::TickFn`.
pub type TickFn = fn();

/// The raw ViceHook C ABI (`vicehook/main.h`).
pub trait ViceHook {
    fn native_init(&mut self, _id: u64) {}
    fn native_push64(&mut self, _cell: u64) {}
    fn native_call(&mut self) -> Option<NativeRet> {
        None
    }
    fn native_exists(&mut self, _id: u64) -> bool {
        true
    }
}

/// The C++ `g_native_id` / `g_ret` / `g_last_fault` trio wrapped around a [`ViceHook`].
pub struct Invoker<H: ViceHook> {
    hook: H,
    native_id: u64,
    last_fault: u32,
}

impl<H: ViceHook> Invoker<H> {
    pub fn new(hook: H) -> Self {
        Self {
            hook,
            native_id: 0,
            last_fault: K_NATIVE_SKIPPED,
        }
    }

    pub fn hook(&self) -> &H {
        &self.hook
    }

    pub fn hook_mut(&mut self) -> &mut H {
        &mut self.hook
    }

    pub fn native_id(&self) -> u64 {
        self.native_id
    }

    pub fn last_fault(&self) -> u32 {
        self.last_fault
    }
}

impl<H: ViceHook> NativeHost for Invoker<H> {
    fn native_init(&mut self, id: u64) {
        self.native_id = id;
        self.hook.native_init(id);
    }

    fn native_push64(&mut self, cell: u64) {
        self.hook.native_push64(cell);
    }

    fn native_call(&mut self) -> NativeRet {
        if !self.hook.native_exists(self.native_id) {
            self.last_fault = K_NATIVE_SKIPPED;
            return [0; 2];
        }
        let r = self.hook.native_call().unwrap_or([0; 2]);
        self.last_fault = 0;
        r
    }

    fn native_exists(&mut self, id: u64) -> bool {
        self.hook.native_exists(id)
    }

    fn native_last_fault(&mut self) -> u32 {
        self.last_fault
    }
}

pub fn invoker_start(_cfg: &Config) -> bool {
    true
}

pub fn invoker_stop() {}

pub fn invoker_ready() -> bool {
    true
}

pub fn invoker_stood_down() -> bool {
    false
}

pub fn game_base() -> *mut u8 {
    std::ptr::null_mut()
}

pub fn handler_of(_id: u64) -> Option<NativeHandler> {
    None
}

pub fn native_exists(host: &mut dyn NativeHost, id: u64) -> bool {
    host.native_exists(id)
}

pub fn register_tick(_f: TickFn) {}

pub fn script_program() -> u64 {
    0
}

pub fn game_tls_block() -> *mut u8 {
    std::ptr::null_mut()
}

// ---------------------------------------------------------------------------
// Spawn shim (ViceHook spawnPed)
// ---------------------------------------------------------------------------

/// `kSpawnTimeoutMs`: how long a pending spawn request may wait for the game.
pub const K_SPAWN_TIMEOUT_MS: u64 = 30_000;

/// Pending spawn request state (the C++ `g_spawn_*` globals).
#[derive(Clone, Debug)]
pub struct SpawnShim {
    pending: bool,
    model: u64,
    pos: Vector3,
    heading: f32,
    kind: SpawnKind,
    label: String,
    at: u64,
}

impl Default for SpawnShim {
    fn default() -> Self {
        Self {
            pending: false,
            model: 0,
            pos: Vector3::default(),
            heading: 0.0,
            kind: SpawnKind::Pet,
            label: String::new(),
            at: 0,
        }
    }
}

impl SpawnShim {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn kind(&self) -> SpawnKind {
        self.kind
    }

    /// Parameters of the pending request, for hosts that drive an asynchronous spawn state
    /// machine themselves (`model`, `pos`, `heading`).
    pub fn request_params(&self) -> Option<(u64, Vector3, f32)> {
        if self.pending {
            Some((self.model, self.pos, self.heading))
        } else {
            None
        }
    }
}

pub fn spawn_request(
    sh: &mut SpawnShim,
    host: &mut dyn Host,
    model_key: u64,
    pos: Vector3,
    heading: f32,
    kind: SpawnKind,
    label: &str,
) -> bool {
    if sh.pending {
        return false;
    }
    sh.pending = true;
    sh.model = model_key;
    sh.pos = pos;
    sh.heading = heading;
    sh.kind = kind;
    sh.label = label.to_string();
    sh.at = host.now_ms();
    logf(format_args!(
        "spawn: request model=0x{:016X} pos=({:.2},{:.2},{:.2}) heading={:.2} label={}",
        model_key, pos.x, pos.y, pos.z, heading, sh.label
    ));
    true
}

pub fn spawn_busy(sh: &SpawnShim) -> bool {
    sh.pending
}

pub fn spawn_cancel(sh: &mut SpawnShim) {
    sh.pending = false;
}

pub fn spawn_tick(sh: &mut SpawnShim, host: &mut dyn Host) -> SpawnTick {
    if !sh.pending {
        return SpawnTick::Pending;
    }
    if host.now_ms().saturating_sub(sh.at) > K_SPAWN_TIMEOUT_MS {
        logf(format_args!(
            "spawn: timeout model=0x{:016X} label={}",
            sh.model, sh.label
        ));
        sh.pending = false;
        return SpawnTick::Error;
    }
    let spawned = host.spawn_ped(sh.model, sh.pos, sh.heading);
    sh.pending = false;
    match spawned {
        Some(ped) if ped.valid() => {
            logf(format_args!(
                "spawn: spawnPed ok a={:016X} b={:016X} label={}",
                ped.a, ped.b, sh.label
            ));
            SpawnTick::Done(ped)
        }
        _ => {
            logf(format_args!(
                "spawn: spawnPed failed model=0x{:016X} label={}",
                sh.model, sh.label
            ));
            SpawnTick::Error
        }
    }
}

// ---------------------------------------------------------------------------
// Weapon / look / vehicle / watchdog shims
// ---------------------------------------------------------------------------

pub fn give_weapon(host: &mut dyn Host, ped: Ped, weapon: u32) -> bool {
    let ok = host.give_weapon(ped, weapon);
    logf(format_args!("give: weapon {:08X} -> {}", weapon, if ok { 1 } else { 0 }));
    ok
}

pub fn give_weapon_tick() {}

/// `kOutfitTask`: the script task type an outfit request runs as (`spawn.cpp`).
pub const K_OUTFIT_TASK: u64 = 0xFB5F_29C7_C0D2_C90F;

/// Largest `end - base` range accepted for one module's task records (`token_for` scan).
const K_MAX_TASK_RECORDS: u32 = 200_000;
/// Largest slot stride accepted for the strong-handle table (`ctx + 0x161C`).
const K_MAX_HANDLE_STRIDE: u32 = 0x1000;

/// Why [`LookSwap::wear`] could not start an outfit swap (`spawn.cpp` `wear_look`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LookWearError {
    /// No script task token for [`K_OUTFIT_TASK`] (`look: no task token`).
    NoTaskToken,
    /// `REQUEST_OUTFIT_FROM_PED` gave no readable task object (`look: call failed`).
    CallFailed { fault: u32, task: u64 },
    /// The engine pin of the task gave no handle (`look: pin failed`).
    PinFailed,
}

/// What the pinned outfit task says (`spawn.cpp` `look_tick`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LookOutfitPoll {
    /// Status byte is not 5 yet.
    Pending,
    /// Status 5 but the request failed or holds no outfit id.
    Refused,
    /// The outfit cells `(q[5], q[6] & 0xFFFFFFFF)` to put on and release.
    Ready(u64, u64),
}

/// Decode the eight cells of a pinned outfit task (`look_tick`: status `(q[2] >> 16) & 0xFF == 5`,
/// refused when `q[4] != 0` or the outfit id in `q[5]` is zero).
pub fn decode_look_task(q: &[u64; 8]) -> LookOutfitPoll {
    if (q[2] >> 16) & 0xFF != 5 {
        return LookOutfitPoll::Pending;
    }
    let outfit = (q[5], q[6] & 0xFFFF_FFFF);
    if q[4] != 0 || outfit.0 as u32 == 0 {
        return LookOutfitPoll::Refused;
    }
    LookOutfitPoll::Ready(outfit.0, outfit.1)
}

/// The raw memory reads the look task hand-off needs: the live host backs it with
/// `ReadProcessMemory`, tests with a map.
pub trait LookMemory {
    fn rd32(&mut self, _addr: u64) -> Option<u32> {
        None
    }
    fn rd64(&mut self, _addr: u64) -> Option<u64> {
        None
    }
}

/// `spawn.cpp` `resolve_strong(handle)`: the TLS block's heap context at `+0x1470`, its handle
/// slots at `ctx + 0x1610` with stride at `ctx + 0x161C`; the handle's slot holds the task
/// pointer with the top byte cleared.
pub fn resolve_look_strong_handle(mem: &mut dyn LookMemory, block: u64, handle: u32) -> u64 {
    if block < 0x10000 || handle == 0 {
        return 0;
    }
    let Some(ctx) = mem.rd64(block + 0x1470) else {
        return 0;
    };
    if ctx < 0x10000 {
        return 0;
    }
    let Some(slots) = mem.rd64(ctx + 0x1610) else {
        return 0;
    };
    let Some(stride) = mem.rd32(ctx + 0x161C) else {
        return 0;
    };
    if slots < 0x10000 || stride < 8 || stride > K_MAX_HANDLE_STRIDE {
        return 0;
    }
    let at = slots.wrapping_add(((handle as u64 >> 4) & 0xFF_FFFF) * stride as u64);
    match mem.rd64(at) {
        Some(v) => v & 0x00FF_FFFF_FFFF_FFFF,
        None => 0,
    }
}

/// `spawn.cpp` `token_for(type_hash)`: walk the script program's module table (`count` at
/// `prog + 0x144`, 24-byte entries `{mod, reserved, base, end}` at `prog + 0x148`), each module
/// listing 136-byte task records at `*(mod + 0x30)` whose type hash sits at `+0x10`; the program
/// index of the first record matching `type_hash` is the token.
pub fn scan_look_task_token(mem: &mut dyn LookMemory, prog: u64, type_hash: u64) -> Option<u32> {
    if prog < 0x10000 {
        return None;
    }
    let count = mem.rd32(prog + 0x144)?;
    let tab = mem.rd64(prog + 0x148)?;
    if count == 0 || count > 64 || tab < 0x10000 {
        return None;
    }
    for i in 0..count as u64 {
        let entry = tab.wrapping_add(i * 24);
        let Some(mod_) = mem.rd64(entry) else {
            continue;
        };
        let (Some(base), Some(end)) = (mem.rd32(entry + 16), mem.rd32(entry + 20)) else {
            continue;
        };
        if mod_ < 0x10000 || end <= base || end - base > K_MAX_TASK_RECORDS {
            continue;
        }
        let Some(recs) = mem.rd64(mod_.wrapping_add(0x30)) else {
            continue;
        };
        if recs < 0x10000 {
            continue;
        }
        for t in base..end {
            let at = recs.wrapping_add((t - base) as u64 * 136 + 0x10);
            let Some(hash) = mem.rd64(at) else {
                break;
            };
            if hash == type_hash {
                return Some(t);
            }
        }
    }
    None
}

/// The native calls and memory reads the look swap makes (`spawn.cpp`'s `wear_look`/`look_tick`:
/// `REQUEST_OUTFIT_FROM_PED` with a script task token, the engine pin/unpin of the task, then
/// `APPLY_INVENTORY_ITEM_TO_PED` + `RELEASE_OUTFIT`).
pub trait LookHost {
    /// `DOES_ENTITY_EXIST(ped)`.
    fn look_ped_exists(&mut self, _ped: Ped) -> bool {
        false
    }
    /// `PED::_GET_EQUIPPED_OUTFIT_FOR_PED(ped)`.
    fn equipped_look(&mut self, _ped: Ped) -> u32 {
        0
    }
    /// Ask the game for `look` on `ped`: `Ok((pin, task))` once the request task is pinned,
    /// `Err(why)` with the step that failed.
    fn request_look_outfit(&mut self, _ped: Ped, _look: u32) -> Result<(u64, u64), LookWearError> {
        Err(LookWearError::NoTaskToken)
    }
    /// Read the pinned task: pending, refused, or the outfit `(a, b)` to put on.
    fn poll_look_outfit(&mut self, _req: (u64, u64)) -> LookOutfitPoll {
        LookOutfitPoll::Pending
    }
    /// `INVENTORY::_APPLY_INVENTORY_ITEM_TO_PED(ped, outfit.0, outfit.1, false)`.
    fn apply_look_outfit(&mut self, _ped: Ped, _outfit: (u64, u64)) -> bool {
        false
    }
    /// `MISC::_RELEASE_OUTFIT(outfit.0, outfit.1)`.
    fn release_look_outfit(&mut self, _outfit: (u64, u64)) {}
    /// Engine unpin of the outfit task (`P_UNPIN(holder = {pin, 0, 0, 0}, null)`).
    fn unpin_look_outfit(&mut self, _req: (u64, u64)) {}
}

/// `kLookWaitFrames`: how many ticks an outfit request task may load for.
pub const K_LOOK_WAIT_FRAMES: i32 = 600;

/// One in-flight look swap.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct LookState {
    ped: Ped,
    look: u32,
    req: (u64, u64),
    frames: i32,
}

/// The look swap state (`g_look_*` in `spawn.cpp`).
#[derive(Default)]
pub struct LookSwap {
    st: Option<LookState>,
}

impl LookSwap {
    pub fn busy(&self) -> bool {
        self.st.is_some()
    }

    /// `wear_look`: one request at a time; the failure steps log what upstream logs.
    pub fn wear(&mut self, host: &mut dyn LookHost, ped: Ped, look: u32) -> bool {
        if self.st.is_some() || look == 0 {
            return false;
        }
        match host.request_look_outfit(ped, look) {
            Ok(req) => {
                self.st = Some(LookState { ped, look, req, frames: 0 });
                true
            }
            Err(err) => {
                match err {
                    LookWearError::NoTaskToken => logf(format_args!("look: no task token")),
                    LookWearError::CallFailed { fault, task } => logf(format_args!(
                        "look: call failed fault={} task=0x{:X}",
                        fault, task
                    )),
                    LookWearError::PinFailed => logf(format_args!("look: pin failed")),
                }
                false
            }
        }
    }

    /// `look_tick`: count frames, poll the pinned task, then apply + release once it holds an
    /// outfit (`was refused` only unpins, as upstream).
    pub fn tick(&mut self, host: &mut dyn LookHost) {
        let Some(mut st) = self.st else {
            return;
        };
        st.frames += 1;
        match host.poll_look_outfit(st.req) {
            LookOutfitPoll::Pending => {
                if st.frames > K_LOOK_WAIT_FRAMES {
                    self.st = None;
                    look_done(host, &st, "did not load");
                } else {
                    self.st = Some(st);
                }
            }
            LookOutfitPoll::Refused => {
                self.st = None;
                look_done(host, &st, "was refused");
            }
            LookOutfitPoll::Ready(a, b) => {
                let exists = host.look_ped_exists(st.ped);
                let ok = exists && host.apply_look_outfit(st.ped, (a, b));
                host.release_look_outfit((a, b));
                self.st = None;
                look_done(host, &st, if ok { "put on" } else { "not put on" });
            }
        }
    }
}

fn look_done(host: &mut dyn LookHost, st: &LookState, how: &str) {
    let wears = if host.look_ped_exists(st.ped) {
        host.equipped_look(st.ped)
    } else {
        0
    };
    logf(format_args!(
        "look: {:08X} {} after {} frames, wears {:08X} now",
        st.look, how, st.frames, wears
    ));
    host.unpin_look_outfit(st.req);
}

static LOOK: Mutex<LookSwap> = Mutex::new(LookSwap { st: None });

fn with_look<R>(f: impl FnOnce(&mut LookSwap) -> R) -> R {
    let mut lock = LOOK.lock().unwrap_or_else(|e| e.into_inner());
    f(&mut lock)
}

pub fn look_busy() -> bool {
    with_look(|s| s.busy())
}

/// `cp::wear_look(ped, look)`.
pub fn wear_look(host: &mut dyn LookHost, ped: Ped, look: u32) -> bool {
    with_look(|s| s.wear(host, ped, look))
}

/// `cp::look_tick()`.
pub fn look_tick(host: &mut dyn LookHost) {
    with_look(|s| s.tick(host));
}

pub fn spawn_live_pinned() -> bool {
    false
}

pub fn spawn_live_pin_handle() -> u32 {
    0
}

pub fn spawn_unpin_live() {}

pub fn veh_install() {}

pub fn veh_remove() {}

pub fn mod_disabled_by_fault() -> bool {
    false
}

pub fn disable_mod_after_fault(where_: &str) {
    logf(format_args!("fault: {}", where_));
}

pub fn drug_display(name: &'static str, zh: bool) -> &'static str {
    pet_drug_display(name, zh)
}

pub fn watch_toggle() {
    logi(format_args!("watch: not ported (read-only debug observer)"));
}

pub fn watch_tick() {}

// ===========================================================================
// Tests
// ===========================================================================

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hud::{HudState, ToastKind};
    use crate::natives::Host as NativeHost;
    use crate::pet::Entity;
    use std::collections::HashMap;
    use std::sync::Mutex;

    #[derive(Clone, Debug, PartialEq)]
    struct RecRect {
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        rgba: u32,
    }

    #[derive(Clone, Debug, PartialEq)]
    struct RecText {
        s: String,
        x: f32,
        y: f32,
        size: f32,
        rgba: u32,
        align: i32,
        font: i32,
    }

    fn hw(x: usize) -> Hwnd {
        x as Hwnd
    }

    fn close(a: f32, b: f32) {
        assert!((a - b).abs() < 1e-4, "expected {b}, got {a}");
    }

    fn v3(x: f32, y: f32, z: f32) -> Vector3 {
        Vector3::make(x, y, z)
    }

    struct PHost {
        now: u64,
        pid: u32,
        game_hwnd: Hwnd,
        fg_hwnd: Hwnd,
        fg_pid: u32,
        visible: HashMap<usize, bool>,
        rects: Vec<RecRect>,
        texts: Vec<RecText>,
        spawn_result: Option<Ped>,
        spawn_calls: Vec<(u64, Vector3, f32)>,
        give_ok: bool,
        give_calls: Vec<(Ped, u32)>,
    }

    impl PHost {
        fn new() -> Self {
            Self {
                now: 0,
                pid: 100,
                game_hwnd: std::ptr::null_mut(),
                fg_hwnd: std::ptr::null_mut(),
                fg_pid: 0,
                visible: HashMap::new(),
                rects: Vec::new(),
                texts: Vec::new(),
                spawn_result: None,
                spawn_calls: Vec::new(),
                give_ok: false,
                give_calls: Vec::new(),
            }
        }

        fn rect(&self, i: usize) -> &RecRect {
            &self.rects[i]
        }

        fn text(&self, i: usize) -> &RecText {
            &self.texts[i]
        }
    }

    impl Host for PHost {
        fn now_ms(&mut self) -> u64 {
            self.now
        }
        fn current_process_id(&mut self) -> u32 {
            self.pid
        }
        fn game_window(&mut self) -> Hwnd {
            self.game_hwnd
        }
        fn foreground_window(&mut self) -> Hwnd {
            self.fg_hwnd
        }
        fn is_window_visible(&mut self, h: Hwnd) -> bool {
            self.visible.get(&(h as usize)).copied().unwrap_or(false)
        }
        fn window_process_id(&mut self, h: Hwnd) -> u32 {
            if h == self.fg_hwnd {
                self.fg_pid
            } else {
                0
            }
        }
        fn draw_rect(&mut self, x: f32, y: f32, w: f32, h: f32, rgba: u32) {
            self.rects.push(RecRect { x, y, w, h, rgba });
        }
        fn draw_text_font(
            &mut self,
            utf8: &str,
            x: f32,
            y: f32,
            size: f32,
            rgba: u32,
            align: i32,
            font: i32,
        ) {
            self.texts.push(RecText {
                s: utf8.to_string(),
                x,
                y,
                size,
                rgba,
                align,
                font,
            });
        }
        fn spawn_ped(&mut self, model: u64, pos: Vector3, heading: f32) -> Option<Ped> {
            self.spawn_calls.push((model, pos, heading));
            self.spawn_result
        }
        fn give_weapon(&mut self, ped: Ped, weapon: u32) -> bool {
            self.give_calls.push((ped, weapon));
            self.give_ok
        }
    }

    fn present_state() -> HudState {
        HudState {
            present: true,
            name: "Rex".to_string(),
            mode_label: "Following".to_string(),
            stance_label: "Defending".to_string(),
            tackle_label: "Tackle".to_string(),
            hurt_label: "Hurt".to_string(),
            sniff_label: "Found drugs".to_string(),
            health: 0.8,
            ..HudState::default()
        }
    }

    // ---------------------------------------------------------------- pure helpers

    #[test]
    fn rgba_packing_and_alpha() {
        assert_eq!(rgba(0x112233, 1.0), 0x1122_33FF);
        assert_eq!(rgba(0x112233, 0.0), 0x1122_3300);
        assert_eq!(rgba(0x112233, 0.5), 0x1122_3380);
        // Alpha is clamped to 0..=1.
        assert_eq!(rgba(0x112233, 2.0), 0x1122_33FF);
        assert_eq!(rgba(0x112233, -1.0), 0x1122_3300);
        // High bits of rgb are masked away.
        assert_eq!(rgba(0xFF11_2233, 1.0), 0x1122_33FF);
        // Rounding: x*255 + 0.5 truncated.
        assert_eq!(rgba(0, 0.499) & 0xFF, 127);
        assert_eq!(rgba(0, 0.002) & 0xFF, 1);
        assert_eq!(rgba(0, 0.001) & 0xFF, 0);
        assert_eq!(rgba(0, 0.99) & 0xFF, 252);
    }

    #[test]
    fn text_estimate_utf8_widths() {
        assert_eq!(text_estimate("", 10.0), 0.0);
        close(text_estimate("abcd", 10.0), 4.0 * 5.6);
        // Two-, three- and four-byte code points each count as one full `size` cell.
        close(text_estimate("é", 10.0), 10.0);
        close(text_estimate("中", 10.0), 10.0);
        close(text_estimate("😀", 10.0), 10.0);
        close(text_estimate("a中b", 10.0), 5.6 + 10.0 + 5.6);
        close(text_estimate("é中😀ab", 20.0), 20.0 * 3.0 + 20.0 * 0.56 * 2.0);
        // DEL (0x7f) is still ASCII; 0x80 starts a two-byte sequence.
        close(text_estimate("\u{7f}", 10.0), 5.6);
        close(text_estimate("\u{80}", 10.0), 10.0);
    }

    #[test]
    fn theme_colors_match_core_theme() {
        assert_eq!(theme::K_PINK, 0xFF2D7A);
        assert_eq!(theme::K_CYAN, 0x24E4FF);
        assert_eq!(theme::K_TOAST_BG, 0x0B1020);
        assert_eq!(theme::K_TEXT, 0xF2F5FF);
        assert_eq!(theme::K_DIM, 0x9AA6C4);
        assert_eq!(theme::K_VALUE, 0xBFD3E8);
        assert_eq!(theme::K_DANGER, 0xFF5C4E);
        assert_eq!(theme::K_WARN, 0xFFD166);
        assert_eq!(theme::K_GOOD, 0x7BE495);
        assert_eq!(theme::K_TRACK, 0x28324D);

        assert_eq!(toast_edge_color(ToastKind::Normal), theme::K_CYAN);
        assert_eq!(toast_edge_color(ToastKind::Danger), theme::K_DANGER);
        assert_eq!(toast_edge_color(ToastKind::Drugs), theme::K_GOOD);

        assert_eq!(health_bar_color(1.0), theme::K_GOOD);
        assert_eq!(health_bar_color(0.51), theme::K_GOOD);
        assert_eq!(health_bar_color(0.5), theme::K_WARN);
        assert_eq!(health_bar_color(0.26), theme::K_WARN);
        assert_eq!(health_bar_color(0.25), theme::K_DANGER);
        assert_eq!(health_bar_color(0.0), theme::K_DANGER);
    }

    #[test]
    fn game_window_candidate_bounds() {
        assert_eq!(K_GAME_WINDOW_MIN_W, 640);
        assert_eq!(K_GAME_WINDOW_MIN_H, 360);
        assert!(window_is_game_candidate(7, 7, true, 640, 360));
        assert!(window_is_game_candidate(7, 7, true, 1920, 1080));
        assert!(!window_is_game_candidate(8, 7, true, 1920, 1080));
        assert!(!window_is_game_candidate(7, 7, false, 1920, 1080));
        assert!(!window_is_game_candidate(7, 7, true, 639, 360));
        assert!(!window_is_game_candidate(7, 7, true, 640, 359));
    }

    // ---------------------------------------------------------------- Overlay state

    #[test]
    fn overlay_defaults_and_setters() {
        let mut ov = Overlay::new();
        assert!(ov.toast_text.is_empty());
        assert_eq!(ov.toast_kind, ToastKind::Normal);
        assert_eq!(ov.toast_until, 0);
        assert_eq!(ov.hud_state, HudState::default());
        assert_eq!(ov.hud_anim, HudAnim::default());
        assert_eq!(ov.hud_anim_last, 0);
        assert!(ov.hud_enabled);
        assert_eq!(ov.hud_pos, 5);
        assert_eq!(ov.visibility, 0);
        assert!(!ov.menu_shown);
        assert!(ov.menu_lines.is_empty());
        assert_eq!(ov.menu_cursor, 0);
        assert!(ov.menu_title.is_empty());
        assert!(ov.menu_on_word.is_empty());
        assert!(ov.menu_off_word.is_empty());
        assert!(!ov.running);
        assert_eq!(Overlay::default(), ov);

        overlay_start(&mut ov);
        assert!(ov.running);
        overlay_stop(&mut ov);
        assert!(!ov.running);

        let mut host = PHost::new();
        host.now = 1000;

        // Toast default duration.
        overlay_toast(&mut ov, &mut host, "hello", 0);
        assert_eq!(ov.toast_text, "hello");
        assert_eq!(ov.toast_kind, ToastKind::Normal);
        assert_eq!(ov.toast_until, 1000 + 2800);
        assert_eq!(K_TOAST_MS, 2800);

        // Negative duration also falls back to the default.
        overlay_toast(&mut ov, &mut host, "neg", -5);
        assert_eq!(ov.toast_until, 1000 + 2800);
        assert_eq!(ov.toast_kind, ToastKind::Normal);

        // Explicit duration and kind.
        host.now = 500;
        overlay_toast_kind(&mut ov, &mut host, "danger", ToastKind::Danger, 1234);
        assert_eq!(ov.toast_text, "danger");
        assert_eq!(ov.toast_kind, ToastKind::Danger);
        assert_eq!(ov.toast_until, 500 + 1234);

        overlay_toast_kind(&mut ov, &mut host, "drugs", ToastKind::Drugs, 0);
        assert_eq!(ov.toast_until, 500 + 2800);
        assert_eq!(ov.toast_kind, ToastKind::Drugs);

        // Menu lines replace the old list; icons are accepted but unused.
        overlay_set_menu_lines(&mut ov, &["a".into(), "b".into()], &[1, 2], 1);
        assert_eq!(ov.menu_lines, vec!["a".to_string(), "b".to_string()]);
        assert_eq!(ov.menu_cursor, 1);
        overlay_set_menu_lines(&mut ov, &["c".into()], &[], 0);
        assert_eq!(ov.menu_lines, vec!["c".to_string()]);
        assert_eq!(ov.menu_cursor, 0);

        // Menu words: only Some updates.
        overlay_set_menu_words(&mut ov, Some("Title"), Some("On"), Some("Off"));
        assert_eq!(ov.menu_title, "Title");
        assert_eq!(ov.menu_on_word, "On");
        assert_eq!(ov.menu_off_word, "Off");
        overlay_set_menu_words(&mut ov, Some("Title2"), None, None);
        assert_eq!(ov.menu_title, "Title2");
        assert_eq!(ov.menu_on_word, "On");
        assert_eq!(ov.menu_off_word, "Off");
        overlay_set_menu_words(&mut ov, None, Some("On2"), None);
        assert_eq!(ov.menu_title, "Title2");
        assert_eq!(ov.menu_on_word, "On2");
        overlay_set_menu_words(&mut ov, None, None, Some("Off2"));
        assert_eq!(ov.menu_off_word, "Off2");

        let st = present_state();
        overlay_set_hud_state(&mut ov, &st);
        assert_eq!(ov.hud_state, st);

        overlay_set_visibility(&mut ov, 2);
        assert_eq!(ov.visibility, 2);
        overlay_show_menu(&mut ov, true);
        assert!(ov.menu_shown);
        overlay_set_hud_enabled(&mut ov, false);
        assert!(!ov.hud_enabled);

        // HUD position clamps out-of-range values to 5 (bottom-right).
        for (input, want) in [(0, 0), (1, 1), (5, 5), (-1, 5), (6, 5), (99, 5)] {
            overlay_set_hud_pos(&mut ov, input);
            assert_eq!(ov.hud_pos, want, "input {input}");
        }
    }

    #[test]
    fn game_window_and_foreground_helpers() {
        let mut host = PHost::new();
        assert!(!overlay_game_ready(&mut host));
        assert!(overlay_game_hwnd(&mut host).is_null());

        host.game_hwnd = hw(0x100);
        assert!(overlay_game_ready(&mut host));
        assert_eq!(overlay_game_hwnd(&mut host), hw(0x100));

        // No foreground window.
        host.fg_hwnd = std::ptr::null_mut();
        assert!(!overlay_game_foreground(&mut host));

        // Foreground window hidden.
        host.fg_hwnd = hw(0x200);
        host.fg_pid = host.pid;
        host.visible.insert(0x200, false);
        assert!(!overlay_game_foreground(&mut host));

        // Visible foreground window, same process.
        host.visible.insert(0x200, true);
        assert!(overlay_game_foreground(&mut host));

        // Visible foreground window, another process.
        host.fg_pid = host.pid + 1;
        assert!(!overlay_game_foreground(&mut host));
    }

    // ---------------------------------------------------------------- painting: HUD

    #[test]
    fn paint_too_small_does_nothing() {
        let mut ov = Overlay::new();
        ov.hud_state = present_state();
        let mut host = PHost::new();
        host.now = 1000;
        overlay_paint(&mut ov, &mut host, 1.99, 1440.0);
        overlay_paint(&mut ov, &mut host, 2560.0, 1.99);
        overlay_paint(&mut ov, &mut host, 1.0, 1.0);
        assert!(host.rects.is_empty());
        assert!(host.texts.is_empty());
        assert_eq!(ov.hud_anim_last, 0);
    }

    #[test]
    fn paint_hud_exact_layout() {
        let mut ov = Overlay::new();
        ov.hud_state = present_state();
        let mut host = PHost::new();
        host.now = 1000;
        overlay_paint(&mut ov, &mut host, 2560.0, 1440.0);
        assert_eq!(ov.hud_anim_last, 1000);

        // hud_place(5, 2560, 1440, 340, 90, 1.0, false): x=490, y=1402-90=1312.
        let x = 490.0f32;
        let y = 1312.0f32;
        let w = 340.0f32;
        let h = 90.0f32;

        assert_eq!(host.rects.len(), 4);
        // Panel background.
        let r = host.rect(0);
        close(r.x, x / 2560.0);
        close(r.y, y / 1440.0);
        close(r.w, w / 2560.0);
        close(r.h, h / 1440.0);
        assert_eq!(r.rgba, 0x0B10_20CC);
        // Pink left edge.
        let r = host.rect(1);
        close(r.x, x / 2560.0);
        close(r.y, y / 1440.0);
        close(r.w, 4.0 / 2560.0);
        close(r.h, h / 1440.0);
        assert_eq!(r.rgba, 0xFF2D_7AF2);
        // Bar track: x+14, y+h-10, w-28 wide, 4 high.
        let r = host.rect(2);
        close(r.x, (x + 14.0) / 2560.0);
        close(r.y, (y + h - 10.0) / 1440.0);
        close(r.w, (w - 28.0) / 2560.0);
        close(r.h, 4.0 / 1440.0);
        assert_eq!(r.rgba, 0x2832_4DFF);
        // Bar fill: 80% of the track, good colour.
        let r = host.rect(3);
        close(r.x, (x + 14.0) / 2560.0);
        close(r.y, (y + h - 10.0) / 1440.0);
        close(r.w, (w - 28.0) * 0.8 / 2560.0);
        close(r.h, 4.0 / 1440.0);
        assert_eq!(r.rgba, 0x7BE4_95FF);

        assert_eq!(host.texts.len(), 3);
        let t = host.text(0);
        assert_eq!(t.s, "Rex");
        close(t.x, (x + 14.0) / 2560.0);
        close(t.y, (y + 8.0) / 1440.0);
        close(t.size, 19.0 / 1440.0);
        assert_eq!(t.rgba, 0xF2F5_FFFF);
        assert_eq!(t.align, 0);
        assert_eq!(t.font, 0);

        let t = host.text(1);
        assert_eq!(t.s, "Following");
        close(t.x, (x + 14.0) / 2560.0);
        close(t.y, (y + 34.0) / 1440.0);
        close(t.size, 15.0 / 1440.0);
        assert_eq!(t.rgba, 0x24E4_FFFF);
        assert_eq!(t.align, 0);

        let t = host.text(2);
        assert_eq!(t.s, "Defending");
        close(t.x, (x + w - 12.0) / 2560.0);
        close(t.y, (y + 34.0) / 1440.0);
        close(t.size, 14.0 / 1440.0);
        assert_eq!(t.rgba, 0xBFD3_E8FF);
        assert_eq!(t.align, 2);
    }

    #[test]
    fn paint_hud_status_lines() {
        // Hurt + lethal: combined line, danger colour; sniff adds distance and drug.
        let mut st = present_state();
        st.health = 1.0;
        st.lethal = true;
        st.hurt = true;
        st.sniff = HudSniff::Found;
        st.sniff_m = 12.6;
        st.drug = "weed".to_string();
        let mut ov = Overlay::new();
        ov.hud_state = st;
        let mut host = PHost::new();
        host.now = 1000;
        overlay_paint(&mut ov, &mut host, 2560.0, 1440.0);

        // ph = 70 + 26 (sniff), no bar: y = 1402 - 96 = 1306.
        let y = 1306.0f32;
        assert_eq!(host.rects.len(), 2);
        close(host.rect(0).y, y / 1440.0);
        close(host.rect(0).h, 96.0 / 1440.0);
        assert_eq!(host.texts.len(), 5);
        let t = host.text(3);
        assert_eq!(t.s, "Hurt  Tackle");
        close(t.x, (490.0 + 14.0) / 2560.0);
        close(t.y, (y + 56.0) / 1440.0);
        close(t.size, 14.0 / 1440.0);
        assert_eq!(t.rgba, 0xFF5C_4EFF); // lethal → danger
        assert_eq!(t.align, 0);
        let t = host.text(4);
        assert_eq!(t.s, "Found drugs 13 m · weed");
        close(t.x, (490.0 + 14.0) / 2560.0);
        close(t.y, (y + 56.0 + 18.0) / 1440.0);
        close(t.size, 14.0 / 1440.0);
        assert_eq!(t.rgba, 0x7BE4_95FF);
        assert_eq!(t.align, 0);

        // Hurt only: hurt label, warn colour.
        let mut st = present_state();
        st.health = 1.0;
        st.hurt = true;
        let mut ov = Overlay::new();
        ov.hud_state = st;
        let mut host = PHost::new();
        host.now = 1000;
        overlay_paint(&mut ov, &mut host, 2560.0, 1440.0);
        assert_eq!(host.texts.len(), 4);
        assert_eq!(host.texts[3].s, "Hurt");
        assert_eq!(host.texts[3].rgba, 0xFFD1_66FF);

        // Lethal only: tackle label, danger colour.
        let mut st = present_state();
        st.health = 1.0;
        st.lethal = true;
        let mut ov = Overlay::new();
        ov.hud_state = st;
        let mut host = PHost::new();
        host.now = 1000;
        overlay_paint(&mut ov, &mut host, 2560.0, 1440.0);
        assert_eq!(host.texts.len(), 4);
        assert_eq!(host.texts[3].s, "Tackle");
        assert_eq!(host.texts[3].rgba, 0xFF5C_4EFF);

        // Sniff without distance (<= 0.5 m) and without drug.
        let mut st = present_state();
        st.health = 1.0;
        st.sniff = HudSniff::Searching;
        st.sniff_m = 0.5;
        let mut ov = Overlay::new();
        ov.hud_state = st;
        let mut host = PHost::new();
        host.now = 1000;
        overlay_paint(&mut ov, &mut host, 2560.0, 1440.0);
        assert_eq!(host.texts.len(), 4);
        assert_eq!(host.texts[3].s, "Found drugs");

        // Sniff with a distance but no drug.
        let mut st = present_state();
        st.health = 1.0;
        st.sniff = HudSniff::Going;
        st.sniff_m = 7.4;
        let mut ov = Overlay::new();
        ov.hud_state = st;
        let mut host = PHost::new();
        host.now = 1000;
        overlay_paint(&mut ov, &mut host, 2560.0, 1440.0);
        assert_eq!(host.texts.len(), 4);
        assert_eq!(host.texts[3].s, "Found drugs 7 m");
    }

    #[test]
    fn paint_hud_bar_thresholds() {
        for (health, want) in [(0.8f32, 0x7BE4_95FF), (0.5, 0xFFD1_66FF), (0.2, 0xFF5C_4EFF)] {
            let mut st = present_state();
            st.health = health;
            let mut ov = Overlay::new();
            ov.hud_state = st;
            let mut host = PHost::new();
            host.now = 1000;
            overlay_paint(&mut ov, &mut host, 2560.0, 1440.0);
            assert_eq!(host.rects.len(), 4, "health {health}");
            assert_eq!(host.rect(3).rgba, want, "health {health}");
            close(host.rect(3).w, (340.0 - 28.0) * health / 2560.0);
        }
    }

    #[test]
    fn paint_hud_faded_and_toast_wakes_it() {
        let mut ov = Overlay::new();
        ov.hud_state = present_state();
        ov.visibility = 1;
        let mut host = PHost::new();
        host.now = 5000;
        overlay_paint(&mut ov, &mut host, 2560.0, 1440.0);
        assert_eq!(host.rects.len(), 4);
        assert_eq!(host.rect(0).rgba, rgba(K_TOAST_BG, 0.80 * 0.45));
        assert_eq!(host.rect(0).rgba & 0xFF, 0x5C);
        assert_eq!(host.rect(1).rgba, rgba(K_PINK, 0.95 * 0.45));

        // A live toast wakes the HUD to full opacity (and paints itself).
        let mut ov = Overlay::new();
        ov.hud_state = present_state();
        ov.visibility = 1;
        let mut host = PHost::new();
        host.now = 5000;
        overlay_toast(&mut ov, &mut host, "hi", 2000);
        overlay_paint(&mut ov, &mut host, 2560.0, 1440.0);
        assert_eq!(host.rects.len(), 6);
        assert_eq!(host.rect(0).rgba, 0x0B10_20CC);
        assert_eq!(host.texts.len(), 4);
    }

    #[test]
    fn paint_hud_suppressed_by_visibility_enabled_or_present() {
        // visibility >= 2
        let mut ov = Overlay::new();
        ov.hud_state = present_state();
        ov.visibility = 2;
        let mut host = PHost::new();
        host.now = 1000;
        overlay_paint(&mut ov, &mut host, 2560.0, 1440.0);
        assert!(host.rects.is_empty());
        assert!(host.texts.is_empty());
        assert_eq!(ov.hud_anim_last, 1000);

        // visibility 3 behaves the same.
        ov.visibility = 3;
        overlay_paint(&mut ov, &mut host, 2560.0, 1440.0);
        assert!(host.rects.is_empty());

        // hud disabled
        let mut ov = Overlay::new();
        ov.hud_state = present_state();
        overlay_set_hud_enabled(&mut ov, false);
        let mut host = PHost::new();
        host.now = 1000;
        overlay_paint(&mut ov, &mut host, 2560.0, 1440.0);
        assert!(host.rects.is_empty());
        assert!(host.texts.is_empty());

        // no pet present
        let mut ov = Overlay::new();
        ov.hud_state = HudState::default();
        let mut host = PHost::new();
        host.now = 1000;
        overlay_paint(&mut ov, &mut host, 2560.0, 1440.0);
        assert!(host.rects.is_empty());
        assert!(host.texts.is_empty());
    }

    // ---------------------------------------------------------------- painting: toast

    #[test]
    fn paint_toast_layout_and_kinds() {
        let mut ov = Overlay::new();
        let mut host = PHost::new();
        host.now = 1000;
        overlay_toast(&mut ov, &mut host, "Hello", 2800);
        assert_eq!(ov.toast_until, 3800);

        overlay_paint(&mut ov, &mut host, 2560.0, 1440.0);
        // "Hello": 5 ASCII chars, est=5*19*0.56=53.2; tw=max(101.2,260)=260.
        let tw = 260.0f32;
        let x = (2560.0 - tw) * 0.5;
        let y = 1440.0 - 190.0;
        assert_eq!(host.rects.len(), 2);
        let r = host.rect(0);
        close(r.x, x / 2560.0);
        close(r.y, y / 1440.0);
        close(r.w, tw / 2560.0);
        close(r.h, 46.0 / 1440.0);
        assert_eq!(r.rgba, 0x0B10_20E0);
        let r = host.rect(1);
        close(r.x, x / 2560.0);
        close(r.y, y / 1440.0);
        close(r.w, 5.0 / 2560.0);
        close(r.h, 46.0 / 1440.0);
        assert_eq!(r.rgba, 0x24E4_FFFF);

        assert_eq!(host.texts.len(), 1);
        let t = host.text(0);
        assert_eq!(t.s, "Hello");
        close(t.x, (x + tw * 0.5) / 2560.0);
        close(t.y, (y + 10.0) / 1440.0);
        close(t.size, 19.0 / 1440.0);
        assert_eq!(t.rgba, 0xF2F5_FFFF);
        assert_eq!(t.align, 1);
        assert_eq!(t.font, 0);

        // Longer text widens the toast to est + 48.
        let mut ov = Overlay::new();
        let mut host = PHost::new();
        host.now = 1000;
        let text = "a".repeat(100);
        overlay_toast(&mut ov, &mut host, &text, 1000);
        overlay_paint(&mut ov, &mut host, 2560.0, 1440.0);
        let est = text_estimate(&text, 19.0);
        let tw = (est + 48.0).max(260.0).min(2560.0 - 60.0);
        close(host.rect(0).w, tw / 2560.0);
        close(host.rect(0).x, (2560.0 - tw) * 0.5 / 2560.0);

        // Very long text is clamped to p.w - 60u.
        let mut ov = Overlay::new();
        let mut host = PHost::new();
        host.now = 1000;
        overlay_toast(&mut ov, &mut host, &"b".repeat(5000), 1000);
        overlay_paint(&mut ov, &mut host, 2560.0, 1440.0);
        close(host.rect(0).w, (2560.0 - 60.0) / 2560.0);
        close(host.rect(0).x, 30.0 / 2560.0);

        // Small window: the minimum width 260u applies (u = h / 1440).
        let mut ov = Overlay::new();
        let mut host = PHost::new();
        host.now = 1000;
        overlay_toast(&mut ov, &mut host, "hi", 1000);
        overlay_paint(&mut ov, &mut host, 300.0, 200.0);
        let u = 200.0 / 1440.0;
        close(host.rect(0).w, 260.0 * u / 300.0);
        close(host.rect(0).h, 46.0 * u / 200.0);
        assert_eq!(host.texts[0].s, "hi");

        // Danger and Drugs edge colours.
        for (kind, edge) in [
            (ToastKind::Danger, 0xFF5C_4EFF),
            (ToastKind::Drugs, 0x7BE4_95FF),
        ] {
            let mut ov = Overlay::new();
            let mut host = PHost::new();
            host.now = 1000;
            overlay_toast_kind(&mut ov, &mut host, "x", kind, 1000);
            overlay_paint(&mut ov, &mut host, 2560.0, 1440.0);
            assert_eq!(host.rect(1).rgba, edge);
        }
    }

    #[test]
    fn paint_toast_expiry_and_empty_text() {
        // Expires when now >= toast_until.
        let mut ov = Overlay::new();
        let mut host = PHost::new();
        host.now = 1000;
        overlay_toast(&mut ov, &mut host, "x", 1000);
        host.now = 1999;
        overlay_paint(&mut ov, &mut host, 2560.0, 1440.0);
        assert_eq!(host.rects.len(), 2);
        assert_eq!(host.texts.len(), 1);

        let mut host = PHost::new();
        host.now = 2000;
        // Paint uses host.now; ov is expired at now == toast_until.
        overlay_paint(&mut ov, &mut host, 2560.0, 1440.0);
        assert!(host.rects.is_empty());
        assert!(host.texts.is_empty());

        // Empty text never paints even while live.
        let mut ov = Overlay::new();
        let mut host = PHost::new();
        host.now = 1000;
        overlay_toast(&mut ov, &mut host, "", 1000);
        assert_eq!(ov.toast_text, "");
        assert_eq!(ov.toast_until, 2000);
        overlay_paint(&mut ov, &mut host, 2560.0, 1440.0);
        assert!(host.rects.is_empty());
        assert!(host.texts.is_empty());
    }

    // ---------------------------------------------------------------- painting: menu

    fn menu_overlay(lines: &[&str], cursor: i32) -> Overlay {
        let mut ov = Overlay::new();
        ov.menu_shown = true;
        ov.menu_title = "Pets".to_string();
        overlay_set_menu_lines(&mut ov, &lines.iter().map(|s| s.to_string()).collect::<Vec<_>>(), &[], cursor);
        ov
    }

    #[test]
    fn paint_menu_exact_layout() {
        let mut ov = menu_overlay(&["One", "Two", "Three"], 1);
        let mut host = PHost::new();
        host.now = 1000;
        overlay_paint(&mut ov, &mut host, 2560.0, 1440.0);

        // n=3 → mh = 58 + 3*42 + 40 = 224; x=(2560-620)/2=970; y=max(40,(1440-224)*0.35).
        let x = 970.0f32;
        let y = (40.0f32).max((1440.0f32 - 224.0) * 0.35);
        assert_eq!(host.rects.len(), 4);
        let r = host.rect(0);
        close(r.x, x / 2560.0);
        close(r.y, y / 1440.0);
        close(r.w, 620.0 / 2560.0);
        close(r.h, 224.0 / 1440.0);
        assert_eq!(r.rgba, 0x0B10_20EB);
        // Top pink strip.
        let r = host.rect(1);
        close(r.x, x / 2560.0);
        close(r.y, y / 1440.0);
        close(r.w, 620.0 / 2560.0);
        close(r.h, 4.0 / 1440.0);
        assert_eq!(r.rgba, 0xFF2D_7AF2);
        // Selected row: i=1 → ry = y + 58 + 42.
        let ry = y + 58.0 + 42.0;
        let r = host.rect(2);
        close(r.x, (x + 8.0) / 2560.0);
        close(r.y, ry / 1440.0);
        close(r.w, (620.0 - 16.0) / 2560.0);
        close(r.h, (42.0 - 4.0) / 1440.0);
        assert_eq!(r.rgba, rgba(K_PINK, 0.22));
        let r = host.rect(3);
        close(r.x, (x + 8.0) / 2560.0);
        close(r.y, ry / 1440.0);
        close(r.w, 4.0 / 2560.0);
        close(r.h, (42.0 - 4.0) / 1440.0);
        assert_eq!(r.rgba, 0xFF2D_7AF2);

        assert_eq!(host.texts.len(), 5);
        let t = host.text(0);
        assert_eq!(t.s, "Pets");
        close(t.x, (x + 22.0) / 2560.0);
        close(t.y, (y + 14.0) / 1440.0);
        close(t.size, 22.0 / 1440.0);
        assert_eq!(t.rgba, 0xF2F5_FFFF);
        assert_eq!(t.align, 0);
        assert_eq!(t.font, 0);

        for (i, (label, sel)) in [("One", false), ("Two", true), ("Three", false)]
            .into_iter()
            .enumerate()
        {
            let t = host.text(1 + i);
            assert_eq!(t.s, label);
            let ry = y + 58.0 + i as f32 * 42.0;
            close(t.x, (x + 26.0) / 2560.0);
            close(t.y, (ry + 8.0) / 1440.0);
            close(t.size, 18.0 / 1440.0);
            assert_eq!(
                t.rgba,
                if sel { 0xF2F5_FFFF } else { 0xBFD3_E8FF }
            );
            assert_eq!(t.align, 0);
            assert_eq!(t.font, 0);
        }

        // Hint text: centred, 32u above the panel's bottom, dim colour.
        let t = host.text(4);
        assert!(!t.s.is_empty());
        close(t.x, (x + 620.0 * 0.5) / 2560.0);
        close(t.y, (y + 224.0 - 32.0) / 1440.0);
        close(t.size, 14.0 / 1440.0);
        assert_eq!(t.rgba, 0x9AA6_C4FF);
        assert_eq!(t.align, 1);
        assert_eq!(t.font, 0);
    }

    #[test]
    fn paint_menu_scales_and_falls_back_to_translated_title() {
        let mut ov = menu_overlay(&["Only"], 0);
        ov.menu_title.clear();
        let mut host = PHost::new();
        host.now = 1000;
        overlay_paint(&mut ov, &mut host, 1280.0, 720.0);

        // u = 0.5: mw=310, mh=58*0.5 + 1*42*0.5 + 40*0.5 = 70; x=(1280-310)/2=485;
        // y=max(20, (720-70)*0.35=227.5)=227.5.
        let u = 0.5f32;
        let x = (1280.0 - 620.0 * u) * 0.5;
        let y = (40.0f32 * u).max((720.0 - (58.0 + 42.0 + 40.0) * u) * 0.35);
        close(host.rect(0).x, x / 1280.0);
        close(host.rect(0).y, y / 720.0);
        close(host.rect(0).w, 620.0 * u / 1280.0);
        close(host.rect(0).h, (58.0 + 42.0 + 40.0) * u / 720.0);
        // Empty title falls back to the translated "hud_menu_title" string.
        assert!(!host.texts[0].s.is_empty());
        close(host.texts[0].x, (x + 22.0 * u) / 1280.0);
        close(host.texts[0].y, (y + 14.0 * u) / 720.0);
        close(host.texts[0].size, 22.0 * u / 720.0);
        // The hint also comes from the translation table.
        assert!(!host.texts[2].s.is_empty());
        assert_eq!(host.texts[1].s, "Only");
        // Row 0 is selected by default cursor.
        close(host.rect(2).y, (y + 58.0 * u) / 720.0);
    }

    #[test]
    fn paint_menu_caps_rows_and_hides_when_off() {
        let labels: Vec<String> = (0..30).map(|i| format!("L{i}")).collect();
        let mut ov = Overlay::new();
        ov.menu_shown = true;
        ov.menu_title = "Many".to_string();
        let refs: Vec<&str> = labels.iter().map(|s| s.as_str()).collect();
        overlay_set_menu_lines(&mut ov, &refs.iter().map(|s| s.to_string()).collect::<Vec<_>>(), &[], 0);
        let mut host = PHost::new();
        host.now = 1000;
        overlay_paint(&mut ov, &mut host, 2560.0, 1440.0);
        // 24 rows + title + hint.
        assert_eq!(host.texts.len(), 26);
        assert_eq!(host.texts[1].s, "L0");
        assert_eq!(host.texts[24].s, "L23");
        assert!(!host.texts.iter().any(|t| t.s == "L24"));
        // One selected row highlight pair (bg + strip) plus panel + top strip.
        assert_eq!(host.rects.len(), 4);

        // Hidden menu paints nothing, even with lines.
        overlay_show_menu(&mut ov, false);
        let mut host = PHost::new();
        host.now = 1000;
        overlay_paint(&mut ov, &mut host, 2560.0, 1440.0);
        assert!(host.rects.is_empty());
        assert!(host.texts.is_empty());

        // Shown but empty paints nothing.
        overlay_show_menu(&mut ov, true);
        overlay_set_menu_lines(&mut ov, &[], &[], 0);
        let mut host = PHost::new();
        host.now = 1000;
        overlay_paint(&mut ov, &mut host, 2560.0, 1440.0);
        assert!(host.rects.is_empty());
        assert!(host.texts.is_empty());
    }

    #[test]
    fn paint_order_is_hud_then_menu_then_toast() {
        let mut ov = menu_overlay(&["One"], 0);
        ov.hud_state = present_state();
        let mut host = PHost::new();
        host.now = 1000;
        overlay_toast(&mut ov, &mut host, "hi", 1000);
        overlay_paint(&mut ov, &mut host, 2560.0, 1440.0);
        // 4 HUD rects, 3 menu rects (panel, top strip, selected row bg+strip = 4), 2 toast rects.
        assert_eq!(host.rects.len(), 4 + 4 + 2);
        // Last text is the toast; first is the HUD name.
        assert_eq!(host.texts[0].s, "Rex");
        assert_eq!(host.texts.last().unwrap().s, "hi");
    }

    #[test]
    fn paint_updates_hud_anim_clock_and_dt() {
        let mut st = present_state();
        st.health = 0.5; // keeps the bar wanted
        let mut ov = Overlay::new();
        ov.hud_state = st;
        let mut host = PHost::new();
        host.now = 1000;
        overlay_paint(&mut ov, &mut host, 2560.0, 1440.0);
        assert_eq!(ov.hud_anim_last, 1000);
        assert_eq!(ov.hud_anim.bar_alpha, 0.0); // first frame: dt = 0

        // Large gap clamps dt to 100 ms.
        host.now = 5000;
        overlay_paint(&mut ov, &mut host, 2560.0, 1440.0);
        assert_eq!(ov.hud_anim_last, 5000);
        close(ov.hud_anim.bar_alpha, 100.0 / 600.0);

        // Another long gap: still clamped at 100 ms.
        host.now = 5150;
        overlay_paint(&mut ov, &mut host, 2560.0, 1440.0);
        close(ov.hud_anim.bar_alpha, 200.0 / 600.0);

        // Small gap uses the real delta.
        host.now = 5200;
        overlay_paint(&mut ov, &mut host, 2560.0, 1440.0);
        assert_eq!(ov.hud_anim_last, 5200);
        close(ov.hud_anim.bar_alpha, 250.0 / 600.0);

        // Clock going backwards saturates dt to 0.
        host.now = 100;
        overlay_paint(&mut ov, &mut host, 2560.0, 1440.0);
        assert_eq!(ov.hud_anim_last, 100);
        close(ov.hud_anim.bar_alpha, 250.0 / 600.0);
    }

    // ---------------------------------------------------------------- spawn shim

    #[test]
    fn spawn_shim_lifecycle() {
        let mut sh = SpawnShim::new();
        assert!(!spawn_busy(&sh));
        assert_eq!(sh.kind(), SpawnKind::Pet);

        let mut host = PHost::new();
        host.now = 1000;
        let pos = v3(1.5, 2.5, 3.5);
        assert!(spawn_request(
            &mut sh,
            &mut host,
            0xABC,
            pos,
            45.0,
            SpawnKind::HumanTest,
            "human"
        ));
        assert!(spawn_busy(&sh));
        assert_eq!(sh.kind(), SpawnKind::HumanTest);
        assert!(host.spawn_calls.is_empty());

        // A second request while pending is refused and keeps the first one.
        assert!(!spawn_request(
            &mut sh,
            &mut host,
            0xDEF,
            v3(9.0, 9.0, 9.0),
            0.0,
            SpawnKind::Pet,
            "other"
        ));

        // Tick at exactly 30000 ms is not a timeout; spawn_ped runs.
        host.now = 1000 + K_SPAWN_TIMEOUT_MS;
        host.spawn_result = Some(Entity::new(0x55, 0x66));
        assert_eq!(spawn_tick(&mut sh, &mut host), SpawnTick::Done(Entity::new(0x55, 0x66)));
        assert!(!spawn_busy(&sh));
        assert_eq!(host.spawn_calls.len(), 1);
        assert_eq!(host.spawn_calls[0].0, 0xABC);
        assert_eq!(host.spawn_calls[0].1, pos);
        assert_eq!(host.spawn_calls[0].2, 45.0);

        // Nothing pending: Pending and no call.
        assert_eq!(spawn_tick(&mut sh, &mut host), SpawnTick::Pending);
        assert_eq!(host.spawn_calls.len(), 1);

        // Cancel clears the pending request.
        host.now = 2000;
        assert!(spawn_request(&mut sh, &mut host, 0x1, pos, 0.0, SpawnKind::Pet, "a"));
        spawn_cancel(&mut sh);
        assert!(!spawn_busy(&sh));
        assert_eq!(spawn_tick(&mut sh, &mut host), SpawnTick::Pending);
        assert_eq!(host.spawn_calls.len(), 1);
    }

    #[test]
    fn spawn_tick_timeout_and_failures() {
        // One millisecond past the timeout: Error, spawn_ped never called.
        let mut sh = SpawnShim::new();
        let mut host = PHost::new();
        host.now = 1000;
        assert!(spawn_request(&mut sh, &mut host, 0xABC, v3(0.0, 0.0, 0.0), 0.0, SpawnKind::Pet, "dog"));
        host.now = 1000 + K_SPAWN_TIMEOUT_MS + 1;
        host.spawn_result = Some(Entity::new(1, 2));
        assert_eq!(spawn_tick(&mut sh, &mut host), SpawnTick::Error);
        assert!(!spawn_busy(&sh));
        assert!(host.spawn_calls.is_empty());

        // spawn_ped returns None.
        let mut host = PHost::new();
        host.now = 1000;
        assert!(spawn_request(&mut sh, &mut host, 0xABC, v3(0.0, 0.0, 0.0), 0.0, SpawnKind::Pet, "dog"));
        host.spawn_result = None;
        assert_eq!(spawn_tick(&mut sh, &mut host), SpawnTick::Error);
        assert_eq!(host.spawn_calls.len(), 1);
        assert!(!spawn_busy(&sh));

        // spawn_ped returns an invalid ped.
        let mut host = PHost::new();
        host.now = 1000;
        assert!(spawn_request(&mut sh, &mut host, 0xABC, v3(0.0, 0.0, 0.0), 0.0, SpawnKind::Pet, ""));
        host.spawn_result = Some(Entity::default());
        assert_eq!(spawn_tick(&mut sh, &mut host), SpawnTick::Error);
        assert_eq!(host.spawn_calls.len(), 1);
        assert!(!spawn_busy(&sh));
    }

    // ---------------------------------------------------------------- weapon / misc shims

    fn state_overlay() -> Overlay {
        Overlay::new()
    }

    #[test]
    fn give_weapon_logs_and_forwards() {
        let mut host = PHost::new();
        host.give_ok = true;
        assert!(give_weapon(&mut host, Entity::new(1, 2), 0xDEAD_BEEF));
        assert_eq!(host.give_calls, vec![(Entity::new(1, 2), 0xDEAD_BEEF)]);

        let mut host = PHost::new();
        host.give_ok = false;
        assert!(!give_weapon(&mut host, Entity::new(3, 4), 0x55));
        assert_eq!(host.give_calls, vec![(Entity::new(3, 4), 0x55)]);
    }

    #[test]
    fn misc_stubs_and_drug_display() {
        give_weapon_tick();
        struct NoLook;
        impl LookHost for NoLook {}
        let mut nolook = NoLook;
        assert!(!look_busy());
        look_tick(&mut nolook);
        assert!(!spawn_live_pinned());
        assert_eq!(spawn_live_pin_handle(), 0);
        spawn_unpin_live();
        veh_install();
        veh_remove();
        assert!(!mod_disabled_by_fault());
        watch_tick();
        log_flush_sync();
        log_install_crash_handlers();
        assert_eq!(script_program(), 0);
        assert!(game_base().is_null());
        assert!(game_tls_block().is_null());
        assert!(handler_of(0x1234).is_none());
        fn tick() {}
        register_tick(tick);
        assert!(invoker_ready());
        assert!(!invoker_stood_down());
        invoker_stop();

        // Drug display names: Chinese when zh, otherwise the key itself.
        for (key, zh_name) in [
            ("acid", "致幻剂"),
            ("cocaine", "可卡因"),
            ("weed", "大麻"),
            ("meth", "冰毒"),
            ("lean", "止咳水"),
        ] {
            assert_eq!(drug_display(key, true), zh_name);
            assert_eq!(drug_display(key, false), key);
        }
        assert_eq!(drug_display("unknown", true), "unknown");
        assert_eq!(drug_display("unknown", false), "unknown");

        // Keep the helper used so the test module has no dead code.
        assert_eq!(state_overlay().hud_pos, 5);
    }

    static LOG_LINES: Mutex<Vec<String>> = Mutex::new(Vec::new());

    fn capture_log(line: &str) {
        LOG_LINES.lock().unwrap_or_else(|e| e.into_inner()).push(line.to_string());
    }

    #[test]
    fn log_helpers() {
        crate::set_logger(capture_log);
        logf(format_args!("spawn: {}", 7));
        logi(format_args!("plain"));
        logfw("prefix:", "body");
        disable_mod_after_fault("tick");
        watch_toggle();

        let lines = LOG_LINES.lock().unwrap_or_else(|e| e.into_inner()).clone();
        assert!(lines.iter().any(|l| l == "k9: spawn: 7"), "{lines:?}");
        assert!(lines.iter().any(|l| l == "k9: plain"), "{lines:?}");
        assert!(lines.iter().any(|l| l == "k9: prefix:body"), "{lines:?}");
        assert!(lines.iter().any(|l| l == "k9: fault: tick"), "{lines:?}");
        assert!(
            lines
                .iter()
                .any(|l| l == "k9: watch: not ported (read-only debug observer)"),
            "{lines:?}"
        );
    }

    #[derive(Default)]
    struct LookFake {
        request: Option<Result<(u64, u64), LookWearError>>,
        poll: Option<LookOutfitPoll>,
        exists: bool,
        equipped: u32,
        apply: bool,
        calls: Vec<String>,
    }

    impl LookHost for LookFake {
        fn look_ped_exists(&mut self, ped: Ped) -> bool {
            self.calls.push(format!("exists({:X})", ped.a));
            self.exists
        }
        fn equipped_look(&mut self, ped: Ped) -> u32 {
            self.calls.push(format!("equipped({:X})", ped.a));
            self.equipped
        }
        fn request_look_outfit(&mut self, ped: Ped, look: u32) -> Result<(u64, u64), LookWearError> {
            self.calls.push(format!("request({:X},{look:08X})", ped.a));
            match self.request {
                Some(r) => r,
                None => Err(LookWearError::NoTaskToken),
            }
        }
        fn poll_look_outfit(&mut self, req: (u64, u64)) -> LookOutfitPoll {
            self.calls.push(format!("poll({:X},{:X})", req.0, req.1));
            self.poll.unwrap_or(LookOutfitPoll::Pending)
        }
        fn apply_look_outfit(&mut self, ped: Ped, outfit: (u64, u64)) -> bool {
            self.calls
                .push(format!("apply({:X},{:X},{:X})", ped.a, outfit.0, outfit.1));
            self.apply
        }
        fn release_look_outfit(&mut self, outfit: (u64, u64)) {
            self.calls.push(format!("release({:X},{:X})", outfit.0, outfit.1));
        }
        fn unpin_look_outfit(&mut self, req: (u64, u64)) {
            self.calls.push(format!("unpin({:X},{:X})", req.0, req.1));
        }
    }

    #[test]
    fn look_swap_refusal_and_busy() {
        let ped = Entity::new(0x10, 0x20);
        let mut swap = LookSwap::default();
        let mut host = LookFake::default();

        // no look hash: nothing is asked
        assert!(!swap.wear(&mut host, ped, 0));
        assert!(!swap.busy());
        assert!(host.calls.is_empty());

        // no task token: nothing is asked of the game
        assert!(!swap.wear(&mut host, ped, 0x11223344));
        assert!(!swap.busy());
        assert_eq!(host.calls, vec!["request(10,11223344)"]);

        // accepted: one swap at a time, the second ask is dropped
        host.request = Some(Ok((0xA1, 0x1B00)));
        host.calls.clear();
        assert!(swap.wear(&mut host, ped, 0x11223344));
        assert!(swap.busy());
        assert!(!swap.wear(&mut host, ped, 0x55667788));
        assert_eq!(host.calls, vec!["request(10,11223344)"]);
    }

    #[test]
    fn look_wear_errors_log_like_upstream() {
        let ped = Entity::new(0x10, 0x20);
        let cases = [
            (LookWearError::NoTaskToken, "k9: look: no task token"),
            (LookWearError::CallFailed { fault: 0, task: 0 }, "k9: look: call failed fault=0 task=0x0"),
            (
                LookWearError::CallFailed { fault: 0xC000_0005, task: 0x2C08_48EB_0000 },
                "k9: look: call failed fault=3221225477 task=0x2C0848EB0000",
            ),
            (LookWearError::PinFailed, "k9: look: pin failed"),
        ];
        for (err, want) in cases {
            let mut swap = LookSwap::default();
            let mut host = LookFake { request: Some(Err(err)), ..LookFake::default() };
            assert!(!swap.wear(&mut host, ped, 0x2C0848EB), "{want}");
            assert!(!swap.busy());
            let lines = LOG_LINES.lock().unwrap_or_else(|e| e.into_inner()).clone();
            assert!(lines.iter().any(|l| l == want), "{want}: {lines:?}");
        }
    }

    #[test]
    fn look_swap_waits_then_applies_and_releases() {
        let ped = Entity::new(0x10, 0x20);
        let req = (0xA1, 0x1B00);
        let mut swap = LookSwap::default();
        let mut host = LookFake {
            request: Some(Ok(req)),
            exists: true,
            equipped: 0x3F4D_392B,
            apply: true,
            ..LookFake::default()
        };
        assert!(swap.wear(&mut host, ped, 0x2C0848EB));
        host.calls.clear();

        // still loading: busy, nothing applied
        swap.tick(&mut host);
        assert!(swap.busy());
        assert_eq!(host.calls, vec!["poll(A1,1B00)"]);

        // loaded: put on, released, logged, then unpinned
        host.poll = Some(LookOutfitPoll::Ready(0x2C0848EB, 0x12));
        host.calls.clear();
        swap.tick(&mut host);
        assert!(!swap.busy());
        assert_eq!(
            host.calls,
            vec![
                "poll(A1,1B00)",
                "exists(10)",
                "apply(10,2C0848EB,12)",
                "release(2C0848EB,12)",
                "exists(10)",
                "equipped(10)",
                "unpin(A1,1B00)",
            ]
        );
        let lines = LOG_LINES.lock().unwrap_or_else(|e| e.into_inner()).clone();
        assert!(
            lines
                .iter()
                .any(|l| l == "k9: look: 2C0848EB put on after 2 frames, wears 3F4D392B now"),
            "{lines:?}"
        );

        // idle ticks do nothing
        host.calls.clear();
        swap.tick(&mut host);
        assert!(host.calls.is_empty());
    }

    #[test]
    fn look_swap_refused_outfit_only_unpins() {
        let ped = Entity::new(0x10, 0x20);
        let mut swap = LookSwap::default();
        let mut host = LookFake {
            request: Some(Ok((0xA1, 0x1B00))),
            poll: Some(LookOutfitPoll::Refused),
            exists: true,
            equipped: 0x3F4D_392B,
            apply: true,
            ..LookFake::default()
        };
        assert!(swap.wear(&mut host, ped, 0x2C0848EB));
        host.calls.clear();
        swap.tick(&mut host);
        assert!(!swap.busy());
        assert_eq!(
            host.calls,
            vec!["poll(A1,1B00)", "exists(10)", "equipped(10)", "unpin(A1,1B00)"]
        );
        let lines = LOG_LINES.lock().unwrap_or_else(|e| e.into_inner()).clone();
        assert!(
            lines
                .iter()
                .any(|l| l == "k9: look: 2C0848EB was refused after 1 frames, wears 3F4D392B now"),
            "{lines:?}"
        );
    }

    #[test]
    fn look_swap_ped_gone_or_apply_failed_still_releases() {
        let ped = Entity::new(0x10, 0x20);
        let req = (0xA1, 0x1B00);
        let ready = LookOutfitPoll::Ready(0x2C0848EB, 0x12);
        let mut host = LookFake {
            request: Some(Ok(req)),
            poll: Some(ready),
            exists: false,
            apply: true,
            ..LookFake::default()
        };
        let mut swap = LookSwap::default();
        assert!(swap.wear(&mut host, ped, 0x2C0848EB));
        host.calls.clear();
        swap.tick(&mut host);
        assert!(!swap.busy());
        assert_eq!(
            host.calls,
            vec![
                "poll(A1,1B00)",
                "exists(10)",
                "release(2C0848EB,12)",
                "exists(10)",
                "unpin(A1,1B00)",
            ]
        );

        let mut host = LookFake {
            request: Some(Ok(req)),
            poll: Some(ready),
            exists: true,
            equipped: 0x3F4D_392B,
            apply: false,
            ..LookFake::default()
        };
        assert!(swap.wear(&mut host, ped, 0x2C0848EB));
        host.calls.clear();
        swap.tick(&mut host);
        assert!(!swap.busy());
        assert_eq!(
            host.calls,
            vec![
                "poll(A1,1B00)",
                "exists(10)",
                "apply(10,2C0848EB,12)",
                "release(2C0848EB,12)",
                "exists(10)",
                "equipped(10)",
                "unpin(A1,1B00)",
            ]
        );
        let lines = LOG_LINES.lock().unwrap_or_else(|e| e.into_inner()).clone();
        assert!(
            lines
                .iter()
                .any(|l| l == "k9: look: 2C0848EB not put on after 1 frames, wears 3F4D392B now"),
            "{lines:?}"
        );
    }

    #[test]
    fn look_swap_gives_up_after_the_wait() {
        let ped = Entity::new(0x10, 0x20);
        let mut swap = LookSwap::default();
        let mut host = LookFake {
            request: Some(Ok((0xA1, 0x1B00))),
            exists: true,
            equipped: 0x3F4D_392B,
            ..LookFake::default()
        };
        assert!(swap.wear(&mut host, ped, 0x2C0848EB));
        host.calls.clear();
        for _ in 0..K_LOOK_WAIT_FRAMES {
            swap.tick(&mut host);
        }
        assert!(swap.busy());
        swap.tick(&mut host);
        assert!(!swap.busy());
        // Only the task polls ran: nothing was applied or released; the done log reads the ped
        // and the task is unpinned.
        let polls = host.calls.iter().filter(|c| c.starts_with("poll(")).count();
        assert_eq!(polls, K_LOOK_WAIT_FRAMES as usize + 1);
        let rest: Vec<&str> = host
            .calls
            .iter()
            .filter(|c| !c.starts_with("poll("))
            .map(String::as_str)
            .collect();
        assert_eq!(rest, vec!["exists(10)", "equipped(10)", "unpin(A1,1B00)"]);
        let lines = LOG_LINES.lock().unwrap_or_else(|e| e.into_inner()).clone();
        assert!(
            lines
                .iter()
                .any(|l| l == "k9: look: 2C0848EB did not load after 601 frames, wears 3F4D392B now"),
            "{lines:?}"
        );
    }

    #[derive(Default)]
    struct MapMem {
        bytes: std::collections::BTreeMap<u64, u8>,
    }

    impl MapMem {
        fn put_u32(&mut self, addr: u64, v: u32) {
            for (i, b) in v.to_le_bytes().iter().enumerate() {
                self.bytes.insert(addr + i as u64, *b);
            }
        }
        fn put_u64(&mut self, addr: u64, v: u64) {
            for (i, b) in v.to_le_bytes().iter().enumerate() {
                self.bytes.insert(addr + i as u64, *b);
            }
        }
    }

    impl LookMemory for MapMem {
        fn rd32(&mut self, addr: u64) -> Option<u32> {
            let mut out = [0u8; 4];
            for (i, slot) in out.iter_mut().enumerate() {
                *slot = *self.bytes.get(&(addr + i as u64))?;
            }
            Some(u32::from_le_bytes(out))
        }
        fn rd64(&mut self, addr: u64) -> Option<u64> {
            let mut out = [0u8; 8];
            for (i, slot) in out.iter_mut().enumerate() {
                *slot = *self.bytes.get(&(addr + i as u64))?;
            }
            Some(u64::from_le_bytes(out))
        }
    }

    #[test]
    fn look_task_decode_reads_status_and_outfit_cells() {
        let mut q = [0u64; 8];
        assert_eq!(decode_look_task(&q), LookOutfitPoll::Pending);
        q[2] = 4 << 16;
        assert_eq!(decode_look_task(&q), LookOutfitPoll::Pending);
        q[2] = (5 << 16) | 0xFF00;
        q[5] = 0x2C08_48EB;
        q[6] = 0x1122_3344_0000_0012;
        assert_eq!(
            decode_look_task(&q),
            LookOutfitPoll::Ready(0x2C08_48EB, 0x12)
        );
        // an error word refuses the outfit
        q[4] = 1;
        assert_eq!(decode_look_task(&q), LookOutfitPoll::Refused);
        q[4] = 0;
        // a zero low half of q[5] holds no outfit id
        q[5] = 0x1_0000_0000;
        assert_eq!(decode_look_task(&q), LookOutfitPoll::Refused);
    }

    #[test]
    fn resolve_strong_handle_walks_the_tls_heap_table() {
        let mut mem = MapMem::default();
        let block = 0x10_0000;
        let ctx = 0x20_0000;
        let slots = 0x30_0000;
        mem.put_u64(block + 0x1470, ctx);
        mem.put_u64(ctx + 0x1610, slots);
        mem.put_u32(ctx + 0x161C, 16);
        let handle = 0x8001_A2B3u32;
        let slot = ((handle >> 4) & 0xFF_FFFF) as u64;
        mem.put_u64(slots + slot * 16, 0xAB00_0000_1234_5678);
        assert_eq!(
            resolve_look_strong_handle(&mut mem, block, handle),
            0x1234_5678
        );

        // missing block/context/slots/stride or an absurd stride resolve to 0
        assert_eq!(resolve_look_strong_handle(&mut mem, 0, handle), 0);
        assert_eq!(resolve_look_strong_handle(&mut mem, block, 0), 0);
        assert_eq!(resolve_look_strong_handle(&mut mem, 0x9999_0000, handle), 0);
        mem.put_u32(ctx + 0x161C, 0);
        assert_eq!(resolve_look_strong_handle(&mut mem, block, handle), 0);
        mem.put_u32(ctx + 0x161C, 0x2000);
        assert_eq!(resolve_look_strong_handle(&mut mem, block, handle), 0);
        mem.put_u32(ctx + 0x161C, 16);
        mem.put_u64(ctx + 0x1610, 0);
        assert_eq!(resolve_look_strong_handle(&mut mem, block, handle), 0);
    }

    #[test]
    fn scan_task_token_walks_module_ranges() {
        let mut mem = MapMem::default();
        let prog = 0x10_0000;
        let tab = 0x20_0000;
        mem.put_u32(prog + 0x144, 2);
        mem.put_u64(prog + 0x148, tab);
        // entry 0: empty range, skipped
        mem.put_u64(tab, 0x30_0000);
        mem.put_u32(tab + 16, 5);
        mem.put_u32(tab + 20, 5);
        // entry 1: module 0x40_0000, records at 0x50_0000, range 10..=12
        let e = tab + 24;
        let recs = 0x50_0000u64;
        mem.put_u64(e, 0x40_0000);
        mem.put_u32(e + 16, 10);
        mem.put_u32(e + 20, 13);
        mem.put_u64(0x40_0000 + 0x30, recs);
        mem.put_u64(recs + 0 * 136 + 0x10, 0x1111);
        mem.put_u64(recs + 1 * 136 + 0x10, 0x2222);
        mem.put_u64(recs + 2 * 136 + 0x10, K_OUTFIT_TASK);
        assert_eq!(
            scan_look_task_token(&mut mem, prog, K_OUTFIT_TASK),
            Some(12)
        );
        assert_eq!(scan_look_task_token(&mut mem, prog, 0x2222), Some(11));
        assert_eq!(scan_look_task_token(&mut mem, prog, 0x3333), None);

        // a program with no table, too many modules, or a missing program
        assert_eq!(scan_look_task_token(&mut mem, 0, K_OUTFIT_TASK), None);
        mem.put_u32(prog + 0x144, 0);
        assert_eq!(scan_look_task_token(&mut mem, prog, K_OUTFIT_TASK), None);
        mem.put_u32(prog + 0x144, 65);
        assert_eq!(scan_look_task_token(&mut mem, prog, K_OUTFIT_TASK), None);

        // an unreadable record breaks that module's scan, a later module still matches
        mem.put_u32(prog + 0x144, 2);
        mem.bytes.retain(|a, _| !(*a >= recs && *a < recs + 3 * 136));
        let e0 = tab;
        mem.put_u64(0x30_0000 + 0x30, 0x60_0000);
        mem.put_u32(e0 + 16, 100);
        mem.put_u32(e0 + 20, 101);
        mem.put_u64(0x60_0000 + 0x10, K_OUTFIT_TASK);
        assert_eq!(scan_look_task_token(&mut mem, prog, K_OUTFIT_TASK), Some(100));

        // ranges over the sanity cap are skipped
        mem.put_u32(e0 + 20, 100 + K_MAX_TASK_RECORDS + 1);
        assert_eq!(scan_look_task_token(&mut mem, prog, K_OUTFIT_TASK), None);
    }

    #[test]
    fn log_dir_roundtrip() {
        log_init(Path::new("C:/tmp/k9-a"));
        assert_eq!(dll_directory(), PathBuf::from("C:/tmp/k9-a"));
        log_init(Path::new("C:/tmp/k9-b"));
        assert_eq!(dll_directory(), PathBuf::from("C:/tmp/k9-b"));
    }

    // ---------------------------------------------------------------- invoker shim

    #[derive(Default)]
    struct TestHook {
        init: Vec<u64>,
        pushed: Vec<u64>,
        calls: usize,
        exists: bool,
        ret: Option<NativeRet>,
    }

    impl TestHook {
        fn ok(ret: NativeRet) -> Self {
            Self {
                exists: true,
                ret: Some(ret),
                ..Self::default()
            }
        }
    }

    impl ViceHook for TestHook {
        fn native_init(&mut self, id: u64) {
            self.init.push(id);
        }
        fn native_push64(&mut self, cell: u64) {
            self.pushed.push(cell);
        }
        fn native_call(&mut self) -> Option<NativeRet> {
            self.calls += 1;
            self.ret
        }
        fn native_exists(&mut self, _id: u64) -> bool {
            self.exists
        }
    }

    #[test]
    fn invoker_state_and_call_semantics() {
        let mut inv = Invoker::new(TestHook::ok([0xAA, 0xBB]));
        assert_eq!(inv.native_id(), 0);
        assert_eq!(inv.last_fault(), K_NATIVE_SKIPPED);
        assert_eq!(K_NATIVE_SKIPPED, 0xFFFF_FFFF);
        assert!(inv.hook().exists);

        NativeHost::native_init(&mut inv, 0x1234);
        assert_eq!(inv.native_id(), 0x1234);
        assert_eq!(inv.hook().init, vec![0x1234]);
        NativeHost::native_push64(&mut inv, 7);
        NativeHost::native_push64(&mut inv, 8);
        assert_eq!(inv.hook().pushed, vec![7, 8]);

        // Existing native with a result: both cells copied, fault cleared.
        assert_eq!(NativeHost::native_call(&mut inv), [0xAA, 0xBB]);
        assert_eq!(inv.last_fault(), 0);
        assert_eq!(inv.hook().calls, 1);

        // Existing native with a null raw result: zeros, still fault 0.
        inv.hook_mut().ret = None;
        assert_eq!(NativeHost::native_call(&mut inv), [0, 0]);
        assert_eq!(inv.last_fault(), 0);
        assert_eq!(inv.hook().calls, 2);

        // Missing native: skipped with K_NATIVE_SKIPPED and the hook is not called.
        inv.hook_mut().exists = false;
        inv.hook_mut().ret = Some([9, 9]);
        assert!(!NativeHost::native_exists(&mut inv, 0x1234));
        assert_eq!(NativeHost::native_call(&mut inv), [0, 0]);
        assert_eq!(inv.last_fault(), K_NATIVE_SKIPPED);
        assert_eq!(inv.hook().calls, 2);
        assert_eq!(NativeHost::native_last_fault(&mut inv), K_NATIVE_SKIPPED);

        inv.hook_mut().exists = true;
        assert!(NativeHost::native_exists(&mut inv, 0x1234));
        assert_eq!(NativeHost::native_call(&mut inv), [9, 9]);
        assert_eq!(inv.last_fault(), 0);
        assert_eq!(inv.hook().calls, 3);
    }

    #[test]
    fn invoker_drives_natives_wrappers() {
        let mut inv = Invoker::new(TestHook::ok([0x55, 0x66]));
        let ped = crate::natives::player_ped(&mut inv);
        assert_eq!(ped, Entity::new(0x55, 0x66));
        assert_eq!(inv.hook().init, vec![crate::natives::PLAYER_PED_ID]);
        assert!(inv.hook().pushed.is_empty());
        assert_eq!(inv.last_fault(), 0);

        // A bigger call records every pushed cell in order.
        let mut inv = Invoker::new(TestHook::ok([1, 0]));
        assert!(crate::natives::does_exist(&mut inv, Entity::new(0x11, 0x22)));
        assert_eq!(inv.hook().init, vec![crate::natives::DOES_ENTITY_EXIST]);
        assert_eq!(inv.hook().pushed, vec![0x11, 0x22]);

        // Missing native: the wrapper sees the zeroed result and the fault latches.
        let mut inv = Invoker::new(TestHook {
            exists: false,
            ret: Some([1, 0]),
            ..TestHook::default()
        });
        assert!(!crate::natives::is_model_valid(&mut inv, 0xABC));
        assert_eq!(inv.last_fault(), K_NATIVE_SKIPPED);
        assert_eq!(inv.hook().calls, 0);
        assert_eq!(inv.hook().init, vec![crate::natives::IS_MODEL_VALID]);
        assert_eq!(inv.hook().pushed, vec![0xABC]);

        // Out-pointer hooks keep their safe defaults through the invoker.
        let mut inv = Invoker::new(TestHook::ok([1, 0]));
        assert_eq!(crate::natives::get_ground_z(&mut inv, v3(0.0, 0.0, 0.0)), None);
        assert_eq!(crate::natives::free_aim_target(&mut inv, 0), None);
        assert_eq!(crate::natives::screen_pos(&mut inv, v3(0.0, 0.0, 0.0)), None);
    }

    #[test]
    fn invoker_stubs_and_native_context() {
        assert!(invoker_start(&Config::default()));
        let mut args = [1u64, 2, 3];
        let mut ret = [0u64; 2];
        let mut ctx = NativeContext {
            args: args.as_mut_ptr(),
            ret: ret.as_mut_ptr(),
            argc: 3,
            retc: 2,
        };
        assert_eq!(ctx.argc, 3);
        assert_eq!(ctx.retc, 2);
        assert!(!ctx.args.is_null());
        assert!(!ctx.ret.is_null());
        fn handler(_c: &mut NativeContext) {}
        let h: NativeHandler = handler;
        h(&mut ctx);
        assert!(handler_of(0x1234).is_none());
        assert_eq!(script_program(), 0);
        assert!(game_base().is_null());
        assert!(game_tls_block().is_null());

        // natives exists helper delegates to the host's native_exists.
        let mut inv = Invoker::new(TestHook {
            exists: true,
            ..TestHook::default()
        });
        assert!(native_exists(&mut inv, 0x42));
        inv.hook_mut().exists = false;
        assert!(!native_exists(&mut inv, 0x42));

        // Re-exported push/ret helpers behave like the natives ones.
        let mut cells = Vec::new();
        push_vec3(&mut cells, v3(1.0, 2.0, 3.0));
        assert_eq!(cells.len(), 2);
        assert!(ret_bool([1, 0]));
    }

    #[test]
    fn toast_hidden_while_hud_hidden() {
        let mut ov = Overlay::new();
        let mut host = PHost::new();
        host.now = 1000;
        overlay_toast(&mut ov, &mut host, "Loaded", 2800);
        ov.visibility = 2;
        overlay_paint(&mut ov, &mut host, 2560.0, 1440.0);
        assert!(host.rects.is_empty());
        assert!(host.texts.is_empty());
        // back in play: the toast paints again
        ov.visibility = 0;
        overlay_paint(&mut ov, &mut host, 2560.0, 1440.0);
        assert!(!host.rects.is_empty());
        assert!(host.texts.iter().any(|t| t.s == "Loaded"));
    }
}
