// SPDX-License-Identifier: AGPL-3.0-or-later
//! The VMs tab (`vms`) and one VM (`vm`): what the app's `InstanceRow` and `InstanceDetail` showed.

use serde_json::json;

use super::Ctx;
use super::common::*;
use super::text::tf;
use crate::agent_protocol::{AgentState, AgentStatus};
use omaflake_sdk::models::{GuestKind, NetworkMode, VmStatus};
use omaflake_sdk::text::{Arg, Text};
use omaflake_sdk::types::Vm;
use omaflake_sdk::views::common::*;

// The page's model (plan B192: in omaflake-sdk); this file builds it
use omaflake_sdk::views::vms::*;

pub(crate) fn page(ctx: &Ctx, p: &VmsParams) -> VmsPage {
    let f = &p.filter;
    let all = &ctx.vms;
    let rows: Vec<VmRowView> = all
        .iter()
        .filter(|v| f.status.is_none_or(|s| s == (v.status == VmStatus::Running)) && f.kind.is_none_or(|k| k == v.kind))
        .map(|v| row(ctx, v))
        .collect();
    let mut head = ListHead::new("Virtual Machines", rows.len(), all.len());
    head.filter = Some(Filter { active: f.is_active(), groups: f.base_groups("Running", "Stopped") });
    head.actions = vec![
        Action::call(
            "import",
            Text::new("Import"),
            Some("import"),
            "ui.step",
            json!({"page": "import", "params": {"expect": "vm"}}),
        )
        .help(Text::new("Import a VM – a copy into the data folder"))
        .ask(Ask::packages("vm", false, "A VM (.omaflake-vm) – it is copied into the data folder", "Import")),
        Action::call(
            "external",
            Text::new("Run from There"),
            Some("external"),
            "ui.step",
            json!({"page": "import", "params": {"expect": "vm", "external": true}}),
        )
        .help(Text::new("Run a VM from where it is – an external disk, a NAS or a folder; nothing is copied"))
        .ask(Ask::packages(
            "vm",
            true,
            "A VM (.omaflake-vm) to run from where it is – nothing is copied",
            "Run from There",
        )),
    ];
    head.empty = if all.is_empty() {
        Some(Hint::new("vm", Text::new("No VMs yet – create one from an image."), Tone::Normal))
    } else if rows.is_empty() {
        Some(filtered_out("vms"))
    } else {
        None
    };
    VmsPage { head, rows, unreadable: unreadable(&ctx.unreadable_vms) }
}

/// macOS VMs (plan B169): until omaflake's own camera extension (M12) the guest's apps see the camera through OBS
/// Unchained macOS VMs (plan B184) have omaflake's own camera extension from their base
pub(crate) const CAMERA_UNCHAINED: &str = "In the VM, apps see this computer's camera as \"omaflake Camera\" – this VM is unchained and has omaflake's own camera extension";
pub(crate) const CAMERA_MACOS: &str = "In the VM, apps see the camera as \"OBS Virtual Camera\": install OBS there, omaflake sets up its scene; then start OBS's virtual camera";

pub fn unreadable(list: &[omaflake_sdk::types::Unreadable]) -> Vec<Hint> {
    list.iter()
        .map(|u| Hint::new("warning", Text::verbatim(format!("{}: {}", u.name, u.reason)), Tone::Warning))
        .collect()
}

/// "dev (words)" – a recipe as its rows name it (`AppModel.recipeName`)
pub(crate) fn recipe_name(ctx: &Ctx, id: &str) -> String {
    match ctx.recipes.recipes.iter().find(|r| r.id == id) {
        Some(r) => match &r.distinction {
            Some(d) => format!("{} ({d})", r.display_name),
            None => r.display_name.clone(),
        },
        None => crate::models::RecipeId::name_of_id(id),
    }
}

/// The guest kind's symbol with its help
pub fn kind_badge(kind: GuestKind) -> Badge {
    match kind {
        GuestKind::Macos => Badge::new("kind", "macos", Text::new("macOS guest"), Tone::Normal),
        GuestKind::Nixos => Badge::new("kind", "nixos", Text::new("NixOS guest"), Tone::Normal),
    }
}

