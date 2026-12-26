// SPDX-License-Identifier: AGPL-3.0-or-later
//! Recipes and builds – port of `RecipesList` and `Build` (Sources/omaf/Omaf.swift) and of `RecipesAvailable`,
//! `RecipesInstall`, `RecipesRemove`, `RecipesVersions` (Sources/omaf/Sources.swift).

use omaflake_vm::recipe_sources::LocalSource;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

use omaflake_client::models::{GuestKind, RecipeSourceKind};
use omaflake_core::Error;
use omaflake_core::omaflake_id::{Lengths, OmaflakeId};
use omaflake_core::platform::Platform;
use omaflake_core::recipes::{RecipeDefaults, RecipeId, RecipeRef};
use omaflake_vm::MacBaseInstaller;
use omaflake_vm::mac_image_builder::BuildRequest;
use omaflake_vm::{BuildLog, Cancellation, MacImageBuilder, RecipeLibrary, SourceClient};

use omaflake_client::client::Client;
use omaflake_client::codes;
use omaflake_client::types::{BuildResult, InstallResult, JobState, LineRemoval};
use serde_json::{Value, json};

use super::{authors, service};
use crate::cli;
use crate::tty::Interrupts;
use crate::util::{Env, Outcome, choose_recipe, folder_path, local_date, pad, shortest_argument, usage};
use omaflake_vm::signing::SignedKind;

/// Header of `omaf recipes`
pub fn recipes_header() -> String {
    pad("RECIPE", 13)
        + &pad("AUTHOR", 10)
        + &pad("KIND", 7)
        + &pad("ARCH", 16)
        + &pad("CPU", 4)
        + &pad("RAM", 6)
        + &pad("DISK", 6)
        + &pad("NETWORK", 9)
        + &pad("SHARE", 6)
        + &pad("EPHEMERAL", 10)
        + "IMAGE"
}

/// One row of `omaf recipes`: `label` is the name (with ⚗ and the distinction), `image` the last column
pub fn recipes_row(label: &str, d: &RecipeDefaults, image: &str) -> String {
    let yes = |b: bool| if b { "yes" } else { "no" };
    let arch: Vec<&str> = d.systems.iter().map(|s| Platform::architecture(s)).collect();
    pad(label, 13)
        + &pad(d.author.as_deref().unwrap_or("–"), 10)
        + &pad(d.kind.as_str(), 7)
        + &pad(&arch.join(","), 16)
        + &pad(&d.cpus.to_string(), 4)
        + &pad(&format!("{}G", d.memory_gb), 6)
        + &pad(&format!("{}G", d.disk_gb), 6)
        + &pad(d.network.as_str(), 9)
        + &pad(yes(d.share), 6)
        + &pad(yes(d.ephemeral), 10)
        + image
}

/// Name column of `omaf recipes`: lab recipes marked ⚗, the source added where two lines share the name
pub fn recipe_label(name: &str, lab: bool, distinction: Option<&String>) -> String {
    let mut label = if lab { format!("{name} ⚗") } else { name.to_string() };
    if let Some(d) = distinction {
        label += &format!(" ({d})");
    }
    label
}

