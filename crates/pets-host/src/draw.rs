//! VISE C ABI 1.10 HUD drawing bridge for `pets-core`.
//!
//! `pets-core` emits normalized coordinates (`0..1`) and packed `0xRRGGBBAA` colors through
//! `platform::Host::{draw_rect, draw_poly, draw_text_font}`. This module translates them into
//! pixel coordinates on VISE's `vise_draw_api_v1` (ABI 1.4, extended through ABI 1.10),
//! eliminating the old D3D11 + DirectComposition overlay window.
//!
//! The `vise_draw_api_v1` table is borrowed for the duration of a `register_hud` callback,
//! so it is stored in a thread-local slot only while that callback runs.

use std::cell::Cell;

use pets_abi::{
    vise_draw_api_v1, VISE_TEXT_ALIGN_CENTER, VISE_TEXT_ALIGN_LEFT, VISE_TEXT_ALIGN_RIGHT,
    VISE_TEXT_WEIGHT_BOLD, VISE_TEXT_WEIGHT_REGULAR, VISE_TEXT_WEIGHT_SEMIBOLD,
};

thread_local! {
    static API: Cell<*const vise_draw_api_v1> = const { Cell::new(std::ptr::null()) };
}

/// Runs `f` with the VISE draw table available to `pets-core`'s draw callbacks.
pub fn with_api<R>(api: &vise_draw_api_v1, f: impl FnOnce() -> R) -> R {
    struct Reset;
    impl Drop for Reset {
        fn drop(&mut self) {
            API.with(|c| c.set(std::ptr::null()));
        }
    }
    API.with(|c| c.set(api));
    let _reset = Reset;
    f()
}

fn unpack(rgba: u32) -> (f32, f32, f32, f32) {
    (
        ((rgba >> 24) & 0xFF) as f32 / 255.0,
        ((rgba >> 16) & 0xFF) as f32 / 255.0,
        ((rgba >> 8) & 0xFF) as f32 / 255.0,
        (rgba & 0xFF) as f32 / 255.0,
    )
}

fn align(a: i32) -> i32 {
    match a {
        1 => VISE_TEXT_ALIGN_CENTER,
        2 => VISE_TEXT_ALIGN_RIGHT,
        _ => VISE_TEXT_ALIGN_LEFT,
    }
}

fn weight(font: i32) -> i32 {
    // ViceHook font 0 = Segoe UI semibold, 1 = Impact, 2 = Bahnschrift bold.
    // VISE 1.10 exposes one default typeface with three weights (ABI 1.8).
    match font {
        0 => VISE_TEXT_WEIGHT_SEMIBOLD,
        1 | 2 => VISE_TEXT_WEIGHT_BOLD,
        _ => VISE_TEXT_WEIGHT_REGULAR,
    }
}

/// Draw a normalized rectangle (`0..1`) through VISE's `draw_rect` (with native rounding).
pub fn rect(x: f32, y: f32, w: f32, h: f32, rgba: u32) {
    API.with(|slot| {
        let ptr = slot.get();
        if ptr.is_null() {
            return;
        }
        let api = unsafe { &*ptr };
        let Some(draw) = api.draw_rect else { return };
        let (r, g, b, a) = unpack(rgba);
        // SAFETY: `api` is borrowed from the active `register_hud` callback; `api.ctx` is its
        // own context; all values are finite scalars.
        unsafe { draw(api.ctx, x * api.viewport_width, y * api.viewport_height,
                      w * api.viewport_width, h * api.viewport_height, r, g, b, a, 0.0) };
    });
}

