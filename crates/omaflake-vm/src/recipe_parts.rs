// SPDX-License-Identifier: AGPL-3.0-or-later
//! What a recipe is made of as the interfaces show it (plan B142): its modules, look, key bindings, what is missing,
//! the files and fields its modules ask for – a build keeps the fields in its image (plan B206).

use crate::needed_files::LocalFile;
use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;

use omaflake_core::types::{ModuleFieldsDto, ModuleUseDto, NeededFileDto, RecipePartsDto};

use crate::paths::{Paths, Settings};
use crate::recipe_sources::RecipeLibrary;

/// One recipe version's module fields as its files and the modules here say (plan B206) – what a build keeps in its
/// image; None when that version is not here
pub fn fields_of_recipe(paths: &Paths, id: &str) -> Option<Vec<ModuleFieldsDto>> {
    let settings = Settings::load(paths);
    let folder = RecipeLibrary::new(paths.clone()).available(&settings).into_iter().find(|a| a.id == id)?.folder;
    recipe_parts(paths, &settings, &HashMap::from([(id.to_string(), folder)])).remove(id).map(|p| p.fields)
}

/// What each recipe (id → its folder) is made of, with the modules, key bindings and looks here (plan B142)
pub fn recipe_parts(
    paths: &Paths,
    settings: &Settings,
    folders: &HashMap<String, PathBuf>,
) -> HashMap<String, RecipePartsDto> {
    let modules = crate::modules::ModuleStore::new(paths.clone());
    let capabilities = modules.capabilities(settings);
    let modules = modules.list(settings);
    let keymaps = crate::keymaps::KeymapStore::new(paths.clone()).list(settings);
    let looks = crate::looks::LookStore::new(paths.clone()).list(settings);
    folders
        .iter()
        .filter_map(|(id, folder)| {
            let spec = crate::recipe_sources::read_spec(folder).ok()?;
            Some((id.clone(), parts_dto(&spec, &modules, &keymaps, &looks, &capabilities)))
        })
        .collect()
}

pub fn parts_dto(
    spec: &omaflake_core::composition::RecipeSpec,
    modules: &[omaflake_core::modules::Module],
    keymaps: &[omaflake_core::keymaps::Keymap],
    looks: &[omaflake_core::looks::Look],
    capabilities: &BTreeMap<String, omaflake_core::modules::Capability>,
) -> RecipePartsDto {
    let c = omaflake_core::composition::Composition::of(spec, modules, keymaps, capabilities);
    let look_id = spec
        .look
        .as_ref()
        .and_then(|r| looks.iter().find(|l| l.reference() == r.id && r.allows(&l.version)))
        .map(|l| l.id.clone());
    RecipePartsDto {
        modules: spec
            .modules
            .iter()
            .map(|r| {
                let here = c.modules.iter().find(|m| m.reference() == r.id);
                ModuleUseDto {
                    reference: r.label(),
                    title: here.map(|m| m.title.clone()),
                    version: here.map(|m| m.version.clone()),
                    provides: here.map(|m| m.provides.clone()).unwrap_or_default(),
                    modes: here.map(|m| m.modes.clone()).unwrap_or_default(),
                }
            })
            .collect(),
        look: spec.look.as_ref().map(omaflake_core::composition::PartRef::label),
        look_id,
        keymaps: spec.keymaps.iter().map(omaflake_core::composition::PartRef::label).collect(),
        bindings: c.bindings,
        issues: c.issues,
        unfree: c.unfree,
        requirements: spec.requirements,
        files: c
            .modules
            .iter()
            .flat_map(|m| m.files.iter().map(move |f| (m, f)))
            .map(|(m, f)| {
                let present = f.present();
                NeededFileDto {
                    module: m.id.clone(),
                    name: f.name.clone(),
                    title: f.title().to_string(),
                    store_path: f.store_path().unwrap_or_default(),
                    present,
                    found: if present { None } else { f.find().map(|p| p.to_string_lossy().into_owned()) },
                    from: f.from.clone(),
                    url: f.url.clone(),
                }
            })
            .collect(),
        fields: c.modules.iter().filter_map(omaflake_core::module_fields::dto).collect(),
        locales: spec.locales.clone(),
    }
}