pub fn list(a: &cli::RecipesList) -> Outcome {
    let env = Env::new();
    let settings = env.settings();
    let show_lab = a.all || settings.developer_mode.unwrap_or(false);
    let flake = settings.flake_path()?;
    let images = env.images();
    let all: HashMap<String, RecipeDefaults> =
        images.recipe_defaults().into_iter().filter(|(_, d)| show_lab || !d.is_lab()).collect();
    let defaults: HashMap<String, RecipeDefaults> =
        all.iter().filter(|(_, d)| a.all_systems || d.runs_here()).map(|(k, d)| (k.clone(), d.clone())).collect();
    let outdated = if a.check {
        let here: HashMap<String, RecipeDefaults> =
            defaults.iter().filter(|(_, d)| d.runs_here()).map(|(k, d)| (k.clone(), d.clone())).collect();
        images.outdated(&here, &flake)
    } else {
        HashSet::new()
    };
    let library = RecipeLibrary::new(env.paths.clone());
    let distinctions = library.distinctions(&settings);
    let places = library.places(&settings);
    let lengths = omaflake_vm::omaflake_id::current_lengths(&env.paths);
    let origins = if a.long { origins(&env) } else { HashMap::new() };
    let folders: HashMap<String, PathBuf> =
        library.available(&settings).into_iter().map(|r| (r.id, r.folder)).collect();
    let mark = |id: &str| -> &'static str {
        let base = omaflake_core::recipes::RecipeRef::id(RecipeId::base(id)).unwrap_or_default();
        let author = base.split('.').next().unwrap_or_default().to_string();
        match folders.get(id) {
            Some(f) => authors::recipe_mark(
                authors::folder_mark(&env.paths, &author, SignedKind::Recipe, &base, "", f),
                settings.allow_unverified_authors.unwrap_or(false),
            )
            .trim_start(),
            None => "",
        }
    };
    println!("{}", recipes_header());
    let mut sorted: Vec<(&String, &RecipeDefaults)> = defaults.iter().collect();
    sorted.sort_by(|(a, x), (b, y)| (x.kind.as_str(), a).cmp(&(y.kind.as_str(), b)));
    for (id, d) in sorted {
        let name = RecipeId::display_name(id, Some(d));
        let arg = shortest_argument(id, &defaults, &places);
        let image = if !d.runs_here() {
            "– (not for this computer)".to_string()
        } else {
            match images.current_name(id) {
                Some(n) if outdated.contains(id) => format!("{n}  ← recipe changed, rebuild: omaf build {arg}"),
                Some(n) => n,
                None => format!("– (omaf build {arg})"),
            }
        };
        let mark = mark(id);
        let image = if mark.is_empty() { image } else { format!("{image}  {mark}") };
        println!("{}", recipes_row(&recipe_label(&name, d.is_lab(), distinctions.get(id)), d, &image));
        if a.long {
            println!("    {}", OmaflakeId::recipe(id, lengths.recipe));
            if let Some(text) = &d.description {
                println!("    {text}");
            }
            if let Some(origin) = origins.get(id) {
                println!("    from {origin}");
            }
        }
    }
    for u in library.unreadable(&settings) {
        println!("⚠ {}: {}", RecipeId::qualified(&u.name), u.reason);
    }
    if defaults.len() < all.len() {
        println!("{} more for other architectures: omaf recipes --all-systems", all.len() - defaults.len());
    }
    if all.is_empty() {
        println!(
            "No recipes yet – install some: omaf recipes available, then omaf recipes install <author>/<kind>/<name>"
        );
    }
    Ok(())
}

/// Where each recipe comes from (a source's name, or "downloaded from …")
fn origins(env: &Env) -> HashMap<String, String> {
    let settings = env.settings();
    let mut sources = HashMap::new();
    for s in settings.recipe_sources() {
        sources.entry(s.id()).or_insert(s);
    }
    RecipeLibrary::new(env.paths.clone())
        .available(&settings)
        .into_iter()
        .map(|r| {
            let origin = match sources.get(&r.source) {
                Some(s) if s.kind == RecipeSourceKind::Folder => format!("the folder {}", s.display_name()),
                Some(s) => format!("{} (downloaded)", s.display_name()),
                None => r.source.clone(),
            };
            (r.id, origin)
        })
        .collect()
}

