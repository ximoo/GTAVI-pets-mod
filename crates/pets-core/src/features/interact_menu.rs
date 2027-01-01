//! Dual-protagonist floating context interaction menu: declarative layout, anchor avoidance,
//! partner identification and a procedural breed avatar badge.
//!
//! All geometry, colors, i18n keys and character identifiers come from `config/ui_layout.json`
//! and `i18n.rs`. The panel anchors near the other protagonist's screen projection and shifts
//! away from native floating/wheel regions so the game's own "give gun / give bag / let drive"
//! actions stay visible. The avatar is a real procedurally rendered breed emblem (RGBA canvas
//! or vector primitives) with zero new assets and zero VFS.

use std::sync::OnceLock;

use crate::config::EMBEDDED_UI_LAYOUT_JSON;
use crate::i18n::{tr, Language};
use crate::log;
use crate::menu::{Anchor, PartnerCharacter, PetAvatarSource, PetRow, INTERACTION_PET_ROWS};
use crate::ports_assets::{parse_hex_u32, Json};

/// Normalized rectangle (`0..1` of the HUD viewport).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Rect {
    pub fn right(self) -> f32 {
        self.x + self.w
    }

    pub fn bottom(self) -> f32 {
        self.y + self.h
    }

    pub fn intersects(self, other: Rect) -> bool {
        self.x < other.right()
            && other.x < self.right()
            && self.y < other.bottom()
            && other.y < self.bottom()
    }

    pub fn clamp_inside(self, margin: f32) -> Rect {
        let max_x = (1.0 - margin - self.w).max(margin);
        let max_y = (1.0 - margin - self.h).max(margin);
        Rect {
            x: self.x.clamp(margin, max_x),
            y: self.y.clamp(margin, max_y),
            ..self
        }
    }

    pub fn shifted(self, dx: f32, dy: f32) -> Rect {
        Rect { x: self.x + dx, y: self.y + dy, ..self }
    }
}

/// Declarative avatar section of `config/ui_layout.json`.
#[derive(Clone, Debug, PartialEq)]
pub struct AvatarLayout {
    pub canvas_px: usize,
    pub size: f32,
    pub border: f32,
    pub native_icon_file: String,
    pub rim: u32,
    pub bg: u32,
    pub dog: u32,
    pub cat: u32,
    pub alligator: u32,
    pub wildlife: u32,
    pub eye: u32,
    pub muzzle: u32,
}

/// Declarative panel geometry of `config/ui_layout.json`.
#[derive(Clone, Debug, PartialEq)]
pub struct PanelLayout {
    pub width: f32,
    pub partner_header_h: f32,
    pub pet_header_h: f32,
    pub row_h: f32,
    pub row_pad_x: f32,
    pub font: f32,
    pub title_font: f32,
    pub hint_font: f32,
    pub margin: f32,
    pub anchor_offset_x: f32,
    pub anchor_offset_y: f32,
    pub default_anchor_x: f32,
    pub default_anchor_y: f32,
    pub native_avoid: Rect,
    pub wheel_avoid: Rect,
    pub avoid_shift_x: f32,
    pub avoid_shift_y: f32,
    pub focus_bar_w: f32,
    pub ascii_min: u32,
    pub ascii_max: u32,
}

/// Full declarative interaction-menu manifest parsed from `config/ui_layout.json`.
#[derive(Clone, Debug, PartialEq)]
pub struct InteractMenuLayout {
    pub title_key: String,
    pub hint_key: String,
    pub pet_status_fmt_key: String,
    pub partner_label_keys: Vec<(PartnerCharacter, String)>,
    pub row_label_keys: Vec<(String, String)>,
    pub partner_hashes: Vec<(u32, PartnerCharacter)>,
    pub auto_open: bool,
    /// Dual-protagonist native probe switch (`PLAYER::_GET_PARTNER_PED` etc.). Its argument
    /// grid is uncalibrated on real hardware, so it defaults to `false` (zero native calls,
    /// single-protagonist deterministic anchor) and must not be enabled before T10/T13.
    pub native_probe: bool,
    pub native_context_probe: bool,
    pub native_context_key: u32,
    pub avatar: AvatarLayout,
    pub panel: PanelLayout,
}

