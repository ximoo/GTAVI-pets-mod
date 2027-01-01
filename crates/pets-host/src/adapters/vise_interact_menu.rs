//! VISE host adapter for the dual-protagonist floating context interaction menu.
//!
//! Renders the nested pet avatar and option rows through `vise_draw_api_v1` inside
//! `register_hud` (no native calls on the overlay thread). Dual-protagonist detection, screen
//! projection anchoring and the optional native context probe run on the script tick using
//! named `pets_abi::natives` symbols only.

use super::*;

use std::ffi::c_void;
use std::sync::atomic::{AtomicU64, Ordering};

use pets_abi::{vise_draw_api_v1, vise_status_t, VISE_OK, natives as abi_natives};
use pets_core::api::legacy::i18n::{tr, Language};
use pets_core::api::legacy::interact_menu as im;
use pets_core::api::legacy::menu::{Anchor, InteractionMenuState, PartnerCharacter};
use pets_core::api::legacy::natives::{push_bool, push_i32, push_ptr, push_vec3, ret_vec3};
use pets_core::api::ui_layout;
use pets_native::NativeResult;
use crate::{draw, has_cap, log_line, vise_native, vise_native_bool, vise_native_status, CAP_NATIVES};

static VIEWPORT: AtomicU64 = AtomicU64::new(0);

/// Store the HUD viewport size reported by `register_hud` for screen-projection normalization.
pub fn set_viewport(w: f32, h: f32) {
    let bits = ((w.to_bits() as u64) << 32) | (h.to_bits() as u64);
    VIEWPORT.store(bits, Ordering::Release);
}

pub fn viewport() -> (f32, f32) {
    let bits = VIEWPORT.load(Ordering::Acquire);
    if bits == 0 {
        return (0.0, 0.0);
    }
    (
        f32::from_bits((bits >> 32) as u32),
        f32::from_bits(bits as u32),
    )
}

/// Normalize a pixel screen projection into `0..1`; fall back to the declarative anchor
/// when the projection is unavailable or outside the viewport.
pub fn anchor_from_screen(sx: f32, sy: f32, vw: f32, vh: f32, fallback: Anchor) -> Anchor {
    if !(vw > 0.0 && vh > 0.0 && sx.is_finite() && sy.is_finite()) {
        return fallback;
    }
    let x = sx / vw;
    let y = sy / vh;
    if !(0.0..=1.0).contains(&x) || !(0.0..=1.0).contains(&y) {
        return fallback;
    }
    Anchor { x, y, visible: true }
}

/// Snapshot of the other protagonist obtained from named dual-protagonist natives.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PartnerProbe {
    pub partner_present: bool,
    pub partner_character: PartnerCharacter,
    pub anchor: Anchor,
    pub ped_a: u64,
    pub ped_b: u64,
}

impl Default for PartnerProbe {
    fn default() -> Self {
        Self {
            partner_present: false,
            partner_character: PartnerCharacter::None,
            anchor: Anchor::default(),
            ped_a: 0,
            ped_b: 0,
        }
    }
}

/// Deterministic single-protagonist fallback anchor from the declarative layout.
fn fallback_anchor(l: &im::InteractMenuLayout) -> Anchor {
    Anchor {
        x: l.panel.default_anchor_x,
        y: l.panel.default_anchor_y,
        visible: false,
    }
}

/// Native call signatures injected so tests can prove the `native_probe=false` gate issues
/// zero native calls without touching VISE.
type NativeInvoke = fn(u64, &[u64]) -> NativeResult;
type NativeBoolInvoke = fn(u64, &[u64]) -> bool;

/// Low-cost presence check (two natives) used while the panel is closed and auto-open is armed.
/// With `interact_menu.native_probe=false` (the default) this performs zero native calls and
/// returns the single-protagonist fallback snapshot.
pub fn probe_partner_presence() -> PartnerProbe {
    probe_partner_presence_with(
        im::layout(),
        has_cap(CAP_NATIVES),
        vise_native,
        vise_native_bool,
    )
}

