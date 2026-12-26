// SPDX-License-Identifier: AGPL-3.0-or-later
//! The Volumes tab (`volumes`, plan B187; German "Platten") – folders of this computer that VMs share – and its two
//! forms: a new volume (`volume`) and the name a VM sees one under (`volumeMount`). The list has the Credentials
//! page's shape, so every UI draws it as it draws that: each volume with its folder, its VMs as lines of their own
//! (the name each sees it under, "Rename …", "Take Out") and "Add VM" right there, as in the Networks tab.
//! A vault (plan B188) has a badge, "Unlock …" (its password asked) or "Lock" in its detail, and a lamp that says which.

use serde_json::json;

use super::Ctx;
use super::text::tf;
use omaflake_core::models::{GuestKind, VmStatus};
use omaflake_core::text::Text;
use omaflake_core::types::{Vm, VolumeDto};
use omaflake_core::views::common::*;
use omaflake_core::views::credentials::{
    ActionMenu, CredentialDetail, CredentialPage, CredentialRow, CredentialsPage, DetailItem,
};
use omaflake_vm::volumes::Volumes;

// The page's model (plan B192: in omaflake-core); this file builds it
use omaflake_core::views::volumes::*;

fn kind_icon(v: Option<&Vm>) -> &'static str {
    match v.map(|v| v.kind) {
        Some(GuestKind::Macos) => "macos",
        Some(GuestKind::Nixos) => "nixos",
        None => "vm",
    }
}

/// A VM that has the volume, as a line of its detail
fn vm_item(ctx: &Ctx, v: &VolumeDto, vm: &str, mount: &str) -> DetailItem {
    let known = ctx.vms.iter().find(|x| x.name == vm);
    let running = known.is_some_and(|x| x.status == VmStatus::Running);
    let shown = known.and_then(|x| x.volumes.iter().find(|m| m.volume == v.name));
    let named = shown.is_some_and(|m| m.named);
    let subtitle = if named {
        tf!("/Volumes/%@ · named for this VM", mount)
    } else {
        tf!("/Volumes/%@ · the folder's name", mount)
    };
    let ids = json!({"volume": v.name, "vm": vm});
    DetailItem {
        id: vm.to_string(),
        name: vm.to_string(),
        icon: kind_icon(known).into(),
        lamp: Lamp::new(
            if running { LampState::On } else { LampState::Off },
            if running { "Running" } else { "Not running" },
        ),
        subtitle,
        badges: vec![],
        actions: vec![
            Action::show(&format!("rename-{vm}"), Text::new("Rename …"), Some("edit"), "volumeMount", ids.clone())
                .help(tf!("The name %@ sees the volume under", vm)),
            Action::call(&format!("detach-{vm}"), Text::new("Take Out"), Some("minus"), "volumes.detach", ids)
                .help(tf!("Take %@ out of %@ – from its next start", vm, v.name.as_str())),
        ],
    }
}

fn add_menu(ctx: &Ctx, v: &VolumeDto) -> ActionMenu {
    let actions: Vec<Action> = ctx
        .vms
        .iter()
        .filter(|x| !v.vms.iter().any(|m| m.vm == x.name))
        .map(|x| {
            Action::call(
                &format!("attach-{}", x.name),
                Text::verbatim(x.name.clone()),
                Some(kind_icon(Some(x))),
                "volumes.attach",
                json!({"volume": v.name, "vm": x.name}),
            )
            .help(tf!("Give %@ the volume %@ – from its next start", x.name.as_str(), v.name.as_str()))
        })
        .collect();
    ActionMenu {
        label: Text::new("Add VM"),
        icon: Some("add".into()),
        empty: actions
            .is_empty()
            .then(|| Text::new(if ctx.vms.is_empty() { "There is no VM yet" } else { "Every VM has this volume" })),
        actions,
    }
}

/// A vault's actions: "Unlock …" with its password, or "Lock"
fn vault_actions(ctx: &Ctx, v: &VolumeDto) -> Vec<Action> {
    let id = json!({"name": v.name});
    if !v.unlocked {
        let mut password = Ask::new("password", AskKind::Password, tf!("Password of %@", &v.name));
        password.prompt =
            Some(Text::new("The vault's password: its files are at its folder until it is locked again."));
        return vec![
            Action::call("unlock", Text::new("Unlock …"), Some("unlock"), "volumes.unlock", id)
                .ask(password)
                .help(Text::new("Put the vault's files at its folder, for its VMs and the Finder"))
                .primary(),
        ];
    }
    let running: Vec<&str> = v
        .vms
        .iter()
        .filter(|m| ctx.vms.iter().any(|x| x.name == m.vm && x.status != VmStatus::Stopped))
        .map(|m| m.vm.as_str())
        .collect();
    let reason = running.first().map(|vm| tf!("%@ has it and runs", *vm));
    vec![
        Action::call("lock", Text::new("Lock"), Some("lock"), "volumes.lock", id)
            .help(Text::new("Take the vault's files away until it is unlocked again"))
            .enabled_if(running.is_empty(), reason),
    ]
}

