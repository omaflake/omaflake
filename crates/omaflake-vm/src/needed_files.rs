// SPDX-License-Identifier: AGPL-3.0-or-later
//! Files a module needs to be built (plan B198) – module.toml `[[files]]` (module/v3), such as Xcode, which nobody may
//! pass on and so no cache has. The module's Nix asks for a fixed-output path (`requireFile`: a name and a hash); this
//! is what omaflake does about it before a build: the path is known from the name and the hash (no Nix needed to know
//! whether it is there), a file the module names is looked for in the places it names (`~/Downloads/Xcode_27.2.xip`),
//! and a file found or chosen is unpacked (`.xip`, `.zip`), added to the Nix Store (`nix-store --add-fixed`) and
//! checked to land at that path – any other content lands elsewhere and is refused. What an entry says
//! and its path are `omaflake_core::needed_files`.

use omaflake_core::needed_files::NeededFile;
use std::path::{Path, PathBuf};

use crate::cancellation::Cancellation;
use crate::shell::{RunOptions, Shell};
use omaflake_core::codes;
use omaflake_core::error::{IoContext, Result};
use omaflake_core::vm_err;

/// A `NeededFile` on this computer
pub trait LocalFile {
    /// It is in the Nix Store
    fn present(&self) -> bool;
    /// The first of its names found in the places it names (`~` is the home folder)
    fn find(&self) -> Option<PathBuf>;
    /// Adds `source` – the file, a folder or app, or an archive of it (`.xip`, `.zip`) – to the Nix Store, unpacked in
    /// `work` (a folder of its own, removed afterwards); its path when it lands where the hash says, else an error
    /// (and what landed elsewhere is removed from the store again)
    fn add(&self, source: &Path, nix: &str, work: &Path, cancel: &Cancellation, log: &dyn Fn(&str)) -> Result<String>;
}

impl LocalFile for NeededFile {
    fn present(&self) -> bool {
        self.store_path().is_some_and(|p| Path::new(&p).exists())
    }

    fn find(&self) -> Option<PathBuf> {
        let home = std::env::var_os("HOME").map(PathBuf::from);
        for dir in &self.search {
            let dir = match (dir.strip_prefix("~/"), &home) {
                (Some(rest), Some(h)) => h.join(rest),
                _ if dir == "~" => home.clone()?,
                _ => PathBuf::from(dir),
            };
            for name in &self.from {
                let p = dir.join(name);
                if p.exists() {
                    return Some(p);
                }
            }
        }
        None
    }

    fn add(&self, source: &Path, nix: &str, work: &Path, cancel: &Cancellation, log: &dyn Fn(&str)) -> Result<String> {
        let expected = self.store_path().ok_or_else(|| vm_err!("{}: no valid hash", self.name))?;
        if !source.exists() {
            return Err(vm_err!(codes::NOT_FOUND, "{} is not there", source.display()));
        }
        if work.exists() {
            std::fs::remove_dir_all(work).with_path(work)?;
        }
        std::fs::create_dir_all(work).with_path(work)?;
        let result = add_in(self, source, nix, &expected, work, cancel, log);
        let _ = std::fs::remove_dir_all(work);
        result
    }
}

fn add_in(
    f: &NeededFile,
    source: &Path,
    nix: &str,
    expected: &str,
    work: &Path,
    cancel: &Cancellation,
    log: &dyn Fn(&str),
) -> Result<String> {
    let opts = RunOptions { cancel: Some(cancel), ..Default::default() };
    let lower = source.to_string_lossy().to_lowercase();
    let unpacked = if lower.ends_with(".xip") || lower.ends_with(".zip") {
        let into = work.join("unpacked");
        std::fs::create_dir_all(&into).with_path(&into)?;
        log(&format!("Unpacking {} (a while for large files)", source.display()));
        let src = source.to_string_lossy().to_string();
        let r = if lower.ends_with(".xip") {
            // xip unpacks into the folder it runs in
            Shell::run("/usr/bin/xip", &["--expand", &src], &RunOptions { cwd: Some(&into), ..opts })?
        } else {
            Shell::run("/usr/bin/ditto", &["-x", "-k", &src, &into.to_string_lossy()], &opts)?
        };
        if r.status != 0 {
            return Err(vm_err!("Could not unpack {}: {}", source.display(), r.stderr.trim()));
        }
        // The name the module needs inside, else the archive's only entry
        let named = into.join(&f.name);
        if named.exists() {
            named
        } else {
            let entries: Vec<PathBuf> = std::fs::read_dir(&into)
                .with_path(&into)?
                .filter_map(|e| e.ok().map(|e| e.path()))
                .filter(|p| !p.file_name().is_some_and(|n| n.to_string_lossy().starts_with('.')))
                .collect();
            match entries.as_slice() {
                [one] => one.clone(),
                _ => return Err(vm_err!("{} holds no {}", source.display(), &f.name)),
            }
        }
    } else {
        source.to_path_buf()
    };
    // The store names the path after the file: under another name it is cloned to the module's (APFS: no copy)
    let named = if unpacked.file_name().is_some_and(|n| n == f.name.as_str()) {
        unpacked
    } else {
        let stage = work.join("named");
        std::fs::create_dir_all(&stage).with_path(&stage)?;
        let to = stage.join(&f.name);
        let r = Shell::run(
            "/bin/cp",
            &["-cR".to_string(), unpacked.to_string_lossy().into(), to.to_string_lossy().into()],
            &opts,
        )?;
        if r.status != 0 {
            return Err(vm_err!("Could not copy {}: {}", unpacked.display(), r.stderr.trim()));
        }
        to
    };
    log(&format!("Adding {} to the Nix Store", f.title()));
    let nix_store = Path::new(nix).with_file_name("nix-store");
    let nix_store = nix_store.to_string_lossy().to_string();
    let mut args = vec!["--add-fixed".to_string()];
    if f.mode != "flat" {
        args.push("--recursive".into());
    }
    args.extend(["sha256".to_string(), named.to_string_lossy().into()]);
    let r = Shell::run(&nix_store, &args, &opts)?;
    if r.status != 0 {
        return Err(vm_err!("nix-store could not add {}: {}", f.title(), r.stderr.trim()));
    }
    let landed = r.stdout.trim().to_string();
    if landed != expected {
        // Not the file the module needs (another version, or changed): out of the store again
        let gone = Shell::run(&nix_store, &["--delete", &landed], &RunOptions::default());
        if !gone.is_ok_and(|r| r.status == 0) {
            log(&format!(
                "{landed} could not be removed from the Nix Store – remove it with: nix-store --delete {landed}"
            ));
        }
        return Err(vm_err!(
            codes::PREREQUISITE,
            "{} is not {} – its content differs from what the module needs (another version?)",
            source.display(),
            f.title()
        ));
    }
    log(&format!("✓ {} is in the Nix Store", f.title()));
    Ok(landed)
}