fn get_str<'a>(v: &'a Json, key: &str) -> Result<&'a str, &'static str> {
    v.string(key).ok_or("missing interact_menu string")
}

fn get_num(v: &Json, key: &str) -> Result<f32, &'static str> {
    let s = v.string(key).ok_or("missing interact_menu decimal")?;
    s.parse::<f32>().map_err(|_| "invalid interact_menu decimal")
}

fn get_color(v: &Json, key: &str) -> Result<u32, &'static str> {
    let s = v.string(key).ok_or("missing interact_menu color")?;
    parse_hex_u32(s).ok_or("invalid interact_menu color")
}

fn get_rect(v: &Json, key: &str) -> Result<Rect, &'static str> {
    let arr = v.array(key).ok_or("missing interact_menu rect")?;
    if arr.len() != 4 {
        return Err("interact_menu rect length mismatch");
    }
    let mut out = [0.0f32; 4];
    for (i, item) in arr.iter().enumerate() {
        out[i] = item.as_str().and_then(|s| s.parse::<f32>().ok()).ok_or("invalid interact_menu rect")?;
    }
    Ok(Rect { x: out[0], y: out[1], w: out[2], h: out[3] })
}

fn parse_key_map(v: &Json, key: &str) -> Result<Vec<(String, String)>, &'static str> {
    let obj = v.get(key).and_then(Json::as_object).ok_or("missing interact_menu key map")?;
    obj.iter()
        .map(|(k, val)| Ok((k.clone(), val.as_str().ok_or("invalid interact_menu key map")?.to_string())))
        .collect()
}

impl InteractMenuLayout {
    /// Parse the `interact_menu` section of a UI layout manifest.
    pub fn parse(json: &str) -> Result<Self, &'static str> {
        let root = Json::parse(json).map_err(|_| "invalid ui layout json")?;
        let menu = root.get("interact_menu").ok_or("missing interact_menu")?;
        let avatar = menu.get("avatar").ok_or("missing interact_menu avatar")?;
        let palette = avatar.get("palette").ok_or("missing avatar palette")?;
        let panel = menu.get("panel").ok_or("missing interact_menu panel")?;
        let native = menu.get("native_context").ok_or("missing native_context")?;
        let hashes = parse_key_map(menu, "partner_hashes")?;
        let mut partner_hashes = Vec::new();
        for (name, hex) in hashes {
            let value = parse_hex_u32(&hex).ok_or("invalid partner hash")?;
            let character = match name.as_str() {
                "lucia" => PartnerCharacter::Lucia,
                "jason" => PartnerCharacter::Jason,
                _ => PartnerCharacter::None,
            };
            if character != PartnerCharacter::None {
                partner_hashes.push((value, character));
            }
        }
        let labels = parse_key_map(menu, "partner_label_keys")?;
        let mut partner_label_keys = Vec::new();
        for (name, key) in labels {
            let character = match name.as_str() {
                "lucia" => PartnerCharacter::Lucia,
                "jason" => PartnerCharacter::Jason,
                _ => continue,
            };
            partner_label_keys.push((character, key));
        }
        let canvas_px = get_num(avatar, "canvas_px")? as usize;
        if canvas_px == 0 {
            return Err("invalid avatar canvas size");
        }
        Ok(Self {
            title_key: get_str(menu, "title_key")?.to_string(),
            hint_key: get_str(menu, "hint_key")?.to_string(),
            pet_status_fmt_key: get_str(menu, "pet_status_fmt_key")?.to_string(),
            partner_label_keys,
            row_label_keys: parse_key_map(menu, "row_label_keys")?,
            partner_hashes,
            auto_open: menu.boolean("auto_open").unwrap_or(false),
            native_probe: menu.boolean("native_probe").unwrap_or(false),
            native_context_probe: native.boolean("probe").unwrap_or(false),
            native_context_key: get_num(native, "context_key")? as u32,
            avatar: AvatarLayout {
                canvas_px,
                size: get_num(avatar, "size")?,
                border: get_num(avatar, "border")?,
                native_icon_file: get_str(avatar, "native_icon_file")?.to_string(),
                rim: get_color(palette, "rim")?,
                bg: get_color(palette, "bg")?,
                dog: get_color(palette, "dog")?,
                cat: get_color(palette, "cat")?,
                alligator: get_color(palette, "alligator")?,
                wildlife: get_color(palette, "wildlife")?,
                eye: get_color(palette, "eye")?,
                muzzle: get_color(palette, "muzzle")?,
            },
            panel: PanelLayout {
                width: get_num(panel, "width")?,
                partner_header_h: get_num(panel, "partner_header_h")?,
                pet_header_h: get_num(panel, "pet_header_h")?,
                row_h: get_num(panel, "row_h")?,
                row_pad_x: get_num(panel, "row_pad_x")?,
                font: get_num(panel, "font")?,
                title_font: get_num(panel, "title_font")?,
                hint_font: get_num(panel, "hint_font")?,
                margin: get_num(panel, "margin")?,
                anchor_offset_x: get_num(panel, "anchor_offset_x")?,
                anchor_offset_y: get_num(panel, "anchor_offset_y")?,
                default_anchor_x: get_num(panel, "default_anchor_x")?,
                default_anchor_y: get_num(panel, "default_anchor_y")?,
                native_avoid: get_rect(panel, "native_avoid")?,
                wheel_avoid: get_rect(panel, "wheel_avoid")?,
                avoid_shift_x: get_num(panel, "avoid_shift_x")?,
                avoid_shift_y: get_num(panel, "avoid_shift_y")?,
                focus_bar_w: get_num(panel, "focus_bar_w")?,
                ascii_min: get_num(panel, "ascii_min")? as u32,
                ascii_max: get_num(panel, "ascii_max")? as u32,
            },
        })
    }
}

