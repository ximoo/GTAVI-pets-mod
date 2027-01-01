//! `OutfitCatalogPort` adapter over the single `AssetProvider` catalogue (§12.6 / §5.5).
//!
//! `OutfitCatalog` / `PetOutfitProvider` is a *view* of `AssetEntry` rows, never a second
//! truth: `entries` / `find` derive `model::OutfitEntry` on demand from `AssetProvider`.

use pets_core::api::legacy::ports_assets::{as_model_outfit, PetOutfitProvider};
use pets_core::model::{AssetId, OutfitEntry};
use pets_core::ports::{AssetProvider, OutfitCatalogPort};

/// Zero-storage `OutfitCatalogPort` view over any `AssetProvider` (typically `AssetCatalog`).
pub struct OutfitCatalogAdapter<'a, T: AssetProvider + ?Sized> {
    catalog: &'a T,
}

impl<'a, T: AssetProvider + ?Sized> OutfitCatalogAdapter<'a, T> {
    pub fn new(catalog: &'a T) -> Self {
        Self { catalog }
    }
}

impl<T: AssetProvider + ?Sized> OutfitCatalogPort for OutfitCatalogAdapter<'_, T> {
    fn entries(&self, species: &str) -> Vec<OutfitEntry> {
        self.catalog
            .outfit_catalog()
            .into_iter()
            .filter(|v| species.is_empty() || v.species.iter().any(|s| s == species))
            .filter_map(|v| as_model_outfit(v.entry))
            .collect()
    }

    fn find(&self, id: &AssetId) -> Option<OutfitEntry> {
        let view = self.catalog.resolve_outfit(id.as_str())?;
        as_model_outfit(view.entry)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pets_core::api::legacy::assets::{AssetCatalog, AssetsLimits, LoadInput, RootManifest};
    use pets_core::api::legacy::capability::CapabilityTable;
    use pets_core::api::legacy::ports_assets::NativeWhitelist;

    fn catalog() -> AssetCatalog {
        AssetCatalog::load(&LoadInput {
            root_manifest: pets_core::api::legacy::assets::EMBEDDED_ROOT_MANIFEST,
            mod_version: "0.1.0",
            capabilities: CapabilityTable::embedded(),
            limits: AssetsLimits::embedded(),
            whitelist: crate::assets::embedded_native_whitelist(),
            pack_reader: &|_| None,
        })
    }

    #[test]
    fn outfit_view_derives_from_single_asset_provider() {
        let c = catalog();
        let view = OutfitCatalogAdapter::new(&c);
        let for_dog = view.entries("dog");
        assert!(!for_dog.is_empty());
        assert_eq!(for_dog.len(), AssetProvider::list(&c, pets_core::model::AssetKind::Outfit, "dog").len());
        let first = &for_dog[0];
        assert_eq!(view.find(&first.id), Some(first.clone()));
        assert_eq!(view.find(&"missing.outfit.id".to_string()), None);
    }
}