/// Why a macOS guest cannot start now (`AppModel.macLimitReason`), None if it can
pub(crate) fn mac_limit(ctx: &Ctx) -> Option<Text> {
    let running: Vec<String> = ctx
        .vms
        .iter()
        .filter(|v| v.kind == GuestKind::Macos && v.status == VmStatus::Running)
        .map(|v| v.name.clone())
        .collect();
    (running.len() >= ctx.mac_max).then(|| {
        tf!("macOS allows at most %lld macOS VMs at the same time – running: %@", ctx.mac_max, running.join(", "))
    })
}

pub(crate) fn row(ctx: &Ctx, v: &Vm) -> VmRowView {
    let name = v.name.as_str();
    let running = v.status == VmStatus::Running;
    let busy = v.busy;
    let lamp = if busy {
        Lamp::new(LampState::Working, "Starting or stopping …")
    } else if running {
        Lamp::new(LampState::On, "Running")
    } else {
        Lamp::new(LampState::Off, "Stopped")
    };
    let mut badges = Vec::new();
    if let Some(location) = &v.location {
        badges.push(Badge::new("external", "external", Text::verbatim(location.clone()), Tone::Normal));
    }
    badges.extend(feature_badges(v));
    // From an unchained image (plan B184): the VM runs without macOS's own protection
    if ctx.images.iter().any(|i| i.name == v.image && i.unchained) {
        badges.push(super::images::unchained_badge(Text::new(
            "Unchained: this VM runs with macOS's System Integrity Protection off",
        )));
    }
    if v.upgradable {
        badges.push(Badge::new("upgradable", "upgrade", Text::new("Newer image available"), Tone::Warning));
    }
    // A module that still needs values (plan B206): seen in the row, its settings fix it
    if let Some(m) = v.modules.iter().find(|m| !m.missing.is_empty()) {
        badges.push(Badge::new("setup", "warning", tf!("%@ is not set up yet – Settings …", &m.title), Tone::Warning));
    }
    let mut subtitle = vec![recipe_name(ctx, &v.recipe)];
    // The image's credential and look (plan B137)
    if let Some(image) = ctx.images.iter().find(|i| i.name == v.image) {
        subtitle.extend(super::images::choice_parts(ctx, image));
    }
    subtitle.extend([format!("{} CPU", v.cpus), format!("{} GB", v.memory_gb)]);
    let ssh = match v.kind {
        GuestKind::Macos => v.address.as_ref().map(|a| format!("SSH {a}")),
        GuestKind::Nixos => v.ssh_port.map(|p| format!("SSH {p}")),
    };
    subtitle.extend(ssh);

    let mut actions: Vec<Action> = super::keys::action(ctx, &v.recipe, json!({"vm": name})).into_iter().collect();
    if v.share {
        actions.push(
            Action::call("showShare", Text::new("Show Volume"), Some("folder"), "vms.share", json!({"name": name}))
                .then(Then::Reveal),
        );
    }
    let start_blockers = ctx.start_blockers(v.kind);
    if busy {
        // The lamp works; no buttons while an action runs
    } else if running {
        actions.push(
            Action::call(
                "terminal",
                Text::new("Open Terminal with SSH"),
                Some("terminal"),
                "vms.ssh",
                json!({"name": name}),
            )
            .then(Then::Terminal)
            .primary(),
        );
        // The VM's diagnosis (plan B162)
        actions.push(Action::show(
            "diagnose",
            Text::new("Diagnose …"),
            Some("diagnose"),
            "diagnostics",
            json!({"name": name}),
        ));
        actions.push(
            Action::call("stop", Text::new("Shut down"), Some("stop"), "vms.stop", json!({"name": name})).destructive(),
        );
    } else if !start_blockers.is_empty() {
        actions.push(Action::doctor_warning(&start_blockers));
    } else {
        let limit = if v.kind == GuestKind::Macos { mac_limit(ctx) } else { None };
        actions.push(
            Action::call(
                "startHeadless",
                Text::new("Start Headless"),
                Some("start-headless"),
                "vms.start",
                json!({"name": name, "display": "none"}),
            )
            .enabled_if(limit.is_none(), limit.clone()),
        );
        actions.push(
            Action::call(
                "startWindow",
                Text::new("Start in Window"),
                Some("start-window"),
                "vms.start",
                json!({"name": name, "display": "auto"}),
            )
            .enabled_if(limit.is_none(), limit)
            .primary(),
        );
    }
    VmRowView {
        name: name.into(),
        lamp,
        kind: kind_badge(v.kind),
        badges,
        subtitle: Text::verbatim(subtitle.join(" · ")),
        actions,
        detail: detail(ctx, v),
        vm: v.clone(),
    }
}

