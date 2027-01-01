//! §12.6 standard declarative asset manifest loader (pure, deterministic, five-fold validation).
//!
//! Loads embedded default packs first, then packs declared by `assets/manifest.json` sorted by
//! `pack_id`. Canonical JSON SHA-256, unique id, native-hash whitelist, capability narrowing and
//! disabled binary injection are enforced here; `pets-host::assets` supplies disk I/O, canonical
//! profile/looks/breeds whitelist and log output. Integration by (待 接线).

use std::collections::BTreeSet;
use std::fmt;

use super::capability::{self, CapabilityTable};
use crate::ports_assets::{
    canonical_digest_without_key, error_reason, parse_asset_entry, AssetEntry, AssetEntryMeta,
    AssetError, AssetKind, AssetProvider, Json, NativeWhitelist, OutfitCategory, OutfitView,
};

pub const MANIFEST_SCHEMA_VERSION: u32 = 1;
/// Structural JSON wrapper levels above `max_constraints_depth` (root/entries/entry/constraints).
pub const JSON_WRAPPER_DEPTH: u8 = 4;
pub const EMBEDDED_LIMITS_JSON: &str = include_str!("../../../../config/assets_limits.json");
pub const EMBEDDED_ROOT_MANIFEST: &str = include_str!("../../../../assets/manifest.json");

/// Embedded default packs (compiled into the `.asi`, loaded in `pack_id` order).
pub const EMBEDDED_PACKS: [&str; 8] = [
    include_str!("../../../../assets/anims/pets.embedded.anims.json"),
    include_str!("../../../../assets/audio/pets.embedded.audio.json"),
    include_str!("../../../../assets/locales/pets.embedded.locales.json"),
    include_str!("../../../../assets/mounts/pets.embedded.mounts.json"),
    include_str!("../../../../assets/outfits/pets.native.looks.json"),
    include_str!("../../../../assets/portraits/pets.embedded.portraits.json"),
    include_str!("../../../../assets/props/pets.embedded.props.json"),
    include_str!("../../../../assets/species/pets.embedded.species.json"),
];

/// Data-driven ceilings from `config/assets_limits.json` (no business literals in code).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AssetsLimits {
    pub max_packs: usize,
    pub max_entries_per_pack: usize,
    pub max_total_entries: usize,
    pub max_file_bytes: usize,
    pub max_id_len: usize,
    pub max_string_len: usize,
    pub max_species_per_entry: usize,
    pub max_constraints_depth: u8,
}

impl AssetsLimits {
    pub fn load(json: &str) -> Result<Self, AssetError> {
        let root = Json::parse(json)?;
        let l = root.get("limits").ok_or(AssetError::SchemaMismatch)?;
        let get = |k: &str| -> Result<usize, AssetError> {
            l.integer(k).and_then(|v| usize::try_from(v).ok()).ok_or(AssetError::SchemaMismatch)
        };
        Ok(Self {
            max_packs: get("max_packs")?,
            max_entries_per_pack: get("max_entries_per_pack")?,
            max_total_entries: get("max_total_entries")?,
            max_file_bytes: get("max_file_bytes")?,
            max_id_len: get("max_id_len")?,
            max_string_len: get("max_string_len")?,
            max_species_per_entry: get("max_species_per_entry")?,
            max_constraints_depth: u8::try_from(get("max_constraints_depth")?)
                .map_err(|_| AssetError::SchemaMismatch)?,
        })
    }

    pub fn embedded() -> Self {
        Self::load(EMBEDDED_LIMITS_JSON).expect("embedded config/assets_limits.json must be valid")
    }
}

/// One declared pack reference in `assets/manifest.json`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PackRef {
    pub pack_id: String,
    pub path: String,
}

/// Root `assets/manifest.json` (schema v1, sorted by `pack_id`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RootManifest {
    pub schema_version: u32,
    pub packs: Vec<PackRef>,
    pub content_hash: String,
}

impl RootManifest {
    pub fn parse(json: &str) -> Result<Self, AssetError> {
        let root = Json::parse(json)?;
        let schema_version = root.integer("schema_version")
            .and_then(|v| u32::try_from(v).ok()).ok_or(AssetError::SchemaMismatch)?;
        if schema_version != MANIFEST_SCHEMA_VERSION {
            return Err(AssetError::SchemaMismatch);
        }
        let content_hash = root.string("content_hash").ok_or(AssetError::SchemaMismatch)?;
        if content_hash != canonical_digest_without_key(&root, "content_hash") {
            return Err(AssetError::ChecksumMismatch);
        }
        let mut packs = root.array("packs").ok_or(AssetError::SchemaMismatch)?
            .iter().map(|p| {
                Ok(PackRef {
                    pack_id: p.string("pack_id").ok_or(AssetError::SchemaMismatch)?.to_string(),
                    path: p.string("path").ok_or(AssetError::SchemaMismatch)?.to_string(),
                })
            })
            .collect::<Result<Vec<_>, AssetError>>()?;
        packs.sort_by(|a, b| a.pack_id.cmp(&b.pack_id));
        Ok(Self { schema_version, packs, content_hash: content_hash.to_string() })
    }
}