/// `omaf build` as a job of the core service: Ctrl-C cancels the job; its log lines go to stderr as without
fn build_in_service(
    client: &Client,
    env: &Env,
    recipe: &str,
    choice: &omaflake_vm::guest_settings::BuildChoice,
    base: Option<String>,
    a: &cli::Build,
) -> Outcome {
    let rpc = |method: &str, params: Value| client.call(method, params).map_err(Error::from);
    rpc("events.subscribe", json!({"topics": ["jobs"]}))?;
    let mut params = json!({
        "recipe": recipe,
        "keepFailed": a.keep_failed,
        "window": a.window,
        "credential": choice.credential.as_ref().map_or("", |c| c.id.as_str()),
        "look": choice.look.as_deref().unwrap_or(""),
        "locale": choice.locale.as_ref().map_or("", |l| l.id.as_str()),
    });
    if let Some(b) = base {
        params["base"] = json!(b);
    }
    // Its modules' build fields (plan B206): built into the image
    if !a.set.is_empty() {
        let modules = super::settings::fields_of_recipe(recipe)?;
        let hint = format!("omaf recipes show {}", RecipeId::qualified(recipe));
        params["fields"] =
            json!(super::settings::parse(&modules, &[omaflake_client::types::FieldWhen::Build], &a.set, None, &hint)?);
    }
    let job = rpc("images.build", params)?;
    eprintln!("Building in the omaflake service (job {}) – Ctrl-C cancels it", job["id"].as_str().unwrap_or("?"));
    let mut print = |lines: &[String]| {
        for line in lines {
            eprintln!("{line}");
        }
    };
    let ended = service::follow(client, &job, &mut print)?;
    if a.verbose
        && ended.hidden_lines > 0
        && let Some(file) = &ended.log_file
    {
        eprintln!("({} routine lines are only in {file})", ended.hidden_lines);
    }
    match ended.state {
        JobState::Finished => {
            let result: BuildResult = serde_json::from_value(ended.result.unwrap_or_default())
                .map_err(|e| Error::new(format!("The service's build result: {e}")))?;
            let n = omaflake_vm::omaflake_id::current_lengths(&env.paths);
            let built = env.images().image(&result.image);
            let image = match &built {
                Ok(image) => OmaflakeId::image(&image.name, image.recipe(), n.image),
                Err(_) => result.image.clone(),
            };
            if built.is_ok_and(|i| i.info.unchained) {
                // Never the recipe's current image (plan B184): its VMs are made from it by name
                println!(
                    "Image {image} ready – unchained, System Integrity Protection off. A VM from it: omaf new <name> \
                     --image {}",
                    result.image
                );
            } else {
                println!("Image {image} ready – new VMs of {} use it.", OmaflakeId::recipe(recipe, n.recipe));
            }
            Ok(())
        }
        JobState::Cancelled => Err(Error::with_code(codes::CANCELLED, "Build cancelled").into()),
        _ => Err(Error::new(ended.error.unwrap_or_else(|| "The build failed".into())).into()),
    }
}

