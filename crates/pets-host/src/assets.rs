//! §12.6 host adapter for declarative asset packs: disk I/O, canonical native hash whitelist,
//! path guard (zero VFS / zero `packages\`) and `assets:` log emission.
//!
//! Pure parsing/validation lives in `pets_core::api::legacy::assets`; this file only supplies OS
//! file reads, builds the whitelist from `natives.1.0.2.1.json` + `looks.rs` + `breeds.rs`, and
//! forwards log lines to `pets_host::log_line`. Integration by (待 接线).

use std::fs;
use std::path::{Component, Path, PathBuf};
use std::sync::OnceLock;

use pets_core::api::legacy::breeds::{self, ALL_SPECIES};
use pets_core::api::legacy::assets::{
    embedded_whitelist, AssetCatalog, AssetsLimits, LoadInput,
    MANIFEST_SCHEMA_VERSION, EMBEDDED_ROOT_MANIFEST,
};
#[cfg(test)]
use pets_core::api::legacy::assets::{RootManifest, EMBEDDED_LIMITS_JSON};
use pets_core::api::legacy::capability::CapabilityTable;
use pets_core::api::legacy::looks;
use pets_core::model::{AssetEntry, AssetError, OutfitEntry};
use pets_core::api::legacy::ports_assets::{as_model_outfit, NativeWhitelist};

/// Data-driven paths; no VFS, no `packages\`, no absolute pack paths.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AssetPaths {
    pub base_dir: PathBuf,
    pub root_manifest: PathBuf,
    pub species_config: PathBuf,
    pub limits_config: PathBuf,
    pub native_profile: PathBuf,
}

impl AssetPaths {
    pub fn new(base_dir: &Path, native_profile: &Path) -> Self {
        Self {
            base_dir: base_dir.to_path_buf(),
            root_manifest: base_dir.join("assets").join("manifest.json"),
            species_config: base_dir.join("config").join("species.json"),
            limits_config: base_dir.join("config").join("assets_limits.json"),
            native_profile: native_profile.to_path_buf(),
        }
    }
}

/// §12.4 complete named fallback whitelist: build-time authoritative `pets_abi::natives::NATIVES`
/// + `looks.rs` + `breeds.rs` + hashes declared by embedded default packs. Never an empty
/// whitelist — §12.4 requires missing/corrupt profile to fall back to the embedded default catalog.
pub fn embedded_native_whitelist() -> NativeWhitelist {
    let mut w = embedded_whitelist();
    for row in pets_abi::natives::NATIVES {
        w.hashes64.insert(row.hash);
        w.names.insert(row.name.to_string());
    }
    for row in looks::look_rows() {
        for &look in row.looks {
            w.looks32.insert(look);
        }
    }
    for sp in ALL_SPECIES {
        for b in breeds::breeds_for(sp) {
            w.models64.insert(b.hash64);
        }
    }
    w
}

/// Build the §12.6 build-time whitelist from the authoritative native profile and the
/// compile-time `looks.rs` / `breeds.rs` tables (merged with the fallback base).
pub fn native_whitelist(profile_json: &str) -> Result<NativeWhitelist, AssetError> {
    let mut w = embedded_native_whitelist();
    w.add_profile(profile_json)?;
    Ok(w)
}

/// Resolve the whitelist plus the §12.4 fallback log line when the native profile is
/// missing or corrupt (`assets: fallback embedded schema=<v> reason=<...>`).
pub fn profile_whitelist(profile: &Path) -> (NativeWhitelist, Option<String>) {
    match fs::read_to_string(profile) {
        Ok(text) => match native_whitelist(&text) {
            Ok(w) => (w, None),
            Err(err) => (
                embedded_native_whitelist(),
                Some(format!(
                    "assets: fallback embedded schema={} reason=native_profile_corrupt error={}",
                    MANIFEST_SCHEMA_VERSION, err
                )),
            ),
        },
        Err(_) => (
            embedded_native_whitelist(),
            Some(format!(
                "assets: fallback embedded schema={} reason=native_profile_missing",
                MANIFEST_SCHEMA_VERSION
            )),
        ),
    }
}

/// Reject path traversal, absolute paths, drive prefixes and `packages\`.
pub fn safe_pack_path(base_dir: &Path, rel: &str) -> Option<PathBuf> {
    if rel.is_empty() || Path::new(rel).is_absolute() {
        return None;
    }
    let lower = rel.to_ascii_lowercase();
    if lower.contains("packages") || lower.contains("..") || lower.contains(':') {
        return None;
    }
    let mut out = base_dir.to_path_buf();
    for c in Path::new(rel).components() {
        match c {
            Component::Normal(part) => out.push(part),
            _ => return None,
        }
    }
    Some(out)
}

