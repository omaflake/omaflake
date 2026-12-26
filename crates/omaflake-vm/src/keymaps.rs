// SPDX-License-Identifier: AGPL-3.0-or-later
//! Key binding sets (plan B141, B142): data (`keymap.toml`, schema keymap/v2) that gives keys to the actions modules
//! offer – `[keys."<author>/<name>"]` tables of action → key, keys, or `{ key, after }` (plan B147). A module works without any set (its module.toml has a
//! default key for each action); a recipe names sets in order and a later one wins for the same action. They come from
//! the sources' catalogs (`keymaps/<author>/<name>/`) and are installed into `<data>/keymaps/` (`parts::PartStore`),
//! or used as they are on disk from a local folder source.

use omaflake_core::keymaps::Keymap;
use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use crate::parts::PartStore;
use crate::paths::{Paths, Settings};
use crate::recipe_sources::{LocalSource, SourceClient};
use omaflake_core::catalog::RecipeCatalog;
use omaflake_core::error::{IoContext, Result};
use omaflake_core::parts::PartKind;
use omaflake_core::{codes, vm_err};

#[derive(Debug, Clone)]
pub struct KeymapStore {
    pub paths: Paths,
}

impl KeymapStore {
    pub fn new(paths: Paths) -> Self {
        KeymapStore { paths }
    }

    fn parts(&self) -> PartStore {
        PartStore::new(self.paths.clone(), PartKind::Keymap)
    }

    /// Reads a folder with keymap.toml
    pub fn read(id: &str, folder: &Path, source: String, hash: Option<String>) -> Result<Keymap> {
        let file = folder.join("keymap.toml");
        let text = fs::read_to_string(&file).with_path(&file)?;
        Keymap::parse(id, &text, folder, source, hash)
    }

    pub fn list_with_errors(&self, settings: &Settings) -> (Vec<Keymap>, Vec<(String, String)>) {
        let mut out = Vec::new();
        let mut errors = Vec::new();
        for e in self.parts().entries(settings) {
            match Self::read(&e.id, &e.folder, e.source, e.installed.map(|i| i.hash)) {
                Ok(k) => out.push(k),
                Err(err) => errors.push((e.id, err.to_string())),
            }
        }
        (out, errors)
    }

    pub fn list(&self, settings: &Settings) -> Vec<Keymap> {
        self.list_with_errors(settings).0
    }

    pub fn find(&self, settings: &Settings, reference: &str) -> Option<Keymap> {
        let id = PartKind::Keymap.id_of(reference, None)?;
        self.list(settings).into_iter().find(|k| k.id == id)
    }

    pub fn installed(&self) -> BTreeMap<String, omaflake_core::parts::InstalledPart> {
        self.parts().installed()
    }

    pub fn install(&self, id: &str, catalog: &RecipeCatalog, client: &SourceClient) -> Result<Keymap> {
        let Some(entry) = catalog.keymaps.iter().find(|k| k.id == id) else {
            return Err(vm_err!(codes::NOT_FOUND, "{} is not in {}", id, client.source.display_name()));
        };
        let source = client.source.id();
        let folder = self
            .parts()
            .install(&entry.part(), client, |work| Self::read(id, work, source.clone(), None).map(|_| ()))?;
        Self::read(id, &folder, source, Some(entry.hash.clone()))
    }

    pub fn remove(&self, id: &str) -> Result<()> {
        self.parts().remove(id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::temp_paths;
    use omaflake_core::models::RecipeSourceKind;
    use omaflake_core::recipe_sources::RecipeSource;

    #[test]
    fn a_local_set() {
        let (_t, paths) = temp_paths();
        let src = tempfile::tempdir().unwrap();
        let f = src.path().join("keymaps/alice/vim");
        fs::create_dir_all(&f).unwrap();
        fs::write(
            f.join("keymap.toml"),
            "\"$schema\" = \"https://omaflake.dev/schema/keymap/v2.json\"\nversion = \"1.0.0\"\ntitle = \"Vim\"\n\
             description = \"x\"\n[keys.\"omaflake/hyprland\"]\nterminal = \"Super+t\"\n",
        )
        .unwrap();
        let mut s = Settings::load(&paths);
        s.sources =
            Some(vec![RecipeSource::new(RecipeSourceKind::Folder, &src.path().to_string_lossy(), None, None, None)]);
        s.save(&paths).unwrap();
        let k = KeymapStore::new(paths).find(&s, "alice/vim").unwrap();
        assert_eq!((k.title.as_str(), k.keys["omaflake/hyprland"]["terminal"].describe().as_str()), ("Vim", "Super+t"));
    }
}
