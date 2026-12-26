// SPDX-License-Identifier: AGPL-3.0-or-later
//! Instances, images, settings, doctor and builder – port of Sources/omaf/Omaf.swift (the recipe list and build are in
//! recipes.rs).

use std::os::unix::fs::MetadataExt;
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::time::{Duration, Instant};

use omaflake_client::models::{DisplayMode, GuestKind, NetworkMode, PrerequisiteStatus, VmStatus};
use omaflake_client::types::{DataMoveResult, RecipeSettings, StopAnswer};
use omaflake_core::Error;
use omaflake_core::instances::InstanceConfig;
use omaflake_core::omaflake_id::OmaflakeId;
use omaflake_core::recipes::{RecipeDefaults, RecipeId};
use omaflake_vm::builder_health::{BuilderHealth, Trust};
use omaflake_vm::builder_maintenance::BuilderMaintenance;
use omaflake_vm::cli_link::CliLink;
use omaflake_vm::guest_choices::GuestChoices;
use omaflake_vm::linux_builder::LinuxBuilder;
use omaflake_vm::qemu_command::Accel;
use omaflake_vm::qemu_command::GlBackend;
use omaflake_vm::volumes::Volumes;
use omaflake_vm::{AgentState, GuestSettings, MacOsRelease, Paths, Prerequisite, Prerequisites, VmBackend};
use serde_json::json;

use super::service;
use crate::cli;
use crate::util::{
    Env, Failure, Outcome, choose_recipe, folder_path, gib, local_date, pad, resolve_image, sudo, usage,
};

fn running(name: &str) -> Error {
    Error::new(format!("\"{name}\" is running – first run: omaf stop {name}"))
}

// MARK: - Images

pub fn images_remove(name: &str) -> Outcome {
    let env = Env::new();
    let image = resolve_image(name, &env)?;
    service::rpc("images.remove", json!({"name": image}))?;
    println!("{image} deleted.");
    Ok(())
}

/// `omaf images unchain <name>` (plan B184): the unchained copy of a macOS image – here, never in the service: the
/// steps in Recovery and the extension's approval are done by the person at this terminal, in the VM's window
pub fn images_unchain(name: &str, no_tools: bool) -> Outcome {
    use omaflake_vm::MacBaseInstaller;
    use omaflake_vm::credentials::Credentials;
    let env = Env::new();
    let image = env.images().image(&resolve_image(name, &env)?)?;
    let credentials = Credentials::new(env.paths.clone());
    let Some(credential) = image.info.credential.as_deref().and_then(|id| credentials.get(id)) else {
        return Err(Error::new(format!(
            "{} has no credential here – its guest user's password is needed for the unchained copy",
            image.name
        ))
        .into());
    };
    let login = credentials.login(&credential)?;
    let installer = MacBaseInstaller::new(env.paths.clone(), env.backends()?.vz()?.clone());
    let tools = if no_tools { None } else { MacBaseInstaller::unchained_tools() };
    if !no_tools && tools.is_none() {
        println!(
            "This omaflake has no omaflake Tools with the camera extension – the copy gets System Integrity Protection off only."
        );
    }
    let step = |n: u32, title: &str| println!("[{n}/{}] {title}", omaflake_vm::mac_base_unchain::STEPS);
    let copy = installer.unchain_image(
        &image,
        &login.user,
        &login.password,
        tools.as_deref(),
        &|line: &str| {
            println!("{line}");
            let _ = std::io::Write::flush(&mut std::io::stdout());
        },
        &step,
    )?;
    println!("A VM from it: omaf new <name> --image {}", copy.name);
    Ok(())
}

pub fn images_list() -> Outcome {
    let env = Env::new();
    let backends = env.backends()?;
    let instances = backends.store.list();
    let images = env.images();
    let lengths = omaflake_vm::omaflake_id::current_lengths(&env.paths);
    for image in images.list() {
        let current =
            if images.current(image.recipe()).is_some_and(|c| c.name == image.name) { "  (current)" } else { "" };
        let users: Vec<&str> = instances.iter().filter(|c| c.image == image.name).map(|c| c.name.as_str()).collect();
        let used = if users.is_empty() { "–".to_string() } else { users.join(", ") };
        println!("{}{current}", image.name);
        println!("    ID:        {}", OmaflakeId::image(&image.name, image.recipe(), lengths.image));
        println!(
            "    Recipe:    {}   revision {}, {}",
            RecipeId::qualified(image.recipe()),
            image.info.revision,
            local_date(&image.info.created, "%Y-%m-%d %H:%M")
        );
        println!("    System:    {}", image.info.system);
        let look =
            image.info.look.as_deref().map_or("unknown (built before looks)".to_string(), GuestChoices::look_name);
        println!("    Look:      {look}");
        let credential = match &image.info.credential {
            None => "this computer's user and name".to_string(),
            Some(id) => omaflake_vm::credentials::Credentials::new(env.paths.clone())
                .get(id)
                .map(|c| c.name)
                .or_else(|| image.info.credential_name.clone().map(|n| format!("{n} (removed)")))
                .unwrap_or_else(|| id.clone()),
        };
        println!("    Credential: {credential}");
        if image.info.unchained {
            println!(
                "    Unchained: System Integrity Protection off – new VMs: omaf new <name> --image {}",
                image.name
            );
        }
        println!("    Instances: {used}");
    }
    // Images this omaflake cannot read (too old, too new, damaged, plan B114)
    for u in images.unreadable() {
        println!("⚠ {}: {}", u.name, u.reason);
    }
    Ok(())
}

// MARK: - Instances

