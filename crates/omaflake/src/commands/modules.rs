// SPDX-License-Identifier: AGPL-3.0-or-later
//! `omaf modules` (plan B142): the modules and key binding sets recipes are made of – installed from the sources'
//! catalogs (or used from a local folder source). Installing a recipe brings what it needs; these install and remove
//! one by hand.

use omaflake_client::models::RecipeSourceKind;
use omaflake_core::parts::PartKind;
use omaflake_core::recipe_sources::RecipeSource;
use omaflake_vm::Settings;
use omaflake_vm::keymaps::KeymapStore;
use omaflake_vm::modules::ModuleStore;
use omaflake_vm::recipe_sources::LocalSource;
use omaflake_vm::recipe_sources::{RecipeCatalog, SourceClient};

use serde_json::json;

use super::{authors, service};
use crate::util::{Env, Outcome, pad, usage};
use omaflake_vm::signing::SignedKind;

/// "<author>/<platform>/<name>" → a module's id, "<author>/<name>" → key bindings' (ids pass as they are)
fn id_of(reference: &str) -> Option<String> {
    let parts: Vec<&str> = reference.split('/').collect();
    match parts.as_slice() {
        [author, platform, name] => PartKind::Module.id_of(&format!("{author}.{platform}.{name}"), None),
        [_, _] => PartKind::Keymap.id_of(reference, None),
        _ => PartKind::Module.id_of(reference, None).or_else(|| PartKind::Keymap.id_of(reference, None)),
    }
}

pub fn list() -> Outcome {
    let env = Env::new();
    let s = Settings::load(&env.paths);
    let (modules, mut unreadable) = ModuleStore::new(env.paths.clone()).list_with_errors(&s);
    let (keymaps, more) = KeymapStore::new(env.paths.clone()).list_with_errors(&s);
    unreadable.extend(more);
    for m in &modules {
        println!(
            "  {}{}{}{}{}",
            pad(&format!("{}/{}/{}", m.author, m.platform.as_str(), m.name), 32),
            pad(&m.title, 22),
            pad(&m.version, 8),
            m.provides.join(", "),
            authors::folder_mark(&env.paths, &m.author, SignedKind::Module, &m.id, &m.version, &m.folder)
        );
    }
    for k in &keymaps {
        println!(
            "  {}{}{}key bindings{}",
            pad(&k.reference(), 32),
            pad(&k.title, 22),
            pad(&k.version, 8),
            authors::folder_mark(&env.paths, &k.author, SignedKind::Keymap, &k.id, &k.version, &k.folder)
        );
    }
    for (id, e) in unreadable {
        eprintln!("⚠ {id}: {e}");
    }
    if modules.is_empty() && keymaps.is_empty() {
        println!("(no module yet – installing a recipe brings the modules it is made of)");
    }
    Ok(())
}

/// The enabled remote sources with their catalogs (errors on stderr)
fn catalogs(s: &Settings) -> Vec<(RecipeSource, RecipeCatalog)> {
    s.recipe_sources()
        .into_iter()
        .filter(|x| x.is_enabled() && x.kind != RecipeSourceKind::Folder)
        .filter_map(|x| match SourceClient::new(x.clone(), None).catalog() {
            Ok(c) => Some((x, c)),
            Err(e) => {
                eprintln!("⚠ {}: {}", x.display_name(), e.message());
                None
            }
        })
        .collect()
}

pub fn available() -> Outcome {
    let env = Env::new();
    let s = Settings::load(&env.paths);
    let here: Vec<String> = ModuleStore::new(env.paths.clone())
        .list(&s)
        .into_iter()
        .map(|m| m.id)
        .chain(KeymapStore::new(env.paths.clone()).list(&s).into_iter().map(|k| k.id))
        .collect();
    let mut any = false;
    for (source, catalog) in catalogs(&s) {
        for m in catalog.modules.iter().filter(|m| !here.contains(&m.id)) {
            any = true;
            let reference = format!("{}/{}/{}", m.author, m.platform.as_str(), m.name);
            let mark = authors::entry_mark(
                &env.paths,
                &m.author,
                SignedKind::Module,
                &m.id,
                &m.version,
                &m.hash,
                m.signature.as_deref(),
            );
            println!(
                "  {}{}{}{}{mark}",
                pad(&reference, 32),
                pad(&m.title, 22),
                pad(&m.version, 8),
                source.display_name()
            );
        }
        for k in catalog.keymaps.iter().filter(|k| !here.contains(&k.id)) {
            any = true;
            let reference = format!("{}/{}", k.author, k.name);
            let mark = authors::entry_mark(
                &env.paths,
                &k.author,
                SignedKind::Keymap,
                &k.id,
                &k.version,
                &k.hash,
                k.signature.as_deref(),
            );
            println!(
                "  {}{}{}{}{mark}",
                pad(&reference, 32),
                pad(&k.title, 22),
                pad(&k.version, 8),
                source.display_name()
            );
        }
    }
    if !any {
        println!("(nothing besides what is here)");
    }
    Ok(())
}

pub fn install(reference: &str) -> Outcome {
    let env = Env::new();
    let s = Settings::load(&env.paths);
    let id = id_of(reference).ok_or_else(|| {
        usage(&["modules", "install"], format!("{reference}: write <author>/<platform>/<name> or <author>/<name>"))
    })?;
    let keymap = PartKind::Keymap.parse_id(&id).is_some();
    for (source, catalog) in catalogs(&s) {
        let has = if keymap {
            catalog.keymaps.iter().any(|k| k.id == id)
        } else {
            catalog.modules.iter().any(|m| m.id == id)
        };
        if !has {
            continue;
        }
        let job =
            service::rpc_job("modules.install", json!({"id": id, "source": source.id()}), &mut service::quiet_lines)?;
        service::finished(job, "Installing the module")?;
        let s = Settings::load(&env.paths);
        let here = if keymap {
            KeymapStore::new(env.paths.clone()).list(&s).into_iter().find(|k| k.id == id).map(|k| (k.title, k.version))
        } else {
            ModuleStore::new(env.paths.clone()).list(&s).into_iter().find(|m| m.id == id).map(|m| (m.title, m.version))
        };
        let (title, version) = here.unwrap_or_else(|| (id.clone(), String::new()));
        println!("Installed {title} {version} from {}.", source.display_name());
        return Ok(());
    }
    Err(usage(&["modules", "install"], format!("{reference} is in none of your sources – see omaf modules available")))
}

pub fn remove(reference: &str) -> Outcome {
    let id = id_of(reference).ok_or_else(|| {
        usage(&["modules", "rm"], format!("{reference}: write <author>/<platform>/<name> or <author>/<name>"))
    })?;
    service::rpc("modules.remove", json!({"id": id}))?;
    println!("Removed {reference} – recipes made of it cannot be built until it is back.");
    Ok(())
}