/// §12.6 `AssetPack` schema v1.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AssetPack {
    pub schema_version: u32,
    pub pack_id: String,
    pub version: String,
    pub min_mod_version: String,
    pub author: String,
    pub content_hash: String,
    pub entries: Vec<Json>,
}

impl AssetPack {
    pub fn parse(json: &str) -> Result<Self, AssetError> {
        let root = Json::parse(json)?;
        Self::from_json(&root)
    }

    pub fn from_json(root: &Json) -> Result<Self, AssetError> {
        const KEYS: [&str; 7] = [
            "schema_version", "pack_id", "version", "min_mod_version",
            "author", "content_hash", "entries",
        ];
        let obj = root.as_object().ok_or(AssetError::SchemaMismatch)?;
        if obj.keys().any(|k| !KEYS.contains(&k.as_str())) {
            return Err(AssetError::SchemaMismatch);
        }
        let schema_version = root.integer("schema_version")
            .and_then(|v| u32::try_from(v).ok()).ok_or(AssetError::SchemaMismatch)?;
        if schema_version != MANIFEST_SCHEMA_VERSION {
            return Err(AssetError::SchemaMismatch);
        }
        let entries = root.array("entries").ok_or(AssetError::SchemaMismatch)?.to_vec();
        Ok(Self {
            schema_version,
            pack_id: root.string("pack_id").ok_or(AssetError::SchemaMismatch)?.to_string(),
            version: root.string("version").ok_or(AssetError::SchemaMismatch)?.to_string(),
            min_mod_version: root.string("min_mod_version").ok_or(AssetError::SchemaMismatch)?.to_string(),
            author: root.string("author").ok_or(AssetError::SchemaMismatch)?.to_string(),
            content_hash: root.string("content_hash").ok_or(AssetError::SchemaMismatch)?.to_string(),
            entries,
        })
    }

    pub fn hash_hex(&self) -> &str {
        self.content_hash.strip_prefix("sha256:").unwrap_or(&self.content_hash)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Rejected {
    pub pack: String,
    pub id: String,
    pub error: AssetError,
    pub detail: &'static str,
}

impl Rejected {
    /// Stable reason token for logs; explicit detail reasons (e.g. `invalid_semver`) take
    /// precedence over the generic `AssetError` reason so rejections are diagnosable.
    pub fn reason_token(&self) -> &'static str {
        if self.detail == "invalid_semver" { "invalid_semver" }
        else { error_reason(self.error) }
    }

    /// `assets: rejected pack=<p> id=<id> reason=<r>`
    pub fn log_line(&self) -> String {
        format!("assets: rejected pack={} id={} reason={}", self.pack, self.id, self.reason_token())
    }
}

#[derive(Clone, Debug)]
struct LoadedPack {
    id: String,
    version: String,
    entries: usize,
    hash: String,
}

impl LoadedPack {
    fn log_line(&self) -> String {
        format!("assets: pack loaded id={} version={} entries={} hash={}",
            self.id, self.version, self.entries, self.hash)
    }
}

/// Pure load inputs; no disk I/O happens inside `pets-core`.
pub struct LoadInput<'a> {
    pub root_manifest: &'a str,
    pub mod_version: &'a str,
    pub capabilities: CapabilityTable,
    pub limits: AssetsLimits,
    pub whitelist: NativeWhitelist,
    pub pack_reader: &'a dyn Fn(&str) -> Option<String>,
}

/// Whitelist derived from embedded declarative packs (model/look/anim/audio hashes only).
/// Production host replaces this with the authoritative `natives.1.0.2.1.json` + `looks.rs` +
/// `breeds.rs` whitelist; this keeps standalone verification honest with no hardcoded hashes.
pub fn embedded_whitelist() -> NativeWhitelist {
    use crate::ports_assets::{parse_hex_u32, parse_hex_u64};
    let mut w = NativeWhitelist::empty();
    for raw in EMBEDDED_PACKS {
        let Ok(root) = Json::parse(raw) else { continue };
        let Some(entries) = root.array("entries") else { continue };
        for e in entries {
            let Some(nr) = e.get("native_refs") else { continue };
            if let Some(h) = nr.string("model_hash64").and_then(parse_hex_u64) { w.models64.insert(h); }
            if let Some(h) = nr.string("look_hash32").and_then(parse_hex_u32) { w.looks32.insert(h); }
            if let Some(h) = nr.string("anim_hash").and_then(parse_hex_u64) { w.hashes64.insert(h); }
            if let Some(h) = nr.string("audio_hash").and_then(parse_hex_u64) { w.hashes64.insert(h); }
        }
    }
    w
}