pub fn new(a: &cli::New) -> Outcome {
    let env = Env::new();
    let defaults = env.images().recipe_defaults();
    let images = env.images();
    let (recipe, image, mut settings) = if let Some(input) = &a.image {
        let image = images.image(&resolve_image(input, &env)?)?;
        let recipe = image.recipe().to_string();
        let settings = defaults.get(&recipe).cloned().unwrap_or_else(|| imported_defaults(image.kind()));
        (recipe, image, settings)
    } else {
        let Some(input) = a.recipe.as_ref().or(a.flavor.as_ref()) else {
            return Err(usage(&["new"], "Missing expected argument '--recipe <recipe>' or '--image <image>'"));
        };
        let chooser = |ids: &[String]| choose_recipe(&env, ids);
        // A name: the newest version of its line that has an image, else its newest (plan B111)
        let has_image = |id: &str| images.current(id).is_some();
        match RecipeId::resolve_newest_in(input, &defaults, &env.recipe_places(), &has_image, Some(&chooser)) {
            Ok(recipe) => {
                let Some(image) = images.current(&recipe) else {
                    return Err(
                        Error::new(format!("No image for \"{recipe}\" yet – first run: omaf build {recipe}")).into()
                    );
                };
                let settings = defaults[&recipe].clone();
                (recipe, image, settings)
            }
            // An image imported from another computer: its recipe (line) is not one of this computer's
            Err(e) => {
                let imported: Vec<_> = images
                    .list()
                    .into_iter()
                    .filter(|i| !defaults.contains_key(i.recipe()) && names_recipe(input, i.recipe()))
                    .collect();
                let mut lines: Vec<String> = imported.iter().map(|i| i.info.recipe.clone()).collect();
                lines.sort();
                lines.dedup();
                let [recipe] = lines.as_slice() else {
                    if lines.len() > 1 {
                        return Err(Error::new(format!(
                            "{input} names several imported images' recipes – choose one with --image (omaf images)"
                        ))
                        .into());
                    }
                    return Err(e.into());
                };
                // Its current image – an imported one has no current link: the newest
                let newest = imported.into_iter().filter(|i| i.recipe() == recipe).max_by_key(|i| i.info.created);
                let Some(image) = images.current(recipe).or(newest) else { return Err(e.into()) };
                eprintln!(
                    "Note: {} is an imported image; its recipe is not here – the VM gets omaflake's standard values.",
                    image.name
                );
                let settings = imported_defaults(image.kind());
                (recipe.clone(), image, settings)
            }
        }
    };
    if let Some(v) = cli::inverted(a.ephemeral, a.no_ephemeral) {
        settings.ephemeral = v;
    }
    if let Some(v) = cli::inverted(a.audio, a.no_audio) {
        settings.audio = Some(v);
    }
    if let Some(v) = cli::inverted(a.microphone, a.no_microphone) {
        settings.microphone = Some(v);
    }
    if let Some(v) = cli::inverted(a.clipboard, a.no_clipboard) {
        settings.clipboard = Some(v);
    }
    if let Some(v) = cli::inverted(a.camera, a.no_camera) {
        settings.camera = Some(v);
    }
    if settings.kind == GuestKind::Macos && settings.camera == Some(true) && !image.info.unchained {
        eprintln!(
            "Note: in macOS VMs apps see the camera as \"OBS Virtual Camera\" – install OBS in the VM (plan B169)."
        );
    }
    if image.info.unchained {
        eprintln!("Note: {} is unchained – this VM runs with System Integrity Protection off (plan B184).", image.name);
    }
    if let Some(v) = cli::inverted(a.midi, a.no_midi) {
        settings.midi = Some(v);
    }
    if let Some(v) = cli::inverted(a.share, a.no_share) {
        settings.share = v;
    }
    // A profile's CPU cores and RAM (plan B142): the one named, else the default; --cpus and --memory win
    let profiles = omaflake_vm::profiles::Profiles::new(env.paths.clone());
    let profile = match &a.profile {
        Some(p) => {
            Some(profiles.find(p).ok_or_else(|| usage(&["new"], format!("No profile {p} – see omaf profiles")))?)
        }
        None => profiles.default_profile(),
    };
    let needs = (settings.cpus, settings.memory_gb);
    if let Some(p) = &profile {
        settings.cpus = p.cpus;
        settings.memory_gb = p.memory_gb;
    }
    if let Some(cpus) = a.cpus {
        settings.cpus = cpus;
    }
    if let Some(user) = &a.user {
        settings.user = Some(user.clone());
    }
    if let Some(memory) = a.memory {
        settings.memory_gb = memory;
    }
    if let Some(disk) = a.disk {
        settings.disk_gb = disk;
    }
    // Only a recipe here says what it needs (an imported image's values are standard ones)
    if defaults.contains_key(&recipe) && (settings.cpus < needs.0 || settings.memory_gb < needs.1) {
        eprintln!(
            "Note: the recipe needs at least {} CPU cores and {} GB RAM – this VM gets {} and {} GB.",
            needs.0, needs.1, settings.cpus, settings.memory_gb
        );
    }
    if let Some(network) = &a.network {
        let Some(mode) = NetworkMode::ALL.into_iter().find(|m| m.as_str() == network) else {
            return Err(Error::new(format!("Unknown network mode \"{network}\"")).into());
        };
        settings.network = mode;
    }
    let mut share_path = None;
    if let Some(dir) = &a.share_dir {
        let path = folder_path(dir);
        if !path.is_dir() {
            return Err(Error::new(format!("No such folder: {}", path.display())).into());
        }
        share_path = Some(path.to_string_lossy().into_owned());
        settings.share = true;
    }
    // More displays (plan B171): NixOS VMs only – checked before the VM exists
    let displays = a.displays.filter(|n| *n != 1);
    if let Some(n) = displays {
        if settings.kind != GuestKind::Nixos {
            return Err(Error::new("macOS VMs have one display – Virtualization.framework allows no more").into());
        }
        if !(1..=InstanceConfig::MAX_DISPLAYS).contains(&n) {
            return Err(
                Error::new(format!("{n} displays are not possible – 1 to {}", InstanceConfig::MAX_DISPLAYS)).into()
            );
        }
    }
    let networks = omaflake_vm::networks::Networks::new(env.paths.clone());
    for n in &a.join {
        networks.get(n)?; // before the VM exists: a wrong name leaves nothing behind
    }
    // Volumes (plan B187): each "<volume>[=<name in the VM>]", checked before the VM exists
    let wanted: Vec<(String, Option<String>)> = a
        .volume
        .iter()
        .map(|v| match v.split_once('=') {
            Some((v, m)) => (v.trim().to_string(), Some(m.trim().to_string())),
            None => (v.trim().to_string(), None),
        })
        .collect();
    for (v, m) in &wanted {
        Volumes::validate_name(v)?;
        if let Some(m) = m {
            Volumes::validate_mount(m)?;
        }
    }
    // Created by the core service (`vms.create`), as the app's New VM page does. Its volumes: without --share and
    // --share-dir only those named; else its own one (in the folder given) and those named besides
    let store = env.backends()?.store;
    let volumes = Volumes::new(env.paths.clone());
    let known = |v: &str| volumes.list(&store.list()).iter().any(|x| x.name == v);
    let only_named = !wanted.is_empty() && !a.share && a.share_dir.is_none();
    let mut params = json!({
        "name": a.name,
        "image": image.name,
        "settings": RecipeSettings {
            kind: settings.kind,
            cpus: settings.cpus,
            memory_gb: settings.memory_gb,
            disk_gb: settings.disk_gb,
            network: settings.network,
            share: settings.share,
            ephemeral: settings.ephemeral,
            user: settings.user.clone(),
            audio: settings.audio,
            microphone: settings.microphone,
            clipboard: settings.clipboard,
            camera: settings.camera,
            midi: settings.midi,
            display: settings.display,
            displays,
        },
    });
    if let Some(path) = share_path {
        params["sharePath"] = json!(path);
    }
    if only_named {
        let list: Vec<serde_json::Value> =
            wanted.iter().map(|(v, m)| json!({"volume": v, "as": m, "create": !known(v)})).collect();
        params["volumes"] = json!(list);
    }
    // Its modules' fields (plan B206): those given, then in a terminal each required one still missing
    let modules = super::settings::fields_of_recipe(image.recipe())?;
    let whens = [omaflake_client::types::FieldWhen::Create, omaflake_client::types::FieldWhen::Always];
    let mut fields =
        super::settings::parse(&modules, &whens, &a.set, a.stdin.as_deref(), "omaf recipes show <recipe>")?;
    if std::io::IsTerminal::is_terminal(&std::io::stdin()) && a.stdin.is_none() {
        super::settings::ask(&modules, &mut fields, &|_, f| {
            whens.contains(&f.when) && f.required && f.default.is_none()
        })?;
    }
    if !fields.is_empty() {
        params["fields"] = json!(fields);
    }
    service::rpc("vms.create", params)?;
    if !only_named {
        for (v, m) in &wanted {
            if !known(v) {
                service::rpc("volumes.create", json!({"name": v}))?;
            }
            service::rpc("volumes.attach", json!({"volume": v, "vm": a.name, "as": m}))?;
        }
    }
    let c = store.load(&a.name)?;
    println!("{}", created_line(&c));
    for n in &a.join {
        let joined = service::rpc("networks.join", json!({"network": n, "vm": c.name}))?;
        println!("{} joins network {} as {}", c.name, n, joined["address"].as_str().unwrap_or("?"));
    }
    Ok(())
}