/// Clipboard, sound, microphone (orange: it listens), camera, ephemeral, network other than shared (`FeatureIcons`)
fn feature_badges(v: &Vm) -> Vec<Badge> {
    let mut b = Vec::new();
    if v.clipboard {
        b.push(Badge::new("clipboard", "clipboard", Text::new("Shared clipboard on"), Tone::Normal));
    }
    if v.audio {
        b.push(Badge::new("sound", "sound", Text::new("Sound on"), Tone::Normal));
    }
    if v.microphone {
        b.push(Badge::new("microphone", "microphone", Text::new("Microphone on"), Tone::Warning));
    }
    if v.camera {
        b.push(Badge::new("camera", "camera", Text::new("Camera on"), Tone::Warning));
    }
    if v.midi {
        b.push(Badge::new("midi", "midi", Text::new("MIDI devices in the VM"), Tone::Normal));
    }
    if v.ephemeral {
        b.push(Badge::new("ephemeral", "ephemeral", Text::new("Ephemeral instance"), Tone::Normal));
    }
    match v.network {
        NetworkMode::Isolated => {
            b.push(Badge::new("network", "network-isolated", Text::new("Network isolated"), Tone::Normal))
        }
        NetworkMode::None => b.push(Badge::new("network", "network-none", Text::new("No network"), Tone::Normal)),
        NetworkMode::Shared => {}
    }
    b
}

