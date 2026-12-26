// SPDX-License-Identifier: AGPL-3.0-or-later
//! Modules (plan B141, B142): what is in a recipe – a desktop, a terminal, an editor, LaTeX … – as Nix (`default.nix`)
//! with a description (`module.toml`, schema module/v2): its version, the capabilities it provides and needs, the
//! modules it enhances, and the actions people can bind keys to, each with a default key. They come from the sources'
//! catalogs (`modules/<author>/<platform>/<name>/`) and are installed into `<data>/modules/` (`parts::PartStore`), or
//! used as they are on disk from a local folder source. Modules are code: only reviewed sources should provide them.
//!
//! Capabilities are a short, fixed list in each catalog (`capabilities.toml`): what "needs a pdf-viewer" means, and
//! which are exclusive (two providers in one recipe are incompatible). omaflake keeps the last catalog's list it saw
//! (`<data>/modules/.capabilities.json`) and reads a local folder's `capabilities.toml`.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use serde::Deserialize;

use crate::file_format::write_atomic;
use crate::parts::PartStore;
use crate::paths::{Paths, Settings};
use crate::recipe_sources::{LocalSource, SourceClient};
use omaflake_core::catalog::RecipeCatalog;
use omaflake_core::error::{IoContext, Result};
use omaflake_core::models::{GuestKind, RecipeSourceKind};
use omaflake_core::modules::{Capability, Module};
use omaflake_core::parts::PartKind;
use omaflake_core::{codes, vm_err};

/// The modules omaflake can use
#[derive(Debug, Clone)]
pub struct ModuleStore {
    pub paths: Paths,
}

impl ModuleStore {
    pub fn new(paths: Paths) -> Self {
        ModuleStore { paths }
    }

    fn parts(&self) -> PartStore {
        PartStore::new(self.paths.clone(), PartKind::Module)
    }

    /// Reads a module's folder: module.toml, checked to be a module this omaflake reads, and its default.nix there
    pub fn read(id: &str, folder: &Path, source: String, hash: Option<String>) -> Result<Module> {
        let file = folder.join("module.toml");
        let text = fs::read_to_string(&file).with_path(&file)?;
        Module::parse(id, &text, folder, folder.join("default.nix").exists(), source, hash)
    }

    /// Every module omaflake can use, and those that could not be read: (id, message)
    pub fn list_with_errors(&self, settings: &Settings) -> (Vec<Module>, Vec<(String, String)>) {
        let mut out = Vec::new();
        let mut errors = Vec::new();
        for e in self.parts().entries(settings) {
            match Self::read(&e.id, &e.folder, e.source, e.installed.map(|i| i.hash)) {
                Ok(m) => out.push(m),
                Err(err) => errors.push((e.id, err.to_string())),
            }
        }
        (out, errors)
    }

    pub fn list(&self, settings: &Settings) -> Vec<Module> {
        self.list_with_errors(settings).0
    }

    /// A module of `platform` by "<author>/<name>" or its id
    pub fn find(&self, settings: &Settings, reference: &str, platform: GuestKind) -> Option<Module> {
        let id = PartKind::Module.id_of(reference, Some(platform))?;
        self.list(settings).into_iter().find(|m| m.id == id)
    }

    pub fn installed(&self) -> BTreeMap<String, omaflake_core::parts::InstalledPart> {
        self.parts().installed()
    }

    /// Downloads a module from a catalog and keeps it (and the catalog's capabilities)
    pub fn install(&self, id: &str, catalog: &RecipeCatalog, client: &SourceClient) -> Result<Module> {
        let Some(entry) = catalog.modules.iter().find(|m| m.id == id) else {
            return Err(vm_err!(codes::NOT_FOUND, "{} is not in {}", id, client.source.display_name()));
        };
        let source = client.source.id();
        let folder = self
            .parts()
            .install(&entry.part(), client, |work| Self::read(id, work, source.clone(), None).map(|_| ()))?;
        self.remember_capabilities(&catalog.capabilities)?;
        Self::read(id, &folder, source, Some(entry.hash.clone()))
    }

    /// Removes an installed module
    pub fn remove(&self, id: &str) -> Result<()> {
        self.parts().remove(id)
    }