fn probe_partner_presence_with(
    l: &im::InteractMenuLayout,
    native_cap: bool,
    invoke: NativeInvoke,
    invoke_bool: NativeBoolInvoke,
) -> PartnerProbe {
    let probe = PartnerProbe { anchor: fallback_anchor(l), ..Default::default() };
    // Dual-protagonist native parameter grids are uncalibrated on real hardware; the
    // declarative switch keeps every partner native off unless explicitly enabled.
    if !l.native_probe {
        return probe;
    }
    if !native_cap {
        return probe;
    }
    let mut probe = probe;
    let mut cells = Vec::new();
    push_i32(&mut cells, 0);
    let partner = invoke(abi_natives::PLAYER::_GET_PARTNER_PED, &cells);
    probe.ped_a = partner.u64(0);
    probe.ped_b = partner.u64(1);
    if (probe.ped_a | probe.ped_b) == 0 {
        return probe;
    }
    let on_screen = [probe.ped_a, probe.ped_b];
    probe.partner_present =
        invoke_bool(abi_natives::ENTITY::IS_ENTITY_ON_SCREEN, &on_screen);
    probe
}

/// Query the other protagonist and its screen projection on the script thread.
/// With `interact_menu.native_probe=false` (the default) this performs zero native calls and
/// returns `PartnerProbe::default()` with the declarative fallback anchor so the pet panel
/// still opens as a single-protagonist floating panel.
pub fn probe_partner(species: &str) -> PartnerProbe {
    probe_partner_with(
        im::layout(),
        species,
        has_cap(CAP_NATIVES),
        vise_native,
        vise_native_bool,
    )
}

fn probe_partner_with(
    l: &im::InteractMenuLayout,
    species: &str,
    native_cap: bool,
    invoke: NativeInvoke,
    invoke_bool: NativeBoolInvoke,
) -> PartnerProbe {
    let fallback = fallback_anchor(l);
    if !l.native_probe {
        return PartnerProbe { anchor: fallback, ..Default::default() };
    }
    let mut probe = probe_partner_presence_with(l, native_cap, invoke, invoke_bool);
    probe.anchor = fallback;
    if !probe.partner_present {
        return probe;
    }
    // The block below is the original opt-in dual-protagonist probe. It stays behind
    // `native_probe` (true) and awaits T10/T13 real-hardware calibration of the native
    // argument grids; it must never be enabled by default.
    let ped_a = probe.ped_a;
    let ped_b = probe.ped_b;
    let mut hash_cells = Vec::new();
    push_i32(&mut hash_cells, 0);
    let hash = invoke(abi_natives::PLAYER::_GET_PARTNER_PLAYER_CHARACTER_HASH, &hash_cells).u32(0);
    let character = im::partner_from_hash(l, hash);
    // Dual-protagonist switch being active is an additional signal, never a requirement:
    // a partner ped on screen is enough to anchor the nested context panel.
    let _ = invoke_bool(abi_natives::PLAYER::_IS_SWITCH_PARTNER_ACTIVE, &[]);

    // World-to-screen projection parameter grid and out-pointer alignment are not yet
    // calibrated on real hardware. Keep the deterministic fallback anchor instead of
    // calling `GET_ENTITY_COORDS` / `GET_SCREEN_COORD_FROM_WORLD_COORD` with guessed cells.
    let _ = (ped_a, ped_b);
    let _ = species;
    probe.partner_character = character;
    probe.anchor = Anchor { visible: true, ..fallback };
    probe
}

type NativeStatusInvoke = fn(u64, &[u64]) -> (vise_status_t, NativeResult);

/// Both natives are void (`ret: null`): VISE_OK only proves the call was submitted, never
/// that the native floating menu accepted the custom context. Report `accepted=0` honestly.
fn native_context_log_submitted(hash: u64, submitted: bool) -> String {
    let line = format!(
        "interact_menu: native_context add={hash:#018X} submitted={} accepted=0",
        u8::from(submitted)
    );
    log_line(&line);
    line
}