fn detail(ctx: &Ctx, v: &Vm) -> VmDetail {
    let name = v.name.as_str();
    let mac = v.kind == GuestKind::Macos;
    let running = v.status == VmStatus::Running;
    let set = |id: &str, label: &str, icon: &str, on: bool, params: serde_json::Value| {
        Action::call(id, Text::new(label), Some(icon), "vms.set", params).switch(on).enabled_if(!v.busy, None)
    };
    let mut microphone = json!({"name": name, "microphone": !v.microphone});
    if !v.microphone {
        // The microphone needs sound
        microphone["audio"] = json!(true);
    }
    let switches = vec![
        set("clipboard", "Clipboard", "clipboard", v.clipboard, json!({"name": name, "clipboard": !v.clipboard}))
            .help(Text::new("Shared Clipboard")),
        set("sound", "Sound", "sound", v.audio, json!({"name": name, "audio": !v.audio})),
        set("microphone", "Microphone", "microphone", v.microphone, microphone),
        {
            let camera = set("camera", "Camera", "camera", v.camera, json!({"name": name, "camera": !v.camera}));
            if mac && ctx.images.iter().any(|i| i.name == v.image && i.unchained) {
                camera.help(Text::new(CAMERA_UNCHAINED))
            } else if mac {
                camera.help(Text::new(CAMERA_MACOS))
            } else {
                camera
            }
        },
        // MIDI (plan B161): every guest kind – macOS through CoreMIDI, NixOS through the ALSA sequencer
        set("midi", "MIDI", "midi", v.midi, json!({"name": name, "midi": !v.midi}))
            .help(Text::new("This computer's MIDI devices in the VM, both ways")),
    ];

    // Cores and memory from the next start, within what this computer has (plan B164)
    let limits = ctx.vm_limits;
    let resource = |id: &str, label: Text, value: u32, min: u32, max: u32| {
        let mut f = Field::new(id, FieldKind::Number, label, json!(value)).range(min as i64, max.max(value) as i64, 1);
        f.set = Some(Setter { method: "vms.set".into(), params: json!({"name": name}), param: id.into() });
        f.enabled_if(!running && !v.busy, running.then(|| Text::new("Stop the VM to change it")))
    };
    let mut fields = vec![
        resource("cpus", tf!("CPU cores: %lld", v.cpus), v.cpus, crate::platform::VmLimits::MIN_CPUS, limits.max_cpus),
        resource(
            "memoryGb",
            tf!("RAM: %lld GB", v.memory_gb),
            v.memory_gb,
            crate::platform::VmLimits::MIN_MEMORY_GB,
            limits.max_memory_gb,
        ),
    ];
    // A larger disk (plan B164, B205): made at the next start – until then it may go back down to the disk it has;
    // also while it runs
    {
        let now = v.disk_gb_now.unwrap_or(0).min(v.disk_gb);
        let mut f = Field::new("diskGb", FieldKind::Number, tf!("Disk: %lld GB", v.disk_gb), json!(v.disk_gb))
            .range(
                i64::from(now.max(1)),
                i64::from(crate::instance_store::InstanceStore::MAX_DISK_GB.max(v.disk_gb)),
                1,
            )
            .help(if now > 0 && now < v.disk_gb {
                tf!("Larger from the next start – until then it can go back to %lld GB.", now)
            } else {
                Text::new("Only larger. The disk grows at the VM's next start.")
            });
        f.set = Some(Setter { method: "vms.set".into(), params: json!({"name": name}), param: "diskGb".into() });
        fields.push(f.enabled_if(!v.busy, None));
    }
    // Ports of other VMs on its localhost (plan B180), over its agent – from the next start, also while it runs
    {
        let mut f = Field::new("forwards", FieldKind::Text, Text::new("Ports of other VMs"), json!(v.forwards))
            .help(Text::new(
                "On this VM's localhost: 5432=db:5432 makes localhost:5432 reach port 5432 of the VM db – a VM in a network with this one. Apart by commas; from the next start; images built with omaflake 0.8.0 or later.",
            ))
            .enabled_if(!v.busy, None);
        f.placeholder = Some(Text::new("none"));
        f.set = Some(Setter { method: "vms.set".into(), params: json!({"name": name}), param: "forwards".into() });
        fields.push(f);
    }
    // More monitors, each in a window of its own (plan B171); macOS VMs have one (Virtualization.framework)
    if !mac {
        fields.push(
            resource(
                "displays",
                tf!("Displays: %lld", v.displays),
                v.displays,
                1,
                crate::models::InstanceConfig::MAX_DISPLAYS,
            )
            .help(Text::new("Each display in a window of its own")),
        );
    }

    let n = ctx.recipes.id_lengths.vm;
    let mut info = Vec::new();
    let mut image = InfoLine::new("Image", Text::verbatim(&v.image)).full(&v.image);
    if v.upgradable {
        image = image.note(Text::new("newer image available"), Tone::Warning);
    }
    info.push(image);
    info.push(InfoLine::new("omaflake ID", Text::verbatim(short_id(&v.omaflake_id, n))).full(&v.omaflake_id));
    let recipe_label = ctx
        .recipes
        .recipes
        .iter()
        .find(|r| r.id == v.recipe)
        .map(|r| r.label.clone())
        .unwrap_or_else(|| crate::models::RecipeId::qualified(&v.recipe));
    info.push(InfoLine::new("Recipe", Text::verbatim(recipe_label)).full(&v.recipe));
    // The credential and the look come with the image (plan B135, B137)
    if let Some(image) = ctx.images.iter().find(|i| i.name == v.image) {
        info.push(super::images::credential_line(ctx, image));
        info.push(super::images::look_line(ctx, image.look.as_deref()));
        info.push(super::images::locale_line(ctx, image));
    }
    info.push(InfoLine::new(
        "Resources",
        Text::verbatim(format!("{} CPU · {} GB RAM · {} GB", v.cpus, v.memory_gb, v.disk_gb)),
    ));
    // Linux hosts (plan B124): KVM, or TCG – emulated, many times slower – when /dev/kvm cannot be used; a Mac's HVF is
    // not shown
    match v.accelerator.as_deref() {
        Some("kvm") => info.push(InfoLine::new("Accelerator", Text::verbatim("KVM"))),
        // No usable /dev/kvm, or forced with OMAFLAKE_ACCEL=tcg – the Doctor tells which (the page does not look at the
        // host: the same model on every machine)
        Some("tcg") => info.push(
            InfoLine::new("Accelerator", Text::verbatim("TCG"))
                .note(Text::new("emulated, many times slower – without KVM (see the Doctor)"), Tone::Warning),
        ),
        _ => {}
    }
    info.push(InfoLine::new("Network", Text::verbatim(v.network.as_str())));
    let ssh = match ctx.ssh.get(name) {
        Some(line) => Text::verbatim(line.clone()),
        None if mac => Text::new("address while running"),
        None => Text::verbatim("…"),
    };
    let full = ctx.ssh.get(name).cloned();
    let mut ssh_line = InfoLine::new("SSH", ssh);
    ssh_line.full = full;
    info.push(ssh_line);
    // Its volumes (plan B187): where the guest sees each, its folder here in full
    for m in &v.volumes {
        info.push(
            InfoLine::new("Volume", Text::verbatim(format!("/Volumes/{}", m.mount)))
                .full(&m.folder)
                .note(tf!("volume %@ · %@", &m.volume, &m.folder), Tone::Normal),
        );
    }
    // Its modules' values (plan B206): handed over, waiting, or missing
    for m in &v.modules {
        let line = InfoLine::new("Module", Text::verbatim(&m.title));
        info.push(if !m.missing.is_empty() {
            line.note(Text::new("not set up yet – its settings need values"), Tone::Warning)
        } else if m.pending && v.status == VmStatus::Running {
            // Running and still pending: handing them over failed or did not run (its log says why)
            line.note(Text::new("new values – not handed over yet: Settings … to try again"), Tone::Warning)
        } else if m.pending {
            line.note(Text::new("new values – handed over at the next start"), Tone::Normal)
        } else {
            match m.applied {
                Some(at) => line.note(Text::fmt("set up %@", vec![Arg::date(at)]), Tone::Normal),
                None => line,
            }
        });
    }
    if v.ephemeral {
        info.push(InfoLine::new("Ephemeral", Text::new("changes are discarded on power-off")));
    }
    info.push(InfoLine::new("Created", Text::fmt("%@", vec![Arg::date(v.created)])));
    if let Some(location) = &v.location {
        info.push(InfoLine::new("Runs from", Text::verbatim(location)).full(location));
    }
    if let Some(agent) = v.agent.as_ref().and_then(|a| serde_json::from_value::<AgentState>(a.clone()).ok())
        && let Some(hello) = &agent.hello
    {
        let line = if agent.agent_is_older() {
            InfoLine::new("Agent", Text::verbatim(&hello.agent))
                .note(Text::new("older than this omaflake – rebuild the image"), Tone::Warning)
        } else {
            let os = hello.os_name.clone().or_else(|| hello.os.clone()).unwrap_or_default();
            InfoLine::new("Agent", Text::verbatim(format!("{} · {os}", hello.agent)))
        };
        info.push(line);
        if let Some(status) = &agent.status {
            let line = guest_line(status);
            let full = line.text.clone();
            let mut guest = InfoLine::new("Guest", line).full(full);
            // Someone is logged in, but not the user omaflake logs in as over SSH: the image's user is another one –
            // a developer's nix/local/settings.nix may set its own (seen in plan B206's check)
            if let Some(users) = status.users.as_ref().filter(|u| !u.is_empty())
                && !v.user.is_empty()
                && !users.iter().any(|u| u == &v.user)
            {
                guest = guest.note(
                    tf!("logged in as %@ – omaflake connects as %@, so SSH may be refused", users.join(", "), &v.user),
                    Tone::Warning,
                );
            }
            info.push(guest);
        }
    }

    let stopped_reason = if running { Some(Text::new("Shut the VM down first")) } else { None };
    let free = !running && !v.busy;
    let mut actions = vec![Action::call(
        "export",
        Text::new("Export …"),
        Some("export"),
        "packages.export",
        json!({"kind": "vm", "name": name}),
    )
    .ask(Ask::export_folder(tf!(
        "Where to put “%@” – an external disk, a NAS or a folder. It goes along with its user, SSH keys and data: keep it for yourself.",
        name
    )))];
    if v.location.is_some() {
        actions.push(Action::call(
            "forget",
            Text::new("Stop Listing"),
            Some("hide"),
            "vms.forget",
            json!({"name": name}),
        ));
    }
    if let (true, Some(latest)) = (v.upgradable, &v.latest_image) {
        actions.push(
            Action::call(
                "upgrade",
                Text::new("Upgrade to New Image …"),
                Some("upgrade"),
                "vms.upgrade",
                json!({"name": name, "image": latest}),
            )
            .confirm(Confirm::new(
                tf!("Upgrade “%@” to %@?", name, latest),
                Text::new("The current state is deleted and cannot be restored; settings are kept."),
            )),
        );
    }
    actions.push(
        Action::call("reset", Text::new("Reset …"), Some("reset"), "vms.reset", json!({"name": name})).confirm(
            Confirm::new(
                tf!("Reset “%@”?", name),
                Text::new("The current state of the VM is deleted and cannot be restored."),
            ),
        ),
    );
    let remove_text = match &v.location {
        Some(location) => tf!(
            "The VM runs from %@ – it is deleted there and cannot be restored. The folders of its volumes stay. To keep it there, choose Stop Listing instead.",
            location
        ),
        None => Text::new("The VM and its disk are deleted and cannot be restored. The folders of its volumes stay."),
    };
    actions.push(
        Action::call("remove", Text::new("Remove …"), Some("trash"), "vms.remove", json!({"name": name}))
            .destructive()
            .confirm(Confirm::new(tf!("Remove “%@”?", name), remove_text).button("Remove").destructive()),
    );
    let mut actions: Vec<Action> = actions.into_iter().map(|a| a.enabled_if(free, stopped_reason.clone())).collect();
    // In place (plan B178): while it runs, keeping its disk and files – the new image's system is switched to
    if let (true, Some(latest)) = (v.upgradable, &v.latest_image) {
        let at = actions.iter().position(|a| a.id == "reset").unwrap_or(actions.len());
        actions.insert(
            at,
            Action::call(
                "upgradeInPlace",
                Text::new("Upgrade, Keep Files …"),
                Some("upgrade"),
                "vms.upgrade",
                json!({"name": name, "image": latest, "keep": true}),
            )
            .confirm(
                Confirm::new(
                    tf!("Upgrade “%@” to %@ and keep its files?", name, latest),
                    Text::new(
                        "omaflake copies the new image's system into the running VM and switches to it – files, settings and the disk stay. A program running in the VM may restart. Needs an image built with omaflake 0.8.0 or later in the VM.",
                    ),
                )
                .button("Upgrade"),
            )
            .enabled_if(running && !v.busy, (!running).then(|| Text::new("Start the VM first"))),
        );
    }
    // Plan B206: the values of its modules that can change after it was created
    if v.modules.iter().any(|m| m.fields.iter().any(|f| f.when == omaflake_sdk::types::FieldWhen::Always)) {
        let at = actions.iter().position(|a| a.id == "reset").unwrap_or(actions.len());
        actions.insert(at, settings_action(v).enabled_if(!v.busy, None));
    }
    let actions = actions;
    VmDetail {
        switches,
        switches_note: running.then(|| Text::new("Changes take effect at the next start.")),
        fields,
        info,
        actions,
    }
}