/// A VM's values for an image whose recipe is not here (imported from another computer) – the New VM page's for a
/// recipe that is gone
fn imported_defaults(kind: GuestKind) -> RecipeDefaults {
    RecipeDefaults::new(kind, None, 4, 8, 64, NetworkMode::Shared, false, false, None)
}

/// Whether `input` ("name", "kind/name", "author/kind/name") names the recipe of `id` ("author.kind.name@words")
fn names_recipe(input: &str, id: &str) -> bool {
    let Some(p) = RecipeId::parts(id) else { return false };
    let parts: Vec<&str> = input.split('/').collect();
    match parts.as_slice() {
        [name] => *name == p.name,
        [kind, name] => *kind == p.kind.as_str() && *name == p.name,
        [author, kind, name] => *author == p.author && *kind == p.kind.as_str() && *name == p.name,
        _ => false,
    }
}

/// "Instance <name> created (image <image>, SSH port <port>[, ephemeral])."
pub fn created_line(c: &InstanceConfig) -> String {
    let ssh = if c.guest_kind() == GuestKind::Macos {
        "SSH on its NAT address".to_string()
    } else {
        format!("SSH port {}", c.ssh_port)
    };
    format!("Instance {} created (image {}, {ssh}{}).", c.name, c.image, if c.ephemeral { ", ephemeral" } else { "" })
}

/// What a start shows: without --window/--headless the recipe's `display` decides (default: headless); a window gets
/// 3D (gpu) unless it is a macOS guest, --no-gl, the recipe asks for a plain window or QEMU cannot do it (`gl`).
pub fn display_for(
    window: bool,
    headless: bool,
    no_gl: bool,
    c: &InstanceConfig,
    gl: impl FnOnce() -> omaflake_core::Result<bool>,
) -> omaflake_core::Result<DisplayMode> {
    let wanted = if headless {
        DisplayMode::None
    } else if window {
        DisplayMode::Gpu
    } else {
        c.display.unwrap_or(DisplayMode::None)
    };
    Ok(if wanted == DisplayMode::None {
        DisplayMode::None
    } else if c.guest_kind() == GuestKind::Macos || no_gl || wanted == DisplayMode::Window {
        DisplayMode::Window
    } else if gl()? {
        DisplayMode::Gpu
    } else {
        DisplayMode::Window
    })
}

pub fn start(a: &cli::Start) -> Outcome {
    let env = Env::new();
    let backends = env.backends()?;
    let c = backends.store.load(&a.name)?;
    let gl = match a.gl.as_str() {
        "es" => GlBackend::Es,
        "on" => GlBackend::On,
        _ => return Err(Error::new("--gl must be es or on").into()),
    };
    let display = display_for(a.window, a.headless, a.no_gl, &c, || Ok(backends.qemu()?.runtime.capabilities().gl))?;
    if a.recovery && c.guest_kind() != GuestKind::Macos {
        return Err(Error::new("--recovery is for macOS VMs").into());
    }
    // Started by the core service (`vms.start`), under its lock: the app sees it at once, and the service starts a
    // macOS guest's helpers – the agent with the camera, MIDI and the diagnosis – once SSH answers (plan B194)
    let shown = match display {
        DisplayMode::None => "none",
        DisplayMode::Window => "window",
        DisplayMode::Gpu => "gpu",
    };
    service::rpc("vms.start", json!({"name": a.name, "display": shown, "gl": gl.as_str(), "recovery": a.recovery}))?;
    if a.window && c.guest_kind() == GuestKind::Nixos {
        let shown = if display == DisplayMode::Gpu {
            format!("3D (virtio-gpu-gl, gl={})", gl.as_str())
        } else {
            "no 3D".to_string()
        };
        println!("Display: {shown}");
    }
    let backend = backends.backend_for(&c)?;
    let pid = match c.guest_kind() {
        GuestKind::Nixos => backends.qemu().ok().and_then(|q| q.runtime.pid(&c.name)),
        GuestKind::Macos => backends.vz().ok().and_then(|vz| vz.pid(&c)),
    };
    println!("{}", running_line(&c, pid.unwrap_or_default()));
    if c.guest_kind() == GuestKind::Nixos {
        // Linux hosts without a usable /dev/kvm (plan B124)
        if let Some(line) =
            backends.qemu().ok().and_then(|q| q.runtime.accelerator(&c.name)).and_then(|a| accel_line(a, kvm_usable()))
        {
            println!("{line}");
        }
    }
    if a.wait {
        wait_for_ssh(&c, backend, 300.0)?;
    }
    Ok(())
}

/// What `omaf start` says about QEMU's accelerator: only TCG is worth a line (plan B124) – forced (`kvm_usable`: KVM
/// was there, OMAFLAKE_ACCEL=tcg) or for want of /dev/kvm
pub fn accel_line(accel: Accel, kvm_usable: bool) -> Option<&'static str> {
    (accel == Accel::Tcg).then_some(if kvm_usable {
        "Accelerator: TCG – emulated, many times slower (OMAFLAKE_ACCEL=tcg); SSH may take minutes"
    } else {
        "Accelerator: TCG – emulated, many times slower (no usable /dev/kvm – see omaf doctor); SSH may take minutes"
    })
}

/// Whether this host's /dev/kvm can be used (a TCG start then was forced)
fn kvm_usable() -> bool {
    omaflake_vm::qemu_host::KvmState::detect() == omaflake_vm::qemu_host::KvmState::Usable
}

/// "<name> is running (PID <pid>[, SSH …])."
pub fn running_line(c: &InstanceConfig, pid: i32) -> String {
    let ssh = if c.network == NetworkMode::None {
        String::new()
    } else if c.guest_kind() == GuestKind::Macos {
        ", SSH once it has its NAT address (omaf wait)".to_string()
    } else {
        format!(", SSH 127.0.0.1:{}", c.ssh_port)
    };
    format!("{} is running (PID {pid}{ssh}).", c.name)
}

pub fn stop(a: &cli::Stop) -> Outcome {
    // Read first: a VM that is not there says so in the store's words
    Env::new().backends()?.store.load(&a.name)?;
    // Longer than any VM takes: "never give up" (JSON has no infinity)
    let timeout = if a.timeout.is_finite() { a.timeout.clamp(0.0, 1e9) } else { 1e9 };
    let answer: StopAnswer = service::rpc_as("vms.stop", json!({"name": a.name, "timeout": timeout}))?;
    println!("{}: {}.", a.name, answer.result.description());
    Ok(())
}

/// Reset, upgrade and rm: the instance must be there and stopped – said here in the command's own words; the core
/// service checks it again under the instance's lock
fn stopped(name: &str) -> Outcome {
    let backends = Env::new().backends()?;
    let c = backends.store.load(name)?;
    if backends.backend_for(&c)?.status(&c) != VmStatus::Stopped {
        return Err(running(name).into());
    }
    Ok(())
}

