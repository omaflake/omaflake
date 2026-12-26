// SPDX-License-Identifier: AGPL-3.0-or-later
//! The Networks tab (`networks`, plan B170, spec §11.12) – networks between VMs – and its two forms: a new network
//! (`network`) and adding a VM to one (`networkMember`). The list has the Credentials page's shape, so every UI draws
//! it as it draws that; on top it carries `graph`: the host, every network, every VM and how they are connected –
//! each VM's own NAT to the host, each membership with the VM's address, and what went between which VMs while the
//! switch runs. UIs draw the graph as a picture (app, Linux app) or as an indented tree (`omaf ui`).

use serde_json::json;

use super::Ctx;
use super::text::tf;
use omaflake_core::models::{GuestKind, NetworkMode, VmStatus};
use omaflake_core::text::{Arg, Text};
use omaflake_core::types::Vm;
use omaflake_core::views::HostOs;
use omaflake_core::views::common::*;
use omaflake_core::views::credentials::{
    ActionMenu, CredentialDetail, CredentialPage, CredentialRow, CredentialsPage, DetailItem,
};

// The page's model (plan B192: in omaflake-core); this file builds it
use omaflake_core::views::networks::*;

fn running(vm: Option<&Vm>) -> bool {
    vm.is_some_and(|v| v.status == VmStatus::Running)
}

fn bytes(n: u64) -> Arg {
    Arg::bytes(n as i64)
}

/// Whether a change of a VM's networks counts at once: a running NixOS VM (plan B179); else from its next start
fn at_once(v: Option<&Vm>) -> bool {
    v.is_some_and(|v| v.status == VmStatus::Running && v.kind == GuestKind::Nixos)
}

/// A member of a network as a line of its detail (plan B185): lamp (green: its card is connected to the running
/// switch, orange: it runs without – it must start again, grey: it is off), its kind, name, address and state, and
/// "Take Out"
pub(crate) fn member_item(info: &NetworkInfo, vm: &str, host: u8, known: Option<&Vm>) -> DetailItem {
    let n = &info.network;
    let address = n.address(host).to_string();
    let port = info.status.as_ref().and_then(|s| s.ports.iter().find(|p| p.vm.as_deref() == Some(vm)));
    let (lamp, subtitle) = match (port, known) {
        (Some(p), _) => (
            Lamp::new(LampState::On, "Connected to the network"),
            tf!("%@ · connected – %@ in, %@ out", &address, bytes(p.rx_bytes), bytes(p.tx_bytes)),
        ),
        (None, None) => {
            (Lamp::new(LampState::Attention, "No such VM any more"), tf!("%@ · no such VM any more", &address))
        }
        (None, Some(v)) if v.status == VmStatus::Running => (
            Lamp::new(LampState::Attention, "Running, but not in the network yet"),
            tf!("%@ · not connected – started before it joined: restart it", &address),
        ),
        (None, Some(_)) => (Lamp::new(LampState::Off, "Not running"), tf!("%@ · not running", &address)),
    };
    let take_out = Action::call(
        &format!("leave-{vm}"),
        Text::new("Take Out"),
        Some("minus"),
        "networks.leave",
        json!({"network": n.name, "vm": vm}),
    )
    .help(if at_once(known) {
        tf!("Take %@ out of %@ – at once", vm, n.name.as_str())
    } else {
        tf!("Take %@ out of %@ – from its next start", vm, n.name.as_str())
    });
    DetailItem {
        id: vm.to_string(),
        name: vm.to_string(),
        icon: match known.map(|v| v.kind) {
            Some(GuestKind::Macos) => "macos",
            Some(GuestKind::Nixos) => "nixos",
            None => "vm",
        }
        .into(),
        lamp,
        subtitle,
        badges: vec![],
        actions: vec![take_out],
    }
}

/// "Add VM": every VM not in the network yet, a choice adds it (`networks.join`)
fn add_menu(ctx: &Ctx, n: &omaflake_core::networks::Network) -> ActionMenu {
    let actions: Vec<Action> = ctx
        .vms
        .iter()
        .filter(|v| !n.members.contains_key(&v.name))
        .map(|v| {
            Action::call(
                &format!("join-{}", v.name),
                Text::verbatim(v.name.clone()),
                Some(if v.kind == GuestKind::Macos { "macos" } else { "nixos" }),
                "networks.join",
                json!({"network": n.name, "vm": v.name}),
            )
            .help(if at_once(Some(v)) {
                tf!("Add %@ to %@ – at once", v.name.as_str(), n.name.as_str())
            } else {
                tf!("Add %@ to %@ – from its next start", v.name.as_str(), n.name.as_str())
            })
        })
        .collect();
    ActionMenu {
        label: Text::new("Add VM"),
        icon: Some("add".into()),
        empty: actions
            .is_empty()
            .then(|| Text::new(if ctx.vms.is_empty() { "There is no VM yet" } else { "Every VM is in this network" })),
        actions,
    }
}