/// Embedded declarative interaction-menu layout (single source of truth).
pub fn layout() -> &'static InteractMenuLayout {
    static LAYOUT: OnceLock<InteractMenuLayout> = OnceLock::new();
    LAYOUT.get_or_init(|| {
        InteractMenuLayout::parse(EMBEDDED_UI_LAYOUT_JSON)
            .expect("embedded interact_menu section must be valid")
    })
}

/// Total panel height for the given partner presence (no empty partner header when alone).
pub fn panel_height(layout: &InteractMenuLayout, partner_present: bool) -> f32 {
    let p = &layout.panel;
    let header = if partner_present { p.partner_header_h } else { 0.0 };
    header + p.pet_header_h + p.row_h * INTERACTION_PET_ROWS.len() as f32 + p.margin
}

/// Panel rectangle anchored near the other protagonist, shifted clear of native menus.
pub fn panel_rect(
    layout: &InteractMenuLayout,
    anchor: Anchor,
    partner_present: bool,
) -> Rect {
    let p = &layout.panel;
    let base_x = if anchor.visible { anchor.x } else { p.default_anchor_x };
    let base_y = if anchor.visible { anchor.y } else { p.default_anchor_y };
    let mut rect = Rect {
        x: base_x + p.anchor_offset_x,
        y: base_y + p.anchor_offset_y,
        w: p.width,
        h: panel_height(layout, partner_present),
    }
    .clamp_inside(p.margin);
    for avoid in [p.native_avoid, p.wheel_avoid] {
        if rect.intersects(avoid) {
            let shifted = rect.shifted(p.avoid_shift_x, p.avoid_shift_y).clamp_inside(p.margin);
            rect = if shifted.intersects(avoid) {
                Rect { x: avoid.x.max(p.margin), y: rect.y, w: rect.w, h: rect.h }
                    .clamp_inside(p.margin)
            } else {
                shifted
            };
        }
    }
    rect
}