fn row(ctx: &Ctx, v: &VolumeDto) -> CredentialRow {
    let id = json!({"name": v.name});
    let subtitle = match v.vms.len() {
        0 => tf!("%@ · no VMs", &v.folder),
        1 => tf!("%@ · 1 VM", &v.folder),
        n => tf!("%@ · %lld VMs", &v.folder, n as i64),
    };
    let mut info = vec![
        InfoLine::new("Folder", Text::verbatim(v.folder.clone()))
            .note(Text::new(if v.custom { "a folder you chose" } else { "in omaflake's data folder" }), Tone::Normal),
    ];
    if v.vault {
        info.push(InfoLine::new(
            "Vault",
            Text::new(if v.unlocked {
                "unlocked – its files are at its folder"
            } else {
                "locked – its files are encrypted; its VMs start once it is unlocked"
            }),
        ));
    }
    let badges = if v.vault {
        vec![
            Badge::new(
                "vault",
                if v.unlocked { "unlock" } else { "lock" },
                Text::new("A vault: its files are encrypted, at its folder only while it is unlocked"),
                if v.unlocked { Tone::Warning } else { Tone::Normal },
            )
            .label(Text::new(if v.unlocked { "unlocked" } else { "locked" })),
        ]
    } else {
        vec![]
    };
    let reveal = Action::call(
        "reveal",
        Text::new(ctx.on_host("Show in Finder", "Show Folder")),
        Some("folder"),
        "volumes.reveal",
        id.clone(),
    )
    .then(Then::Reveal);
    let mut remove = Action::call("remove", Text::new("Remove …"), Some("trash"), "volumes.remove", id)
        .destructive()
        .confirm(
        Confirm::new(
            tf!("Remove the volume “%@”?", &v.name),
            Text::new(if v.vault {
                "Its VMs lose it at their next start. Its encrypted container stays in the data folder's vaults folder."
            } else {
                "Its VMs lose it at their next start. Its folder and the files in it stay."
            }),
        )
        .button("Remove")
        .destructive(),
    );
    if v.unlocked {
        remove = remove.enabled_if(false, Some(Text::new("Lock the vault first")));
    }
    let mut actions = if v.vault { vault_actions(ctx, v) } else { vec![] };
    actions.extend([reveal, remove]);
    CredentialRow {
        id: v.name.clone(),
        name: v.name.clone(),
        lamp: Lamp::new(if v.vms.is_empty() { LampState::Off } else { LampState::On }, "VMs have it"),
        subtitle,
        badges,
        used_by: v.vms.iter().map(|m| m.vm.clone()).collect(),
        actions: vec![],
        detail: CredentialDetail {
            info,
            items: v.vms.iter().map(|m| vm_item(ctx, v, &m.vm, &m.mount)).collect(),
            add: Some(add_menu(ctx, v)),
            actions,
        },
    }
}

pub(crate) fn page(ctx: &Ctx) -> CredentialsPage {
    CredentialsPage {
        title: Text::new("Volumes"),
        intro: Text::new(
            "Volumes are folders of this computer that VMs share: a VM has none, one or several, and several VMs can have the same one. A VM sees each at /Volumes/<name> – by default the folder's name, or one you give it for that VM. Add a VM with “Add VM” under the volume; “Take Out” on its line takes it out. A VM gets its volumes at its next start.",
        ),
        rows: ctx.volumes.iter().map(|v| row(ctx, v)).collect(),
        add: Action::show("add", Text::new("New Volume …"), Some("add"), "volume", json!({})).primary(),
        footer: Text::new(
            "Removing a volume never deletes its folder: your files stay. Every VM with a volume can read and change all of it.",
        ),
    }
}

// MARK: Forms