/// Deterministic unified asset catalogue. `entries` and `metas` are parallel 1:1 vectors;
/// `model::AssetEntry` remains the single truth source, metas hold §12.6 extended fields.
#[derive(Clone, Debug)]
pub struct AssetCatalog {
    schema_version: u32,
    entries: Vec<AssetEntry>,
    metas: Vec<AssetEntryMeta>,
    rejected: Vec<Rejected>,
    loaded: Vec<LoadedPack>,
    logs: Vec<String>,
    embedded_count: usize,
    capabilities: CapabilityTable,
    limits: AssetsLimits,
}

impl AssetCatalog {
    pub fn load(input: &LoadInput<'_>) -> Self {
        let mut c = Self {
            schema_version: MANIFEST_SCHEMA_VERSION,
            entries: Vec::new(),
            metas: Vec::new(),
            rejected: Vec::new(),
            loaded: Vec::new(),
            logs: Vec::new(),
            embedded_count: 0,
            capabilities: input.capabilities.clone(),
            limits: input.limits,
        };

        // 1. Embedded defaults, deterministic by pack_id.
        let mut embedded: Vec<(String, AssetPack)> = EMBEDDED_PACKS.iter()
            .filter_map(|raw| AssetPack::parse(raw).ok().map(|p| (raw.to_string(), p)))
            .collect();
        embedded.sort_by(|a, b| a.1.pack_id.cmp(&b.1.pack_id));
        for (raw, _) in &embedded {
            c.accept_pack_text(raw, "embedded", input);
        }
        c.embedded_count = c.entries.len();
        c.logs.push(format!("assets: embedded loaded schema={} entries={}",
            c.schema_version, c.embedded_count));

        // 2. Root manifest + external packs sorted by pack_id lexicographically.
        match RootManifest::parse(input.root_manifest) {
            Err(err) => c.reject("assets/manifest.json", "assets/manifest.json", err, "root manifest"),
            Ok(manifest) => {
                if manifest.packs.len() > input.limits.max_packs {
                    c.reject("assets/manifest.json", "assets/manifest.json",
                        AssetError::SchemaMismatch, "max_packs");
                } else {
                    for pref in &manifest.packs {
                        let Some(text) = (input.pack_reader)(&pref.path) else {
                            c.reject(&pref.path, &pref.pack_id, AssetError::SchemaMismatch, "pack missing");
                            continue;
                        };
                        if text.len() > input.limits.max_file_bytes {
                            c.reject(&pref.path, &pref.pack_id, AssetError::SchemaMismatch, "max_file_bytes");
                            continue;
                        }
                        c.accept_pack_text(&text, &pref.path, input);
                    }
                }
            }
        }

        for p in &c.loaded { c.logs.push(p.log_line()); }
        for r in &c.rejected { c.logs.push(r.log_line()); }
        let reasons: BTreeSet<&'static str> = c.rejected.iter()
            .map(|r| r.reason_token()).collect();
        for reason in reasons {
            c.logs.push(format!("assets: fallback embedded schema={} reason={}",
                c.schema_version, reason));
        }
        c.logs.push(format!("assets: catalog ready total={} rejected={}",
            c.entries.len(), c.rejected.len()));
        c
    }

    pub fn load_embedded() -> Self {
        let empty = |_: &str| -> Option<String> { None };
        Self::load(&LoadInput {
            root_manifest: EMBEDDED_ROOT_MANIFEST,
            mod_version: "0.1.0",
            capabilities: CapabilityTable::embedded(),
            limits: AssetsLimits::embedded(),
            whitelist: embedded_whitelist(),
            pack_reader: &empty,
        })
    }