/// Header rectangle for the other protagonist (`None` when single-protagonist play).
pub fn partner_header_rect(
    layout: &InteractMenuLayout,
    panel: Rect,
    partner_present: bool,
) -> Option<Rect> {
    (partner_present && layout.panel.partner_header_h > 0.0).then_some(Rect {
        x: panel.x,
        y: panel.y,
        w: panel.w,
        h: layout.panel.partner_header_h,
    })
}

/// Nested pet header rectangle containing the avatar badge and free-form name.
pub fn pet_header_rect(layout: &InteractMenuLayout, panel: Rect, partner_present: bool) -> Rect {
    let y = panel.y + if partner_present { layout.panel.partner_header_h } else { 0.0 };
    Rect { x: panel.x, y, w: panel.w, h: layout.panel.pet_header_h }
}

/// Avatar badge rectangle inside the nested pet header.
pub fn avatar_rect(layout: &InteractMenuLayout, panel: Rect, partner_present: bool) -> Rect {
    let header = pet_header_rect(layout, panel, partner_present);
    let a = &layout.avatar;
    Rect {
        x: header.x + layout.panel.row_pad_x,
        y: header.y + (header.h - a.size).max(0.0) / 2.0,
        w: a.size,
        h: a.size,
    }
}

/// Rectangle of the `index`-th nested pet option row.
pub fn option_row_rect(
    layout: &InteractMenuLayout,
    panel: Rect,
    partner_present: bool,
    index: usize,
) -> Option<Rect> {
    if index >= INTERACTION_PET_ROWS.len() {
        return None;
    }
    let header = pet_header_rect(layout, panel, partner_present);
    Some(Rect {
        x: panel.x + layout.panel.row_pad_x,
        y: header.bottom() + index as f32 * layout.panel.row_h,
        w: panel.w - layout.panel.row_pad_x * 2.0,
        h: layout.panel.row_h,
    })
}

/// Map a native partner character hash to a named other protagonist.
pub fn partner_from_hash(layout: &InteractMenuLayout, hash: u32) -> PartnerCharacter {
    layout
        .partner_hashes
        .iter()
        .find(|(known, _)| *known == hash)
        .map(|(_, character)| *character)
        .unwrap_or(PartnerCharacter::None)
}

/// Localized partner label from the declarative i18n key map.
pub fn partner_label(layout: &InteractMenuLayout, lang: Language, partner: PartnerCharacter) -> String {
    let key = layout
        .partner_label_keys
        .iter()
        .find(|(c, _)| *c == partner)
        .map(|(_, k)| k.as_str())
        .unwrap_or("");
    tr(lang, key).to_string()
}

/// Localized nested row label from the declarative i18n key map.
pub fn row_label(layout: &InteractMenuLayout, lang: Language, row: &PetRow) -> String {
    let key = layout
        .row_label_keys
        .iter()
        .find(|(k, _)| k == row.key)
        .map(|(_, v)| v.as_str())
        .unwrap_or("");
    tr(lang, key).to_string()
}

/// Localized pet status line (bond level) from the declarative i18n key map.
pub fn pet_status_label(layout: &InteractMenuLayout, lang: Language, bond_level: u8) -> String {
    let fmt = tr(lang, &layout.pet_status_fmt_key);
    fmt.replacen("%s", &bond_level.to_string(), 1)
}

/// Unpack a `0xRRGGBBAA` color into `[r, g, b, a]` bytes.
pub fn unpack_rgba(rgba: u32) -> [u8; 4] {
    [
        (rgba >> 24) as u8,
        (rgba >> 16) as u8,
        (rgba >> 8) as u8,
        rgba as u8,
    ]
}

/// Species fur color from the declarative avatar palette.
pub fn fur_color(layout: &InteractMenuLayout, species: &str) -> [u8; 4] {
    let rgba = match species {
        "cat" => layout.avatar.cat,
        "alligator" => layout.avatar.alligator,
        "wildlife" => layout.avatar.wildlife,
        _ => layout.avatar.dog,
    };
    unpack_rgba(rgba)
}