/// "Settings …" (plan B206): the VM's module fields that can change after it was created (`vmSettings`)
pub(crate) fn settings_action(v: &Vm) -> Action {
    Action::show("settings", Text::new("Settings …"), Some("settings"), "vmSettings", json!({"name": v.name}))
}

/// Load, free memory and disk, addresses, users – as the agent reported them (plan B96)
fn guest_line(s: &AgentStatus) -> Text {
    let mut parts = Vec::new();
    if let Some(load) = s.load.as_ref().and_then(|l| l.first()) {
        parts.push(tf!("load %@", format!("{load:.2}")));
    }
    if let Some(m) = &s.memory {
        parts.push(Text::fmt("%@ of %@ RAM free", vec![Arg::bytes(m.available as i64), Arg::bytes(m.total as i64)]));
    }
    if let Some(d) = &s.disk {
        parts.push(Text::fmt("%@ of %@ disk free", vec![Arg::bytes(d.free as i64), Arg::bytes(d.total as i64)]));
    }
    if let Some(a) = &s.addresses {
        let v4: Vec<&str> = a.iter().filter(|a| a.family == "ipv4").map(|a| a.address.as_str()).collect();
        if !v4.is_empty() {
            parts.push(Text::verbatim(v4.join(", ")));
        }
    }
    if let Some(u) = s.users.as_ref().filter(|u| !u.is_empty()) {
        parts.push(Text::verbatim(u.join(", ")));
    }
    if parts.is_empty() {
        return Text::verbatim("");
    }
    Text::joined(parts)
}

