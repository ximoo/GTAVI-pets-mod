//! Structural domain value types shared by `api`, `state` and `ports`.
//!
//! This module holds data shapes only: no business thresholds, no virtual-key literals,
//! no native hashes, no UI copy and no host side effects. All data-driven limits and
//! labels come from configuration or declarative asset manifests (§12.4, §12.6).

use std::fmt;

/// Stable, namespace-qualified identifier stored in saves (never an array index).
pub type AssetId = String;

/// Data-driven action identifier used by the `KeyMap` and command dispatch.
pub type ActionId = String;

/// Row identifier for native/self-drawn UI tables.
pub type RowId = u32;

/// Kind of a declarative, native-referencing asset entry (§12.6).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum AssetKind {
    Outfit,
    Portrait,
    MountTack,
    SaddleBag,
    Prop,
    Anim,
    Audio,
    Locale,
    SpeciesPatch,
}

impl AssetKind {
    /// Stable wire/log name for this kind.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Outfit => "outfit",
            Self::Portrait => "portrait",
            Self::MountTack => "mount_tack",
            Self::SaddleBag => "saddle_bag",
            Self::Prop => "prop",
            Self::Anim => "anim",
            Self::Audio => "audio",
            Self::Locale => "locale",
            Self::SpeciesPatch => "species_patch",
        }
    }
}

impl fmt::Display for AssetKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Native keys referenced by an asset entry; binary paths are never loaded.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct NativeRefs {
    pub model_hash64: Option<u64>,
    pub look_hash32: Option<u32>,
    pub collection: Option<String>,
    pub bone: Option<String>,
    pub anim_hash: Option<u64>,
    pub audio_hash: Option<u64>,
}

/// One declarative asset catalog entry (§12.6 schema v1).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AssetEntry {
    pub id: AssetId,
    pub kind: AssetKind,
    pub species: Vec<String>,
    pub display_key: String,
    pub native_refs: NativeRefs,
    pub enabled: bool,
}

/// Rejection reasons for declarative asset packs (§12.6).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum AssetError {
    SchemaMismatch,
    ChecksumMismatch,
    DuplicateId,
    UnknownNativeRef,
    BinaryInjectionDisabled,
    CapabilityEscalation,
    VersionTooNew,
}

impl AssetError {
    /// Stable reason token for `assets: rejected ... reason=<r>` logs.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::SchemaMismatch => "schema_mismatch",
            Self::ChecksumMismatch => "checksum_mismatch",
            Self::DuplicateId => "duplicate_id",
            Self::UnknownNativeRef => "unknown_native_ref",
            Self::BinaryInjectionDisabled => "binary_injection_disabled",
            Self::CapabilityEscalation => "capability_escalation",
            Self::VersionTooNew => "version_too_new",
        }
    }
}

impl fmt::Display for AssetError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// An outfit catalog entry resolved through `OutfitCatalogPort` / `AssetProvider`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OutfitEntry {
    pub id: AssetId,
    pub species: String,
    pub display_key: String,
    pub native_refs: NativeRefs,
    pub enabled: bool,
}

/// Storage port error taxonomy; the adapter supplies OS-specific context in logs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum StorageError {
    Unavailable,
    NotFound,
    Io,
    InvalidData,
}

/// Generic port failure taxonomy (no business semantics).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum PortError {
    Unavailable,
    InvalidArgument,
    Rejected,
}

/// Camera view modes consumed by `CameraPort` ( refines the native mapping).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum ViewMode {
    #[default]
    Default,
    FirstPerson,
    Scripted,
}

/// One key edge queued by the window-thread callback and consumed on the script tick.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct KeyEvent {
    pub vk: u32,
    pub down: bool,
    pub mods: u32,
}

/// One data-driven key binding (virtual-key numbers come from `[keys]` / `keymap.json`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KeyBinding {
    pub action: ActionId,
    pub vk: u32,
    pub mods: u32,
}

/// Text draw request passed across `DrawPort`.
#[derive(Clone, Debug, PartialEq)]
pub struct DrawTextSpec {
    pub x: f32,
    pub y: f32,
    pub font_scale: f32,
    pub color: [u8; 4],
    pub text: String,
}

/// Rectangle draw request passed across `DrawPort`.
#[derive(Clone, Debug, PartialEq)]
pub struct DrawRectSpec {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    pub color: [u8; 4],
}

/// Image draw request passed across `DrawPort`; reference is a catalog/display key.
#[derive(Clone, Debug, PartialEq)]
pub struct DrawImageSpec {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    pub display_key: String,
}

/// Typed value of a settings/menu row; labels stay in locale data.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum GameUiValue {
    Toggle(bool),
    Number(f64),
    List(usize),
    Action,
}

/// One row description for `GameUiPort::set_rows`.
#[derive(Clone, Debug, PartialEq)]
pub struct GameUiRow {
    pub id: RowId,
    pub display_key: String,
    pub help_key: String,
    pub value: GameUiValue,
    pub enabled: bool,
    pub visible: bool,
}

/// A floating context menu request passed across `MenuPort`.
#[derive(Clone, Debug, PartialEq)]
pub struct MenuSpec {
    pub display_key: String,
    pub anchor_x: f32,
    pub anchor_y: f32,
    pub rows: Vec<MenuRow>,
}

/// One row of a floating context menu.
#[derive(Clone, Debug, PartialEq)]
pub struct MenuRow {
    pub id: RowId,
    pub display_key: String,
    pub enabled: bool,
}

/// Action chosen from a floating context menu.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MenuAction {
    pub row: RowId,
    pub action: ActionId,
}

#[cfg(test)]
mod tests {
    use super::{AssetError, AssetKind};

    #[test]
    fn asset_taxonomy_is_stable_for_logs() {
        assert_eq!(AssetKind::MountTack.as_str(), "mount_tack");
        assert_eq!(AssetKind::SpeciesPatch.to_string(), "species_patch");
        assert_eq!(AssetError::BinaryInjectionDisabled.as_str(), "binary_injection_disabled");
        assert_eq!(AssetError::CapabilityEscalation.to_string(), "capability_escalation");
    }
}