    /// Five-fold validation of one pack JSON text: schema, canonical SHA-256, unique id,
    /// native-hash whitelist, capability narrowing (+ binary injection disabled).
    fn accept_pack_text(&mut self, raw: &str, pack_label: &str, input: &LoadInput<'_>) {
        // Depth-bounded parse BEFORE `check_limits`, so deeply nested hostile JSON cannot overflow
        // the recursive parser or canonical serializer.
        let max_depth = input.limits.max_constraints_depth.saturating_add(JSON_WRAPPER_DEPTH);
        let root = match Json::parse_with_depth(raw, max_depth) {
            Ok(v) => v,
            Err(err) => { self.reject(pack_label, pack_label, err, "invalid json / depth"); return; }
        };
        let pack = match AssetPack::from_json(&root) {
            Ok(p) => p,
            Err(err) => { self.reject(pack_label, pack_label, err, "pack schema"); return; }
        };
        let label = if pack_label == "embedded" { pack.pack_id.as_str() } else { pack_label };
        // (1)+(2) schema version and canonical JSON SHA-256
        if pack.content_hash != canonical_digest_without_key(&root, "content_hash") {
            self.reject(label, &pack.pack_id, AssetError::ChecksumMismatch, "canonical sha256");
            return;
        }
        // Reject malformed versions explicitly instead of silently coercing components to 0.
        let (Some(min_ver), Some(mod_ver)) = (
            parse_semver(&pack.min_mod_version),
            parse_semver(input.mod_version),
        ) else {
            self.reject(label, &pack.pack_id, AssetError::SchemaMismatch, "invalid_semver");
            return;
        };
        if min_ver > mod_ver {
            self.reject(label, &pack.pack_id, AssetError::VersionTooNew, "min_mod_version");
            return;
        }
        if pack.entries.len() > input.limits.max_entries_per_pack
            || self.entries.len() + pack.entries.len() > input.limits.max_total_entries
        {
            self.reject(label, &pack.pack_id, AssetError::SchemaMismatch, "limit_exceeded");
            return;
        }
        let before = self.entries.len();
        for raw_entry in &pack.entries {
            let id = raw_entry.string("id").unwrap_or("<missing>").to_string();
            let (entry, meta) = match parse_asset_entry(raw_entry, Some(&pack.pack_id)) {
                Ok(v) => v,
                Err(err) => { self.reject(label, &id, err, "entry schema / binary injection"); continue; }
            };
            if !self.check_limits(&entry, &meta, input.limits) {
                self.reject(label, &id, AssetError::SchemaMismatch, "limits");
                continue;
            }
            // (3) unique id
            if self.entries.iter().any(|e| e.id == entry.id) {
                self.reject(label, &id, AssetError::DuplicateId, "duplicate id");
                continue;
            }
            // (4) native hash whitelist
            if !self.check_native_refs(&entry, &input.whitelist) {
                self.reject(label, &id, AssetError::UnknownNativeRef, "native whitelist");
                continue;
            }
            // (5) capability may only narrow; never enable attack for can_attack=false species
            let cap_err = if entry.kind == AssetKind::SpeciesPatch {
                capability::validate_asset_patch(&self.capabilities, &entry.species, &meta.constraints).err()
            } else {
                self.check_inline_capability_escalation(&entry, &meta)
            };
            if let Some(err) = cap_err {
                self.reject(label, &id, err, "capability narrowing");
                continue;
            }
            self.entries.push(entry);
            self.metas.push(meta);
        }
        let accepted = self.entries.len() - before;
        if accepted > 0 {
            self.loaded.push(LoadedPack {
                id: pack.pack_id.clone(),
                version: pack.version.clone(),
                entries: accepted,
                hash: pack.hash_hex().to_string(),
            });
        }
    }

    fn reject(&mut self, pack: &str, id: &str, error: AssetError, detail: &'static str) {
        self.rejected.push(Rejected { pack: pack.to_string(), id: id.to_string(), error, detail });
    }

    fn check_limits(&self, entry: &AssetEntry, meta: &AssetEntryMeta, l: AssetsLimits) -> bool {
        if entry.id.len() > l.max_id_len
            || entry.display_key.len() > l.max_string_len
            || entry.species.len() > l.max_species_per_entry
            || meta.source.len() > l.max_string_len
        {
            return false;
        }
        for sp in &entry.species {
            if self.capabilities.get(sp).is_none() { return false; }
        }
        depth(&meta.constraints) <= l.max_constraints_depth
    }

    fn check_native_refs(&self, e: &AssetEntry, w: &NativeWhitelist) -> bool {
        let nr = &e.native_refs;
        nr.model_hash64.is_none_or(|h| w.contains_model64(h))
            && nr.look_hash32.is_none_or(|h| w.contains_look32(h))
            && nr.anim_hash.is_none_or(|h| w.contains_hash64(h))
            && nr.audio_hash.is_none_or(|h| w.contains_hash64(h))
    }

    fn check_inline_capability_escalation(&self, entry: &AssetEntry, meta: &AssetEntryMeta) -> Option<AssetError> {
        let escalates = |sp: &str, patch: &Json| -> bool {
            patch.boolean("can_attack") == Some(true)
                && self.capabilities.get(sp).is_some_and(|r| !r.can_attack)
        };
        if let Some(caps) = meta.constraints.get("capabilities") {
            if let Some(map) = caps.as_object() {
                for (sp, patch) in map {
                    if escalates(sp, patch) { return Some(AssetError::CapabilityEscalation); }
                }
            }
        }
        if meta.constraints.boolean("can_attack") == Some(true) {
            if entry.species.iter().any(|sp| escalates(sp, &meta.constraints)) {
                return Some(AssetError::CapabilityEscalation);
            }
        }
        None
    }

    pub fn meta(&self, id: &str) -> Option<&AssetEntryMeta> {
        self.entries.iter().position(|e| e.id == id).map(|i| &self.metas[i])
    }

    pub fn logs(&self) -> &[String] { &self.logs }
    pub fn rejections(&self) -> &[Rejected] { &self.rejected }
    pub fn embedded_count(&self) -> usize { self.embedded_count }
    pub fn schema_version(&self) -> u32 { self.schema_version }
    pub fn limits(&self) -> AssetsLimits { self.limits }
    pub fn capabilities(&self) -> &CapabilityTable { &self.capabilities }