pub fn reset(name: &str, yes: bool) -> Outcome {
    if !yes && !confirmed(&format!("Reset {name}? Everything on its disk is deleted (its volumes' folders stay)."))? {
        return Ok(());
    }
    stopped(name)?;
    service::rpc("vms.reset", json!({"name": name}))?;
    println!("{name} reset.");
    Ok(())
}

pub fn upgrade(name: &str, keep: bool) -> Outcome {
    // In place (plan B178): a job of the core service that builds and copies the system, the VM running – its log on
    // stderr, Ctrl-C cancels it. The ended job says how it went: its result's message, or its error – read wrong, a
    // failed upgrade printed nothing and exited 0 (plan B189)
    if keep {
        use omaflake_client::codes;
        use omaflake_client::types::JobState;
        let job = service::rpc_job("vms.upgrade", json!({"name": name, "keep": true}), &mut service::to_stderr)?;
        return match job.state {
            JobState::Finished => {
                if let Some(m) = job.result.as_ref().and_then(|r| r.get("message")).and_then(|m| m.as_str()) {
                    println!("{m}.");
                }
                Ok(())
            }
            JobState::Cancelled => Err(Error::with_code(codes::CANCELLED, "Upgrade cancelled").into()),
            _ => {
                let why = job.error.unwrap_or_else(|| "The upgrade failed".into());
                let log = job.log_file.map(|f| format!(" (log: {f})")).unwrap_or_default();
                Err(Error::new(format!("{why}{log}")).into())
            }
        };
    }
    let env = Env::new();
    let c = env.backends()?.store.load(name)?;
    let image = env
        .images()
        .current(&c.recipe)
        .ok_or_else(|| Error::new(format!("No image for \"{}\" – first run: omaf build {}", c.recipe, c.recipe)))?;
    stopped(name)?;
    service::rpc("vms.upgrade", json!({"name": name, "image": image.name}))?;
    println!("{name} now uses {}.", image.name);
    Ok(())
}

pub fn remove(name: &str, yes: bool) -> Outcome {
    if !yes && !confirmed(&format!("Delete {name}? Its disk is deleted (its volumes' folders stay)."))? {
        return Ok(());
    }
    stopped(name)?;
    service::rpc("vms.remove", json!({"name": name}))?;
    println!("{name} deleted.");
    Ok(())
}

/// In a terminal: asks `question` and reads y or n (Enter is no); without one nothing is asked – scripts and pipes go
/// on as before. False: the user said no (said so here).
fn confirmed(question: &str) -> Result<bool, Failure> {
    use std::io::{IsTerminal, Write};
    if !std::io::stdin().is_terminal() || !std::io::stderr().is_terminal() {
        return Ok(true);
    }
    eprint!("{question} [y/N] ");
    let _ = std::io::stderr().flush();
    let mut line = String::new();
    std::io::stdin().read_line(&mut line).map_err(|e| Error::new(format!("No answer: {e}")))?;
    let yes = matches!(line.trim().to_ascii_lowercase().as_str(), "y" | "yes");
    if !yes {
        eprintln!("Nothing deleted.");
    }
    Ok(yes)
}

/// Header of `omaf list`
pub fn list_header() -> String {
    pad("NAME", 16)
        + &pad("STATUS", 8)
        + &pad("KIND", 7)
        + &pad("RECIPE", 13)
        + &pad("SSH", 16)
        + &pad("EPHEMERAL", 10)
        + &pad("DISK", 10)
        + "IMAGE"
}

/// One row of `omaf list`
pub fn list_row(c: &InstanceConfig, status: Option<VmStatus>, ssh: &str, used: &str, image_words: usize) -> String {
    let image = RecipeId::base(&c.image).to_string()
        + &RecipeId::words(&c.image).map(|w| format!("@{}", OmaflakeId::short(w, image_words))).unwrap_or_default();
    pad(&c.name, 16)
        + &pad(status.map(|s| s.as_str()).unwrap_or("?"), 8)
        + &pad(c.guest_kind().as_str(), 7)
        + &pad(&RecipeId::name_of_id(&c.recipe), 13)
        + &pad(ssh, 16)
        + &pad(if c.ephemeral { "yes" } else { "no" }, 10)
        + &pad(used, 10)
        + &image
}

pub fn list(a: &cli::List) -> Outcome {
    let env = Env::new();
    let backends = env.backends()?;
    let all = backends.store.list();
    // VMs this omaflake cannot read (too old, too new, damaged, plan B114)
    for u in backends.store.unreadable() {
        println!("⚠ {}: {}", u.name, u.reason);
    }
    if all.is_empty() {
        println!("No instances. Create one with: omaf new <name> --recipe <recipe>");
        return Ok(());
    }
    let lengths = omaflake_vm::omaflake_id::current_lengths(&env.paths);
    println!("{}", list_header());
    for c in &all {
        let mut used = gib(allocated_size(&env.paths.instance(&c.name).disk()));
        let backend = backends.backend_for(c).ok();
        let status = backend.map(|b| b.status(c));
        let mut ssh = c.ssh_port.to_string();
        if c.guest_kind() == GuestKind::Macos {
            // NAT address while running. The disk is an APFS clone of the image; its own share (the changed blocks)
            // cannot be read cheaply, the allocated size would count the shared blocks too.
            ssh = if status == Some(VmStatus::Running) {
                backends.vz().ok().and_then(|vz| vz.address(c)).unwrap_or_else(|| "–".into())
            } else {
                "–".into()
            };
            used = "clone".into();
        }
        println!("{}", list_row(c, status, &ssh, &used, lengths.image));
        if backends.store.is_external(&c.name) {
            println!("    runs from {}", env.paths.instance(&c.name).dir.display());
        }
        if a.long {
            println!("    {}  from {}", OmaflakeId::vm(c, lengths.vm), OmaflakeId::recipe(&c.recipe, lengths.recipe));
        }
    }
    Ok(())
}

/// Blocks the file takes on disk (Swift `totalFileAllocatedSize`); 0 when it is not there
fn allocated_size(file: &Path) -> u64 {
    std::fs::metadata(file).map(|m| m.blocks() * 512).unwrap_or(0)
}

pub fn ssh(a: &cli::Ssh) -> Outcome {
    let env = Env::new();
    let backends = env.backends()?;
    let c = backends.store.load(&a.name)?;
    if c.network == NetworkMode::None {
        return Err(Error::new(format!("\"{}\" has no network – serial console only (omaf log)", a.name)).into());
    }
    let command: Vec<String> = a.command.iter().skip_while(|s| *s == "--").cloned().collect();
    let args = backends.backend_for(&c)?.ssh_arguments(&c, &command);
    let Some((first, rest)) = args.split_first() else { return Err(Error::new("Could not start ssh").into()) };
    let e = std::process::Command::new(first).arg0("ssh").args(rest).exec();
    Err(Error::new(format!("Could not start ssh: {}", omaflake_core::error::os_text(&e))).into())
}

pub fn wait(a: &cli::Wait) -> Outcome {
    let env = Env::new();
    let backends = env.backends()?;
    let c = backends.store.load(&a.name)?;
    wait_for_ssh(&c, backends.backend_for(&c)?, a.timeout)?;
    Ok(())
}