/// Submit the declarative context chain with both protagonist entities in the authoritative
/// 3-cell entity+int argument grid of `_SET_ENTITY_INTERACTION_CONTEXT`.
fn native_context_submit(
    probe_enabled: bool,
    ped_a: u64,
    ped_b: u64,
    hash: u64,
    invoke: NativeStatusInvoke,
) -> (bool, String) {
    if !probe_enabled || (ped_a | ped_b) == 0 {
        return (false, String::new());
    }
    let added = invoke(abi_natives::PLAYER::_ADD_INTERACTION_CONTEXT, &[0, hash]).0 == VISE_OK;
    let bound = added
        && invoke(
            abi_natives::ENTITY::_SET_ENTITY_INTERACTION_CONTEXT,
            &[ped_a, ped_b, hash],
        ).0 == VISE_OK;
    (bound, native_context_log_submitted(hash, bound))
}

/// Optional native interaction-context injection experiment: try adding a custom context
/// floating menu. Never enabled by default and never claimed as native integration before
/// real-machine acceptance.
pub fn native_context_probe(ped_a: u64, ped_b: u64) -> bool {
    let l = im::layout();
    if !l.native_context_probe || !has_cap(CAP_NATIVES) || (ped_a | ped_b) == 0 {
        return false;
    }
    native_context_submit(
        true,
        ped_a,
        ped_b,
        l.native_context_key as u64,
        vise_native_status,
    ).0
}