/// Generate a real RGBA procedural breed emblem (no assets, no VFS).
///
/// The badge contains a circular rim, species-specific ears/silhouette, head, muzzle, eyes
/// and nose; transparent outside the disk so `draw_canvas` composites cleanly.
pub fn emblem_rgba(layout: &InteractMenuLayout, species: &str) -> Vec<u8> {
    let size = layout.avatar.canvas_px.max(1);
    let rim = unpack_rgba(layout.avatar.rim);
    let bg = unpack_rgba(layout.avatar.bg);
    let fur = fur_color(layout, species);
    let eye = unpack_rgba(layout.avatar.eye);
    let muzzle = unpack_rgba(layout.avatar.muzzle);
    let mut out = vec![0u8; size * size * 4];
    for py in 0..size {
        let ny = ((py as f32 + 0.5) / size as f32) * 2.0 - 1.0;
        for px in 0..size {
            let nx = ((px as f32 + 0.5) / size as f32) * 2.0 - 1.0;
            let dist2 = nx * nx + ny * ny;
            let mut color = if dist2 > 0.96 * 0.96 {
                [0u8; 4]
            } else if dist2 > 0.84 * 0.84 {
                rim
            } else {
                bg
            };
            let ear = match species {
                "cat" => ny < -0.18 && ny > -0.88 && (nx.abs() - 0.44).abs() < (ny + 0.88) * 0.36,
                "alligator" => ny < -0.22 && ny > -0.65 && (nx.abs() - 0.42).abs() < 0.14,
                "wildlife" => ny < -0.20 && ny > -0.78 && (nx.abs() - 0.50).abs() < 0.20,
                _ => ny < -0.12 && ny > -0.72 && (nx.abs() - 0.56).abs() < 0.18,
            };
            let head = (nx / 0.58).powi(2) + ((ny + 0.04) / 0.56).powi(2) < 1.0;
            let snout = match species {
                "alligator" => (nx / 0.40).powi(2) + ((ny - 0.34) / 0.16).powi(2) < 1.0,
                _ => (nx / 0.30).powi(2) + ((ny - 0.30) / 0.21).powi(2) < 1.0,
            };
            let left_eye = (nx + 0.24).powi(2) + (ny + 0.08).powi(2) < 0.085 * 0.085;
            let right_eye = (nx - 0.24).powi(2) + (ny + 0.08).powi(2) < 0.085 * 0.085;
            let nose = nx * nx + (ny - 0.25).powi(2) < 0.075 * 0.075;
            if ear || head {
                color = fur;
            }
            if snout {
                color = muzzle;
            }
            if left_eye || right_eye || nose {
                color = eye;
            }
            let at = (py * size + px) * 4;
            out[at..at + 4].copy_from_slice(&color);
        }
    }
    out
}

/// Vector-primitive fallback for the procedural avatar when the canvas API is unavailable.
/// Every shape is a normalized `Rect` or flat polygon pair list; never a blank placeholder.
#[derive(Clone, Debug, PartialEq)]
pub enum EmblemShape {
    Rect(Rect),
    Poly(Vec<f32>),
}