pub fn build(a: &cli::Build) -> Outcome {
    let env = Env::new();
    let flake = env.settings().flake_path()?;
    let images = env.images();
    let defaults = images.recipe_defaults();
    let chooser = |ids: &[String]| choose_recipe(&env, ids);
    let places = env.recipe_places();
    let recipe = RecipeId::resolve_newest_in(&a.recipe, &defaults, &places, &|_| true, Some(&chooser))?;
    let d = &defaults[&recipe];
    if !d.runs_here() {
        return Err(Error::new(format!(
            "{} is for {} – not for this computer",
            RecipeId::qualified(&recipe),
            d.systems.join(", ")
        ))
        .into());
    }
    // Files its modules need (plan B198): one found nowhere stops here, before anything is asked; those found are added
    // below when this command builds itself – in the core service its job does it (plan B203)
    let add_files = omaflake_vm::needed_files::to_add(&env.paths, &recipe)?;
    // Routine lines of the disk image tool are left out (BuildLog::is_noise, plan B83); --verbose shows everything
    let verbose = a.verbose;
    let log = move |line: &str| {
        if verbose || !BuildLog::is_noise(line) {
            eprintln!("{line}");
        }
    };
    // The credential and look of the image (plan B137); without --look the recipe's when it is installed (B142)
    let suggested = if a.look.is_none() {
        let settings = env.settings();
        RecipeLibrary::new(env.paths.clone())
            .available(&settings)
            .into_iter()
            .find(|x| x.id == recipe)
            .and_then(|x| omaflake_vm::composition::RecipeSpec::read(&x.folder).ok())
            .and_then(|spec| omaflake_vm::looks::LookStore::new(env.paths.clone()).suggested(&settings, &spec))
            .map(|l| l.id)
    } else {
        None
    };
    let look = a.look.clone().or(suggested);
    let choice =
        super::credentials::build_choice(&env.paths, a.credential.as_deref(), look.as_deref(), a.locale.as_deref())?;
    // macOS: the base and its credential's password – nothing is asked (plan B139)
    let mut choice = choice;
    let mut mac: Option<(MacImageBuilder, PathBuf, String, String)> = None;
    if d.kind == GuestKind::Macos {
        let builder = MacImageBuilder::new(env.paths.clone(), env.backends()?.vz()?.clone());
        // The chosen credential's newest base (plan B166)
        let chosen = choice.credential.as_ref().map(|c| (c.id.clone(), c.name.clone()));
        let credential = chosen.as_ref().map(|c| c.0.as_str());
        if a.unchained && MacBaseInstaller::newest_unchained_for(&env.paths, credential).is_none() {
            let name = chosen.map(|c| c.1).unwrap_or_default();
            return Err(Error::new(format!(
                "No unchained macOS base for the credential “{name}” in {} – make one with: omaf macos unchain <base> \
                 (omaf macos bases lists them)",
                env.paths.bases().display()
            ))
            .into());
        }
        let Some(base) = (if a.unchained {
            MacBaseInstaller::newest_unchained_for(&env.paths, credential)
        } else {
            a.base.as_deref().map(folder_path).or_else(|| MacImageBuilder::base_for_credential(&env.paths, credential))
        }) else {
            let name = chosen.map(|c| c.1).unwrap_or_default();
            return Err(Error::new(format!(
                "No macOS base for the credential “{name}” in {} – create one with: omaf macos install --credential \"{name}\"",
                env.paths.bases().display()
            ))
            .into());
        };
        let login = omaflake_vm::credentials::Credentials::new(env.paths.clone()).login_of_base(&base)?;
        // The base's user: each credential has its own base (plan B166)
        let user = login.user.clone();
        choice.credential = Some(login.credential.clone());
        mac = Some((builder, base, user, login.password));
    }
    // The build is a job of the core service: the app and other clients see it, it waits in the same queue (plan
    // B120); this command follows its log. Not with VM_FLAKE: the service – started by the app or another terminal –
    // does not have this terminal's environment and would build with config.json's flake
    let service = if std::env::var("VM_FLAKE").is_ok_and(|v| !v.is_empty()) {
        if service::connect_running(&env.paths).is_some() {
            eprintln!(
                "VM_FLAKE is set: building here, not in the omaflake service (it builds with config.json's flake)"
            );
        }
        None
    } else {
        // Started when it does not run, as for every command that changes something (docs/cli.md)
        Some(service::ensure_running(&env.paths)?)
    };
    if let Some(service::Running { client, .. }) = service {
        // The service takes the base's credential itself
        let base = mac.as_ref().map(|(_, b, _, _)| b.to_string_lossy().into_owned());
        return build_in_service(&client, &env, &recipe, &choice, base, a);
    }
    if !a.set.is_empty() {
        return Err(Error::new("--set needs the omaflake service – not with VM_FLAKE").into());
    }
    // From here Ctrl-C cancels cleanly: the running step stops, a macOS build VM is forced off, its folder deleted
    let token = Cancellation::new();
    let interrupts = {
        let token = token.clone();
        Interrupts::handle(move || {
            eprintln!("Cancelling …");
            token.cancel();
        })?
    };
    for (f, path) in &add_files {
        omaflake_vm::needed_files::add_from(&env.paths, f, path, &token, &log)?;
    }
    let built = match mac {
        Some((builder, base, user, password)) => builder.build(
            &BuildRequest {
                recipe: recipe.clone(),
                flake: flake.clone(),
                user,
                password,
                base: Some(base),
                keep_failed: a.keep_failed,
                choice: choice.clone(),
                window: a.window,
            },
            &token,
            &log,
        ),
        None => images.build(&recipe, &flake, &choice, None, &token, &log),
    };
    drop(interrupts);
    let image = built?;
    let n = omaflake_vm::omaflake_id::current_lengths(&env.paths);
    if image.info.unchained {
        // Never the recipe's current image (plan B184): its VMs are made from it by name
        println!(
            "Image {} ready – unchained, System Integrity Protection off. A VM from it: omaf new <name> --image {}",
            OmaflakeId::image(&image.name, image.recipe(), n.image),
            image.name
        );
    } else {
        println!(
            "Image {} ready – new VMs of {} use it.",
            OmaflakeId::image(&image.name, image.recipe(), n.image),
            OmaflakeId::recipe(&recipe, n.recipe)
        );
    }
    // Not while a VM's file cannot be read: its image is not known, and must not go
    if let Ok(backends) = env.backends()
        && backends.store.unreadable().is_empty()
    {
        let used: HashSet<String> = backends.store.list().into_iter().map(|c| c.image).collect();
        for name in images.prune(&recipe, &used) {
            println!("Removed older image {name}");
        }
    }
    Ok(())
}