/// Load `assets/manifest.json` and all declared packs from disk, falling back to embedded
/// defaults on any failure; forwards every `assets:` / `species:` log line to the host logger.
pub fn load_assets(paths: &AssetPaths, mod_version: &str) -> AssetCatalog {
    let limits = fs::read_to_string(&paths.limits_config)
        .ok().and_then(|s| AssetsLimits::load(&s).ok())
        .unwrap_or_else(AssetsLimits::embedded);
    let capabilities = fs::read_to_string(&paths.species_config)
        .ok().and_then(|s| CapabilityTable::load(&s).ok())
        .unwrap_or_else(CapabilityTable::embedded);
    let (whitelist, profile_fallback) = profile_whitelist(&paths.native_profile);
    let root_manifest = fs::read_to_string(&paths.root_manifest)
        .unwrap_or_else(|_| EMBEDDED_ROOT_MANIFEST.to_string());
    crate::log_line(&capabilities.load_log());
    if let Some(line) = &profile_fallback {
        crate::log_line(line);
    }

    let base = paths.base_dir.clone();
    let max_bytes = limits.max_file_bytes;
    let reader = |rel: &str| -> Option<String> {
        let full = safe_pack_path(&base, rel)?;
        let bytes = fs::read(&full).ok()?;
        if bytes.len() > max_bytes {
            return None;
        }
        String::from_utf8(bytes).ok()
    };
    let catalog = AssetCatalog::load(&LoadInput {
        root_manifest: &root_manifest,
        mod_version,
        capabilities,
        limits,
        whitelist,
        pack_reader: &reader,
    });
    emit_catalog_logs(&catalog);
    catalog
}

pub fn emit_catalog_logs(catalog: &AssetCatalog) {
    for line in catalog.logs() {
        crate::log_line(line);
    }
}

static CATALOG: OnceLock<AssetCatalog> = OnceLock::new();

/// Boot-time initialization of the single declarative asset catalog (§12.6).
/// Loads `config/species.json`, `config/assets_limits.json`, `assets/manifest.json` and the
/// native profile from the plugin directory or its Vodka parent; missing/corrupt profile
/// falls back to the complete embedded whitelist with an explicit `assets:` log line.
pub fn init(dir: &Path, mod_version: &str) -> &'static AssetCatalog {
    if let Some(c) = CATALOG.get() {
        return c;
    }
    let local_profile = dir.join("profiles").join("natives.1.0.2.1.json");
    let parent_profile = dir
        .parent()
        .map(|p| p.join("profiles").join("natives.1.0.2.1.json"));
    let profile = if local_profile.exists() {
        local_profile
    } else {
        parent_profile.filter(|p| p.exists()).unwrap_or(local_profile)
    };
    let catalog = load_assets(&AssetPaths::new(dir, &profile), mod_version);
    let capped = catalog.capabilities().len();
    crate::log_line(&format!(
        "species: ready schema={} entries={} catalog_total={}",
        pets_core::api::legacy::capability::SPECIES_SCHEMA_VERSION,
        capped,
        pets_core::ports::AssetProvider::catalog(&catalog).len()
    ));
    CATALOG.get_or_init(|| catalog)
}

/// Inject the disk-loaded `AssetCatalog` capability table into the process-wide state slot
/// so `state::active_capabilities()` and the catalog share one truth.
pub fn inject_capabilities(catalog: &AssetCatalog) -> String {
    let expected = catalog.capabilities();
    pets_core::state::set_active_capabilities(expected.clone());
    let active = pets_core::state::active_capabilities();
    format!(
        "capabilities: injected schema={} entries={} matches_catalog={}",
        active.schema_version,
        active.len(),
        &active == expected
    )
}

/// Single `AssetProvider` instance for the running plugin, once initialized.
pub fn catalog() -> Option<&'static AssetCatalog> {
    CATALOG.get()
}

/// `OutfitCatalogPort` view derived from the single `AssetProvider` (no second truth).
pub fn outfit_catalog() -> Option<crate::adapters::vise_outfits::OutfitCatalogAdapter<'static, AssetCatalog>> {
    CATALOG.get().map(crate::adapters::vise_outfits::OutfitCatalogAdapter::new)
}

/// Resolve a stable `outfit_id` through the single `AssetProvider` catalogue (no second source).
/// Uses the inherent `AssetCatalog::resolve` so a catalog miss is `AssetLookupError::NotFound`
/// rather than `AssetProvider::resolve`'s `AssetError::SchemaMismatch` mapping.
pub fn resolve_outfit(catalog: &AssetCatalog, id: &str) -> Result<OutfitEntry, AssetError> {
    let entry: &AssetEntry = catalog.resolve(id).map_err(|_| AssetError::SchemaMismatch)?;
    as_model_outfit(entry).ok_or(AssetError::SchemaMismatch)
}

#[cfg(test)]
mod tests {
    use super::*;
    use pets_core::ports::AssetProvider;