pub fn emblem_shapes(layout: &InteractMenuLayout, badge: Rect, species: &str) -> Vec<EmblemShape> {
    let s = badge.w.min(badge.h);
    let cx = badge.x + badge.w / 2.0;
    let cy = badge.y + badge.h / 2.0;
    let pt = |ux: f32, uy: f32| -> (f32, f32) { (cx + ux * s * 0.5, cy + uy * s * 0.5) };
    let mut shapes = vec![
        EmblemShape::Rect(badge),
        EmblemShape::Rect(Rect {
            x: badge.x + layout.avatar.border,
            y: badge.y + layout.avatar.border,
            w: badge.w - layout.avatar.border * 2.0,
            h: badge.h - layout.avatar.border * 2.0,
        }),
    ];
    // Ears + head as polygon silhouettes, then eyes / muzzle / nose as rects.
    let (ear_l, ear_r, ear_tip) = match species {
        "cat" => ((-0.62, -0.18), (0.62, -0.18), (-0.44, -0.86)),
        "alligator" => ((-0.54, -0.22), (0.54, -0.22), (-0.42, -0.62)),
        "wildlife" => ((-0.66, -0.16), (0.66, -0.16), (-0.50, -0.78)),
        _ => ((-0.70, -0.10), (0.70, -0.10), (-0.56, -0.68)),
    };
    let (l, r, tip) = (pt(ear_l.0, ear_l.1), pt(ear_r.0, ear_r.1), pt(ear_tip.0, ear_tip.1));
    let (mirror_tip_x, _) = pt(-ear_tip.0, ear_tip.1);
    shapes.push(EmblemShape::Poly(vec![l.0, l.1, tip.0, tip.1, cx, cy + s * 0.12]));
    shapes.push(EmblemShape::Poly(vec![cx, cy + s * 0.12, mirror_tip_x, tip.1, r.0, r.1]));
    let eye = s * 0.045;
    for ex in [-0.24, 0.24] {
        let (x, y) = pt(ex, -0.08);
        shapes.push(EmblemShape::Rect(Rect { x: x - eye, y: y - eye, w: eye * 2.0, h: eye * 2.0 }));
    }
    let (mx, my) = pt(0.0, 0.30);
    shapes.push(EmblemShape::Rect(Rect { x: mx - s * 0.14, y: my - s * 0.06, w: s * 0.28, h: s * 0.12 }));
    let (nx, ny) = pt(0.0, 0.25);
    shapes.push(EmblemShape::Rect(Rect { x: nx - eye, y: ny - eye, w: eye * 2.0, h: eye * 2.0 }));
    shapes
}

/// Exact design log line for the avatar source.
pub fn avatar_log(source: PetAvatarSource, ok: bool) -> String {
    let line = format!("interact_menu: avatar source={} ok={}", source.as_str(), u8::from(ok));
    log(&line);
    line
}

/// Exact design log line for the optional native context injection experiment.
pub fn native_context_log(hash: u64, accepted: bool) -> String {
    let line = format!("interact_menu: native_context add={hash:#018X} accepted={}", u8::from(accepted));
    log(&line);
    line
}