/// Draw a normalized polygon (flat `[x0, y0, x1, y1, ...]` pairs) with a convex scanline fill.
///
/// `pets-core` uses `draw_poly` for rounded rectangles, circular gamepad keycaps and button
/// borders. VISE's HUD surface offers `draw_rect` with a `rounding` radius but no arbitrary
/// polygon primitive; scanline rectangles reproduce those shapes without changing K9's HUD.
pub fn poly(xy: &[f32], rgba: u32) {
    API.with(|slot| {
        let ptr = slot.get();
        if ptr.is_null() {
            return;
        }
        let api = unsafe { &*ptr };
        let Some(draw) = api.draw_rect else { return };
        if xy.len() < 6 {
            return;
        }
        let vw = api.viewport_width;
        let vh = api.viewport_height;
        let pts: Vec<(f32, f32)> = xy
            .chunks_exact(2)
            .map(|p| (p[0] * vw, p[1] * vh))
            .collect();
        let mut y_min = f32::INFINITY;
        let mut y_max = f32::NEG_INFINITY;
        for &(x, y) in &pts {
            if x.is_finite() && y.is_finite() {
                y_min = y_min.min(y);
                y_max = y_max.max(y);
            }
        }
        if !(y_min.is_finite() && y_max.is_finite() && y_max > y_min) {
            return;
        }
        let (r, g, b, a) = unpack(rgba);
        // Two-pixel scanlines are visually seamless for the 1–4 px strokes and filled keycaps
        // K9 draws, while keeping per-frame draw_rect calls bounded.
        let mut y = y_min + 0.5;
        let n = pts.len();
        while y < y_max {
            let mut xs = Vec::new();
            // Closed ring: the last vertex connects back to the first so no edge is missing.
            for i in 0..n {
                let (x0, y0) = pts[i];
                let (x1, y1) = pts[(i + 1) % n];
                if (y0 <= y && y1 > y) || (y1 <= y && y0 > y) {
                    let t = (y - y0) / (y1 - y0);
                    xs.push(x0 + t * (x1 - x0));
                }
            }
            xs.sort_by(|a, b| a.total_cmp(b));
            for pair in xs.chunks_exact(2) {
                let left = pair[0];
                let right = pair[1];
                if right > left {
                    // SAFETY: active HUD callback, finite scalars.
                    unsafe { draw(api.ctx, left, y, right - left, 2.0, r, g, b, a, 0.0) };
                }
            }
            y += 2.0;
        }
    });
}

/// Per-field size gate for the ABI 1.10 RGBA canvas helpers (no hardcoded table size).
pub fn has_canvas_api(api: &vise_draw_api_v1) -> bool {
    let size = api.size as usize;
    size >= std::mem::offset_of!(vise_draw_api_v1, destroy_canvas)
        + std::mem::size_of_val(&api.destroy_canvas)
}

/// Upload one RGBA badge into a transient canvas and draw it in normalized coordinates.
/// Returns `false` when the ABI helpers are missing or any call is rejected, so the caller
/// can render the vector emblem fallback instead of leaving a blank avatar slot.
pub fn avatar_canvas(api: &vise_draw_api_v1, rgba: &[u8], x: f32, y: f32, w: f32, h: f32) -> bool {
    if !has_canvas_api(api) {
        return false;
    }
    let (Some(create), Some(update), Some(draw), Some(destroy)) =
        (api.create_canvas, api.update_canvas, api.draw_canvas, api.destroy_canvas)
    else {
        return false;
    };
    let dim = ((rgba.len() / 4) as u32).isqrt();
    if dim == 0 || (dim as usize) * (dim as usize) * 4 != rgba.len() {
        return false;
    }
    // SAFETY: the draw table is borrowed from the active `register_hud` callback; the RGBA
    // buffer is caller-owned and lives through these synchronous calls.
    let id = unsafe { create(api.ctx, dim, dim) };
    if id == 0 {
        return false;
    }
    let uploaded = unsafe { update(api.ctx, id, rgba.as_ptr(), rgba.len(), dim * 4) } > 0;
    let drawn = uploaded
        && unsafe {
            draw(
                api.ctx,
                id,
                x * api.viewport_width,
                y * api.viewport_height,
                w * api.viewport_width,
                h * api.viewport_height,
                1.0,
                1.0,
                1.0,
                1.0,
            )
        } > 0;
    unsafe { destroy(api.ctx, id) };
    drawn
}

/// Draw normalized UTF-8 text through VISE ABI 1.8 `draw_text_px` (or ABI 1.4 `draw_text`).
pub fn text(utf8: &str, x: f32, y: f32, size_norm: f32, rgba: u32, align_vk: i32, font: i32) {
    if utf8.is_empty() {
        return;
    }
    API.with(|slot| {
        let ptr = slot.get();
        if ptr.is_null() {
            return;
        }
        let api = unsafe { &*ptr };
        let size_px = size_norm * api.viewport_height;
        if !(size_px > 0.0 && size_px.is_finite()) {
            return;
        }
        let (r, g, b, alpha) = unpack(rgba);
        let view = pets_abi::vise_str_view_t::from_str(utf8);
        let px = x * api.viewport_width;
        let py = y * api.viewport_height;
        let align_v = align(align_vk);
        if let (Some(draw_px), true) =
            (api.draw_text_px, api.size >= std::mem::size_of::<vise_draw_api_v1>() as u32)
        {
            // SAFETY: active HUD callback; `utf8` outlives the synchronous call.
            unsafe { draw_px(api.ctx, px, py, view, size_px, weight(font), r, g, b, alpha, align_v) };
        } else if let Some(draw_text) = api.draw_text {
            // SAFETY: active HUD callback; `utf8` outlives the synchronous call.
            unsafe { draw_text(api.ctx, px, py, view, size_px / 20.0, r, g, b, alpha, align_v) };
        }
    });
}