// MARK: - Installing recipes (Sources.swift)

/// One line of `omaf recipes available`
pub fn available_line(qualified: &str, shown: &str, description: &str) -> String {
    format!("  {}{}{description}", pad(qualified, 34), pad(shown, 18))
}

pub fn available(a: &cli::RecipesAvailable) -> Outcome {
    let env = Env::new();
    let settings = env.settings();
    let library = RecipeLibrary::new(env.paths.clone());
    let installed = library.installed();
    let here: HashSet<String> = library.available(&settings).into_iter().map(|r| r.id).collect();
    let show_lab = a.all || settings.developer_mode.unwrap_or(false);
    for s in settings.recipe_sources().into_iter().filter(|s| s.is_enabled() && s.kind != RecipeSourceKind::Folder) {
        let catalog = match SourceClient::new(s.clone(), None).catalog() {
            Ok(c) => c,
            Err(e) => {
                println!("{}: {e}", s.display_name());
                continue;
            }
        };
        // What was installed before its author signed it takes the signature now (plan B213)
        omaflake_vm::parts::adopt_catalog_signatures(&env.paths, &catalog);
        println!("{} – {}{}", catalog.source.name, s.display_name(), if s.is_official() { " (official)" } else { "" });
        for r in
            catalog.recipes.iter().filter(|r| (show_lab || !r.lab.unwrap_or(false)) && (a.all_systems || r.runs_here()))
        {
            // By ID (plan B110): the same content is here (from any source), or an older version of this source
            let state = if here.contains(&RecipeId::make_with_hash(&r.id, &r.content_hash(), OmaflakeId::LENGTH)) {
                "installed"
            } else if installed.iter().any(|(k, v)| RecipeId::base(k) == r.id && v.source == s.id()) {
                "update available"
            } else {
                ""
            };
            let hash = r.catalog_hash();
            let signature = r.signature.as_deref().filter(|_| r.version.to_lowercase() == hash);
            let mark = authors::recipe_mark(
                authors::entry_mark(&env.paths, &r.author, SignedKind::Recipe, &r.id, &hash, &hash, signature),
                settings.allow_unverified_authors.unwrap_or(false),
            );
            let shown = if r.runs_here() {
                format!("{state}{mark}").trim_start().to_string()
            } else {
                let arch: Vec<&str> = r.systems.iter().map(|s| Platform::architecture(s)).collect();
                format!("for {}", arch.join(","))
            };
            println!(
                "{}",
                available_line(&format!("{}/{}/{}", r.author, r.kind.as_str(), r.name), &shown, &r.description)
            );
        }
    }
    Ok(())
}