/// The files the modules of a recipe need (module id, file) – of the modules here in versions the recipe allows
pub fn of_recipe(paths: &crate::paths::Paths, recipe: &str) -> Vec<(String, NeededFile)> {
    let settings = crate::paths::Settings::load(paths);
    let Some(folder) = crate::recipe_sources::RecipeLibrary::new(paths.clone())
        .available(&settings)
        .into_iter()
        .find(|x| x.id == recipe)
        .map(|x| x.folder)
    else {
        return Vec::new();
    };
    let Ok(spec) = crate::composition::RecipeSpec::read(&folder) else { return Vec::new() };
    let store = crate::modules::ModuleStore::new(paths.clone());
    let modules = store.list(&settings);
    let keymaps = crate::keymaps::KeymapStore::new(paths.clone()).list(&settings);
    let c = crate::composition::Composition::of(&spec, &modules, &keymaps, &store.capabilities(&settings));
    c.modules.iter().flat_map(|m| m.files.iter().map(|f| (m.id.clone(), f.clone()))).collect()
}

/// What a build of `recipe` has to add first (plan B198, B203): each file not in the Nix Store with where it was
/// found; one found nowhere is the error, with what to do. Both ways of building ask this – the core service's
/// `images.build` and `omaf build` without the service.
pub fn to_add(paths: &crate::paths::Paths, recipe: &str) -> Result<Vec<(NeededFile, PathBuf)>> {
    let mut add = Vec::new();
    for (module, f) in of_recipe(paths, recipe) {
        if f.present() {
            continue;
        }
        let Some(path) = f.find() else {
            // "omaflake.macos.xcode" → "omaflake/xcode", as `omaf files add` takes it
            let mut words = module.split('.');
            let reference = match (words.next(), words.next_back()) {
                (Some(author), Some(name)) => format!("{author}/{name}"),
                _ => module.clone(),
            };
            return Err(vm_err!(
                codes::PREREQUISITE,
                "{} needs {} ({}), which is not on this computer yet – download it{}, then build again: it is found in {}, or choose it on the build page (omaf files add {} <file>)",
                omaflake_core::recipes::RecipeId::qualified(recipe),
                f.title(),
                module,
                f.url.as_deref().map(|u| format!(" ({u})")).unwrap_or_default(),
                f.search.join(", "),
                reference
            ));
        };
        add.push((f, path));
    }
    Ok(add)
}

/// Adds `f` from `path` to the Nix Store with this computer's Nix (`LocalFile::add` in `<data>/cache/files/`)
pub fn add_from(
    paths: &crate::paths::Paths,
    f: &NeededFile,
    path: &Path,
    cancel: &Cancellation,
    log: &dyn Fn(&str),
) -> Result<String> {
    let nix = crate::prerequisites::Prerequisites::locate_nix(&crate::paths::Settings::load(paths))
        .ok_or_else(|| vm_err!(codes::PREREQUISITE, "Nix is not installed – see the Doctor"))?;
    log(&format!("{} from {}", f.title(), path.display()));
    f.add(path, &nix, &paths.cache().join("files").join(&f.name), cancel, log)
}

#[cfg(test)]
mod tests {
    use super::*;
    use omaflake_core::needed_files::NeededFile;

    fn xcode() -> NeededFile {
        NeededFile {
            name: "Xcode.app".into(),
            hash: "sha256-zs5OMdddog5+11qHlkkDMC7liJ4qllxmF4qiVy4zdf8=".into(),
            mode: "recursive".into(),
            title: "Xcode 27.2".into(),
            from: vec!["Xcode_27.2.xip".into(), "Xcode.app".into()],
            search: vec!["~/Downloads".into()],
            url: None,
        }
    }

    #[test]
    fn it_is_found_in_the_places_it_names() {
        let dir = tempfile::tempdir().unwrap();
        let mut f = xcode();
        f.search = vec![dir.path().join("nothing").to_string_lossy().into(), dir.path().to_string_lossy().into()];
        assert_eq!(f.find(), None);
        std::fs::create_dir(dir.path().join("Xcode.app")).unwrap();
        assert_eq!(f.find(), Some(dir.path().join("Xcode.app")));
        std::fs::write(dir.path().join("Xcode_27.2.xip"), b"x").unwrap();
        assert_eq!(f.find(), Some(dir.path().join("Xcode_27.2.xip")), "the download first");
    }
}