/// Swift `Wait.wait`: until sshd sends its banner, or the timeout
pub fn wait_for_ssh(c: &InstanceConfig, backend: &dyn VmBackend, timeout: f64) -> omaflake_core::Result<()> {
    if c.network == NetworkMode::None {
        return Err(Error::new(format!("\"{}\" has no network – cannot check SSH", c.name)));
    }
    let t0 = Instant::now();
    if !backend.wait_for_ssh(c, Duration::try_from_secs_f64(timeout.max(0.0)).unwrap_or(Duration::MAX)) {
        return Err(Error::new(if backend.status(c) == VmStatus::Stopped {
            format!("\"{}\" is not running", c.name)
        } else {
            format!("SSH not ready after {} s", timeout as i64)
        }));
    }
    println!("{}: SSH ready after {} s.", c.name, t0.elapsed().as_secs());
    Ok(())
}

pub fn agent(a: &cli::Agent) -> Outcome {
    let env = Env::new();
    let backends = env.backends()?;
    let c = backends.store.load(&a.name)?;
    let backend = backends.backend_for(&c)?;
    if backend.status(&c) != VmStatus::Running {
        return Err(Error::new(format!("\"{}\" is not running", a.name)).into());
    }
    let t0 = Instant::now();
    let mut state = backend.agent_state(&c);
    while !state.as_ref().is_some_and(AgentState::is_ready) && t0.elapsed().as_secs_f64() < a.wait {
        std::thread::sleep(Duration::from_millis(500));
        state = backend.agent_state(&c);
    }
    let Some(state) = state else {
        return Err(Error::new(if c.guest_kind() == GuestKind::Macos {
            "macOS guests have no omaflake agent yet (spec §11.9)"
        } else {
            "No word from the agent (yet) – an image built before the agent has none; omaf wait checks SSH"
        })
        .into());
    };
    if a.json {
        println!("{}", String::from_utf8_lossy(&omaflake_core::json::to_pretty(&state, true)?));
        return Ok(());
    }
    for line in agent_lines(&state, omaflake_client::time::Date::now()) {
        println!("{line}");
    }
    Ok(())
}

/// What `omaf agent` prints for a state, `now` for "Reported: … s ago"
pub fn agent_lines(state: &AgentState, now: omaflake_client::time::Date) -> Vec<String> {
    let mut out = Vec::new();
    if let Some(problem) = &state.problem {
        out.push(format!("Problem:  {problem}"));
    }
    if let Some(h) = &state.hello {
        // Swift `formatted(date: .omitted, time: .standard)` – locale-dependent there; 24-hour time here
        let at = state.hello_at.map(|d| format!(" at {}", local_date(&d, "%H:%M:%S"))).unwrap_or_default();
        let protocol = state.protocol_version.map(|v| v.to_string()).unwrap_or_else(|| "none".into());
        let older = if state.agent_is_older() { " (older than this omaflake – rebuild the image)" } else { "" };
        out.push(format!("Agent:    {}, protocol {protocol}{at}{older}", h.agent));
        let guest: Vec<String> =
            [h.os_name.clone(), h.kernel.as_ref().map(|k| format!("kernel {k}")), h.hostname.clone()]
                .into_iter()
                .flatten()
                .collect();
        out.push(format!("Guest:    {}", guest.join(", ")));
    }
    if let Some(s) = &state.status {
        let gb = |n: u64| format!("{:.1} GB", n as f64 / 1_073_741_824.0);
        if let Some(up) = s.uptime {
            out.push(format!("Uptime:   {} s", up as i64));
        }
        if let Some(l) = &s.load {
            out.push(format!("Load:     {}", l.iter().map(|x| format!("{x:.2}")).collect::<Vec<_>>().join(" ")));
        }
        if let Some(m) = &s.memory {
            out.push(format!("Memory:   {} of {} available", gb(m.available), gb(m.total)));
        }
        if let Some(d) = &s.disk {
            out.push(format!("Disk:     {} of {} free ({})", gb(d.free), gb(d.total), d.path));
        }
        for a in s.addresses.iter().flatten() {
            out.push(format!("Address:  {} ({})", a.address, a.interface));
        }
        if let Some(u) = s.users.as_ref().filter(|u| !u.is_empty()) {
            out.push(format!("Users:    {}", u.join(", ")));
        }
        if let Some(at) = state.status_at {
            out.push(format!("Reported: {} s ago", omaflake_client::time::seconds_between(now, at)));
        }
    }
    if let Some(m) = &state.midi {
        let mut line = format!("MIDI:     {} endpoints in the guest", m.endpoints);
        if let Some(r) = &m.round_trip_ms {
            line += &format!(", round trip {:.2} ms (median of {}, max {:.2})", r.median, r.samples, r.max);
        }
        out.push(line);
        if !m.failed.is_empty() {
            out.push(format!("          not created: {}", m.failed.join(", ")));
        }
    }
    if state.goodbye_at.is_some() {
        out.push("The agent said goodbye (the guest is shutting down).".into());
    }
    out
}

pub fn log(a: &cli::Log) -> Outcome {
    let ip = Env::new().paths.instance(&a.name);
    let file = if a.qemu { ip.qemu_log() } else { ip.serial_log() };
    if !file.exists() {
        return Err(Error::new(format!("No log: {}", file.display())).into());
    }
    let mut args = vec!["-n".to_string(), a.lines.to_string()];
    if a.follow {
        args.push("-f".into());
    }
    args.push(file.to_string_lossy().into_owned());
    let _ =
        std::process::Command::new(omaflake_vm::platform::host_tool("/usr/bin/tail")).arg0("tail").args(&args).exec();
    Err(Error::new("Could not start tail").into())
}

pub fn set(a: &cli::Set) -> Outcome {
    let store = Env::new().backends()?.store;
    // Read first: a VM that is not there says so in the store's words
    store.load(&a.name)?;
    // By the core service (`vms.set`), under the instance's lock: it checks the host's limits and what needs the VM
    // stopped, and writes a macOS VM's folder too (plan B164)
    let mut params = json!({"name": a.name});
    let numbers = [("cpus", a.cpus), ("memoryGb", a.memory), ("diskGb", a.disk), ("displays", a.displays)];
    for (key, value) in numbers {
        if let Some(n) = value {
            params[key] = n.into();
        }
    }
    let switches = [
        ("audio", cli::inverted(a.audio, a.no_audio)),
        ("microphone", cli::inverted(a.microphone, a.no_microphone)),
        ("clipboard", cli::inverted(a.clipboard, a.no_clipboard)),
        ("camera", cli::inverted(a.camera, a.no_camera)),
        ("midi", cli::inverted(a.midi, a.no_midi)),
    ];
    for (key, value) in switches {
        if let Some(v) = value {
            params[key] = v.into();
        }
    }
    service::rpc("vms.set", params)?;
    println!("{}", set_line(&store.load(&a.name)?));
    Ok(())
}