/// Render the compact floating context panel and nested pet rows.
/// Returns `true` when a non-blank avatar was drawn.
#[allow(clippy::too_many_arguments)]
pub fn draw_panel(
    api: &vise_draw_api_v1,
    state: &InteractionMenuState,
    cursor: usize,
    lang: Language,
    species: &str,
    bond_level: u8,
    avatar_rgba: &[u8],
    avatar_ok: bool,
) -> bool {
    let l = im::layout();
    let c = &ui_layout().colors;
    let p = &l.panel;
    let panel = im::panel_rect(l, state.anchor, state.partner_present);
    let border = l.avatar.border;

    // Panel frame and translucent background.
    draw::rect(panel.x, panel.y, panel.w, panel.h, c.pink);
    draw::rect(
        panel.x + border,
        panel.y + border,
        panel.w - border * 2.0,
        panel.h - border * 2.0,
        c.bg,
    );

    // Other protagonist header (omitted entirely in single-protagonist play).
    if let Some(header) = im::partner_header_rect(l, panel, state.partner_present) {
        draw::rect(header.x + border, header.y + border, header.w - border * 2.0, header.h, c.card);
        draw::rect(header.x + border, header.bottom() - border, header.w - border * 2.0, border, c.pink);
        draw::text(
            &im::partner_label(l, lang, state.partner_character),
            header.x + p.row_pad_x,
            header.y + (header.h - p.title_font) / 2.0,
            p.title_font,
            c.text,
            0,
            0,
        );
    }

    // Nested pet header: avatar badge + free-form name + bond level.
    let pet = im::pet_header_rect(l, panel, state.partner_present);
    let badge = im::avatar_rect(l, panel, state.partner_present);
    let canvas_drawn = avatar_ok && draw::avatar_canvas(api, avatar_rgba, badge.x, badge.y, badge.w, badge.h);
    let mut avatar_drawn = canvas_drawn;
    if !canvas_drawn {
        let shapes = im::emblem_shapes(l, badge, species);
        let fur = im::fur_color(l, species);
        let pack = |c: [u8; 4]| {
            u32::from(c[0]) << 24 | u32::from(c[1]) << 16 | u32::from(c[2]) << 8 | u32::from(c[3])
        };
        let rim = pack(im::unpack_rgba(l.avatar.rim));
        let bg = pack(im::unpack_rgba(l.avatar.bg));
        let eye = pack(im::unpack_rgba(l.avatar.eye));
        let muzzle = pack(im::unpack_rgba(l.avatar.muzzle));
        let fur_c = pack(fur);
        for (i, shape) in shapes.iter().enumerate() {
            let color = match i {
                0 => bg,
                1 => rim,
                2..=3 => fur_c,
                6 => muzzle,
                _ => eye,
            };
            match shape {
                im::EmblemShape::Rect(r) => draw::rect(r.x, r.y, r.w, r.h, color),
                im::EmblemShape::Poly(xy) => draw::poly(xy, color),
            }
            avatar_drawn = true;
        }
    }

    let text_x = badge.right() + p.row_pad_x;
    let text_y = pet.y + border * 2.0;
    if let Some(avatar) = &state.pet_avatar {
        draw::text(&avatar.name, text_x, text_y, p.title_font, c.text, 0, 0);
    }
    draw::text(
        &im::pet_status_label(l, lang, bond_level),
        text_x,
        text_y + p.title_font + border,
        p.hint_font,
        c.dim,
        0,
        0,
    );

    // Nested interaction options; no partner row when alone, no blank placeholders.
    for (index, row) in state.pet_rows.iter().enumerate() {
        let Some(rect) = im::option_row_rect(l, panel, state.partner_present, index) else { break };
        let focused = index == cursor;
        if focused {
            draw::rect(rect.x, rect.y, rect.w, rect.h, c.selection);
            draw::rect(rect.x, rect.y, p.focus_bar_w, rect.h, c.cyan);
        }
        draw::text(
            &im::row_label(l, lang, row),
            rect.x + p.row_pad_x,
            rect.y + (rect.h - p.font) / 2.0,
            p.font,
            if focused { c.cyan } else { c.text },
            0,
            0,
        );
    }

    // The hint sits inside the bottom margin so it never overlaps the last option row.
    draw::text(
        tr(lang, &l.hint_key),
        panel.x + p.row_pad_x,
        panel.bottom() - p.hint_font,
        p.hint_font,
        c.dim,
        0,
        0,
    );
    avatar_drawn
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    thread_local! {
        static CALLS: RefCell<Vec<(u64, Vec<u64>)>> = const { RefCell::new(Vec::new()) };
        static NATIVE_CALLS: RefCell<Vec<u64>> = const { RefCell::new(Vec::new()) };
    }

    fn recording_native(id: u64, _args: &[u64]) -> NativeResult {
        NATIVE_CALLS.with(|c| c.borrow_mut().push(id));
        NativeResult::default()
    }

    fn recording_bool(id: u64, _args: &[u64]) -> bool {
        NATIVE_CALLS.with(|c| c.borrow_mut().push(id));
        false
    }

    fn enabled_layout() -> im::InteractMenuLayout {
        let json = pets_core::api::legacy::config::EMBEDDED_UI_LAYOUT_JSON
            .replacen("\"native_probe\": false", "\"native_probe\": true", 1);
        im::InteractMenuLayout::parse(&json).expect("native_probe=true fixture must parse")
    }

    fn void_ok_stub(id: u64, args: &[u64]) -> (vise_status_t, NativeResult) {
        CALLS.with(|c| c.borrow_mut().push((id, args.to_vec())));
        (VISE_OK, NativeResult::default())
    }

    #[test]
    fn native_context_submit_passes_both_entities_in_three_cell_grid() {
        CALLS.with(|c| c.borrow_mut().clear());
        let (bound, line) = native_context_submit(true, 0x1111, 0x2222, 0x77, void_ok_stub);
        assert!(bound);
        assert_eq!(CALLS.with(|c| c.borrow().clone()), vec![
            (abi_natives::PLAYER::_ADD_INTERACTION_CONTEXT, vec![0, 0x77]),
            (abi_natives::ENTITY::_SET_ENTITY_INTERACTION_CONTEXT, vec![0x1111, 0x2222, 0x77]),
        ]);
        let calls = CALLS.with(|c| c.borrow().clone());
        assert_eq!(calls[1].1.len(), 3, "entity(2) + int(1) authoritative argument grid");
        assert!(calls[1].1.contains(&0x1111));
        assert!(calls[1].1.contains(&0x2222));
        assert!(!line.contains("accepted=1"), "void native call submission is not acceptance");
        assert!(line.contains("submitted=1"));
    }

    #[test]
    fn native_context_submit_never_claims_acceptance_on_void_native() {
        CALLS.with(|c| c.borrow_mut().clear());
        let hash = im::layout().native_context_key as u64;
        let (_, line) = native_context_submit(true, 1, 2, hash, void_ok_stub);
        assert_eq!(line, format!(
            "interact_menu: native_context add={hash:#018X} submitted=1 accepted=0"
        ));
        assert!(!line.contains("accepted=1"));
    }

    #[test]
    fn native_context_submit_requires_both_entities() {
        CALLS.with(|c| c.borrow_mut().clear());
        assert_eq!(native_context_submit(true, 0, 0, 0x77, void_ok_stub), (false, String::new()));
        assert!(CALLS.with(|c| c.borrow().is_empty()));
    }

    #[test]
    fn hint_line_stays_clear_of_the_last_option_row() {
        let l = im::layout();
        let p = &l.panel;
        let panel = im::panel_rect(l, Anchor::default(), true);
        let rows = pets_core::api::legacy::menu::INTERACTION_PET_ROWS.len();
        let last = im::option_row_rect(l, panel, true, rows - 1).unwrap();
        let hint_y = panel.bottom() - p.hint_font;
        assert!(hint_y >= last.bottom(), "hint must not overlap the last row");
        assert!(hint_y + p.hint_font <= panel.bottom(), "hint must stay inside the panel");
    }

    #[test]
    fn native_probe_off_issues_zero_native_calls_and_returns_fallback() {
        let l = im::layout();
        assert!(!l.native_probe, "native_probe must default to false");
        NATIVE_CALLS.with(|c| c.borrow_mut().clear());
        let presence = probe_partner_presence_with(l, true, recording_native, recording_bool);
        let full = probe_partner_with(l, "dog", true, recording_native, recording_bool);
        assert!(
            NATIVE_CALLS.with(|c| c.borrow().is_empty()),
            "native_probe=false must not reach any partner native"
        );
        let fallback = Anchor {
            x: l.panel.default_anchor_x,
            y: l.panel.default_anchor_y,
            visible: false,
        };
        let expected = PartnerProbe { anchor: fallback, ..Default::default() };
        assert_eq!(presence, expected);
        assert_eq!(full, expected);
        assert!(!full.partner_present);
        assert_eq!(full.partner_character, PartnerCharacter::None);
        assert_eq!(full.ped_a | full.ped_b, 0);
    }

    #[test]
    fn native_probe_on_gate_still_reaches_the_invoke_path() {
        let l = enabled_layout();
        assert!(l.native_probe);
        NATIVE_CALLS.with(|c| c.borrow_mut().clear());
        let _ = probe_partner_presence_with(&l, true, recording_native, recording_bool);
        assert_eq!(
            NATIVE_CALLS.with(|c| c.borrow().clone()),
            vec![abi_natives::PLAYER::_GET_PARTNER_PED]
        );
        NATIVE_CALLS.with(|c| c.borrow_mut().clear());
        let probe = probe_partner_with(&l, "dog", true, recording_native, recording_bool);
        assert!(!probe.partner_present, "zero-ped stub ends the probe after the presence native");
        assert_eq!(
            NATIVE_CALLS.with(|c| c.borrow().clone()),
            vec![abi_natives::PLAYER::_GET_PARTNER_PED]
        );
    }

    #[test]
    fn public_probe_partner_defaults_to_single_protagonist_fallback_anchor() {
        let l = im::layout();
        let probe = probe_partner("dog");
        assert!(!probe.partner_present);
        assert_eq!(probe.partner_character, PartnerCharacter::None);
        assert_eq!(
            probe.anchor,
            Anchor { x: l.panel.default_anchor_x, y: l.panel.default_anchor_y, visible: false }
        );
        let presence = probe_partner_presence();
        assert!(!presence.partner_present);
        assert_eq!(presence.anchor, probe.anchor);
    }

    #[test]
    fn screen_projection_normalizes_and_falls_back() {
        let fallback = Anchor { x: 0.42, y: 0.33, visible: false };
        assert_eq!(anchor_from_screen(640.0, 360.0, 1280.0, 720.0, fallback), Anchor { x: 0.5, y: 0.5, visible: true });
        assert_eq!(anchor_from_screen(-10.0, 360.0, 1280.0, 720.0, fallback), fallback);
        assert_eq!(anchor_from_screen(640.0, 360.0, 0.0, 720.0, fallback), fallback);
    }

    #[test]
    fn viewport_round_trips_packed_f32_bits() {
        set_viewport(1920.0, 1080.0);
        assert_eq!(viewport(), (1920.0, 1080.0));
    }
}