    /// §12.6 red line: binary asset injection is reserved but always disabled.
    pub fn open_binary(&self, _id: &str) -> Result<Vec<u8>, AssetError> {
        Err(AssetError::BinaryInjectionDisabled)
    }

    /// Outfit view over the same `entries`/`metas` (no second outfit catalogue).
    pub fn outfit_catalog(&self) -> Vec<OutfitView<'_>> {
        self.entries.iter().enumerate()
            .filter(|(_, e)| e.kind == AssetKind::Outfit && e.enabled)
            .map(|(i, e)| OutfitView {
                id: &e.id,
                category: self.metas[i].constraints.string("category")
                    .map(OutfitCategory::from_key).unwrap_or(OutfitCategory::Custom),
                display_key: &e.display_key,
                species: &e.species,
                model_hash: e.native_refs.model_hash64,
                look: e.native_refs.look_hash32,
                mount_bone: self.metas[i].constraints.integer("mount_bone")
                    .and_then(|n| u32::try_from(n).ok()),
                verified: self.metas[i].constraints.boolean("t5_verified").unwrap_or(false),
                entry: e,
                meta: Some(&self.metas[i]),
            })
            .collect()
    }
}

/// Explicit catalogue lookup outcome, distinct from `AssetError::UnknownNativeRef`
/// (which is reserved for native-hash whitelist rejections during pack loading).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AssetLookupError {
    NotFound,
}

impl AssetLookupError {
    pub fn as_str(self) -> &'static str {
        match self { Self::NotFound => "not_found" }
    }
}

impl fmt::Display for AssetLookupError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result { f.write_str(self.as_str()) }
}

impl std::error::Error for AssetLookupError {}

impl AssetCatalog {
    /// Resolve a stable `id` with explicit `NotFound` semantics.
    pub fn resolve_entry(&self, id: &str) -> Result<&AssetEntry, AssetLookupError> {
        self.entries.iter().find(|e| e.id == id).ok_or(AssetLookupError::NotFound)
    }

    /// Inherent lookup returning `AssetLookupError::NotFound` (shadows the trait method for
    /// direct `AssetCatalog` callers; `AssetProvider::resolve` remains the trait contract).
    pub fn resolve(&self, id: &str) -> Result<&AssetEntry, AssetLookupError> {
        self.resolve_entry(id)
    }
}

impl AssetProvider for AssetCatalog {
    fn catalog(&self) -> &[AssetEntry] { &self.entries }

    fn resolve(&self, id: &str) -> Result<&AssetEntry, AssetError> {
 // `AssetError` has no `NotFound` variant; a catalog miss maps to `SchemaMismatch`
        // and must never be reported as `UnknownNativeRef`.
        self.resolve_entry(id).map_err(|_| AssetError::SchemaMismatch)
    }

    fn list(&self, kind: AssetKind, species: &str) -> Vec<&AssetEntry> {
        self.entries.iter()
            .filter(|e| e.kind == kind && e.enabled
                && (species.is_empty() || e.species.iter().any(|s| s == species)))
            .collect()
    }

    fn validate(&self) -> Vec<AssetError> {
        let mut errs = Vec::new();
        let mut ids = BTreeSet::new();
        for (i, e) in self.entries.iter().enumerate() {
            if !ids.insert(e.id.as_str()) { errs.push(AssetError::DuplicateId); }
            if self.metas[i].asset_path.is_some() { errs.push(AssetError::BinaryInjectionDisabled); }
        }
        errs
    }
}

fn depth(v: &Json) -> u8 {
    match v {
        Json::Obj(m) => 1 + m.values().map(depth).max().unwrap_or(0),
        Json::Arr(a) => 1 + a.iter().map(depth).max().unwrap_or(0),
        _ => 0,
    }
}

/// Strict `major.minor.patch` version parser; malformed or overflowing versions are rejected.
pub fn parse_semver(s: &str) -> Option<[u32; 3]> {
    let mut parts = s.split('.');
    let mut out = [0u32; 3];
    for slot in &mut out {
        let p = parts.next()?;
        if p.is_empty() || !p.bytes().all(|c| c.is_ascii_digit()) { return None; }
        *slot = p.parse::<u32>().ok()?;
    }
    parts.next().is_none().then_some(out)
}