pub fn install(a: &cli::RecipesInstall) -> Outcome {
    let env = Env::new();
    let Some(id) = RecipeRef::public_id(&a.recipe) else {
        return Err(usage(&["recipes", "install"], "Write the recipe as <author>/<kind>/<name>"));
    };
    for s in
        env.settings().recipe_sources().into_iter().filter(|s| s.is_enabled() && s.kind != RecipeSourceKind::Folder)
    {
        let client = SourceClient::new(s.clone(), None);
        let Ok(catalog) = client.catalog() else { continue };
        if !catalog.recipes.iter().any(|r| r.id == id) {
            continue;
        }
        // A job of the core service: the recipe, then what it is made of – modules, key bindings, its look (plan
        // B142); its log names each
        let mut lines: Vec<String> = Vec::new();
        let job = service::rpc_job("recipes.install", json!({"id": id, "source": s.id()}), &mut |new: &[String]| {
            lines.extend_from_slice(new)
        })?;
        let written = service::finished_as::<InstallResult>(job, "Installing the recipe")?.installed;
        if written.is_empty() {
            println!("{} is up to date.", a.recipe);
        } else {
            let names: Vec<String> = written.iter().map(|w| RecipeId::qualified(w)).collect();
            println!("Installed from {}: {}", s.display_name(), names.join(", "));
        }
        let said: Vec<String> = written.iter().map(|w| format!("Installed {}", RecipeId::qualified(w))).collect();
        for line in lines.iter().filter(|l| !said.contains(l)) {
            println!("{line}");
        }
        return Ok(());
    }
    Err(usage(
        &["recipes", "install"],
        format!("No enabled remote source has {} – see omaf recipes available", a.recipe),
    ))
}

pub fn remove(a: &cli::RecipesRemove) -> Outcome {
    let env = Env::new();
    let library = RecipeLibrary::new(env.paths.clone());
    let versions: Vec<_> = library.versions(&env.settings()).into_values().flatten().collect();
    let ids: Vec<String> = versions.iter().filter(|v| a.all || !v.is_live).map(|v| v.id.clone()).collect();
    let id = RecipeId::resolve(&a.recipe, &ids, None)?;
    if a.all {
        let source = versions.iter().find(|v| v.id == id).map(|v| v.source.as_str()).unwrap_or("");
        let gone: LineRemoval =
            service::rpc_as("recipes.removeLine", json!({"line": RecipeId::line_key(&id, source)}))?;
        for r in gone.removed {
            println!("Removed {}", OmaflakeId::recipe(&r, 3));
        }
        for k in gone.kept {
            println!("Kept {k}");
        }
    } else {
        service::rpc("recipes.remove", json!({"id": id}))?;
        println!("Removed {}.", OmaflakeId::recipe(&id, 3));
    }
    Ok(())
}

/// A version's state in `omaf recipes versions`: "in the folder" or when it came, "newest", "images: n"
pub fn version_state(v: &omaflake_vm::recipe_sources::Version) -> String {
    let added =
        if v.is_live { Some("in the folder".to_string()) } else { v.added.map(|d| local_date(&d, "%Y-%m-%d %H:%M")) };
    let parts: Vec<String> = [
        added,
        v.is_newest.then(|| "newest".to_string()),
        (!v.images.is_empty()).then(|| format!("images: {}", v.images.len())),
    ]
    .into_iter()
    .flatten()
    .collect();
    parts.join(", ")
}