fn row(ctx: &Ctx, info: &NetworkInfo) -> CredentialRow {
    let n = &info.network;
    let id = json!({"name": n.name});
    let count = n.members.len();
    let subtitle = match count {
        0 => tf!("%@ · no VMs", n.subnet()),
        1 => tf!("%@ · 1 VM", n.subnet()),
        _ => tf!("%@ · %lld VMs", n.subnet(), count as i64),
    };
    let info_lines = vec![
        InfoLine::new("Subnet", Text::verbatim(n.subnet())),
        InfoLine::new("Switch", Text::verbatim(n.switch_address().to_string())).note(
            Text::new(if info.status.is_some() {
                "running"
            } else {
                "starts with the first VM of the network, ends a minute after the last"
            }),
            if info.status.is_some() { Tone::Success } else { Tone::Normal },
        ),
    ];
    // Its VMs: lines of their own (plan B185)
    let items: Vec<DetailItem> = n
        .members
        .iter()
        .map(|(vm, host)| member_item(info, vm, *host, ctx.vms.iter().find(|v| &v.name == vm)))
        .collect();
    let mut actions = vec![];
    actions.push(
        Action::call("remove", Text::new("Remove …"), Some("trash"), "networks.remove", id).destructive().confirm(
            Confirm::new(
                tf!("Remove the network “%@”?", &n.name),
                Text::new("Its VMs lose that card at their next start; their own network stays."),
            )
            .button("Remove")
            .destructive(),
        ),
    );
    CredentialRow {
        id: n.name.clone(),
        name: n.name.clone(),
        lamp: Lamp::new(
            if info.status.is_some() { LampState::On } else { LampState::Off },
            "The network's switch runs",
        ),
        subtitle,
        badges: vec![],
        used_by: n.members.keys().cloned().collect(),
        actions: vec![],
        detail: CredentialDetail { info: info_lines, items, add: Some(add_menu(ctx, n)), actions },
    }
}

/// "This Mac" / "This computer"
fn host_name(ctx: &Ctx) -> Text {
    Text::new(if ctx.host == HostOs::Macos { "This Mac" } else { "This computer" })
}

/// Where a tunnel opens: "on localhost:8080 of this Mac" / "… of research"
fn opens(ctx: &Ctx, t: &omaflake_core::types::TunnelDto) -> Text {
    match (t.from == omaflake_core::networks::HOST, ctx.host == HostOs::Macos) {
        (true, true) => tf!("on localhost:%lld of this Mac", t.port as i64),
        (true, false) => tf!("on localhost:%lld of this computer", t.port as i64),
        (false, _) => tf!("on localhost:%lld of %@", t.port as i64, t.from.as_str()),
    }
}

/// A tunnel as a line of the row "Tunnels" (plan B224): lamp (green: open, orange: it cannot open, grey: off), what
/// it connects, and switching it on and off or removing it
fn tunnel_item(ctx: &Ctx, t: &omaflake_core::types::TunnelDto) -> DetailItem {
    let (lamp, why) = match t.state.as_str() {
        "open" => (Lamp::new(LampState::On, "Open"), None),
        "off" => (Lamp::new(LampState::Off, "Switched off"), None),
        "conflict" => (
            Lamp::new(LampState::Attention, "Its port is taken"),
            Some(Text::new("its port is taken there by another tunnel")),
        ),
        _ => (
            Lamp::new(LampState::Attention, "No shared network"),
            Some(tf!("%@ and %@ share no network", t.from.as_str(), t.to.as_str())),
        ),
    };
    let what = opens(ctx, t);
    let subtitle = match why {
        Some(why) => tf!("%@ · %@", what, why),
        None => what,
    };
    let mut actions = vec![if t.on {
        Action::call("off", Text::new("Switch Off"), Some("pause"), "tunnels.set", json!({"id": t.id, "on": false}))
    } else {
        Action::call("on", Text::new("Switch On"), Some("apply"), "tunnels.set", json!({"id": t.id, "on": true}))
    }];
    if !t.auto {
        actions.push(
            Action::call("remove", Text::new("Remove"), Some("minus"), "tunnels.remove", json!({"id": t.id}))
                .destructive(),
        );
    }
    DetailItem {
        id: t.id.clone(),
        // Its port in that VM, and the container behind it
        name: match &t.container {
            Some(c) => format!("{}:{} ({c})", t.to, t.to_port),
            None => format!("{}:{}", t.to, t.to_port),
        },
        icon: if t.from == omaflake_core::networks::HOST { "globe" } else { "network" }.into(),
        lamp,
        subtitle,
        badges: if t.auto {
            vec![Badge::new(
                "automatic",
                "refresh",
                Text::new("Automatic: a port the Docker VM publishes"),
                Tone::Normal,
            )]
        } else {
            vec![]
        },
        actions,
    }
}