/// "<name>: 4 CPU, 8 GB, disk 64 GB, sound on, microphone off, clipboard on, camera off, MIDI off (from the next
/// start)"; ", 2 displays" before the bracket when it has more than one
pub fn set_line(c: &InstanceConfig) -> String {
    let on = |b: bool| if b { "on" } else { "off" };
    let displays = match c.displays_count() {
        1 => String::new(),
        n => format!(", {n} displays"),
    };
    format!(
        "{}: {} CPU, {} GB, disk {} GB, sound {}, microphone {}, clipboard {}, camera {}, MIDI {}{displays} (from the next \
         start)",
        c.name,
        c.cpus,
        c.memory_gb,
        c.disk_gb,
        on(c.sound_on()),
        on(c.microphone_on()),
        on(c.clipboard_on()),
        on(c.camera_on()),
        on(c.midi_on())
    )
}

// MARK: - Settings, doctor, builder

pub fn config(a: &cli::Config) -> Outcome {
    let mut env = Env::new();
    if let Some(home) = &a.home {
        // A job of the core service (`dataFolder.move`): it serves the new folder from then on
        let target = if home == "default" { Paths::default_home() } else { folder_path(home) };
        let job = service::rpc_job("dataFolder.move", json!({"target": target}), &mut service::to_stdout)?;
        let moved: DataMoveResult = service::finished_as(job, "Moving the data folder")?;
        env = Env::with_paths(Paths::new(moved.data_folder, Some(env.paths.config_file.clone())));
    }
    // The settings given, changed by the core service (`settings.set`): null is "back to the default"
    let mut change = serde_json::Map::new();
    if let Some(flake) = &a.flake {
        // Flake URLs (path:, github:, git+file:, …) as given; folders as absolute paths
        let flake = if flake.contains(':') { flake.clone() } else { folder_path(flake).to_string_lossy().into_owned() };
        change.insert("flake".into(), json!(flake));
    }
    if let Some(qemu) = &a.qemu {
        change.insert("qemu".into(), json!(qemu));
    }
    if let Some(runner) = &a.runner {
        change.insert("runner".into(), json!(folder_path(runner)));
    }
    if let Some(nix) = &a.nix {
        change.insert("nix".into(), json!(folder_path(nix)));
    }
    if let Some(k) = &a.host_keyboard {
        if !k.is_empty() && !GuestChoices::KEYBOARDS.iter().any(|(c, _)| c == k) {
            let codes: Vec<&str> = GuestChoices::KEYBOARDS.iter().map(|(c, _)| *c).collect();
            return Err(usage(&["config"], format!("--host-keyboard: one of {}", codes.join(", "))));
        }
        change.insert("hostKeyboard".into(), if k.is_empty() { json!(null) } else { json!(k) });
    }
    if let Some(keep) = &a.keep_recipe_versions {
        if keep != "on" && keep != "off" {
            return Err(usage(&["config"], "--keep-recipe-versions: on or off"));
        }
        change.insert("keepRecipeVersions".into(), json!(keep == "on"));
    }
    if let Some(on) = &a.allow_unverified_authors {
        if on != "on" && on != "off" {
            return Err(usage(&["config"], "--allow-unverified-authors: on or off"));
        }
        change.insert("allowUnverifiedAuthors".into(), json!(on == "on"));
    }
    if let Some(on) = &a.volumes_in_finder {
        if on != "on" && on != "off" {
            return Err(usage(&["config"], "--volumes-in-finder: on or off"));
        }
        change.insert("volumesInFinder".into(), json!(on == "on"));
    }
    if let Some(f) = &a.volumes_folder {
        let folder = match f.as_str() {
            "default" | "" => json!(null),
            f => json!(
                std::fs::canonicalize(omaflake_vm::platform::expand_tilde(f))
                    .map_err(|_| Error::new(format!("--volumes-folder: no folder {f}")))?
            ),
        };
        change.insert("volumesFolder".into(), folder);
    }
    if let Some(n) = &a.volumes_name {
        let name = if n != "default" && !n.trim().is_empty() { json!(n.trim()) } else { json!(null) };
        change.insert("volumesName".into(), name);
    }
    if !change.is_empty() {
        service::rpc("settings.set", change.into())?;
    }
    if a.keep_recipe_versions.as_deref() == Some("off") {
        // Also when it was off already: older versions go unless an image uses them (plan B111)
        service::rpc("recipes.pruneVersions", json!(null))?;
    }
    for line in config_lines(&env.settings(), &env.paths, &GuestSettings::current(&env.paths)) {
        println!("{line}");
    }
    Ok(())
}

/// What `omaf config` shows
pub fn config_lines(s: &omaflake_vm::Settings, paths: &Paths, g: &GuestSettings) -> Vec<String> {
    vec![
        format!("flake:  {}", s.flake.as_deref().unwrap_or("–")),
        format!("qemu:   {}", s.qemu.as_deref().unwrap_or("– (PATH)")),
        format!("runner: {}", s.runner.as_deref().unwrap_or("– (next to omaf, then PATH)")),
        format!("nix:    {}", s.nix.as_deref().unwrap_or("– (PATH)")),
        format!("home:   {}", paths.root.display()),
        format!("config: {}", paths.config_file.display()),
        format!(
            "keyboard: {} (this computer's{})",
            s.host_keyboard.clone().unwrap_or_else(|| GuestSettings::mac().keyboard),
            if s.host_keyboard.is_some() { "" } else { ", as the system says" }
        ),
        format!("ssh keys: {} (into every guest)", g.authorized_keys.len()),
        format!(
            "default locale: {}",
            omaflake_vm::locales::Locales::new(paths.clone()).default_locale().map_or_else(
                || "– (none yet: images get this computer's values; omaf locales add)".to_string(),
                |l| format!("{} ({}, {}, {})", l.name, l.locale, l.time_zone, l.keyboards.join("+"))
            )
        ),
        format!(
            "default credential: {}",
            omaflake_vm::credentials::Credentials::new(paths.clone())
                .default_credential()
                .map_or_else(|| "– (none yet: omaf credentials add)".to_string(), |c| c.name)
        ),
        format!(
            "default look: {}",
            omaflake_vm::looks::LookStore::new(paths.clone())
                .default_look(s)
                .map_or_else(|| "– (none installed: omaf looks install recommended)".to_string(), |l| l.title)
        ),
        format!(
            "recipe versions: {}",
            if s.keep_recipe_versions.unwrap_or(false) {
                "older ones are kept"
            } else {
                "the newest and those images use"
            }
        ),
        format!(
            "unverified authors: {}",
            if s.allow_unverified_authors.unwrap_or(false) {
                "allowed – no warning"
            } else {
                "their recipes carry a warning"
            }
        ),
        if cfg!(target_os = "macos") && s.volumes_in_finder.unwrap_or(true) {
            format!(
                "volumes in the Finder: {} as “{}”",
                omaflake_vm::finder_volumes::folder(paths, s).display(),
                s.volumes_name.as_deref().unwrap_or("omaflake volumes")
            )
        } else {
            "volumes in the Finder: off".to_string()
        },
    ]
}