pub fn versions(a: &cli::RecipesVersions) -> Outcome {
    let env = Env::new();
    let settings = env.settings();
    let library = RecipeLibrary::new(env.paths.clone());
    let lines = library.versions(&settings);
    let all: Vec<String> = lines.values().flatten().map(|v| v.id.clone()).collect();
    let n = Lengths::new(&all, &[], &[]).recipe;
    let wanted: Option<HashSet<String>> = a
        .recipe
        .as_ref()
        .map(|r| RecipeId::candidates(r, &all).iter().map(|id| RecipeId::base(id).to_string()).collect());
    let mut sorted: Vec<_> = lines.iter().collect();
    sorted.sort_by(|a, b| a.0.cmp(b.0));
    for (_, list) in sorted {
        let Some(first) = list.first() else { continue };
        if !wanted.as_ref().is_none_or(|w| w.contains(RecipeId::base(&first.id))) {
            continue;
        }
        println!("{}  from {}", RecipeId::qualified(&first.id), library.source_name(&first.source, &settings));
        for v in list {
            println!("    {}{}", pad(&OmaflakeId::recipe(&v.id, n), 50), version_state(v));
        }
    }
    if wanted.is_some_and(|w| w.is_empty()) {
        return Err(usage(&["recipes", "versions"], format!("No recipe {}", a.recipe.as_deref().unwrap_or(""))));
    }
    Ok(())
}