/// `volume`: a new volume – its name and folder
pub(crate) fn volume_page(ctx: &Ctx, p: &VolumeParams) -> CredentialPage {
    let name = p.values.name.clone().unwrap_or_default();
    let trimmed = name.trim().to_string();
    let vault = p.values.vault.unwrap_or(false);
    let path = p.values.path.clone().filter(|s| !s.trim().is_empty() && !vault);
    let mut field = Field::new("name", FieldKind::Text, Text::new("Name"), json!(name))
        .param("name")
        .value_param("name")
        .help(Text::new("Lowercase letters, digits and dashes, e.g. “projects”."));
    if trimmed.is_empty() {
        field.error = Some(Text::new("A volume needs a name"));
    } else if Volumes::validate_name(&trimmed).is_err() {
        field.error = Some(Text::new("1 to 31 lowercase letters, digits and dashes"));
    } else if ctx.volumes.iter().any(|v| v.name == trimmed) {
        field.error = Some(tf!("There is a volume \"%@\" already", &trimmed));
    }
    let mut folder =
        Field::new("path", FieldKind::Path, Text::new("Folder"), json!(path)).param("path").value_param("path");
    folder.placeholder = Some(Text::verbatim(format!(
        "{}/share/{}",
        ctx.settings.data_folder,
        if trimmed.is_empty() { "<name>" } else { trimmed.as_str() }
    )));
    folder.ask = Some(
        Ask::new("path", AskKind::Folder, Text::new("Choose …"))
            .prompt(Text::new("Folder for the volume"))
            .button("Choose"),
    );
    folder.help = Some(Text::new("Default"));
    let vault_field = Field::new("vault", FieldKind::Toggle, Text::new("Vault"), json!(vault))
        .param("vault")
        .value_param("vault")
        .help(Text::new(
            "Encrypted with a password: its files are at its folder only while it is unlocked, and a VM that has it starts only then. It lives in omaflake's data folder.",
        ));
    let error = field.error.clone();
    let mut params = json!({"name": trimmed});
    if let Some(p) = &path {
        params["path"] = json!(p);
    }
    let mut create = Action::call("create", Text::new("Create"), Some("create"), "volumes.create", params.clone());
    if vault {
        params["vault"] = json!(true);
        let mut password = Ask::new("password", AskKind::Password, tf!("Password of %@", &trimmed));
        password.prompt = Some(Text::new(
            "The vault's password. omaflake keeps it nowhere: without it nobody – you neither – gets at the files again.",
        ));
        password.repeat = true;
        create = Action::call("create", Text::new("Create …"), Some("create"), "volumes.create", params).ask(password);
    }
    let create = create.then(Then::Back).enabled_if(error.is_none(), error).primary();
    let mut fields = vec![field, vault_field];
    if !vault {
        fields.push(folder);
    }
    CredentialPage {
        title: Text::new("New Volume"),
        id: None,
        intro: Text::new(
            "A folder VMs share: a new one in omaflake's data folder, or one of yours. Give it to VMs afterwards.",
        ),
        fields,
        locked: None,
        actions: vec![Action::call("cancel", Text::new("Cancel"), None, "ui.back", json!({})), create],
    }
}

/// `volumeMount`: the name a VM sees a volume under
pub(crate) fn mount_page(ctx: &Ctx, p: &MountParams) -> Option<CredentialPage> {
    let v = ctx.volumes.iter().find(|v| v.name == p.volume)?;
    let vm = ctx.vms.iter().find(|x| x.name == p.vm)?;
    let current = vm.volumes.iter().find(|m| m.volume == p.volume)?;
    let default = std::path::Path::new(&v.folder)
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .filter(|n| Volumes::validate_mount(n).is_ok())
        .unwrap_or_else(|| v.name.clone());
    let value =
        p.values.mount.clone().unwrap_or_else(|| if current.named { current.mount.clone() } else { String::new() });
    let trimmed = value.trim().to_string();
    let shown = if trimmed.is_empty() { default.clone() } else { trimmed.clone() };
    let mut field = Field::new("as", FieldKind::Text, Text::new("Name in the VM"), json!(value))
        .param("as")
        .value_param("as")
        .help(tf!("%@ sees the volume at /Volumes/%@ – empty: the folder's name", &p.vm, &shown));
    field.placeholder = Some(Text::verbatim(&default));
    if !trimmed.is_empty() && Volumes::validate_mount(&trimmed).is_err() {
        field.error = Some(Text::new("1 to 31 characters, no “/”, “,”, “=” or “:”, not starting with “.”"));
    } else if vm.volumes.iter().any(|m| m.volume != p.volume && m.mount.eq_ignore_ascii_case(&shown)) {
        field.error = Some(tf!("%@ has another volume at /Volumes/%@", &p.vm, &shown));
    }
    let error = field.error.clone();
    let save = Action::call(
        "save",
        Text::new("Save"),
        Some("apply"),
        "volumes.rename",
        json!({"volume": p.volume, "vm": p.vm, "as": trimmed}),
    )
    .then(Then::Back)
    .enabled_if(error.is_none(), error)
    .primary();
    Some(CredentialPage {
        title: tf!("“%@” in %@", &p.volume, &p.vm),
        id: Some(p.volume.clone()),
        intro: Text::new("The name the VM sees this volume under – from its next start."),
        fields: vec![field],
        locked: None,
        actions: vec![Action::call("cancel", Text::new("Cancel"), None, "ui.back", json!({})), save],
    })
}