/// The row "Tunnels" (plan B224): every tunnel, and "New Tunnel …"
fn tunnels_row(ctx: &Ctx) -> CredentialRow {
    let open = ctx.tunnels.iter().filter(|t| t.state == "open").count();
    let subtitle = match ctx.tunnels.len() {
        0 => Text::new("A VM's port on the localhost of another VM or of this computer"),
        n => tf!("%lld open of %lld", open as i64, n as i64),
    };
    let new = Action::show("new-tunnel", Text::new("New Tunnel …"), Some("add"), "tunnel", json!({}));
    CredentialRow {
        id: "tunnels".into(),
        name: "Tunnels".into(),
        lamp: Lamp::new(if open > 0 { LampState::On } else { LampState::Off }, "A tunnel is open"),
        subtitle,
        badges: vec![],
        used_by: vec![],
        actions: vec![],
        detail: CredentialDetail {
            info: vec![InfoLine::new(
                "How",
                Text::new(
                    "A tunnel puts a VM's port on the localhost of another VM in a network with it, or of this computer. A Docker VM's published ports become tunnels for every other VM in its networks by themselves – switch off those you do not want. Changes count at once, also while the VMs run.",
                ),
            )],
            items: ctx.tunnels.iter().map(|t| tunnel_item(ctx, t)).collect(),
            add: None,
            actions: vec![new],
        },
    }
}

/// The graph: every VM (with its NAT to the host) and every network (with its members)
pub(crate) fn graph(ctx: &Ctx) -> NetworkGraph {
    let host = Text::new(if ctx.host == HostOs::Macos { "This Mac" } else { "This computer" });
    let mut vms: Vec<GraphVm> = ctx
        .vms
        .iter()
        .map(|v| GraphVm {
            id: v.name.clone(),
            label: v.name.clone(),
            kind: v.kind.as_str().into(),
            running: v.status == VmStatus::Running,
        })
        .collect();
    let mut links = vec![];
    for v in &ctx.vms {
        let label = match v.network {
            NetworkMode::Shared => Text::new("NAT · internet"),
            NetworkMode::Isolated => Text::new("NAT · no internet"),
            NetworkMode::None => continue,
        };
        links.push(GraphLink {
            vm: v.name.clone(),
            to: "host".into(),
            kind: "nat".into(),
            label,
            active: v.network == NetworkMode::Shared,
            bytes: None,
        });
    }
    let mut networks = vec![];
    let mut flows = vec![];
    for info in &ctx.networks {
        let n = &info.network;
        networks.push(GraphNetwork {
            id: n.name.clone(),
            label: n.name.clone(),
            subnet: n.subnet(),
            running: info.status.is_some(),
        });
        for (vm, host) in &n.members {
            let known = ctx.vms.iter().find(|v| &v.name == vm);
            if known.is_none() && !vms.iter().any(|g| &g.id == vm) {
                vms.push(GraphVm { id: vm.clone(), label: vm.clone(), kind: "unknown".into(), running: false });
            }
            let port = info.status.as_ref().and_then(|s| s.ports.iter().find(|p| p.vm.as_deref() == Some(vm)));
            links.push(GraphLink {
                vm: vm.clone(),
                to: n.name.clone(),
                kind: "network".into(),
                label: Text::verbatim(n.address(*host).to_string()),
                active: port.is_some() && running(known),
                bytes: port.map(|p| p.rx_bytes + p.tx_bytes),
            });
        }
        for f in info.status.as_ref().map(|s| s.flows.as_slice()).unwrap_or_default() {
            flows.push(GraphFlow { network: n.name.clone(), from: f.from.clone(), to: f.to.clone(), bytes: f.bytes });
        }
    }
    NetworkGraph { host, networks, vms, links, flows }
}