/// `omaf recipes show`: what a recipe is made of (plan B142) – its modules (here or missing), look, key bindings, every
/// key, and what is wrong; `--install` installs what is missing
pub fn show(a: &cli::RecipesShow) -> Outcome {
    use omaflake_client::models::Issue;
    use omaflake_vm::composition::{Composition, RecipeSpec};
    let env = Env::new();
    let settings = env.settings();
    let library = RecipeLibrary::new(env.paths.clone());
    let available = library.available(&settings);
    let ids: Vec<String> = available.iter().map(|x| x.id.clone()).collect();
    let id = RecipeId::resolve(&a.recipe, &ids, None)?;
    let Some(entry) = available.iter().find(|x| x.id == id) else {
        return Err(usage(&["recipes", "show"], format!("No recipe {} – see omaf recipes", a.recipe)));
    };
    let spec = RecipeSpec::read(&entry.folder)?;
    if a.install {
        let job = service::rpc_job("recipes.installParts", json!({"id": id}), &mut service::to_stdout)?;
        service::finished(job, "Installing what the recipe is made of")?;
    }
    let modules = omaflake_vm::modules::ModuleStore::new(env.paths.clone());
    let c = Composition::of(
        &spec,
        &modules.list(&settings),
        &omaflake_vm::keymaps::KeymapStore::new(env.paths.clone()).list(&settings),
        &modules.capabilities(&settings),
    );
    println!("{} ({})", RecipeId::qualified(&id), spec.platform.as_str());
    let base = omaflake_core::recipes::RecipeRef::id(RecipeId::base(&id)).unwrap_or_default();
    let author = base.split('.').next().unwrap_or_default();
    match omaflake_vm::signing::of_folder(&env.paths, author, SignedKind::Recipe, &base, "", &entry.folder) {
        Some(s) if s.known => println!("signed by its author, verified – key {}", s.fingerprint),
        Some(s) => {
            println!("signed with another key than the one known for {author} ({}) – see omaf authors", s.fingerprint)
        }
        None if settings.allow_unverified_authors.unwrap_or(false) => {}
        None => println!(
            "unverified – its author has not signed it (omaf config --allow-unverified-authors on turns this warning off)"
        ),
    }
    println!("modules:");
    for r in &spec.modules {
        match c.modules.iter().find(|m| m.reference() == r.id) {
            Some(m) => println!("  {}{} {}", pad(&r.label(), 30), m.title, m.version),
            None => println!("  {}– not here", pad(&r.label(), 30)),
        }
    }
    if let Some(look) = &spec.look {
        println!("look:          {}", look.label());
    }
    if !spec.keymaps.is_empty() {
        println!("key bindings:  {}", spec.keymaps.iter().map(|k| k.label()).collect::<Vec<_>>().join(", "));
    }
    let r = spec.requirements;
    if r.cpus > 0 {
        println!("needs:         {} CPU · {} GB RAM · {} GB disk", r.cpus, r.memory_gb, r.disk_gb);
    }
    if !c.bindings.is_empty() {
        println!("keys:");
        for b in &c.bindings {
            let mode = match (b.modes.as_slice(), &b.after) {
                ([], None) => String::new(),
                ([], Some(after)) => format!(" (then {after})"),
                (modes, None) => format!(" (in {})", modes.join(", ")),
                (modes, Some(after)) => format!(" (in {}, then {after})", modes.join(", ")),
            };
            println!("  {}{}{}{mode}", pad(&b.key_text(), 22), pad(&b.module, 22), b.title);
        }
    }
    for i in &c.issues {
        let text = match i {
            Issue::MissingModule { reference, have } | Issue::MissingKeymap { reference, have } => match have {
                Some(v) => format!("{reference} is here in {v}, which the recipe does not allow"),
                None => format!("{reference} is not here – omaf recipes show {} --install", a.recipe),
            },
            Issue::Needs { module, capability } => format!("{module} needs a {capability} – no module provides one"),
            Issue::Incompatible { capability, modules } => {
                format!("{} do not go together: each is the {capability}", modules.join(" + "))
            }
            Issue::KeysOverlap { first, second } => format!(
                "keys overlap: {} {} ({}) and {} {} ({})",
                first.module,
                first.action,
                first.key_text(),
                second.module,
                second.action,
                second.key_text()
            ),
            Issue::KeyRule { binding } => format!(
                "{} {} ({}): without a mode a key starts with Super or Ctrl",
                binding.module,
                binding.action,
                binding.key_text()
            ),
        };
        println!("{} {text}", if i.blocks() { "✗" } else { "⚠" });
    }
    if !c.unfree.is_empty() {
        println!("not free software: {}", c.unfree.join(", "));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use omaflake_client::models::NetworkMode;

    #[test]
    fn recipe_rows() {
        assert_eq!(
            recipes_header(),
            "RECIPE       AUTHOR    KIND   ARCH            CPU RAM   DISK  NETWORK  SHARE EPHEMERAL IMAGE"
        );
        let mut d = RecipeDefaults::new(
            GuestKind::Nixos,
            Some(vec!["aarch64-linux".into(), "x86_64-linux".into()]),
            4,
            8,
            40,
            NetworkMode::Shared,
            true,
            false,
            None,
        );
        d.author = Some("omaflake".into());
        assert_eq!(
            recipes_row(&recipe_label("dev", true, None), &d, "– (omaf build dev)"),
            format!(
                "dev ⚗        omaflake  nixos  {}4   8G    40G   shared   yes   no        – (omaf build dev)",
                pad(
                    &format!("{},{}", Platform::architecture("aarch64-linux"), Platform::architecture("x86_64-linux")),
                    16
                )
            )
        );
        assert_eq!(recipe_label("dev", false, Some(&"my-fork".to_string())), "dev (my-fork)");
    }

    #[test]
    fn available_lines() {
        assert_eq!(
            available_line("omaflake/nixos/minimal", "installed", "A small NixOS"),
            "  omaflake/nixos/minimal            installed         A small NixOS"
        );
    }

    #[test]
    fn version_states() {
        let mut v = omaflake_vm::recipe_sources::Version {
            id: "omaflake.nixos.dev@apple".into(),
            source: "folder".into(),
            added: None,
            is_newest: true,
            is_live: true,
            images: vec!["a".into(), "b".into()],
        };
        assert_eq!(version_state(&v), "in the folder, newest, images: 2");
        v.is_live = false;
        v.is_newest = false;
        v.images.clear();
        assert_eq!(version_state(&v), "");
    }
}