    fn capabilities_file(&self) -> PathBuf {
        self.parts().dir().join(".capabilities.json")
    }

    /// Keeps a catalog's capabilities (the official catalog's win over others' for the same name)
    pub fn remember_capabilities(&self, from: &BTreeMap<String, Capability>) -> Result<()> {
        if from.is_empty() {
            return Ok(());
        }
        let mut known = self.saved_capabilities();
        for (k, v) in from {
            known.insert(k.clone(), v.clone());
        }
        let file = self.capabilities_file();
        if let Some(dir) = file.parent() {
            fs::create_dir_all(dir).with_path(dir)?;
        }
        write_atomic(&file, &omaflake_core::json::value_to_pretty(&serde_json::to_value(&known)?, false))
    }

    fn saved_capabilities(&self) -> BTreeMap<String, Capability> {
        fs::read(self.capabilities_file()).ok().and_then(|d| serde_json::from_slice(&d).ok()).unwrap_or_default()
    }

    /// The capabilities omaflake knows: the local folders' capabilities.toml, then those kept from catalogs
    pub fn capabilities(&self, settings: &Settings) -> BTreeMap<String, Capability> {
        #[derive(Deserialize)]
        struct File {
            #[serde(default)]
            capabilities: BTreeMap<String, Capability>,
        }
        let mut out = self.saved_capabilities();
        for s in settings.recipe_sources() {
            if s.is_enabled() && s.kind == RecipeSourceKind::Folder {
                let path = Path::new(&s.location).join("capabilities.toml");
                if let Some(f) = fs::read_to_string(&path).ok().and_then(|t| toml::from_str::<File>(&t).ok()) {
                    out.extend(f.capabilities);
                }
            }
        }
        out
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::testing::temp_paths;
    use omaflake_core::models::RecipeSourceKind;
    use omaflake_core::recipe_sources::RecipeSource;

    pub(crate) fn module_toml(provides: &[&str], needs: &[&str], actions: &[(&str, &str)]) -> String {
        let list = |l: &[&str]| l.iter().map(|x| format!("\"{x}\"")).collect::<Vec<_>>().join(", ");
        let mut s = format!(
            "\"$schema\" = \"https://omaflake.dev/schema/module/v2.json\"\nversion = \"1.2.0\"\ntitle = \"T\"\n\
             description = \"D\"\ndescription_de = \"De\"\nprovides = [{}]\nneeds = [{}]\n",
            list(provides),
            list(needs)
        );
        for (name, key) in actions {
            s.push_str(&format!("[actions.{name}]\ntitle = \"{name}\"\nkey = \"{key}\"\n"));
        }
        s
    }

    /// A module folder under `root` (a local source): modules/<author>/<platform>/<name>/
    pub(crate) fn put_module(root: &Path, author: &str, platform: &str, name: &str, toml: &str) -> PathBuf {
        let f = root.join("modules").join(author).join(platform).join(name);
        fs::create_dir_all(&f).unwrap();
        fs::write(f.join("module.toml"), toml).unwrap();
        fs::write(f.join("default.nix"), "{ ... }: { }\n").unwrap();
        f
    }

    /// module/v4's [[fields]] and [setup] (plan B206); v3's [[files]] as file fields of the build
    #[test]
    fn fields_of_v4_and_files_of_v3() {
        let src = tempfile::tempdir().unwrap();
        let head = |v: u8| {
            format!(
                "\"$schema\" = \"https://omaflake.dev/schema/module/v{v}.json\"\nversion = \"1.0.0\"\ntitle = \"T\"\n"
            )
        };
        let v4 = format!(
            "{}[setup]\ncommand = \"runner-setup\"\n\n[[fields]]\nname = \"url\"\ntype = \"text\"\nwhen = \"always\"\n\
             required = true\ntitle = \"URL\"\n\n[[fields]]\nname = \"n\"\ntype = \"number\"\nwhen = \"build\"\ntitle = \"N\"\n\
             min = 1\nmax = 9\ndefault = 3\n\n[[fields]]\nname = \"xcode\"\ntype = \"file\"\nwhen = \"build\"\ntitle = \"Xcode\"\n\
             store = \"Xcode.app\"\nhash = \"sha256-zs5OMdddog5+11qHlkkDMC7liJ4qllxmF4qiVy4zdf8=\"\n",
            head(4)
        );
        let dir = put_module(src.path(), "alice", "macos", "runner", &v4);
        let m = ModuleStore::read("alice.macos.runner", &dir, "s".into(), None).unwrap();
        assert_eq!(m.fields.iter().map(|f| f.name.as_str()).collect::<Vec<_>>(), ["url", "n", "xcode"]);
        assert_eq!(m.fields[1].default, Some(serde_json::json!(3)));
        assert_eq!(m.setup.as_ref().unwrap().command, "runner-setup");
        assert_eq!(m.files.len(), 1, "the build's file is a needed file");
        assert_eq!(m.files[0].name, "Xcode.app");
        // A secret at the build is refused; [[files]] in v4 too; [[fields]] in v3 too
        let bad = format!("{}[[fields]]\nname = \"t\"\ntype = \"secret\"\nwhen = \"build\"\ntitle = \"T\"\n", head(4));
        let dir = put_module(src.path(), "alice", "macos", "bad", &bad);
        let e = ModuleStore::read("alice.macos.bad", &dir, "s".into(), None).unwrap_err();
        assert!(e.message().contains("never built into an image"), "{}", e.message());
        let files = "[[files]]\nname = \"Xcode.app\"\nhash = \"sha256-zs5OMdddog5+11qHlkkDMC7liJ4qllxmF4qiVy4zdf8=\"\n";
        let dir = put_module(src.path(), "alice", "macos", "old", &format!("{}{files}", head(4)));
        assert!(ModuleStore::read("alice.macos.old", &dir, "s".into(), None).is_err());
        let dir = put_module(src.path(), "alice", "macos", "v3", &format!("{}{files}", head(3)));
        let m = ModuleStore::read("alice.macos.v3", &dir, "s".into(), None).unwrap();
        assert_eq!((m.fields.len(), m.fields[0].name.as_str(), m.files.len()), (1, "xcode_app", 1));
        let dir = put_module(src.path(), "alice", "macos", "v3f", &format!("{}[setup]\ncommand = \"x\"\n", head(3)));
        assert!(ModuleStore::read("alice.macos.v3f", &dir, "s".into(), None).is_err());
    }

    #[test]
    fn local_modules_and_capabilities() {
        let (_t, paths) = temp_paths();
        let src = tempfile::tempdir().unwrap();
        put_module(src.path(), "alice", "nixos", "zathura", &module_toml(&["pdf-viewer"], &[], &[]));
        put_module(src.path(), "alice", "nixos", "latex", &module_toml(&[], &["pdf-viewer"], &[("build", "Ctrl+b")]));
        put_module(src.path(), "alice", "macos", "broken", "title = 1");
        fs::write(
            src.path().join("capabilities.toml"),
            "[capabilities.pdf-viewer]\nexclusive = false\ndescription = \"x\"\n",
        )
        .unwrap();
        let mut s = Settings::load(&paths);
        s.sources =
            Some(vec![RecipeSource::new(RecipeSourceKind::Folder, &src.path().to_string_lossy(), None, None, None)]);
        s.save(&paths).unwrap();
        let store = ModuleStore::new(paths.clone());
        let (modules, errors) = store.list_with_errors(&s);
        assert_eq!(
            modules.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(),
            ["alice.nixos.latex", "alice.nixos.zathura"]
        );
        assert_eq!(errors.len(), 1);
        let latex = store.find(&s, "alice/latex", GuestKind::Nixos).unwrap();
        assert_eq!((latex.version.as_str(), latex.needs.clone()), ("1.2.0", vec!["pdf-viewer".to_string()]));
        assert_eq!(latex.actions["build"].key, ["Ctrl+b"]);
        assert_eq!(latex.description_in(Some("de")), "De");
        assert!(store.find(&s, "alice/latex", GuestKind::Macos).is_none());
        assert!(!store.capabilities(&s)["pdf-viewer"].exclusive);
        store
            .remember_capabilities(&BTreeMap::from([(
                "desktop".to_string(),
                Capability { exclusive: true, description: "d".into() },
            )]))
            .unwrap();
        assert!(store.capabilities(&s)["desktop"].exclusive);
    }
}