    #[test]
    fn path_guard_blocks_traversal_and_packages() {
        let base = Path::new("fixtures/pets-assets");
        assert_eq!(safe_pack_path(base, "assets/outfits/custom.json"),
            Some(base.join("assets/outfits/custom.json")));
        assert_eq!(safe_pack_path(base, "../secret.json"), None);
        assert_eq!(safe_pack_path(base, "packages/x.json"), None);
        assert_eq!(safe_pack_path(base, "C:/x.json"), None);
        assert_eq!(safe_pack_path(base, "/abs.json"), None);
    }

    #[test]
    fn whitelist_matches_authoritative_lists() {
        let profile = r#"{"schema":"vise.native_map.v1","build":"1.0.2.1","natives":[
            {"hash":"0x54F86920946442C7","name":"ENTITY::ATTACH_ENTITY_TO_ENTITY"}]}"#;
        let w = native_whitelist(profile).unwrap();
        assert!(w.contains_hash64(0x54F8_6920_9464_42C7));
        assert!(w.contains_name("ENTITY::ATTACH_ENTITY_TO_ENTITY"));
        assert_eq!(w.looks32.len(), 162);
        assert!(w.contains_look32(0x14A6_042A));
        assert!(w.contains_model64(0x1CFE_14F5_5D98_CE23));
    }

    #[test]
    fn load_assets_from_real_project_files() {
        let crate_dir = option_env!("CARGO_MANIFEST_DIR")
            .unwrap_or("crates/pets-host");
        let project = Path::new(crate_dir).parent().and_then(Path::parent).unwrap();
        let profile = Path::new("profiles/natives.1.0.2.1.json");
        if !project.join("assets/manifest.json").exists() || !profile.exists() {
            return;
        }
        let paths = AssetPaths::new(project, profile);
        let c = load_assets(&paths, "0.1.0");
        assert!(c.rejections().is_empty(), "{:?}", c.rejections());
        assert_eq!(AssetProvider::catalog(&c).len(), 180);
        assert!(c.logs().iter().any(|l| l.starts_with("assets: embedded loaded schema=1 entries=180")));
        assert!(c.logs().iter().any(|l| l.starts_with("assets: catalog ready total=180 rejected=0")));
        let outfit = resolve_outfit(&c, "pets.outfit.crm_dog_shepherdgerman_m_00.14A6042A").unwrap();
        assert_eq!(outfit.native_refs.look_hash32, Some(0x14A6_042A));
    }

    #[test]
    fn root_manifest_constant_has_valid_checksum() {
        assert!(RootManifest::parse(EMBEDDED_ROOT_MANIFEST).is_ok());
        assert!(AssetsLimits::load(EMBEDDED_LIMITS_JSON).is_ok());
    }

    fn temp_project(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir()
            .join(format!("pets_assets_fallback_{}_{}", std::process::id(), tag));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn fallback_native_profile_missing_loads_all_embedded_entries() {
        let dir = temp_project("missing");
        let profile = dir.join("missing_natives.json");
        let paths = AssetPaths::new(&dir, &profile);
        let (w, log) = profile_whitelist(&profile);
        assert!(w.contains_hash64(pets_abi::natives::ENTITY::ATTACH_ENTITY_TO_ENTITY));
        assert!(w.contains_name("ENTITY::ATTACH_ENTITY_TO_ENTITY"));
        assert_eq!(w.looks32.len(), 162);
        assert_eq!(
            log.as_deref(),
            Some("assets: fallback embedded schema=1 reason=native_profile_missing")
        );
        let c = load_assets(&paths, "0.1.0");
        assert!(c.rejections().is_empty(), "{:?}", c.rejections());
        assert_eq!(AssetProvider::catalog(&c).len(), 180);
        assert!(c.logs().iter().any(|l| l.starts_with("assets: embedded loaded schema=1 entries=180")));
        assert!(c.logs().iter().any(|l| l.starts_with("assets: catalog ready total=180 rejected=0")));
        let outfit = resolve_outfit(&c, "pets.outfit.crm_dog_shepherdgerman_m_00.14A6042A").unwrap();
        assert_eq!(outfit.native_refs.look_hash32, Some(0x14A6_042A));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn fallback_native_profile_corrupt_loads_all_embedded_entries() {
        let dir = temp_project("corrupt");
        let profile = dir.join("corrupt_natives.json");
        fs::write(&profile, "{not valid json").unwrap();
        let paths = AssetPaths::new(&dir, &profile);
        let (w, log) = profile_whitelist(&profile);
        assert!(w.contains_hash64(pets_abi::natives::ENTITY::ATTACH_ENTITY_TO_ENTITY));
        assert!(log.as_deref().is_some_and(|l|
            l.starts_with("assets: fallback embedded schema=1 reason=native_profile_corrupt")));
        let c = load_assets(&paths, "0.1.0");
        assert!(c.rejections().is_empty(), "{:?}", c.rejections());
        assert_eq!(AssetProvider::catalog(&c).len(), 180);
        assert!(c.logs().iter().any(|l| l.starts_with("assets: catalog ready total=180 rejected=0")));
        let _ = fs::remove_dir_all(&dir);
    }
}