/// `semver_gt(a, b)`: whether both versions are valid and `a` exceeds `b`.
/// Callers must validate with `parse_semver` to reject malformed versions explicitly.
pub fn semver_gt(a: &str, b: &str) -> bool {
    match (parse_semver(a), parse_semver(b)) {
        (Some(x), Some(y)) => x > y,
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;
    use crate::ports_assets::{canonical_digest_without_key, PetOutfitProvider};

    fn white() -> NativeWhitelist {
        embedded_whitelist()
    }

    fn sign(root: &mut Json, key: &str) {
        let h = canonical_digest_without_key(root, key);
        if let Json::Obj(m) = root { m.insert(key.into(), Json::Str(h)); }
    }

    fn root_with(packs: &[(&str, &str)]) -> String {
        let arr = packs.iter().map(|(id, path)| {
            let mut m = BTreeMap::new();
            m.insert("pack_id".into(), Json::Str((*id).into()));
            m.insert("path".into(), Json::Str((*path).into()));
            Json::Obj(m)
        }).collect();
        let mut root = Json::Obj(BTreeMap::from([
            ("schema_version".into(), Json::Num(1)),
            ("packs".into(), Json::Arr(arr)),
        ]));
        sign(&mut root, "content_hash");
        root.canonical()
    }

    fn pack_with(entries: &[Json], pack_id: &str, min_mod: &str) -> String {
        let mut root = Json::Obj(BTreeMap::from([
            ("schema_version".into(), Json::Num(1)),
            ("pack_id".into(), Json::Str(pack_id.into())),
            ("version".into(), Json::Str("1.0.0".into())),
            ("min_mod_version".into(), Json::Str(min_mod.into())),
            ("author".into(), Json::Str("test".into())),
            ("entries".into(), Json::Arr(entries.to_vec())),
        ]));
        sign(&mut root, "content_hash");
        root.canonical()
    }

    fn valid_entry(id: &str) -> Json {
        Json::parse(&format!(r#"{{"id":"{id}","kind":"prop","species":["dog"],"display_key":"asset.pets.prop.test","source":"native","native_refs":{{}},"constraints":{{}},"asset_path":null,"enabled":true}}"#)).unwrap()
    }

    fn catalog_with(root: &str, packs: Vec<(String, String)>) -> AssetCatalog {
        let reader = |path: &str| -> Option<String> {
            packs.iter().find(|(p, _)| p == path).map(|(_, body)| body.clone())
        };
        AssetCatalog::load(&LoadInput {
            root_manifest: root,
            mod_version: "0.1.0",
            capabilities: CapabilityTable::embedded(),
            limits: AssetsLimits::embedded(),
            whitelist: white(),
            pack_reader: &reader,
        })
    }

    #[test]
    fn embedded_defaults_pass_checksum_and_limits() {
        for raw in EMBEDDED_PACKS {
            let pack = AssetPack::parse(raw).unwrap();
            let root = Json::parse(raw).unwrap();
            assert_eq!(pack.content_hash, canonical_digest_without_key(&root, "content_hash"),
                "checksum mismatch for {}", pack.pack_id);
            assert!(pack.entries.len() <= AssetsLimits::embedded().max_entries_per_pack);
        }
        assert!(RootManifest::parse(EMBEDDED_ROOT_MANIFEST).is_ok());
    }

    #[test]
    fn embedded_catalog_loads_162_looks_and_logs_sequence() {
        let c = AssetCatalog::load_embedded();
        assert!(c.rejections().is_empty(), "{:?}", c.rejections());
        assert_eq!(c.list(AssetKind::Outfit, "dog").len(), 132);
        assert_eq!(c.list(AssetKind::Outfit, "cat").len(), 14);
        assert_eq!(c.list(AssetKind::Outfit, "alligator").len(), 16);
        assert_eq!(c.embedded_count(), 162 + 6 + 2 + 3 + 3 + 2 + 1 + 1);
        assert!(c.logs()[0].starts_with("assets: embedded loaded schema=1 entries="));
        assert!(c.logs().last().unwrap().starts_with("assets: catalog ready total="));
        assert_eq!(c.validate(), Vec::<AssetError>::new());
        assert_eq!(c.open_binary("pets.outfit.dog.0"), Err(AssetError::BinaryInjectionDisabled));
    }

    #[test]
    fn outfit_view_is_single_truth_source() {
        let c = AssetCatalog::load_embedded();
        let view = c.outfit_catalog();
        assert_eq!(view.len(), c.list(AssetKind::Outfit, "").len());
        let first = &view[0];
        assert_eq!(first.id, AssetProvider::resolve(&c, first.id).unwrap().id);
        assert!(first.look.is_some());
        assert!(!first.verified);
        let via_trait = PetOutfitProvider::resolve_outfit(&c, first.id).unwrap();
        assert_eq!(via_trait.id, first.id);
        assert_eq!(via_trait.look, first.look);
        assert!(crate::ports_assets::as_model_outfit(first.entry).is_some());
    }

    #[test]
    fn deterministic_load_order_by_pack_id() {
        let a = pack_with(&[valid_entry("pets.pack.a.1")], "pets.pack.a", "0.1.0");
        let b = pack_with(&[valid_entry("pets.pack.b.1")], "pets.pack.b", "0.1.0");
        let root = root_with(&[("pets.pack.b", "b.json"), ("pets.pack.a", "a.json")]);
        let c = catalog_with(&root, vec![("b.json".into(), b), ("a.json".into(), a)]);
        assert!(c.rejections().is_empty(), "{:?}", c.rejections());
        let loaded: Vec<&str> = c.logs().iter()
            .filter(|l| l.starts_with("assets: pack loaded") && l.contains("pets.pack."))
            .map(|l| l.split("id=").nth(1).unwrap().split_whitespace().next().unwrap())
            .collect();
        assert_eq!(loaded, ["pets.pack.a", "pets.pack.b"]);
        assert_eq!(c.meta("pets.pack.a.1").unwrap().pack_id.as_deref(), Some("pets.pack.a"));
    }

    #[test]
    fn reject_tampered_content_hash() {
        let pack = pack_with(&[valid_entry("pets.bad.hash.1")], "pets.bad.hash", "0.1.0")
            .replace("\"content_hash\":\"sha256:", "\"content_hash\":\"sha256:0");
        let root = root_with(&[("pets.bad.hash", "bad.json")]);
        let c = catalog_with(&root, vec![("bad.json".into(), pack)]);
        assert_eq!(c.rejections()[0].error, AssetError::ChecksumMismatch);
        assert!(c.logs().iter().any(|l| l.contains("reason=checksum_mismatch")));
        assert!(c.logs().iter().any(|l| l.starts_with("assets: fallback embedded schema=1 reason=checksum_mismatch")));
        assert_eq!(c.embedded_count(), AssetProvider::catalog(&c).len());
    }

    #[test]
    fn reject_duplicate_id() {
        let pack = pack_with(&[valid_entry("pets.outfit.crm_dog_boxer_f_00.4C051B3F")], "pets.dup", "0.1.0");
        let root = root_with(&[("pets.dup", "dup.json")]);
        let c = catalog_with(&root, vec![("dup.json".into(), pack)]);
        assert_eq!(c.rejections()[0].error, AssetError::DuplicateId);
        assert!(c.logs().iter().any(|l| l.contains("reason=duplicate_id")));
    }

    #[test]
    fn reject_unknown_native_ref() {
        let mut e = valid_entry("pets.unknown.native.1");
        if let Json::Obj(m) = &mut e {
            m.insert("native_refs".into(), Json::parse(r#"{"look_hash32":"0xDEADBEEF"}"#).unwrap());
        }
        let pack = pack_with(&[e], "pets.unknown.native", "0.1.0");
        let root = root_with(&[("pets.unknown.native", "u.json")]);
        let c = catalog_with(&root, vec![("u.json".into(), pack)]);
        assert_eq!(c.rejections()[0].error, AssetError::UnknownNativeRef);
        assert!(c.logs().iter().any(|l| l.contains("reason=unknown_native_ref")));
    }

    #[test]
    fn reject_horse_can_attack_true() {
        let e = Json::parse(r#"{"id":"pets.patch.horse.attack","kind":"species_patch","species":["horse"],"display_key":"asset.pets.patch.horse","native_refs":{},"constraints":{"can_attack":true},"asset_path":null,"enabled":true}"#).unwrap();
        let pack = pack_with(&[e], "pets.horse.attack", "0.1.0");
        let root = root_with(&[("pets.horse.attack", "h.json")]);
        let c = catalog_with(&root, vec![("h.json".into(), pack)]);
        assert_eq!(c.rejections()[0].error, AssetError::CapabilityEscalation);
        assert!(c.logs().iter().any(|l| l.contains("reason=capability_escalation")));
    }

    #[test]
    fn reject_non_null_asset_path_and_always_disable_binary() {
        let e = Json::parse(r#"{"id":"pets.binary.1","kind":"outfit","species":["dog"],"display_key":"asset.pets.binary","native_refs":{},"constraints":{},"asset_path":"assets/custom.ytd","enabled":true}"#).unwrap();
        let pack = pack_with(&[e], "pets.binary", "0.1.0");
        let root = root_with(&[("pets.binary", "b.json")]);
        let c = catalog_with(&root, vec![("b.json".into(), pack)]);
        assert_eq!(c.rejections()[0].error, AssetError::BinaryInjectionDisabled);
        assert_eq!(c.open_binary("anything"), Err(AssetError::BinaryInjectionDisabled));
    }

    #[test]
    fn reject_version_too_new_and_corrupt_root() {
        let pack = pack_with(&[valid_entry("pets.v.1")], "pets.v", "9.9.9");
        let root = root_with(&[("pets.v", "v.json")]);
        let c = catalog_with(&root, vec![("v.json".into(), pack)]);
        assert_eq!(c.rejections()[0].error, AssetError::VersionTooNew);
        assert!(c.logs().iter().any(|l| l.contains("reason=version_too_new")));
        assert!(semver_gt("9.9.9", "0.1.0"));
        let bad_root = "{\"schema_version\":1,\"packs\":[],\"content_hash\":\"sha256:dead\"}";
        let c2 = catalog_with(bad_root, vec![]);
        assert_eq!(c2.rejections()[0].error, AssetError::ChecksumMismatch);
        assert_eq!(c2.embedded_count(), AssetProvider::catalog(&c2).len());
    }

    #[test]
    fn reject_schema_mismatch() {
        let mut root = Json::Obj(BTreeMap::from([
            ("schema_version".into(), Json::Num(9)),
            ("pack_id".into(), Json::Str("pets.bad.schema".into())),
            ("version".into(), Json::Str("1.0.0".into())),
            ("min_mod_version".into(), Json::Str("0.1.0".into())),
            ("author".into(), Json::Str("test".into())),
            ("entries".into(), Json::Arr(vec![])),
        ]));
        sign(&mut root, "content_hash");
        let text = root.canonical();
        let root_m = root_with(&[("pets.bad.schema", "s.json")]);
        let c = catalog_with(&root_m, vec![("s.json".into(), text)]);
        assert_eq!(c.rejections()[0].error, AssetError::SchemaMismatch);
    }

    #[test]
    fn rejected_pack_does_not_affect_valid_pack() {
        let bad = pack_with(&[valid_entry("pets.ok.1")], "pets.bad", "0.1.0")
            .replace("sha256:", "sha256:1");
        let good = pack_with(&[valid_entry("pets.ok.2")], "pets.good", "0.1.0");
        let root = root_with(&[("pets.bad", "bad.json"), ("pets.good", "good.json")]);
        let c = catalog_with(&root, vec![("bad.json".into(), bad), ("good.json".into(), good)]);
        assert_eq!(c.rejections().len(), 1);
        assert!(c.resolve("pets.ok.2").is_ok());
        assert_eq!(c.resolve("pets.ok.1"), Err(AssetLookupError::NotFound));
        assert_eq!(AssetProvider::resolve(&c, "pets.ok.1").unwrap_err(), AssetError::SchemaMismatch);
    }

    #[test]
    fn reject_invalid_semver_with_explicit_reason() {
        for bad in ["", "abc", "1.2", "1.2.3.4", "1.x.0", "4294967296.0.0", "0.1.-2"] {
            assert_eq!(parse_semver(bad), None, "{bad}");
            assert!(!semver_gt(bad, "0.1.0"));
            let pack = pack_with(&[valid_entry("pets.semver.1")], "pets.semver", bad);
            let root = root_with(&[("pets.semver", "s.json")]);
            let c = catalog_with(&root, vec![("s.json".into(), pack)]);
            assert_eq!(c.rejections()[0].error, AssetError::SchemaMismatch);
            assert_eq!(c.rejections()[0].detail, "invalid_semver");
            assert!(c.logs().iter().any(|l| l.contains("reason=invalid_semver")));
            assert!(c.logs().iter().any(|l| l.starts_with(
                "assets: fallback embedded schema=1 reason=invalid_semver")));
        }
        assert_eq!(parse_semver("0.2.0"), Some([0, 2, 0]));
        assert!(semver_gt("0.2.0", "0.1.0"));
    }

    #[test]
    fn reject_deeply_nested_json_before_recursive_limit_check() {
        let mut deep = "1".to_string();
        for _ in 0..32 { deep = format!("{{\"a\":{deep}}}"); }
        let entry = format!(
            r#"{{"id":"pets.deep.1","kind":"prop","species":["dog"],"display_key":"asset.pets.deep","native_refs":{{}},"constraints":{deep},"asset_path":null,"enabled":true}}"#);
        let mut root = Json::parse(&format!(
            r#"{{"schema_version":1,"pack_id":"pets.deep","version":"1.0.0","min_mod_version":"0.1.0","author":"test","entries":[{entry}]}}"#)).unwrap();
        sign(&mut root, "content_hash");
        let pack = root.canonical();
        let root_m = root_with(&[("pets.deep", "deep.json")]);
        let c = catalog_with(&root_m, vec![("deep.json".into(), pack)]);
        assert_eq!(c.rejections()[0].error, AssetError::SchemaMismatch);
        assert_eq!(c.rejections()[0].detail, "invalid json / depth");
        assert_eq!(c.embedded_count(), AssetProvider::catalog(&c).len());
    }

    #[test]
    fn limits_are_data_driven() {
        let mut l = AssetsLimits::embedded();
        l.max_id_len = 4;
        let reader = |_: &str| -> Option<String> { None };
        let c = AssetCatalog::load(&LoadInput {
            root_manifest: EMBEDDED_ROOT_MANIFEST,
            mod_version: "0.1.0",
            capabilities: CapabilityTable::embedded(),
            limits: l,
            whitelist: white(),
            pack_reader: &reader,
        });
        assert!(!c.rejections().is_empty());
        assert!(c.rejections().iter().all(|r| r.error == AssetError::SchemaMismatch));
    }
}