pub fn doctor(a: &cli::Doctor) -> Outcome {
    if a.install_cli || a.uninstall_cli {
        return cli_link(a.install_cli);
    }
    let env = Env::new();
    let pre = Prerequisites::new(env.paths.clone());
    let latest = env.backends().ok().and_then(|b| b.vz().ok().and_then(|vz| MacOsRelease::latest(&vz.runner)));
    let groups = [
        ("Requirements", pre.check()),
        ("NixOS preflight", pre.nixos_preflight()),
        ("macOS preflight", pre.macos_preflight(latest.as_ref())),
    ];
    for (title, items) in &groups {
        // A Linux host has no macOS preflight (plan B124)
        if items.is_empty() {
            continue;
        }
        println!("{title}");
        for p in items {
            for line in doctor_lines(p) {
                println!("{line}");
            }
        }
    }
    if groups[0].1.iter().any(|p| p.required() && p.status == PrerequisiteStatus::Missing) {
        return Err(Failure::Exit(1));
    }
    Ok(())
}

/// One item of `omaf doctor`: mark, name, detail; then hint and install command (continued lines indented)
pub fn doctor_lines(p: &Prerequisite) -> Vec<String> {
    let mark = match p.status {
        PrerequisiteStatus::Ok => "✓",
        PrerequisiteStatus::Limited => "~",
        PrerequisiteStatus::Missing => "✗",
    };
    let mut out = vec![format!("  {mark} {}{}", pad(p.item.as_str(), 15), p.detail)];
    if !p.hint.is_empty() {
        out.push(format!("      {}", p.hint));
    }
    if let Some(cmd) = &p.install {
        out.push(format!("      {}", cmd.replace("\\\n", "\\\n      ")));
    }
    out
}

/// `omaf doctor --install-cli` / `--uninstall-cli`: the link to this omaf (cli_link.rs); root through sudo on macOS
fn cli_link(install: bool) -> Outcome {
    let link = CliLink::current();
    let as_root = |script: &str| -> omaflake_core::Result<()> {
        println!("{} needs an administrator (sudo) …", link.link.display());
        sudo(script).map_err(|_| Error::new("sudo failed – nothing was changed"))
    };
    let done = if install { link.install(&as_root)? } else { link.uninstall(&as_root)? };
    println!("{done}");
    Ok(())
}

fn stderr_line(line: &str) {
    eprintln!("{line}");
}

fn stdout_line(line: &str) {
    println!("{line}");
}

/// `omaf builder setup`: omaflake's own Linux builder, as the user – no nix-darwin, no sudo (plan B160). A builder
/// of Nix's own (nix-darwin) is used as it is.
pub fn builder_setup() -> Outcome {
    let b = LinuxBuilder::new(Env::new().paths);
    b.set_up(&stdout_line, &|| false)?;
    println!("The Linux builder runs.");
    Ok(())
}

/// `omaf builder apply`: omaflake's builder built again with its settings (as the user); with nix-darwin's builder
/// darwin-rebuild of omaflake's builder host (sudo)
pub fn builder_apply(force: bool) -> Outcome {
    let paths = Env::new().paths;
    let b = LinuxBuilder::new(paths.clone());
    if b.is_set_up() || !b.system_has_builder() {
        b.apply(&stdout_line, &|| false)?;
        println!("Linux builder settings applied.");
        return Ok(());
    }
    let m = BuilderMaintenance::new(paths);
    if !(m.system_is_omaflakes() || force) {
        return Err(Error::new(format!(
            "This Mac's nix-darwin system is not omaflake's builder host ({} is missing). Applying replaces your \
             nix-darwin configuration – run with --force if that is what you want.",
            BuilderMaintenance::MARKER
        ))
        .into());
    }
    println!("Building the builder host …");
    let system = m.build_system("linux-builder", &stderr_line)?;
    sudo(&m.root_script(&BuilderMaintenance::activate_command(&system))?)
}

/// `omaf builder clean-up`: unused paths in the builder – omaflake's as the user, nix-darwin's through sudo
pub fn builder_clean_up() -> Outcome {
    let paths = Env::new().paths;
    let b = LinuxBuilder::new(paths.clone());
    if b.is_set_up() && !b.system_has_builder() {
        let status = std::process::Command::new("/usr/bin/ssh")
            .args(b.ssh_arguments(BuilderMaintenance::CLEAN_UP_REMOTE))
            .status()
            .map_err(|e| Error::new(e.to_string()))?;
        if !status.success() {
            return Err(Error::new("Cleaning up the Linux builder failed – does it run?").into());
        }
        return Ok(());
    }
    let m = BuilderMaintenance::new(paths);
    sudo(&m.root_script(BuilderMaintenance::CLEAN_UP_COMMAND)?)
}

/// `omaf builder check`: does the Linux builder accept this Mac's builds? (plan B175)
pub fn builder_check() -> Outcome {
    println!("Checking whether the Linux builder accepts this Mac's builds …");
    match BuilderHealth::new(Env::new().paths).probe() {
        Trust::Accepted => {
            println!("✓ The Linux builder accepts this Mac's builds.");
            Ok(())
        }
        Trust::Refused => Err(Error::new(
            "The Linux builder refuses what this Mac built (it no longer trusts it). Repair it: omaf builder repair",
        )
        .into()),
        Trust::Failed(why) => Err(Error::new(format!("Checking the Linux builder failed:\n{why}")).into()),
    }
}