/// The first `count` words of an omaflake ID ("vm:research:amber-lake-quiet", 1 → "vm:research:amber"; `IDText.short`)
pub fn short_id(id: &str, count: usize) -> String {
    match id.rfind([':', '@']) {
        Some(cut) => format!("{}{}", &id[..=cut], crate::omaflake_id::OmaflakeId::short(&id[cut + 1..], count)),
        None => id.to_string(),
    }
}

pub(crate) fn vm_page(ctx: &Ctx, p: &VmParams) -> Option<VmPage> {
    ctx.vms.iter().find(|v| v.name == p.name).map(|v| VmPage { title: Text::verbatim(&v.name), row: row(ctx, v) })
}

/// `vmSettings` (plan B206): the VM's module fields that can change after it was created (`always`), with what it has
/// now; Save keeps them and hands them to the VM at once while it runs, else at its next start
pub(crate) fn settings_page(
    ctx: &Ctx,
    p: &omaflake_sdk::views::vms::VmSettingsParams,
) -> Option<omaflake_sdk::views::credentials::CredentialPage> {
    use omaflake_sdk::types::{FieldType, FieldWhen};
    let v = ctx.vms.iter().find(|v| v.name == p.name)?;
    let language = ctx.language.as_deref();
    let mut fields = Vec::new();
    let mut values: std::collections::BTreeMap<String, std::collections::BTreeMap<String, serde_json::Value>> =
        Default::default();
    let mut clear: std::collections::BTreeMap<String, Vec<String>> = Default::default();
    let mut problem = None;
    for m in &v.modules {
        for f in m.fields.iter().filter(|f| f.when == FieldWhen::Always) {
            // Runners on GitHub (plan B212): a row per organisation
            if f.kind == FieldType::GithubRunners {
                let (rows, value, wrong) =
                    super::module_fields::runner_fields(ctx, &m.reference, f, &p.values, m.values.get(&f.name));
                if problem.is_none() {
                    problem = wrong;
                }
                match value {
                    Some(x) => {
                        values.entry(m.reference.clone()).or_default().insert(f.name.clone(), x);
                    }
                    None if m.values.contains_key(&f.name) => {
                        clear.entry(m.reference.clone()).or_default().push(f.name.clone());
                    }
                    None => {}
                }
                fields.extend(rows);
                continue;
            }
            let typed = super::module_fields::typed_of(&p.values, &m.reference, &f.name);
            let secret =
                super::module_fields::SecretState { kept: m.secrets.contains(&f.name), taken: m.applied.is_some() };
            let (mut field, value) =
                super::module_fields::field(ctx, &m.reference, f, typed, m.values.get(&f.name), secret);
            // Several modules: each field says whose it is
            if v.modules.len() > 1 {
                field.label = Text::verbatim(format!("{} – {}", m.title, f.title_in(language)));
            }
            let has = match f.kind {
                FieldType::Secret => value.is_some() || secret.kept || secret.taken,
                _ => value.is_some() || f.default.is_some(),
            };
            if problem.is_none() {
                if let Some(e) = &field.error {
                    problem = Some(tf!("%@: %@", f.title_in(language), e.text.clone()));
                } else if f.required && !has {
                    problem = Some(tf!("%@ needs a value", f.title_in(language)));
                }
            }
            match value {
                Some(x) => {
                    values.entry(m.reference.clone()).or_default().insert(f.name.clone(), x);
                }
                // Emptied: back to the default (a kept secret stays unless it is typed anew)
                None if f.kind != FieldType::Secret && typed.is_some() && m.values.contains_key(&f.name) => {
                    clear.entry(m.reference.clone()).or_default().push(f.name.clone());
                }
                None => {}
            }
            // A secret is sent only when typed; the others with the values the VM has
            if f.kind == FieldType::Secret && typed.is_none() {
                values.get_mut(&m.reference).map(|x| x.remove(&f.name));
            }
            fields.push(field);
        }
    }
    let running = v.status == VmStatus::Running;
    let save = Action::call(
        "save",
        Text::new("Save"),
        Some("apply"),
        "vms.settings",
        json!({"name": v.name, "fields": values, "clear": clear}),
    )
    .then(Then::Back)
    .enabled_if(problem.is_none(), problem)
    .primary();
    Some(omaflake_sdk::views::credentials::CredentialPage {
        title: tf!("Settings of %@", &v.name),
        id: Some(v.name.clone()),
        intro: if running {
            Text::new("What its modules take after the VM was created. Saved values are handed to the VM at once.")
        } else {
            Text::new(
                "What its modules take after the VM was created. Saved values are handed to the VM at its next start.",
            )
        },
        fields,
        locked: None,
        actions: vec![Action::call("cancel", Text::new("Cancel"), None, "ui.back", json!({})), save],
    })
}