pub(crate) fn page(ctx: &Ctx) -> NetworksPage {
    NetworksPage {
        list: CredentialsPage {
            title: Text::new("Networks"),
            intro: Text::new(
                "Networks between VMs: each VM in a network gets a second network card there and reaches the network's other VMs – NixOS and macOS alike, e.g. one VM with services for several others. Its own network (SSH, the internet) stays as it is. Add a VM by drawing a line from it to a network in the picture, or with “Add VM” under the network; × on a line or “Take Out” on its line takes it out. A running NixOS VM changes at once, a macOS VM at its next start.",
            ),
            // The networks, then the tunnels through them (plan B224)
            rows: ctx
                .networks
                .iter()
                .map(|n| row(ctx, n))
                .chain((!ctx.networks.is_empty() || !ctx.tunnels.is_empty()).then(|| tunnels_row(ctx)))
                .collect(),
            add: Action::show("add", Text::new("New Network …"), Some("add"), "network", json!({})).primary(),
            footer: Text::new(
                "Networks stay on this computer. omaflake runs each network's switch itself – no administrator rights, nothing reaches the network from outside. Every VM in a network can reach every service the others offer there.",
            ),
        },
        graph: graph(ctx),
    }
}

// MARK: Forms

/// `network`: a new network – its name
pub(crate) fn network_page(ctx: &Ctx, p: &NetworkParams) -> CredentialPage {
    let name = p.values.name.clone().unwrap_or_default();
    let trimmed = name.trim().to_string();
    let mut field = Field::new("name", FieldKind::Text, Text::new("Name"), json!(name))
        .param("name")
        .value_param("name")
        .help(Text::new("Lowercase letters, digits and dashes, e.g. “dev” – the VMs' address range is chosen for it."));
    if trimmed.is_empty() {
        field.error = Some(Text::new("A network needs a name"));
    } else if omaflake_vm::networks::Networks::validate_name(&trimmed).is_err() {
        field.error = Some(Text::new("1 to 24 lowercase letters, digits and dashes (not at the start or end)"));
    } else if ctx.networks.iter().any(|n| n.network.name == trimmed) {
        field.error = Some(tf!("There is a network \"%@\" already", &trimmed));
    }
    let error = field.error.clone();
    let create =
        Action::call("create", Text::new("Create"), Some("create"), "networks.create", json!({"name": trimmed}))
            .then(Then::Back)
            .enabled_if(error.is_none(), error)
            .primary();
    CredentialPage {
        title: Text::new("New Network"),
        id: None,
        intro: Text::new("A network between VMs. Add VMs to it afterwards; each gets a fixed address in it."),
        fields: vec![field],
        locked: None,
        actions: vec![Action::call("cancel", Text::new("Cancel"), None, "ui.back", json!({})), create],
    }
}

/// A port number from the form (a number or a text)
fn port_value(v: &Option<serde_json::Value>) -> Option<u16> {
    match v.as_ref()? {
        serde_json::Value::Number(n) => n.as_u64().and_then(|n| u16::try_from(n).ok()),
        serde_json::Value::String(s) => s.trim().parse().ok(),
        _ => None,
    }
}