/// `omaf builder repair`: a new disk for a builder that refuses the Mac's builds – omaflake's as the user,
/// nix-darwin's through sudo (plan B175)
pub fn builder_repair(force: bool) -> Outcome {
    let paths = Env::new().paths;
    let health = BuilderHealth::new(paths.clone());
    if !force {
        println!("Checking whether the Linux builder accepts this Mac's builds …");
        match health.probe() {
            Trust::Accepted => {
                println!(
                    "✓ The Linux builder accepts this Mac's builds – nothing to repair (--force gives it a new disk anyway)."
                );
                return Ok(());
            }
            Trust::Refused => println!("The Linux builder refuses this Mac's builds – giving it a new disk."),
            Trust::Failed(why) => {
                return Err(Error::new(format!(
                    "Checking the Linux builder failed:\n{why}\nA new disk only helps when it refuses the builds (--force to do it anyway)."
                ))
                .into());
            }
        }
    }
    let builder = LinuxBuilder::new(paths);
    let message = health.repair(
        &stdout_line,
        &|command| {
            sudo(command).map_err(|_| Error::new("Giving the Linux builder a new disk failed (sudo)"))?;
            Ok(String::new())
        },
        &|| builder.wait(10, &stdout_line, &|| false),
    )?;
    println!("✓ {message}.");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use omaflake_client::models::PrerequisiteItem;
    use omaflake_vm::agent_protocol::{AgentAddress, AgentDisk, AgentMemory, ProtocolRange};
    use omaflake_vm::{AgentHello, AgentStatus};

    /// `omaf new -r` finds an imported image's recipe by its name, kind/name or author/kind/name
    #[test]
    fn a_name_names_an_imported_recipe() {
        let id = "alice.nixos.research@abcd-efgh";
        for input in ["research", "nixos/research", "alice/nixos/research"] {
            assert!(names_recipe(input, id), "{input}");
        }
        for input in ["dev", "macos/research", "omaflake/nixos/research", "a/b/c/d", ""] {
            assert!(!names_recipe(input, id), "{input}");
        }
        assert!(!names_recipe("research", "not-an-id"));
        let d = imported_defaults(GuestKind::Nixos);
        assert_eq!((d.cpus, d.memory_gb, d.disk_gb, d.share, d.ephemeral), (4, 8, 64, false, false));
    }

    fn config(name: &str, kind: GuestKind) -> InstanceConfig {
        let mut d = RecipeDefaults::new(
            kind,
            Some(vec!["aarch64-linux".into()]),
            2,
            4,
            20,
            NetworkMode::Shared,
            true,
            false,
            None,
        );
        d.display = None;
        InstanceConfig::new(
            name,
            "omaflake.nixos.dev@apple-banana-cherry",
            "omaflake.nixos.dev@date-eagle-fig",
            "/images/x",
            "aarch64-linux",
            &d,
            2222,
            omaflake_client::time::now(),
        )
    }

    #[test]
    fn list_lines() {
        assert_eq!(
            list_header(),
            "NAME            STATUS  KIND   RECIPE       SSH             EPHEMERAL DISK      IMAGE"
        );
        let c = config("dev", GuestKind::Nixos);
        assert_eq!(
            list_row(&c, Some(VmStatus::Running), "2222", "1.5 GiB", 1),
            "dev             running nixos  dev          2222            no        1.5 GiB   omaflake.nixos.dev@date"
        );
        assert!(list_row(&c, None, "–", "clone", 2).starts_with("dev             ?       "));
    }

    #[test]
    fn instance_lines() {
        let mut c = config("dev", GuestKind::Nixos);
        assert_eq!(created_line(&c), "Instance dev created (image omaflake.nixos.dev@date-eagle-fig, SSH port 2222).");
        assert_eq!(running_line(&c, 42), "dev is running (PID 42, SSH 127.0.0.1:2222).");
        assert!(accel_line(Accel::Tcg, false).unwrap().contains("no usable /dev/kvm"));
        assert!(accel_line(Accel::Tcg, true).unwrap().contains("(OMAFLAKE_ACCEL=tcg)"));
        assert_eq!(accel_line(Accel::Kvm, true), None);
        assert_eq!(accel_line(Accel::Hvf, false), None);
        c.ephemeral = true;
        c.kind = GuestKind::Macos;
        assert_eq!(
            created_line(&c),
            "Instance dev created (image omaflake.nixos.dev@date-eagle-fig, SSH on its NAT address, ephemeral)."
        );
        assert_eq!(running_line(&c, 7), "dev is running (PID 7, SSH once it has its NAT address (omaf wait)).");
        c.network = NetworkMode::None;
        assert_eq!(running_line(&c, 7), "dev is running (PID 7).");
        c.microphone = Some(true);
        c.camera = Some(true);
        assert_eq!(
            set_line(&c),
            format!(
                "dev: {} CPU, {} GB, disk {} GB, sound on, microphone on, clipboard on, camera on, MIDI off (from the next start)",
                c.cpus, c.memory_gb, c.disk_gb
            )
        );
        c.audio = Some(false);
        c.midi = Some(true);
        assert_eq!(
            set_line(&c),
            format!(
                "dev: {} CPU, {} GB, disk {} GB, sound off, microphone off, clipboard on, camera on, MIDI on (from the next start)",
                c.cpus, c.memory_gb, c.disk_gb
            )
        );
    }

    #[test]
    fn display_choice() {
        let mut c = config("dev", GuestKind::Nixos);
        let gl = |b: bool| move || Ok(b);
        assert_eq!(display_for(false, false, false, &c, gl(true)).unwrap(), DisplayMode::None);
        assert_eq!(display_for(true, false, false, &c, gl(true)).unwrap(), DisplayMode::Gpu);
        assert_eq!(display_for(true, false, false, &c, gl(false)).unwrap(), DisplayMode::Window);
        assert_eq!(display_for(true, false, true, &c, gl(true)).unwrap(), DisplayMode::Window);
        assert_eq!(display_for(true, true, false, &c, gl(true)).unwrap(), DisplayMode::None);
        c.display = Some(DisplayMode::Window);
        assert_eq!(display_for(false, false, false, &c, gl(true)).unwrap(), DisplayMode::Window);
        c.display = Some(DisplayMode::Gpu);
        assert_eq!(display_for(false, false, false, &c, gl(true)).unwrap(), DisplayMode::Gpu);
        c.kind = GuestKind::Macos;
        assert_eq!(display_for(true, false, false, &c, gl(true)).unwrap(), DisplayMode::Window);
    }

    #[test]
    fn doctor_items() {
        let mut p = Prerequisite::new(
            PrerequisiteItem::Nix,
            PrerequisiteStatus::Missing,
            "not found",
            "Install Nix:",
            Some("curl … \\\n  | sh".into()),
        );
        assert_eq!(
            doctor_lines(&p),
            vec![
                "  ✗ nix            not found".to_string(),
                "      Install Nix:".into(),
                "      curl … \\\n        | sh".into()
            ]
        );
        p.status = PrerequisiteStatus::Ok;
        p.hint = String::new();
        p.install = None;
        assert_eq!(doctor_lines(&p), vec!["  ✓ nix            not found".to_string()]);
    }

    #[test]
    fn agent_report() {
        let now = omaflake_client::time::Date::now();
        let state = AgentState {
            hello: Some(AgentHello {
                agent: "omaflake-agent 0.2.0".into(),
                protocol: ProtocolRange { min: 1, max: 1 },
                os: None,
                os_name: Some("NixOS 26.05".into()),
                kernel: Some("6.12".into()),
                hostname: Some("dev".into()),
                boot_id: None,
                features: None,
            }),
            hello_at: None,
            protocol_version: Some(1),
            status: Some(AgentStatus {
                uptime: Some(61.9),
                load: Some(vec![0.5, 0.25, 0.126]),
                memory: Some(AgentMemory { total: 4 * 1_073_741_824, available: 1_073_741_824 }),
                disk: Some(AgentDisk { path: "/".into(), total: 20 * 1_073_741_824, free: 5 * 1_073_741_824 }),
                addresses: Some(vec![AgentAddress {
                    interface: "eth0".into(),
                    family: "inet".into(),
                    address: "10.0.2.15".into(),
                }]),
                users: Some(vec![]),
            }),
            status_at: Some(now - jiff::SignedDuration::from_secs(3)),
            goodbye_at: None,
            problem: None,
            features: None,
            midi: Some(omaflake_vm::agent_protocol::AgentMidiState {
                endpoints: 4,
                failed: vec!["Piano".into()],
                round_trip_ms: Some(omaflake_vm::agent_protocol::RoundTrip {
                    min: 0.2,
                    median: 0.31,
                    max: 1.5,
                    samples: 60,
                }),
            }),
            published: None,
        };
        let lines = agent_lines(&state, now);
        assert_eq!(lines[0], format!("Agent:    omaflake-agent 0.2.0, protocol 1{}", older_note(&state)));
        assert_eq!(
            &lines[1..],
            [
                "Guest:    NixOS 26.05, kernel 6.12, dev",
                "Uptime:   61 s",
                "Load:     0.50 0.25 0.13",
                "Memory:   1.0 GB of 4.0 GB available",
                "Disk:     5.0 GB of 20.0 GB free (/)",
                "Address:  10.0.2.15 (eth0)",
                "Reported: 3 s ago",
                "MIDI:     4 endpoints in the guest, round trip 0.31 ms (median of 60, max 1.50)",
                "          not created: Piano",
            ]
        );
    }

    fn older_note(state: &AgentState) -> &'static str {
        if state.agent_is_older() { " (older than this omaflake – rebuild the image)" } else { "" }
    }
}