/// Map a printable virtual key to its UTF-8 character for free-form rename entry.
/// Non-printable keys return `None` (navigation is handled by the rename state machine).
pub fn printable_vk_char(layout: &InteractMenuLayout, vk: u32) -> Option<char> {
    if vk >= layout.panel.ascii_min && vk <= layout.panel.ascii_max {
        char::from_u32(vk)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn embedded_manifest_parses_all_sections() {
        let l = layout();
        assert_eq!(l.partner_hashes.len(), 2);
        assert_eq!(partner_from_hash(l, 0xD058819F), PartnerCharacter::Lucia);
        assert_eq!(partner_from_hash(l, 0x072B3FF4), PartnerCharacter::Jason);
        assert_eq!(partner_from_hash(l, 0x12345678), PartnerCharacter::None);
        assert_eq!(l.row_label_keys.len(), INTERACTION_PET_ROWS.len());
        assert_eq!(l.avatar.canvas_px, 48);
        assert!(!l.native_context_probe);
        assert_eq!(printable_vk_char(l, b'M' as u32), Some('M'));
        assert_eq!(printable_vk_char(l, 0x0D), None);
    }

    #[test]
    fn native_probe_defaults_to_false_in_declarative_layout() {
        let l = layout();
        assert!(!l.native_probe, "uncalibrated dual-protagonist natives must stay off by default");
        assert!(!InteractMenuLayout::parse(EMBEDDED_UI_LAYOUT_JSON).unwrap().native_probe);
        let enabled = EMBEDDED_UI_LAYOUT_JSON.replacen("\"native_probe\": false", "\"native_probe\": true", 1);
        assert_ne!(enabled, EMBEDDED_UI_LAYOUT_JSON, "manifest must declare native_probe");
        assert!(InteractMenuLayout::parse(&enabled).unwrap().native_probe);
        let absent = EMBEDDED_UI_LAYOUT_JSON.replacen("\"native_probe\": false,", "", 1);
        assert_ne!(absent, EMBEDDED_UI_LAYOUT_JSON);
        assert!(!InteractMenuLayout::parse(&absent).unwrap().native_probe, "absent key defaults to false");
    }

    #[test]
    fn single_protagonist_fallback_still_assembles_full_pet_menu() {
        use crate::menu::{assemble_interaction_menu, PetAvatarSource};
        let l = layout();
        let anchor = Anchor { x: l.panel.default_anchor_x, y: l.panel.default_anchor_y, visible: false };
        let st = assemble_interaction_menu(
            false,
            PartnerCharacter::None,
            "Chop",
            "uid-fallback",
            PetAvatarSource::Procedural,
            anchor,
        )
        .expect("pet menu must open without partner");
        assert!(!st.partner_present);
        assert_eq!(st.partner_character, PartnerCharacter::None);
        assert!(st.pet_avatar.is_some());
        assert_eq!(st.pet_rows.len(), INTERACTION_PET_ROWS.len());
        assert!(st.pet_rows.iter().all(|r| !r.nested_under_partner));
        assert_eq!(st.anchor, anchor);
        let panel = panel_rect(l, st.anchor, st.partner_present);
        assert!(partner_header_rect(l, panel, st.partner_present).is_none());
        assert!(option_row_rect(l, panel, st.partner_present, st.pet_rows.len() - 1).is_some());
    }

    #[test]
    fn manifest_rejects_missing_section() {
        assert_eq!(InteractMenuLayout::parse("{}"), Err("missing interact_menu"));
    }

    #[test]
    fn dual_protagonist_panel_has_header_and_pet_rows_nested() {
        let l = layout();
        let anchor = Anchor { x: 0.50, y: 0.35, visible: true };
        let panel = panel_rect(l, anchor, true);
        assert!(partner_header_rect(l, panel, true).is_some());
        let pet = pet_header_rect(l, panel, true);
        assert_eq!(pet.y, panel.y + l.panel.partner_header_h);
        let badge = avatar_rect(l, panel, true);
        assert!(badge.x >= pet.x && badge.y >= pet.y && badge.bottom() <= pet.bottom());
        for (i, row) in INTERACTION_PET_ROWS.iter().enumerate() {
            let rect = option_row_rect(l, panel, true, i).expect("row rect");
            assert!(rect.y >= pet.bottom());
            assert!(row_label(l, Language::En, row).len() > 2);
            assert!(row_label(l, Language::Zh, row).chars().any(|c| ('\u{4e00}'..='\u{9fff}').contains(&c)));
        }
        assert!(option_row_rect(l, panel, true, INTERACTION_PET_ROWS.len()).is_none());
    }

    #[test]
    fn single_protagonist_has_no_partner_header_or_placeholder() {
        let l = layout();
        let panel = panel_rect(l, Anchor::default(), false);
        assert_eq!(partner_header_rect(l, panel, false), None);
        assert!(panel.h < panel_height(l, true));
        assert_eq!(pet_header_rect(l, panel, false).y, panel.y);
        assert_eq!(option_row_rect(l, panel, false, 0).unwrap().y, pet_header_rect(l, panel, false).bottom());
    }

    #[test]
    fn panel_clamps_to_viewport_and_avoids_native_regions() {
        let l = layout();
        let panel = panel_rect(l, Anchor { x: 0.99, y: 0.99, visible: true }, true);
        assert!(panel.x >= l.panel.margin && panel.right() <= 1.0 - l.panel.margin + 0.001);
        assert!(panel.y >= l.panel.margin && panel.bottom() <= 1.0 - l.panel.margin + 0.001);
        assert!(!panel.intersects(l.panel.native_avoid), "must clear native floating menu");
        assert!(!panel.intersects(l.panel.wheel_avoid), "must clear switch wheel");
    }

    #[test]
    fn rect_geometry_helpers() {
        let a = Rect { x: 0.1, y: 0.1, w: 0.2, h: 0.2 };
        let b = Rect { x: 0.25, y: 0.25, w: 0.2, h: 0.2 };
        assert!(a.intersects(b));
        assert!(!a.intersects(Rect { x: 0.5, y: 0.5, w: 0.1, h: 0.1 }));
        assert_eq!(a.shifted(0.1, -0.05).x, 0.2);
        assert_eq!(a.right(), 0.3);
        assert_eq!(a.bottom(), 0.3);
    }

    #[test]
    fn procedural_emblem_has_real_pixels_for_every_species() {
        let l = layout();
        for species in ["dog", "cat", "alligator", "wildlife"] {
            let rgba = emblem_rgba(l, species);
            assert_eq!(rgba.len(), l.avatar.canvas_px * l.avatar.canvas_px * 4);
            let opaque = rgba.chunks_exact(4).filter(|p| p[3] > 0).count();
            assert!(opaque > 1000, "{species} emblem must not be blank");
            let corners = [rgba[3], rgba[(l.avatar.canvas_px - 1) * 4 + 3]];
            assert_eq!(corners, [0, 0], "outside disk stays transparent");
        }
        assert_ne!(fur_color(l, "dog"), fur_color(l, "cat"));
        assert_ne!(emblem_rgba(l, "dog"), emblem_rgba(l, "cat"));
        assert_ne!(emblem_rgba(l, "cat"), emblem_rgba(l, "alligator"));
    }

    #[test]
    fn vector_emblem_fallback_has_shapes_and_stays_inside_badge() {
        let l = layout();
        let panel = panel_rect(l, Anchor { x: 0.4, y: 0.3, visible: true }, true);
        let badge = avatar_rect(l, panel, true);
        let shapes = emblem_shapes(l, badge, "dog");
        assert!(shapes.len() >= 6);
        for shape in shapes {
            match shape {
                EmblemShape::Rect(r) => {
                    assert!(r.x >= badge.x - 0.001 && r.right() <= badge.right() + 0.001);
                    assert!(r.y >= badge.y - 0.001 && r.bottom() <= badge.bottom() + 0.001);
                }
                EmblemShape::Poly(xy) => {
                    assert_eq!(xy.len() % 2, 0);
                    for p in xy.chunks_exact(2) {
                        assert!(p[0] >= badge.x - 0.001 && p[0] <= badge.right() + 0.001);
                    }
                }
            }
        }
    }

    #[test]
    fn partner_and_status_labels_come_from_i18n() {
        let l = layout();
        assert_eq!(partner_label(l, Language::En, PartnerCharacter::Lucia), "Lucia");
        assert_eq!(partner_label(l, Language::En, PartnerCharacter::Jason), "Jason");
        assert_eq!(partner_label(l, Language::En, PartnerCharacter::None), "");
        assert_eq!(pet_status_label(l, Language::Zh, 2), "羁绊等级 2");
        assert_eq!(pet_status_label(l, Language::En, 0), "Bond level 0");
    }

    #[test]
    fn log_lines_match_required_format() {
        assert_eq!(
            avatar_log(PetAvatarSource::Procedural, true),
            "interact_menu: avatar source=procedural ok=1"
        );
        assert_eq!(
            avatar_log(PetAvatarSource::Native, false),
            "interact_menu: avatar source=native ok=0"
        );
        assert_eq!(
            native_context_log(0x916477ADD9DAFE41, false),
            "interact_menu: native_context add=0x916477ADD9DAFE41 accepted=0"
        );
    }

    #[test]
    fn unpack_rgba_preserves_channel_order() {
        assert_eq!(unpack_rgba(0xFF2D7AFF), [0xFF, 0x2D, 0x7A, 0xFF]);
    }
}