/// `tunnel`: a new tunnel – from (a VM or this computer), to (a VM), its port there and here (plan B224)
pub(crate) fn tunnel_page(ctx: &Ctx, p: &TunnelParams) -> CredentialPage {
    let v = &p.values;
    let vm_choice = |name: &str| {
        let kind = ctx.vms.iter().find(|v| v.name == name).map(|v| v.kind);
        Choice::new(json!(name), Text::verbatim(name.to_string())).icon(if kind == Some(GuestKind::Macos) {
            "macos"
        } else {
            "nixos"
        })
    };
    let to = v.to.clone().or_else(|| ctx.vms.first().map(|v| v.name.clone())).unwrap_or_default();
    let from = v.from.clone().unwrap_or_else(|| omaflake_core::networks::HOST.to_string());
    let to_port = port_value(&v.to_port);
    let port = port_value(&v.port).or(to_port);
    let mut to_field = Field::new("to", FieldKind::Choice, Text::new("VM"), json!(to))
        .param("to")
        .value_param("to")
        .help(Text::new("The VM whose port it is."));
    to_field.choices = ctx.vms.iter().map(|v| vm_choice(&v.name)).collect();
    if ctx.vms.is_empty() {
        to_field.error = Some(Text::new("There is no VM yet"));
    }
    let mut to_port_field = Field::new("toPort", FieldKind::Number, Text::new("Its port"), json!(to_port))
        .param("toPort")
        .value_param("toPort")
        .range(1, 65535, 1)
        .help(Text::new("The port the service listens on in that VM, e.g. 5432."));
    to_port_field.placeholder = Some(Text::verbatim("5432"));
    if to_port.is_none() {
        to_port_field.error = Some(Text::new("A port from 1 to 65535"));
    }
    let mut from_field = Field::new("from", FieldKind::Choice, Text::new("On localhost of"), json!(from))
        .param("from")
        .value_param("from")
        .help(Text::new("Where the port opens: this computer, or a VM in a network with that VM."));
    from_field.choices =
        std::iter::once(Choice::new(json!(omaflake_core::networks::HOST), host_name(ctx)).icon("globe"))
            .chain(ctx.vms.iter().filter(|v| v.name != to).map(|v| vm_choice(&v.name)))
            .collect();
    if from == to {
        from_field.error = Some(Text::new("A tunnel goes from one VM to another (or from this computer)"));
    } else if from != omaflake_core::networks::HOST
        && !ctx.networks.iter().any(|n| n.network.members.contains_key(&from) && n.network.members.contains_key(&to))
    {
        from_field.error = Some(tf!("%@ and %@ share no network – add both to one first", from.as_str(), to.as_str()));
    }
    let mut port_field = Field::new("port", FieldKind::Number, Text::new("Port there"), json!(port))
        .param("port")
        .value_param("port")
        .range(1, 65535, 1)
        .help(Text::new("The port on that localhost – the same as the VM's unless it is taken there."));
    port_field.placeholder = to_port.map(|p| Text::verbatim(p.to_string()));
    if let Some(port) = port
        && let Some(t) = ctx.tunnels.iter().find(|t| t.from == from && t.port == port && t.on && !t.auto)
    {
        port_field.error = Some(tf!("Port %@ is taken by tunnel %@ already", port.to_string().as_str(), t.id.as_str()));
    }
    let error = [&to_field, &to_port_field, &from_field, &port_field].iter().find_map(|f| f.error.clone());
    let add = Action::call(
        "add",
        Text::new("Add"),
        Some("add"),
        "tunnels.add",
        json!({"from": from, "to": to, "port": port, "toPort": to_port}),
    )
    .then(Then::Back)
    .enabled_if(error.is_none(), error)
    .primary();
    CredentialPage {
        title: Text::new("New Tunnel"),
        id: None,
        intro: Text::new(
            "A VM's port on the localhost of this computer or of another VM: localhost:<port there> reaches the service in that VM – also one that listens on its own localhost only. Counts at once.",
        ),
        fields: vec![to_field, to_port_field, from_field, port_field],
        locked: None,
        actions: vec![Action::call("cancel", Text::new("Cancel"), None, "ui.back", json!({})), add],
    }
}

/// `networkMember`: which VM joins a network
pub(crate) fn member_page(ctx: &Ctx, p: &MemberParams) -> Option<CredentialPage> {
    let info = ctx.networks.iter().find(|n| n.network.name == p.network)?;
    let candidates: Vec<&Vm> = ctx.vms.iter().filter(|v| !info.network.members.contains_key(&v.name)).collect();
    let vm = p.values.vm.clone().or_else(|| candidates.first().map(|v| v.name.clone())).unwrap_or_default();
    let choices = candidates
        .iter()
        .map(|v| {
            Choice::new(json!(v.name), Text::verbatim(v.name.clone())).icon(if v.kind == GuestKind::Macos {
                "macos"
            } else {
                "nixos"
            })
        })
        .collect();
    let mut field = Field::new("vm", FieldKind::Choice, Text::new("VM"), json!(vm))
        .param("vm")
        .value_param("vm")
        .help(Text::new("It gets a second network card in this network from its next start."));
    field.choices = choices;
    if candidates.is_empty() {
        field.error = Some(Text::new("Every VM is in it"));
    }
    let error = field.error.clone();
    let join =
        Action::call("join", Text::new("Add"), Some("add"), "networks.join", json!({"network": p.network, "vm": vm}))
            .then(Then::Back)
            .enabled_if(error.is_none(), error)
            .primary();
    Some(CredentialPage {
        title: tf!("Add a VM to “%@”", &p.network),
        id: Some(p.network.clone()),
        intro: tf!(
            "A VM in %@ reaches the network's other VMs; a running VM gets the card at its next start.",
            info.network.subnet()
        ),
        fields: vec![field],
        locked: None,
        actions: vec![Action::call("cancel", Text::new("Cancel"), None, "ui.back", json!({})), join],
    })
}
