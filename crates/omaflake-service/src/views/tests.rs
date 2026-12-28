// SPDX-License-Identifier: AGPL-3.0-or-later
//! Tests of every page's model: built from the contract's fixtures (`contract`) – the same values the golden
//! files of the lists hold – and through a server on a temporary data folder.

use std::collections::BTreeMap;

use serde_json::{Value, json};

use super::*;
use crate::contract as fx;
use omaflake_core::models::VmStatus;
use omaflake_core::text::{Arg, Text};
use omaflake_core::types::*;
use omaflake_core::views::activity::{ActivityEntry, Notification};

/// A context from the contract's fixtures: a running NixOS VM, a busy stopped macOS VM, two images, two recipes, the
/// catalogs looked into, the Doctor's report, the jobs of `jobs.list`, an update check, two activity entries
/// Rosé Pine Dawn installed (the default, an image built with it), omaflake's look in a local folder, Catppuccin offered
pub(crate) fn looks_fixture() -> omaflake_core::types::LooksAnswer {
    use omaflake_core::models::Swatches;
    use omaflake_core::types::{LookDto, LooksAnswer, OfferedLookDto};
    let swatches = |bg: &str, accent: &str| {
        Some(Swatches {
            background: bg.into(),
            surface: bg.into(),
            text: "#575279".into(),
            accent: accent.into(),
            urgent: "#b4637a".into(),
            terminal: vec!["#f2e9e1".into(); 16],
        })
    };
    let look =
        |name: &str, title: &str, appearance: &str, installed: bool, default: bool, images: Vec<String>| LookDto {
            signature: None,
            id: format!("omaflake.look.{name}"),
            reference: format!("omaflake/{name}"),
            author: "omaflake".into(),
            name: name.into(),
            title: title.into(),
            description: format!("{title}."),
            tags: vec![appearance.into()],
            appearance: Some(appearance.into()),
            plain: false,
            swatches: swatches("#faf4ed", "#907aa9"),
            source: if installed { "github:omaflake/catalog@main".into() } else { "folder:/src/catalog".into() },
            source_name: if installed { "omaflake/catalog".into() } else { "/src/catalog".into() },
            official: installed,
            installed,
            update: false,
            is_default: default,
            broken: None,
            images,
        };
    LooksAnswer {
        looks: vec![
            look(
                "rose-pine-dawn",
                "Rosé Pine Dawn",
                "light",
                true,
                true,
                vec!["omaflake.nixos.dev@cedar-mango-lift".into()],
            ),
            look("omaflake", "omaflake", "dark", false, false, vec![]),
        ],
        offered: vec![OfferedLookDto {
            signature: Some(omaflake_core::types::SignatureDto { fingerprint: "SHA256:t3st".into(), known: true }),
            id: "omaflake.look.catppuccin".into(),
            reference: "omaflake/catppuccin".into(),
            author: "omaflake".into(),
            name: "catppuccin".into(),
            title: "Catppuccin Mocha".into(),
            description: "Pastel.".into(),
            tags: vec!["dark".into()],
            appearance: Some("dark".into()),
            plain: false,
            swatches: swatches("#1e1e2e", "#cba6f7"),
            source: "github:omaflake/catalog@main".into(),
            source_name: "omaflake/catalog".into(),
            official: true,
        }],
        unreadable: vec![],
        fetched: true,
    }
}

/// A module here (used by the dev recipe), key bindings, and a module a catalog offers
pub(crate) fn modules_fixture() -> omaflake_core::types::ModulesAnswer {
    use omaflake_core::types::PartDto;
    let part = |id: &str, kind: &str, title: &str| PartDto {
        signature: None,
        id: id.into(),
        reference: omaflake_core::parts::PartKind::Module.reference(id),
        kind: kind.into(),
        platform: (kind == "module").then_some(GuestKind::Nixos),
        title: title.into(),
        description: format!("{title}."),
        version: "1.0.0".into(),
        tags: vec![],
        provides: vec![],
        needs: vec![],
        enhances: vec![],
        keys: BTreeMap::new(),
        unfree: false,
        source: "github:omaflake/catalog@main".into(),
        source_name: "omaflake/catalog".into(),
        official: true,
        installed: true,
        update: false,
        broken: None,
        changed: false,
        recipes: vec![],
    };
    omaflake_core::types::ModulesAnswer {
        parts: vec![
            PartDto {
                provides: vec!["desktop".into()],
                needs: vec!["terminal".into()],
                keys: BTreeMap::from([("terminal".to_string(), "Super+Return".to_string())]),
                recipes: vec!["dev".into()],
                update: true,
                ..part("omaflake.nixos.hyprland", "module", "Hyprland")
            },
            PartDto {
                reference: "omaflake/default".into(),
                keys: BTreeMap::from([("omaflake/hyprland terminal".to_string(), "Super+Return".to_string())]),
                update: true,
                changed: true,
                ..part("omaflake.keymap.default", "keymap", "omaflake")
            },
        ],
        offered: vec![
            PartDto {
                installed: false,
                unfree: true,
                platform: Some(GuestKind::Macos),
                ..part("omaflake.macos.vscode", "module", "VS Code")
            },
            PartDto {
                installed: false,
                provides: vec!["terminal".into()],
                tags: vec!["terminal".into()],
                ..part("omaflake.nixos.wezterm", "module", "WezTerm")
            },
        ],
        unreadable: vec![],
        fetched: true,
    }
}

pub(crate) fn ctx() -> Ctx {
    let answer = fx::settings_answer();
    Ctx {
        diagnostics: Default::default(),
        language: None,
        paths: Paths::new("/data", None),
        vms: vec![fx::vm_full(), fx::vm_mac()],
        unreadable_vms: vec![Unreadable {
            name: "old".into(),
            reason: "written by a newer omaflake (version 9)".into(),
        }],
        images: vec![fx::image(false), fx::image_old()],
        unreadable_images: vec![],
        recipes: fx::recipe_list(),
        jobs: fx::jobs(),
        doctor: Some(fx::doctor()),
        checking: false,
        available: Some(fx::available()),
        fetching: false,
        sources: vec![fx::source_official(), fx::source_private()],
        credentials: vec![omaflake_core::types::CredentialDto {
            id: "c-1".into(),
            name: "Work".into(),
            user: Some("alex".into()),
            full_name: Some("Alex Doe".into()),
            email: None,
            has_password: true,
            is_default: true,
        }],
        looks: looks_fixture(),
        modules: modules_fixture(),
        networks: vec![],
        tunnels: vec![],
        volumes: vec![],
        profiles: vec![omaflake_core::types::ProfileDto {
            id: "p-1".into(),
            name: "Small".into(),
            cpus: 2,
            memory_gb: 4,
            is_default: true,
        }],
        locales: vec![omaflake_core::types::LocaleDto {
            id: "l-1".into(),
            name: "German".into(),
            locale: "de_DE.UTF-8".into(),
            time_zone: "Europe/Berlin".into(),
            keyboards: vec!["de".into(), "ru".into()],
            is_default: true,
            images: vec!["omaflake.nixos.dev@cedar-mango-lift".into()],
        }],
        bases: vec![
            omaflake_core::types::BaseDto {
                name: "mac-base-26A434".into(),
                path: "/data/bases/mac-base-26A434".into(),
                os_build: Some("26A434".into()),
                user: Some("alex".into()),
                ready: true,
                newest: true,
                created: Some(fx::date("2026-10-17T10:00:00Z")),
                size_bytes: Some(41_000_000_000),
                credential: Some("c-1".into()),
                credential_name: Some("Work".into()),
                own_key: true,
                version: Some("27.0.1".into()),
                in_use: false,
                unchained: false,
            },
            omaflake_core::types::BaseDto {
                name: "mac-base-25F71".into(),
                path: "/data/bases/mac-base-25F71".into(),
                os_build: Some("25F71".into()),
                user: Some("alex".into()),
                ready: true,
                newest: false,
                created: Some(fx::date("2026-09-01T10:00:00Z")),
                size_bytes: Some(39_000_000_000),
                credential: Some("c-1".into()),
                credential_name: Some("Work".into()),
                own_key: false,
                version: None,
                in_use: true,
                unchained: false,
            },
        ],
        settings: answer.settings.clone(),
        settings_answer: Some(answer),
        default_data_folder: "/home/.omaflake".into(),
        mac_max: 2,
        vm_limits: omaflake_vm::platform::VmLimits { max_cpus: 10, max_memory_gb: 30 },
        activity: vec![
            ActivityEntry {
                id: 2,
                time: fx::date("2026-10-23T09:42:00Z"),
                level: Level::Info,
                text: Text::fmt("%@ is ready", vec![Arg::from("research")]),
                notification: Some(Notification {
                    title: Text::new("VM ready"),
                    body: Text::fmt("%@ is running and answers SSH.", vec![Arg::from("research")]),
                }),
            },
            ActivityEntry {
                id: 1,
                time: fx::date("2026-10-23T09:41:00Z"),
                level: Level::Error,
                text: Text::verbatim("work: running – stop it first"),
                notification: None,
            },
        ],
        update: UpdateRecord {
            state: Some(UpdateState::UpToDate),
            release: None,
            checked: Some(fx::date("2026-10-23T09:00:00Z")),
            error: None,
            checking: false,
        },
        omaf_version: "0.1.0".into(),
        github: omaflake_core::types::GithubStatusDto {
            available: true,
            login: Some("alex".into()),
            orgs: vec![
                omaflake_core::types::GithubOrgDto {
                    login: "acme".into(),
                    groups: vec!["Default".into(), "macos".into()],
                },
                omaflake_core::types::GithubOrgDto { login: "tools".into(), groups: vec!["Default".into()] },
            ],
            checked: Some(fx::date("2026-12-16T09:00:00Z")),
            pending: None,
            install_url: omaflake_vm::github::APP_PAGE.into(),
            note: None,
        },
        client_version: Some("0.1.2".into()),
        ssh: BTreeMap::from([("research".to_string(), "'/usr/bin/ssh' '-p' '2201' 'alex@127.0.0.1'".to_string())]),
        host_user: "alex".into(),
        host_full_name: "Alex Example".into(),
        host: HostOs::Macos,
        guides: None,
        licenses: None,
    }
}

/// The views' context with diagnoses (plan B162): "research" (NixOS) finished with every kind of status, "work"
/// (macOS, running here) with SSH refused – `mac` picks which VM's page the tests look at
/// The test context with two networks (plan B170): "dev" with both VMs and a running switch, "lab" empty and idle
pub(crate) fn networks_ctx() -> Ctx {
    use omaflake_core::networks::Network;
    use omaflake_core::networks::{Flow, PortStatus, SwitchStatus};
    use std::collections::BTreeMap;
    let mut c = ctx();
    let created = omaflake_core::time::parse_date("2026-11-25T10:00:00Z").unwrap();
    let dev = Network {
        name: "dev".into(),
        number: 1,
        created,
        members: BTreeMap::from([("research".to_string(), 10), ("work".to_string(), 11)]),
    };
    let status = SwitchStatus {
        network: "dev".into(),
        pid: 4242,
        started: created,
        updated: created,
        ports: vec![PortStatus {
            kind: "qemu".into(),
            mac: Some("02:6f:6d:01:0a:00".into()),
            vm: Some("research".into()),
            address: Some("10.231.1.10".into()),
            rx_frames: 40,
            rx_bytes: 12_000,
            tx_frames: 12,
            tx_bytes: 3_000,
            dropped: 0,
        }],
        flows: vec![Flow { from: "research".into(), to: "work".into(), bytes: 2_500 }],
    };
    let lab = Network { name: "lab".into(), number: 2, created, members: BTreeMap::new() };
    c.networks = vec![
        omaflake_core::views::networks::NetworkInfo { network: dev, status: Some(status) },
        omaflake_core::views::networks::NetworkInfo { network: lab, status: None },
    ];
    // A tunnel made by hand from the Mac, and a Docker port switched off (plan B224)
    let tunnel = |id: &str, from: &str, port: u16, state: &str, auto: bool| omaflake_core::types::TunnelDto {
        id: id.into(),
        from: from.into(),
        to: "research".into(),
        port,
        to_port: port,
        on: state != "off",
        state: state.into(),
        auto,
        container: auto.then(|| "db".to_string()),
        network: (from != "mac").then(|| "dev".to_string()),
    };
    c.tunnels =
        vec![tunnel("t1", "mac", 8080, "open", false), tunnel("auto:research:5432:work", "work", 5432, "off", true)];
    c
}

#[test]
fn tunnels_on_the_networks_tab() {
    let c = networks_ctx();
    let page = get(&c, "networks", json!({}));
    let row = &page["rows"][2];
    assert_eq!((row["id"].clone(), row["subtitle"]["text"].clone()), (json!("tunnels"), json!("1 open of 2")));
    let items = row["detail"]["items"].as_array().unwrap();
    assert_eq!(items[0]["name"], "research:8080");
    assert_eq!(items[0]["subtitle"]["text"], "on localhost:8080 of this Mac");
    assert_eq!(items[1]["subtitle"]["text"], "on localhost:5432 of work");
    assert_eq!(items[0]["actions"][0]["params"], json!({"id": "t1", "on": false}));
    assert_eq!(items[0]["actions"][1]["method"], "tunnels.remove");
    // An automatic one: its container, switched on again, never removed
    assert_eq!(items[1]["name"], "research:5432 (db)");
    assert_eq!(items[1]["lamp"]["state"], "off");
    assert_eq!(items[1]["badges"][0]["id"], "automatic");
    assert_eq!(items[1]["actions"].as_array().unwrap().len(), 1);
    assert_eq!(items[1]["actions"][0]["params"], json!({"id": "auto:research:5432:work", "on": true}));
    assert_eq!(row["detail"]["actions"][0]["id"], "new-tunnel");
    // The form: this Mac by default, the same port there; a port taken; VMs without a shared network
    let form = get(&c, "tunnel", json!({"values": {"to": "work", "toPort": 5432}}));
    assert_eq!(form["fields"][2]["value"], "mac");
    assert_eq!(form["actions"][1]["params"], json!({"from": "mac", "to": "work", "port": 5432, "toPort": 5432}));
    assert_eq!(form["actions"][1]["enabled"], true);
    let taken = get(&c, "tunnel", json!({"values": {"to": "work", "toPort": 80, "port": 8080}}));
    assert_eq!(taken["fields"][3]["error"]["text"], "Port 8080 is taken by tunnel t1 already");
    let lab = get(&c, "tunnel", json!({"values": {"to": "work", "from": "research", "toPort": "22"}}));
    assert!(lab["fields"][2]["error"].is_null(), "both are in dev");
    let none = get(&c, "tunnel", json!({"values": {"to": "work"}}));
    assert_eq!(none["fields"][1]["error"]["text"], "A port from 1 to 65535");
    assert_eq!(none["actions"][1]["enabled"], false);
}

#[test]
fn the_networks_tab() {
    let c = networks_ctx();
    let page = get(&c, "networks", json!({}));
    assert_eq!(page["title"]["key"], "Networks");
    let dev = &page["rows"][0];
    assert_eq!(dev["subtitle"]["text"], "10.231.1.0/24 · 2 VMs");
    assert_eq!(dev["lamp"]["state"], "on");
    assert_eq!(dev["usedBy"], json!(["research", "work"]));
    // Its VMs as lines of their own (plan B185): address and state, a lamp, "Take Out"
    let items = dev["detail"]["items"].as_array().unwrap();
    let subtitles: Vec<&str> = items.iter().map(|i| i["subtitle"]["text"].as_str().unwrap()).collect();
    assert_eq!(items.iter().map(|i| i["name"].as_str().unwrap()).collect::<Vec<_>>(), ["research", "work"]);
    assert!(subtitles.contains(&"10.231.1.10 · connected – 12.0 KB in, 3.0 KB out"), "{subtitles:?}");
    assert!(subtitles.iter().any(|l| l.starts_with("10.231.1.11 · ")), "{subtitles:?}");
    assert_eq!(items[0]["lamp"]["state"], "on");
    assert_eq!(items[0]["actions"][0]["method"], "networks.leave");
    assert_eq!(items[0]["actions"][0]["params"], json!({"network": "dev", "vm": "research"}));
    assert_eq!(items[1]["icon"], "macos");
    // Every VM is in dev: nothing to add, and why; the other network offers both
    assert_eq!(dev["detail"]["add"]["actions"], json!([]));
    assert_eq!(dev["detail"]["add"]["empty"]["text"], "Every VM is in this network");
    let lab = &page["rows"][1]["detail"]["add"]["actions"];
    assert_eq!(
        lab.as_array().unwrap().iter().map(|a| a["label"]["text"].as_str().unwrap()).collect::<Vec<_>>(),
        ["research", "work"]
    );
    assert_eq!(lab[0]["method"], "networks.join");
    let actions: Vec<&str> =
        dev["detail"]["actions"].as_array().unwrap().iter().map(|a| a["id"].as_str().unwrap()).collect();
    assert_eq!(actions, ["remove"]);
    assert_eq!(page["rows"][1]["subtitle"]["text"], "10.231.2.0/24 · no VMs");
    // The graph: NAT links of both VMs, two memberships of dev, the flow
    let g = &page["graph"];
    assert_eq!(g["networks"].as_array().unwrap().len(), 2);
    let links: Vec<(String, String, bool)> = g["links"]
        .as_array()
        .unwrap()
        .iter()
        .map(|l| (l["vm"].as_str().unwrap().into(), l["to"].as_str().unwrap().into(), l["active"].as_bool().unwrap()))
        .collect();
    assert!(links.contains(&("research".into(), "host".into(), true)), "{links:?}");
    assert!(links.contains(&("research".into(), "dev".into(), true)), "{links:?}");
    assert!(links.contains(&("work".into(), "dev".into(), false)), "work is not connected: {links:?}");
    assert_eq!(g["flows"][0]["bytes"], 2500);
    // The forms
    let new = get(&c, "network", json!({"values": {"name": "dev"}}));
    assert_eq!(new["fields"][0]["error"]["text"], "There is a network \"dev\" already");
    let ok = get(&c, "network", json!({"values": {"name": "ops"}}));
    assert_eq!(ok["actions"][1]["params"], json!({"name": "ops"}));
    let member = get(&c, "networkMember", json!({"network": "lab"}));
    assert_eq!(member["fields"][0]["choices"].as_array().unwrap().len(), 2);
    assert_eq!(member["actions"][1]["params"], json!({"network": "lab", "vm": "research"}));
}

pub(crate) fn diagnosis_ctx() -> Ctx {
    use omaflake_core::diagnostics::{CheckResult as R, CheckStatus as S};
    use omaflake_core::views::diagnostics::DiagnosisRecord;
    let mut c = ctx();
    let mut job = c.jobs[0].clone();
    job.id = "j9".into();
    job.kind = JobKind::Diagnostics;
    job.title = "Diagnosis of research".into();
    job.recipe = None;
    job.guest_kind = None;
    job.progress = None;
    job.state = JobState::Finished;
    job.log_file = Some("/data/logs/diagnostics-research-20261122-101500.log".into());
    job.hidden_lines = 0;
    c.jobs.push(job);
    let mut r =
        DiagnosisRecord::new(Some("4242@1".into()), "/data/logs/diagnostics-research-20261122-101500.log".into());
    r.job = "j9".into();
    r.finished = Some(omaflake_core::time::parse_date("2026-11-22T10:15:30Z").unwrap());
    for x in [
        R::new("agent", S::Pass, "0.4.0 · NixOS 26.05 · round trip 3 ms"),
        R::new("ssh", S::Pass, "omaflake's key is accepted"),
        R::new("clipboard", S::Pass, omaflake_vm::diagnostics::PASS_BOTH_WAYS),
        R::new("share", S::Fail, "the guest does not see this computer's file"),
        R::new("network", S::Pass, "1 address(es) · DNS yes · internet yes"),
        R::new("sound", S::Confirm, "played 440 Hz on the default output"),
        R::new("microphone", S::Skipped, omaflake_vm::diagnostics::SKIP_MICROPHONE),
        R::new("camera", S::Skipped, omaflake_vm::diagnostics::SKIP_CAMERA),
        R::new("midi", S::Skipped, omaflake_vm::diagnostics::SKIP_MIDI),
        R::new("disk", S::Pass, "20.0 GB of 64.0 GB free"),
    ] {
        r.set(&x);
    }
    c.diagnostics.insert("research".into(), r);
    // "work" runs here, with an address, and refused omaflake's key
    let work = c.vms.iter_mut().find(|v| v.name == "work").unwrap();
    work.status = VmStatus::Running;
    work.busy = false;
    work.address = Some("192.168.64.7".into());
    let mut w = DiagnosisRecord::new(Some("77@1".into()), "/data/logs/diagnostics-work-20261122-101600.log".into());
    w.set(&R::new("agent", S::Fail, "no word from the guest's agent – macOS guests start it over SSH (see SSH); images built before 0.7.4 have none"));
    w.set(&R::new("ssh", S::Fail, "alex@192.168.64.7: Permission denied (publickey)."));
    w.set(&R::new("clipboard", S::Running, ""));
    c.diagnostics.insert("work".into(), w);
    c
}

#[test]
fn diagnosis_page_rows_and_actions() {
    let c = diagnosis_ctx();
    let p = get(&c, "diagnostics", json!({"name": "research"}));
    assert_eq!(p["state"], "finished");
    let ids: Vec<&str> = p["checks"].as_array().unwrap().iter().map(|x| x["id"].as_str().unwrap()).collect();
    assert_eq!(ids, omaflake_core::diagnostics::CHECKS);
    let sound = &p["checks"][5];
    assert_eq!(sound["status"], "confirm");
    assert_eq!(super::tests::ids(&sound["actions"]), ["heard", "notHeard"]);
    assert_eq!(sound["actions"][0]["params"], json!({"name": "research", "check": "sound", "ok": true}));
    assert_eq!(p["checks"][6]["detail"]["key"], "The microphone is off for this VM", "own words translated");
    assert!(p["checks"][3]["hint"]["key"].as_str().unwrap().starts_with("A guest mounts each volume"));
    assert_eq!(super::tests::ids(&p["actions"]), ["run", "copy", "reveal"]);
    assert_eq!(p["actions"][0]["label"]["key"], "Run Again");
    assert_eq!(p["actions"][0]["primary"], true);
    assert_eq!(p["log"]["job"], "j9");
    // macOS: SSH refused – the way to add omaflake's key, with the user's own key
    let m = get(&c, "diagnostics", json!({"name": "work"}));
    assert_eq!(m["state"], "failed", "its job is gone");
    let ssh = &m["checks"][1];
    let add = action(&ssh["actions"], "addKey");
    assert_eq!(add["method"], "ui.terminal");
    assert_eq!(
        add["params"]["line"],
        "ssh -p 22 alex@192.168.64.7 'mkdir -p ~/.ssh && cat >> ~/.ssh/authorized_keys' < '/data/ssh/id_ed25519.pub'"
    );
    assert_eq!(m["checks"][2]["status"], "running");
    // A stopped VM: nothing to run
    let mut stopped = c.clone();
    stopped.vms[0].status = VmStatus::Stopped;
    let s = get(&stopped, "diagnostics", json!({"name": "research"}));
    assert_eq!(s["state"], "idle");
    assert_eq!(s["actions"][0]["enabled"], false);
    assert_eq!(s["checks"][0]["status"], "pending");
}

fn get(ctx: &Ctx, page: &str, params: Value) -> Value {
    build(ctx, &PageRef { page: page.into(), params }).unwrap()
}

fn ids(actions: &Value) -> Vec<String> {
    actions.as_array().unwrap().iter().map(|a| a["id"].as_str().unwrap().to_string()).collect()
}

fn action<'a>(actions: &'a Value, id: &str) -> &'a Value {
    actions.as_array().unwrap().iter().find(|a| a["id"] == id).unwrap_or_else(|| panic!("no action {id} in {actions}"))
}

// MARK: VMs

#[test]
fn vm_rows_say_what_the_app_said() {
    let c = ctx();
    let page = get(&c, "vms", json!({}));
    assert_eq!(page["title"]["key"], "Virtual Machines");
    assert_eq!(page["count"], 2);
    assert!(page.get("of").is_none() && page.get("empty").is_none());
    assert_eq!(page["unreadable"][0]["text"]["text"], "old: written by a newer omaflake (version 9)");
    let research = &page["rows"][0];
    assert_eq!(research["lamp"]["state"], "on");
    // The image's credential and look next to the recipe (plan B137)
    assert_eq!(research["subtitle"]["text"], "dev (velvet) · Work · omaflake · 4 CPU · 8 GB · SSH 2201");
    let badges: Vec<&str> = research["badges"].as_array().unwrap().iter().map(|b| b["id"].as_str().unwrap()).collect();
    assert_eq!(badges, ["external", "clipboard", "sound", "upgradable"]);
    // Running: its keys, share folder, terminal, its diagnosis (plan B162), stop
    assert_eq!(ids(&research["actions"]), ["keys", "showShare", "terminal", "diagnose", "stop"]);
    assert_eq!(
        action(&research["actions"], "diagnose")["params"],
        json!({"page": "diagnostics", "params": {"name": "research"}})
    );
    assert_eq!(action(&research["actions"], "terminal")["then"], "terminal");
    assert_eq!(action(&research["actions"], "showShare")["then"], "reveal");
    // Its details while it runs: everything that changes it waits for the shutdown
    let d = &research["detail"];
    assert_eq!(d["switchesNote"]["key"], "Changes take effect at the next start.");
    assert_eq!(ids(&d["actions"]), ["export", "forget", "upgrade", "upgradeInPlace", "reset", "remove"]);
    for a in d["actions"].as_array().unwrap().iter().filter(|a| a["id"] != "upgradeInPlace") {
        assert_eq!(a["enabled"], false);
        assert_eq!(a["reason"]["key"], "Shut the VM down first");
    }
    // In place (plan B178): only while it runs, keeping its files
    let keep = action(&d["actions"], "upgradeInPlace");
    assert_eq!(keep["enabled"], true);
    assert_eq!(
        keep["params"],
        json!({"name": "research", "image": "omaflake.nixos.dev@mint-river-cloud", "keep": true})
    );
    assert!(keep["confirm"].is_object());
    let remove = action(&d["actions"], "remove");
    assert_eq!(remove["confirm"]["title"]["text"], "Remove “research”?");
    assert_eq!(
        remove["confirm"]["text"]["key"],
        "The VM runs from %@ – it is deleted there and cannot be restored. The folders of its volumes stay. To keep it there, choose Stop Listing instead."
    );
    assert_eq!(remove["confirm"]["destructive"], true);
    assert_eq!(
        action(&d["actions"], "upgrade")["params"],
        json!({"name": "research", "image": "omaflake.nixos.dev@mint-river-cloud"})
    );
    assert_eq!(action(&d["actions"], "export")["ask"][0]["param"], "folder");
    let info: Vec<&str> = d["info"].as_array().unwrap().iter().map(|l| l["label"]["key"].as_str().unwrap()).collect();
    assert_eq!(
        info,
        [
            "Image",
            "omaflake ID",
            "Recipe",
            "Credential",
            "Look",
            "Locale",
            "Resources",
            "Network",
            "SSH",
            "Volume",
            "Created",
            "Runs from",
            "Agent",
            "Guest"
        ]
    );
    assert_eq!(d["info"][1]["value"]["text"], "vm:research:amber");
    assert_eq!(d["info"][0]["note"]["key"], "newer image available");
    // The credential and the look come with the image (plan B135, B137)
    assert_eq!(d["info"][3]["value"]["text"], "Work (alex)");
    assert_eq!(d["info"][4]["value"]["text"], "omaflake");
    // The microphone switch turns sound on with it
    assert_eq!(
        action(&d["switches"], "microphone")["params"],
        json!({"name": "research", "microphone": true, "audio": true})
    );
    assert_eq!(action(&d["switches"], "sound")["on"], true);

    // The macOS VM is busy: the lamp works, no buttons, no switches; its camera is on – through OBS (plan B169)
    let work = &page["rows"][1];
    assert_eq!(work["lamp"]["state"], "working");
    assert_eq!(work["actions"], json!([]));
    let camera = action(&work["detail"]["switches"], "camera");
    assert_eq!((camera["enabled"].clone(), camera["on"].clone()), (json!(false), json!(true)));
    assert!(camera["help"]["text"].as_str().unwrap().contains("OBS Virtual Camera"));
    assert!(camera.get("reason").is_none(), "no longer \"comes with a signed release\"");
    let badges: Vec<&str> = work["badges"].as_array().unwrap().iter().map(|b| b["icon"].as_str().unwrap()).collect();
    // Its runner still needs a token (plan B206): a warning in the row
    assert_eq!(badges, ["microphone", "camera", "midi", "ephemeral", "network-isolated", "warning"]);
    // MIDI reaches every guest kind (plan B161): macOS and NixOS guests have the switch
    let midi = action(&work["detail"]["switches"], "midi");
    assert_eq!(midi["on"], true);
    assert_eq!(midi["params"], json!({"name": "work", "midi": false}));
    let midi = action(&d["switches"], "midi");
    assert_eq!((midi["enabled"].clone(), midi["on"].clone()), (json!(true), json!(false)));
    assert_eq!(midi["params"], json!({"name": "research", "midi": true}));
    let info = work["detail"]["info"].as_array().unwrap();
    let line = |label: &str| info.iter().find(|l| l["label"]["key"] == label).unwrap().clone();
    assert_eq!(line("SSH")["value"]["key"], "address while running");
    // Its image is from before looks
    assert_eq!(line("Look")["value"]["key"], "unknown – built before looks");
}

#[test]
fn vms_filter_and_start_rules() {
    let mut c = ctx();
    let page = get(&c, "vms", json!({"filter": {"status": true}}));
    assert_eq!((page["count"].clone(), page["of"].clone()), (json!(1), json!(2)));
    assert_eq!(page["filter"]["active"], true);
    assert_eq!(page["filter"]["groups"][0]["value"], true);
    let none = get(&c, "vms", json!({"filter": {"kind": "macos", "status": true}}));
    assert_eq!(none["empty"]["text"]["key"], "Nothing matches the filter.");
    assert_eq!(none["empty"]["action"]["method"], "ui.filter");

    // Stopped NixOS VM with QEMU missing: the Doctor's warning instead of the start buttons
    c.vms[0].status = VmStatus::Stopped;
    let row = &get(&c, "vms", json!({}))["rows"][0];
    assert_eq!(ids(&row["actions"]), ["keys", "showShare", "doctor"]);
    assert_eq!(row["actions"][2]["help"]["text"], "Open the Doctor first: QEMU (NixOS guests)");
    assert_eq!(row["detail"]["actions"][0]["enabled"], true);

    // Without blockers it starts; two macOS VMs run: a third waits
    c.doctor.as_mut().unwrap().start_blockers.nixos.clear();
    let row = &get(&c, "vms", json!({}))["rows"][0];
    assert_eq!(ids(&row["actions"]), ["keys", "showShare", "startHeadless", "startWindow"]);
    assert_eq!(action(&row["actions"], "startWindow")["params"], json!({"name": "research", "display": "auto"}));
    c.vms[1].busy = false;
    for n in ["m1", "m2"] {
        let mut m = fx::vm_mac();
        m.name = n.into();
        m.status = VmStatus::Running;
        m.busy = false;
        c.vms.push(m);
    }
    let page = get(&c, "vms", json!({}));
    let work = page["rows"].as_array().unwrap().iter().find(|r| r["name"] == "work").unwrap();
    let start = action(&work["actions"], "startHeadless");
    assert_eq!(start["enabled"], false);
    assert_eq!(start["reason"]["text"], "macOS allows at most 2 macOS VMs at the same time – running: m1, m2");

    c.vms.clear();
    assert_eq!(get(&c, "vms", json!({}))["empty"]["text"]["key"], "No VMs yet – create one from an image.");
    let e = build(&c, &PageRef { page: "vm".into(), params: json!({"name": "nope"}) }).unwrap_err();
    assert_eq!(e.kind, Some(omaflake_core::codes::NOT_FOUND));
}

#[test]
fn one_vm_is_its_row() {
    let c = ctx();
    let page = get(&c, "vm", json!({"name": "work"}));
    assert_eq!(page["row"]["name"], "work");
    assert_eq!(page["row"]["vm"]["kind"], "macos");
}

/// A running VM on a Linux host names its accelerator; TCG with a warning (plan B124); a Mac's HVF is not shown
#[test]
fn vm_details_name_the_accelerator() {
    let mut c = ctx();
    let line = |c: &Ctx| -> Option<Value> {
        let page = get(c, "vm", json!({"name": "research"}));
        page["row"]["detail"]["info"].as_array().unwrap().iter().find(|l| l["label"]["key"] == "Accelerator").cloned()
    };
    assert_eq!(line(&c), None);
    let vm = c.vms.iter_mut().find(|v| v.name == "research").unwrap();
    vm.accelerator = Some("tcg".into());
    let tcg = line(&c).unwrap();
    assert_eq!(tcg["value"]["text"], "TCG");
    assert_eq!(tcg["tone"], "warning");
    c.vms.iter_mut().find(|v| v.name == "research").unwrap().accelerator = Some("kvm".into());
    assert_eq!(line(&c).unwrap()["value"]["text"], "KVM");
    c.vms.iter_mut().find(|v| v.name == "research").unwrap().accelerator = Some("hvf".into());
    assert_eq!(line(&c), None);
}

// MARK: Images

#[test]
fn image_rows_and_builds() {
    let c = ctx();
    let page = get(&c, "images", json!({}));
    // Builds that wait or run on top (finished ones are images), images below
    let jobs: Vec<&str> = page["jobs"].as_array().unwrap().iter().map(|j| j["id"].as_str().unwrap()).collect();
    assert_eq!(jobs, ["j1", "j2"]);
    assert_eq!(page["jobs"][0]["title"]["text"], "3/5 Copying the image");
    assert_eq!(page["jobs"][0]["count"]["text"], "120/400");
    assert_eq!(
        page["jobs"][0]["open"]["params"],
        json!({"page": "build", "params": {"recipe": "omaflake.nixos.dev@velvet-tiger-orbit"}})
    );
    assert_eq!(page["jobs"][1]["title"]["key"], "Waiting to build");
    assert_eq!(page["jobs"][1]["actions"][0]["label"]["key"], "Remove from the queue");
    let used = &page["rows"][0];
    assert_eq!(used["lamp"]["state"], "on");
    assert_eq!(used["subtitle"]["args"][2]["key"], "1 VM");
    assert_eq!(ids(&used["actions"]), ["keys", "reveal", "doctor"], "QEMU missing: no new VM from a NixOS image");
    let remove = action(&used["detail"]["actions"], "remove");
    assert_eq!(
        (remove["enabled"].clone(), remove["reason"]["key"].clone()),
        (json!(false), json!("Used by VMs – remove or upgrade them first"))
    );
    let mac = &page["rows"][1];
    assert_eq!(mac["lamp"]["state"], "off");
    assert_eq!(
        action(&mac["actions"], "newVm")["params"],
        json!({"page": "newVm", "params": {"image": "omaflake.macos.dev@stone-lamp"}})
    );
    assert_eq!(mac["detail"]["info"][3]["value"]["key"], "no git revision");
    // The recipe filter offers the images' recipes; status "in use" hides the builds
    // "In use" as the app counts it: an image a VM names (both fixture VMs do)
    let filtered = get(&c, "images", json!({"filter": {"status": true}}));
    assert_eq!((filtered["count"].clone(), filtered["jobs"].clone()), (json!(2), json!([])));
    let unused = get(&c, "images", json!({"filter": {"status": false, "kind": "nixos"}}));
    assert_eq!((unused["count"].clone(), unused["jobs"].as_array().unwrap().len()), (json!(0), 1));
    let groups = page["filter"]["groups"].as_array().unwrap();
    assert_eq!(groups.last().unwrap()["id"], "recipe");
    assert_eq!(groups.last().unwrap()["options"].as_array().unwrap().len(), 3);
    let one = get(&c, "image", json!({"name": "omaflake.nixos.dev@cedar-mango-lift"}));
    assert_eq!(one["row"]["image"]["instances"], json!(["research"]));
}

// MARK: Recipes

#[test]
fn recipe_rows_by_line_with_offers_and_updates() {
    let c = ctx();
    let page = get(&c, "recipes", json!({}));
    // The lab recipe is for another architecture: hidden unless asked
    assert_eq!((page["count"].clone(), page["of"].clone()), (json!(1), json!(2)));
    let dev = &page["rows"][0];
    assert_eq!(dev["lamp"]["state"], "working", "j1 builds it");
    assert_eq!(dev["secondary"], json!(["velvet"]));
    // The Linux builder does not answer: the build button stays, greyed out with the Doctor's sign
    assert_eq!(ids(&dev["actions"]), ["keys", "reveal", "build"]);
    assert_eq!(action(&dev["actions"], "keys")["params"]["page"], "keys");
    let build = &dev["actions"][2];
    assert_eq!(
        (build["enabled"].clone(), build["badge"].clone(), build["primary"].clone()),
        (json!(false), json!(1), json!(true))
    );
    assert_eq!(build["reason"]["key"], "Open the Doctor first: %@");
    let d = &dev["detail"];
    assert_eq!(d["info"][3]["value"]["text"], "Clipboard · Sound · MIDI · Own volume");
    assert_eq!(d["info"][4]["value"]["key"], "%lld built, the newest %@");
    assert_eq!(ids(&d["actions"]), ["update", "copy", "removeAll"]);
    // What it is made of (plan B142): its modules, look, key bindings and what is wrong – its keys on a page of their own
    let info: Vec<&str> = d["info"].as_array().unwrap().iter().filter_map(|l| l["label"]["key"].as_str()).collect();
    assert!(info.contains(&"Modules") && info.contains(&"Look") && info.contains(&"Key bindings"), "{info:?}");
    assert_eq!(d["notes"][0]["action"]["method"], "recipes.installParts");
    assert_eq!(d["notes"][1]["text"]["key"], "%@ (%@): without a mode a key starts with Super or Ctrl");
    assert_eq!(d["notes"][1]["keys"], json!([[["t"]]]), "the key as caps after the text (plan B148)");
    assert!(d.get("keys").is_none(), "the keys page has them (plan B147)");
    assert_eq!(dev["lamp"]["state"], "working");
    assert_eq!(action(&d["actions"], "removeAll")["enabled"], true, "the older version has no image");
    let versions = d["versions"].as_array().unwrap();
    assert_eq!(versions[0]["words"], "velvet");
    assert_eq!(versions[0]["state"]["text"], "2026-10-20 08:00 UTC · newest · images: 1");
    assert_eq!(action(&versions[0]["actions"], "remove")["reason"]["key"], "Kept while images built from it are there");
    assert_eq!(action(&versions[1]["actions"], "remove")["enabled"], true);

    let all = get(&c, "recipes", json!({"filter": {"otherSystems": true}}));
    assert_eq!(all["count"], 2);
    let lab = &all["rows"][1];
    assert_eq!(lab["lamp"]["state"], "off");
    let badges: Vec<&str> = lab["badges"].as_array().unwrap().iter().map(|b| b["id"].as_str().unwrap()).collect();
    assert_eq!(badges, ["verified", "lab", "arch"]); // "verified": the warning "unverified" (plan B211)
    assert_eq!(lab["badges"][0]["label"]["text"], "unverified");
    assert_eq!(lab["actions"][1]["enabled"], false);
    assert_eq!(lab["actions"][1]["reason"]["text"], "Not for this Mac – it is built for aarch64-darwin");

    // Offered: not installed, from the official source – the catalog's tab (plan B147)
    assert!(page["offered"].as_array().unwrap().is_empty(), "Build Images has the recipes here only");
    let catalog = get(&c, "recipeCatalog", json!({"filter": {"otherSystems": true}}));
    assert_eq!(catalog["title"]["key"], "Recipes in your sources");
    assert!(catalog["rows"].as_array().unwrap().is_empty());
    let page = catalog;
    let offered: Vec<&str> = page["offered"].as_array().unwrap().iter().map(|o| o["id"].as_str().unwrap()).collect();
    assert_eq!(offered, ["omaflake.nixos.minimal", "lab.nixos.try"]);
    assert_eq!(page["offered"][0]["actions"][0]["label"]["text"], "Install from omaflake/catalog");
    assert!(page["offered"][0]["detail"].get("warning").is_none());
    assert_eq!(
        page["offered"][1]["detail"]["warning"]["key"],
        "Not reviewed by the omaflake team – its Nix code runs on this Mac when you build it."
    );
    assert_eq!(page["errors"][0]["text"]["text"], "example.org: HTTP 404");
    assert_eq!(page["catalogsLoaded"], true);
    assert!(page.get("updates").is_none(), "newer versions of the recipes here: Build Images");
    let build = get(&c, "recipes", json!({}));
    assert_eq!(build["updates"]["rows"][0]["action"]["label"]["key"], "Update");
    assert!(build["updates"].get("all").is_none());
    assert!(build.get("suggestion").is_none(), "there are recipes already");
    assert!(build["errors"].as_array().unwrap().is_empty(), "the sources' errors are the catalog's");
    let tags = get(&c, "recipes", json!({"filter": {"tag": "gui"}}));
    assert_eq!((tags["count"].clone(), tags["offered"].clone()), (json!(1), json!([])));
}

#[test]
fn recipes_at_the_first_start() {
    let mut c = ctx();
    c.recipes.recipes.clear();
    let page = get(&c, "recipes", json!({}));
    assert_eq!(page["suggestion"]["action"]["method"], "recipes.installSuggested");
    assert_eq!(
        page["empty"]["text"]["key"],
        "No recipes here yet – install some from the catalog (Catalog → Recipes), or put one together in the Recipe Studio."
    );
    c.available = None;
    c.fetching = true;
    let page = get(&c, "recipeCatalog", json!({}));
    assert_eq!(page["empty"]["text"]["key"], "Looking into the recipe sources …");
    assert_eq!((page["catalogsLoaded"].clone(), page["loading"].clone()), (json!(false), json!(true)));
    assert_eq!(action(&page["actions"], "refresh")["busy"], true);
}

// MARK: New VM

#[test]
fn new_vm_defaults_and_validation() {
    let c = ctx();
    let page = get(&c, "newVm", json!({"image": "omaflake.nixos.dev@cedar-mango-lift"}));
    let create = action(&page["actions"], "create");
    assert_eq!(create["enabled"], true);
    assert_eq!(create["then"], "back");
    assert_eq!(create["params"]["name"], "dev", "the next free name");
    // The default profile (plan B142): its CPU cores and RAM, fixed; less than the recipe needs is said
    assert_eq!(
        (create["params"]["settings"]["cpus"].clone(), create["params"]["settings"]["memoryGB"].clone()),
        (json!(2), json!(4))
    );
    assert_eq!(
        page["warnings"][0]["key"].as_str().unwrap().split(' ').take(3).collect::<Vec<_>>(),
        ["Its", "recipe", "needs"]
    );
    let custom =
        get(&c, "newVm", json!({"image": "omaflake.nixos.dev@cedar-mango-lift", "values": {"profile": "", "cpus": 6}}));
    assert_eq!(action(&custom["actions"], "create")["params"]["settings"]["cpus"], 6, "custom values: the form's");
    assert_eq!(create["params"]["settings"]["display"], "gpu");
    assert_eq!(page["subtitle"]["text"], "recipe dev (velvet)");
    assert_eq!(page["blockers"]["items"][0]["title"]["key"], "QEMU (NixOS guests)");
    let fields: Vec<&str> = page["sections"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|s| s["fields"].as_array().unwrap().iter().map(|f| f["id"].as_str().unwrap()))
        .collect();
    assert_eq!(
        fields,
        [
            "name",
            "ephemeral",
            "profile",
            "cpus",
            "memoryGB",
            "diskGB",
            "displays",
            "audio",
            "microphone",
            "clipboard",
            "camera",
            "midi",
            "network",
            "volume",
            "volumeName",
            "sharePath",
            "mountAs",
            "start"
        ]
    );
    // Displays (plan B171): one unless the form says more; the create params carry the form's
    let displays = action(&page["sections"][1]["fields"], "displays");
    assert_eq!(
        (displays["id"].clone(), displays["value"].clone(), displays["max"].clone()),
        (json!("displays"), json!(1), json!(4))
    );
    assert!(create["params"]["settings"].get("displays").is_none());
    let two = get(&c, "newVm", json!({"image": "omaflake.nixos.dev@cedar-mango-lift", "values": {"displays": 2}}));
    assert_eq!(action(&two["actions"], "create")["params"]["settings"]["displays"], 2);
    // Its volume (plan B187): a new one by default when the recipe shares a folder, in share/<name>, named after it
    let share = &page["sections"][2]["fields"][2];
    assert_eq!(share["placeholder"]["text"], "/data/share/dev");
    assert_eq!(create["params"]["volumes"], json!([{"volume": "dev", "create": true}]));
    let none = get(&c, "newVm", json!({"image": "omaflake.nixos.dev@cedar-mango-lift", "values": {"volume": ""}}));
    let none_create = action(&none["actions"], "create");
    assert_eq!(none_create["params"]["volumes"], json!([]));
    assert_eq!(none_create["params"]["settings"]["share"], false);
    let named = get(
        &c,
        "newVm",
        json!({"image": "omaflake.nixos.dev@cedar-mango-lift", "values": {"volumeName": "projects", "mountAs": "My Code", "sharePath": "/x/Work"}}),
    );
    assert_eq!(
        action(&named["actions"], "create")["params"]["volumes"],
        json!([{"volume": "projects", "as": "My Code", "create": true, "path": "/x/Work"}])
    );
    let bad_mount =
        get(&c, "newVm", json!({"image": "omaflake.nixos.dev@cedar-mango-lift", "values": {"mountAs": "a/b"}}));
    assert_eq!(bad_mount["valid"], false);
    // Values the UI sends back: kept, checked
    let page = get(
        &c,
        "newVm",
        json!({"image": "omaflake.nixos.dev@cedar-mango-lift", "values": {"name": "research", "audio": false, "microphone": true, "cpus": 2}}),
    );
    let name = &page["sections"][0]["fields"][0];
    assert_eq!(name["error"]["text"], "“research” is here already");
    assert_eq!(page["valid"], false);
    let create = action(&page["actions"], "create");
    assert_eq!(create["enabled"], false);
    assert_eq!(create["params"]["settings"]["microphone"], false, "no microphone without sound");
    assert_eq!(page["sections"][1]["fields"][0]["id"], "profile");
    assert_eq!(page["sections"][1]["fields"][1]["label"]["text"], "CPU cores: 2");
    assert_eq!(page["sections"][1]["fields"][1]["enabled"], false, "the profile's");
    let bad = get(&c, "newVm", json!({"image": "omaflake.nixos.dev@cedar-mango-lift", "values": {"name": "Bad Name"}}));
    assert!(bad["sections"][0]["fields"][0]["error"]["text"].as_str().unwrap().starts_with("Invalid name"));

    // macOS: no isolated network, the disk as the image; the camera through OBS (plan B169)
    let mac = get(&c, "newVm", json!({"image": "omaflake.macos.dev@stone-lamp", "values": {"network": "isolated"}}));
    let resources = &mac["sections"][1]["fields"];
    let network = action(resources, "network");
    assert_eq!(network["value"], "shared");
    assert_eq!(network["choices"].as_array().unwrap().len(), 2);
    assert_eq!(action(resources, "diskGB")["kind"], "number");
    // Its disk (plan B217): never below the image's, larger as the form says
    let dir = tempfile::tempdir().unwrap();
    let disk = omaflake_vm::mac_vm::MacVmBundle::new(dir.path()).disk();
    std::fs::File::create(&disk).unwrap().set_len(80 << 30).unwrap();
    let mut c80 = ctx();
    c80.images.iter_mut().find(|i| i.name == "omaflake.macos.dev@stone-lamp").unwrap().path =
        dir.path().to_string_lossy().into_owned();
    let small = get(&c80, "newVm", json!({"image": "omaflake.macos.dev@stone-lamp", "values": {"diskGB": 20}}));
    let field = action(&small["sections"][1]["fields"], "diskGB");
    assert_eq!((field["value"].clone(), field["min"].clone()), (json!(80), json!(80)));
    assert_eq!(action(&small["actions"], "create")["params"]["settings"]["diskGB"], 80);
    let large = get(&c80, "newVm", json!({"image": "omaflake.macos.dev@stone-lamp", "values": {"diskGB": 200}}));
    assert_eq!(action(&large["actions"], "create")["params"]["settings"]["diskGB"], 200);
    let camera = action(resources, "camera");
    assert_eq!(camera["kind"], "toggle");
    assert!(camera["help"]["text"].as_str().unwrap().contains("OBS Virtual Camera"));
    let e = build(&c, &PageRef { page: "newVm".into(), params: json!({"image": "nope"}) }).unwrap_err();
    assert_eq!(e.kind, Some(omaflake_core::codes::NOT_FOUND));
}

// MARK: Build

#[test]
fn build_page_follows_the_job() {
    let mut c = ctx();
    let page = get(&c, "build", json!({"recipe": "omaflake.nixos.dev@velvet-tiger-orbit"}));
    assert_eq!(page["state"], "running");
    assert_eq!(ids(&page["actions"]), ["cancel"]);
    assert_eq!(page["progress"]["step"]["text"], "3/5");
    assert_eq!(page["progress"]["title"]["key"], "Copying the image");
    assert_eq!(page["log"]["job"], "j1");
    assert!(page.get("blockers").is_none(), "not while it runs");
    // Queued (macOS): Remove from Queue
    let page = get(&c, "build", json!({"recipe": "omaflake.macos.dev@ocean-maple"}));
    assert_eq!(
        (page["state"].clone(), page["status"]["key"].clone()),
        (json!("queued"), json!("Waiting in the queue"))
    );
    assert_eq!(page["actions"][0]["label"]["key"], "Remove from Queue");
    // Ended: the outcome and Build again – blocked by the Doctor
    c.jobs[0].state = JobState::Failed;
    c.jobs[0].error = Some("nix build failed".into());
    c.jobs[0].hidden_lines = 3;
    let page = get(&c, "build", json!({"recipe": "omaflake.nixos.dev@velvet-tiger-orbit"}));
    assert_eq!(page["outcome"]["title"]["key"], "Build failed");
    assert_eq!(page["outcome"]["detail"]["text"], "nix build failed");
    let build = action(&page["actions"], "build");
    assert_eq!(build["enabled"], false);
    assert_eq!(build["reason"]["text"], "Open the Doctor first: Linux builder answers");
    assert_eq!(
        page["blockers"]["items"][0]["hint"]["key"],
        "The Linux builder VM does not answer – it is started by nix-darwin (launchd: org.nixos.linux-builder)."
    );
    assert!(page["log"]["note"]["text"].as_str().unwrap().starts_with("(3 routine lines"));
    // Finished: New VM from the image
    c.jobs[0].state = JobState::Finished;
    c.jobs[0].result = Some(json!({"image": "omaflake.nixos.dev@cedar-mango-lift", "removed": []}));
    let page = get(&c, "build", json!({"recipe": "omaflake.nixos.dev@velvet-tiger-orbit"}));
    assert_eq!(page["outcome"]["action"]["params"]["params"]["image"], "omaflake.nixos.dev@cedar-mango-lift");
    // A macOS recipe: no password is ever asked – the base's credential has it (plan B139)
    c.recipes.recipes[0].runs_here = true;
    c.jobs.retain(|j| j.id != "j2");
    c.doctor.as_mut().unwrap().build_blockers.macos.clear();
    // The form (plan B166): the credential is chosen – an unknown one falls back to the default, which has a base
    let page = get(&c, "build", json!({"recipe": "lab.macos.base@ocean-maple", "values": {"credential": "c-9"}}));
    let build = action(&page["actions"], "build");
    assert!(build.get("ask").is_none());
    assert_eq!(build["enabled"], true);
    assert_eq!(
        build["params"],
        json!({"recipe": "lab.macos.base@ocean-maple", "credential": "c-1", "look": "omaflake.look.rose-pine-dawn", "locale": "l-1", "window": false})
    );
    let fields: Vec<&str> = page["fields"].as_array().unwrap().iter().map(|f| f["id"].as_str().unwrap()).collect();
    assert_eq!(fields, ["credential", "look", "locale", "window"]);
    assert_eq!(page["fields"][0]["valueParam"], "credential");
    assert_eq!(page["fields"][0]["enabled"], true);
    assert_eq!(page["fields"][0]["choices"][0]["label"]["text"], "Work – alex");
    assert!(page.get("macBase").is_none());
    // Show the build VM: into the build's params
    let page = get(&c, "build", json!({"recipe": "lab.macos.base@ocean-maple", "values": {"window": true}}));
    assert_eq!(action(&page["actions"], "build")["params"]["window"], true);
    // A credential without a base: the build waits, the note offers to create its base
    let mut other = c.clone();
    let mut second = other.credentials[0].clone();
    second.id = "c-2".into();
    second.name = "Home".into();
    other.credentials.push(second);
    let home = get(&other, "build", json!({"recipe": "lab.macos.base@ocean-maple", "values": {"credential": "c-2"}}));
    let home_build = action(&home["actions"], "build");
    assert_eq!(
        (home_build["enabled"].clone(), home_build["reason"]["text"].clone()),
        (json!(false), json!("No macOS base for Home yet"))
    );
    assert_eq!(home["macBase"]["action"]["label"]["text"], "Create Base for Home …");
    assert_eq!(
        home["macBase"]["action"]["params"],
        json!({"page": "macBase", "params": {"values": {"credential": "c-2"}}})
    );
    let page = get(&c, "build", json!({"recipe": "lab.macos.base@ocean-maple"}));
    let build = action(&page["actions"], "build");
    // The installed looks (plan B141), the default preset; no "recipe's own" any more
    let looks: Vec<&str> =
        page["fields"][1]["choices"].as_array().unwrap().iter().map(|c| c["value"].as_str().unwrap()).collect();
    assert_eq!(looks, ["omaflake.look.rose-pine-dawn", "omaflake.look.omaflake"]);
    assert_eq!(build["enabled"], true);
    assert_eq!(page["state"], "idle");
    // A base from before credentials: assign one first – still no password asked
    c.bases[0].credential = None;
    let page = get(&c, "build", json!({"recipe": "lab.macos.base@ocean-maple"}));
    let build = action(&page["actions"], "build");
    assert!(build.get("ask").is_none());
    assert_eq!(build["enabled"], false);
    assert_eq!(
        page["macBase"]["action"]["params"],
        json!({"page": "baseCredential", "params": {"name": "mac-base-26A434"}})
    );
    // No credential at all: nothing is built (the Doctor says so too)
    c.credentials.clear();
    c.bases[0].credential = Some("c-1".into());
    let page = get(&c, "build", json!({"recipe": "omaflake.nixos.dev@velvet-tiger-orbit"}));
    assert_eq!(action(&page["actions"], "build")["enabled"], false);
}

// MARK: Keys

/// The keys page (plan B147): by module, the desktop's first; a mode with the way there and where each key leads
#[test]
fn keys_page_by_module_and_mode() {
    let mut c = ctx();
    c.language = Some("de".into());
    c.host = omaflake_core::views::HostOs::Macos;
    let page = get(&c, "keys", json!({"recipe": "omaflake.nixos.dev@velvet-tiger-orbit"}));
    assert_eq!(page["title"]["key"], "Keys of %@");
    let modules: Vec<&str> =
        page["modules"].as_array().unwrap().iter().map(|m| m["reference"].as_str().unwrap()).collect();
    assert_eq!(modules, ["omaflake/hyprland", "omaflake/zellij"], "the desktop's first; WezTerm has no keys");
    let hyprland = &page["modules"][0]["groups"][0];
    assert_eq!(hyprland["title"]["key"], "Anywhere on the desktop");
    let terminal = hyprland["rows"].as_array().unwrap().iter().find(|r| r["action"] == "terminal").unwrap();
    assert_eq!(terminal["caps"][0], json!([["Cmd", "Enter"]]), "Super is Cmd on a Mac");
    let groups = page["modules"][1]["groups"].as_array().unwrap();
    let titles: Vec<&str> = groups.iter().map(|g| g["title"]["text"].as_str().unwrap()).collect();
    assert_eq!(titles, ["Gesperrt", "Unlocked", "Pane"], "the start mode first, then as they are reached");
    assert_eq!(groups[0]["start"], true);
    // Pane: Ctrl+g › p
    let way: Vec<&Value> = groups[2]["way"].as_array().unwrap().iter().map(|s| &s["caps"]).collect();
    assert_eq!(way, [&json!([["Ctrl", "g"]]), &json!([["p"]])]);
    assert_eq!(groups[2]["way"][1]["mode"]["text"], "Pane");
    let rows = groups[2]["rows"].as_array().unwrap();
    let new_pane = rows.iter().find(|r| r["action"] == "new-pane").unwrap();
    assert_eq!(new_pane["title"]["text"], "Neuer Bereich");
    assert_eq!(
        (new_pane["after"]["key"].clone(), new_pane["after"]["args"][0]["text"].clone()),
        (json!("then %@"), json!("Gesperrt"))
    );
    assert_eq!((new_pane["backToStart"].clone(), new_pane["switches"].clone()), (json!(true), json!(false)));
    assert_eq!((new_pane["does"].clone(), new_pane["from"].clone()), (json!("NewPane"), json!("omaflake/default")));
    let focus = rows.iter().find(|r| r["action"] == "focus-left").unwrap();
    assert_eq!(focus["caps"], json!([[["h"]], [["←"]]]));
    assert!(focus.get("after").is_none(), "it stays in the mode");
    // Quit works in two modes: listed in both
    assert!(groups[1]["rows"].as_array().unwrap().iter().any(|r| r["action"] == "quit"));
    assert!(rows.iter().any(|r| r["action"] == "quit"));
    // An image or a VM: through its recipe, with a note
    let vm = get(&c, "keys", json!({"vm": "research"}));
    assert_eq!(vm["subtitle"]["key"], "VM %@");
    assert_eq!(
        vm["notes"][0]["text"]["key"],
        "As its recipe has them now – a module or key binding set updated since the build may differ."
    );
    let gone = get(&c, "keys", json!({"recipe": "nope"}));
    assert_eq!(gone["notes"][0]["tone"], "warning");
    assert!(gone["modules"].as_array().unwrap().is_empty());
}

/// The key binding studio (plan B147): a module of a local folder source with modes, a set to start from; values
/// change a key and the mode after one; what overlaps is said; only differences are saved
#[test]
fn keymap_studio_changes_keys_and_modes() {
    use omaflake_core::models::RecipeSourceKind;
    use omaflake_core::recipe_sources::RecipeSource;
    let (_t, paths) = omaflake_vm::testing::temp_paths();
    let src = tempfile::tempdir().unwrap();
    let module = src.path().join("modules/alice/nixos/mux");
    std::fs::create_dir_all(&module).unwrap();
    std::fs::write(module.join("default.nix"), "{ ... }: { }\n").unwrap();
    std::fs::write(
        module.join("module.toml"),
        r#""$schema" = "https://omaflake.dev/schema/module/v2.json"
version = "1.0.0"
title = "Mux"
[modes.locked]
title = "Locked"
title_de = "Gesperrt"
start = true
[modes.pane]
title = "Pane"
[actions.unlock]
title = "Unlock"
key = "Ctrl+g"
mode = "locked"
after = "pane"
[actions.new]
title = "New pane"
title_de = "Neuer Bereich"
key = "n"
mode = "pane"
does = "NewPane"
after = "locked"
[actions.left]
title = "Focus left"
key = ["h", "Left"]
mode = "pane"
[actions.copy]
title = "Copy"
key = "Ctrl+Shift+c"
own = true
"#,
    )
    .unwrap();
    let set = src.path().join("keymaps/alice/base");
    std::fs::create_dir_all(&set).unwrap();
    std::fs::write(
        set.join("keymap.toml"),
        "\"$schema\" = \"https://omaflake.dev/schema/keymap/v2.json\"\nversion = \"1.0.0\"\ntitle = \"Base\"\n[keys.\"alice/mux\"]\nunlock = \"Ctrl+a\"\n[keys.\"bob/elsewhere\"]\nx = \"Ctrl+x\"\n",
    )
    .unwrap();
    let mut s = omaflake_vm::paths::Settings::load(&paths);
    s.sources =
        Some(vec![RecipeSource::new(RecipeSourceKind::Folder, &src.path().to_string_lossy(), None, None, None)]);
    s.save(&paths).unwrap();
    let mut c = ctx();
    c.paths = paths;
    c.language = Some("de".into());
    c.host = omaflake_core::views::HostOs::Macos;
    // A copy of alice/base: its key, the module's otherwise; the set covers the modules the base names (plan B148)
    let page = get(&c, "keymapStudio", json!({"id": "alice.keymap.base", "values": {"name": "mine"}}));
    assert_eq!(page["title"]["key"], "Copy Key Bindings");
    let chips: Vec<(&str, bool)> = page["modules"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| (c["reference"].as_str().unwrap(), c["on"].as_bool().unwrap()))
        .collect();
    assert!(chips.contains(&("alice/mux", true)), "{chips:?}");
    let card = &page["cards"][0];
    assert_eq!((card["reference"].as_str(), card["open"].as_bool()), (Some("alice/mux"), Some(true)));
    let groups = card["groups"].as_array().unwrap();
    let titles: Vec<&str> = groups.iter().map(|g| g["title"]["text"].as_str().unwrap()).collect();
    assert_eq!(titles, ["In every mode", "Gesperrt", "Pane"]);
    assert_eq!(
        (groups[1]["open"].as_bool(), groups[2]["open"].as_bool()),
        (Some(true), Some(false)),
        "the start mode open"
    );
    assert_eq!(groups[2]["way"], json!([[["Ctrl", "a"]]]), "the way to Pane with the set's key");
    let row = |page: &Value, action: &str| -> Value {
        page["cards"][0]["groups"]
            .as_array()
            .unwrap()
            .iter()
            .flat_map(|g| g["rows"].as_array().unwrap().clone())
            .find(|r| r["action"] == action)
            .unwrap()
    };
    let unlock = row(&page, "unlock");
    assert_eq!((unlock["caps"].clone(), unlock["changed"].clone()), (json!([[["Ctrl", "a"]]]), json!(true)));
    let copy = row(&page, "copy");
    assert_eq!(copy["own"], true);
    assert!(copy.get("edit").is_none(), "the program's own key is not changed");
    let new = row(&page, "new");
    assert_eq!(new["title"]["text"], "Neuer Bereich");
    assert_eq!(new["after"]["args"][0]["text"], "Gesperrt");
    assert_eq!(new["edit"]["params"]["value"], "alice/mux:new");
    // The key editor: the keys as caps, the modifiers and keys to put one together, where it leads
    let editing = json!({"id": "alice.keymap.base", "values": {"name": "mine", "edit": "alice/mux:new"}});
    let ed = get(&c, "keymapStudio", editing)["editor"].clone();
    assert_eq!(ed["keys"], json!(["n"]));
    assert_eq!(ed["modifiers"][3], json!({"value": "Super", "label": "Cmd"}), "the Mac's name for Super");
    assert_eq!(ed["keyGroups"][0]["keys"][0]["value"], "a");
    assert_eq!(ed["after"]["value"], "locked");
    assert_eq!(ed["after"]["choices"][0]["label"]["key"], "stays in %@", "staying first");
    assert_eq!(ed["after"]["choices"][1]["label"]["key"], "back to %@", "then the start mode");
    assert_eq!(ed["apply"]["params"]["value"], json!(["n"]));
    // A draft: Alt+n staying in pane mode – Apply takes it, closing the editor
    let values = json!({"name": "mine", "edit": "alice/mux:new", "draft": ["Alt+n"], "draftAfter": "pane"});
    let page = get(&c, "keymapStudio", json!({"id": "alice.keymap.base", "values": values}));
    let ed = &page["editor"];
    assert_eq!(ed["caps"], json!([[["Opt", "n"]]]));
    let apply = &ed["apply"]["params"];
    assert_eq!((apply["valueParam"].as_str(), &apply["value"]), (Some("key:alice/mux:new"), &json!(["Alt+n"])));
    let also: Vec<(&str, &Value)> =
        apply["also"].as_array().unwrap().iter().map(|a| (a["valueParam"].as_str().unwrap(), &a["value"])).collect();
    assert_eq!(also[0], ("after:alice/mux:new", &json!("pane")));
    assert!(also.contains(&("edit", &Value::Null)) && also.contains(&("draft", &Value::Null)));
    assert_eq!(ed["default"]["params"]["value"], json!(["n"]), "back to the module's own");
    // Values: new stays in pane mode, left gets n too – they overlap
    let values = json!({"name": "mine", "after:alice/mux:new": "pane", "key:alice/mux:left": ["n", "Left"]});
    let page = get(&c, "keymapStudio", json!({"id": "alice.keymap.base", "values": values}));
    let left = row(&page, "left");
    assert_eq!(left["conflict"]["key"], "Overlaps %@");
    assert_eq!(page["cards"][0]["conflicts"], 2);
    assert_eq!(page["hints"][0]["text"]["key"], "Keys overlap: %@ and %@");
    assert_eq!(left["reset"]["params"]["also"][0]["valueParam"], "after:alice/mux:left");
    let save = action(&page["actions"], "save");
    // A module not here (another platform's, or not installed) keeps what the base set gives it (B154)
    assert_eq!(
        save["params"]["keys"],
        json!({"alice/mux": {"unlock": "Ctrl+a", "new": {"after": "pane"}, "left": ["n", "Left"]},
            "bob/elsewhere": {"x": "Ctrl+x"}})
    );
    // Staying in its mode is no change for an action without `after`; the last key taken out leaves none to apply
    let values = json!({"name": "mine", "after:alice/mux:left": "pane"});
    let page = get(&c, "keymapStudio", json!({"id": "alice.keymap.base", "values": values}));
    assert_eq!(row(&page, "left")["changed"], false);
    assert!(action(&page["actions"], "save")["params"]["keys"]["alice/mux"].get("left").is_none());
    let values = json!({"name": "mine", "edit": "alice/mux:left", "draft": []});
    let ed = get(&c, "keymapStudio", json!({"id": "alice.keymap.base", "values": values}))["editor"].clone();
    assert_eq!((ed["keys"].clone(), ed["apply"]["enabled"].clone()), (json!([]), json!(false)));
    // A key that is "/" itself, typed
    let values = json!({"name": "mine", "edit": "alice/mux:left", "draftText": "Ctrl+/ / Left"});
    let ed = get(&c, "keymapStudio", json!({"id": "alice.keymap.base", "values": values}))["editor"].clone();
    assert_eq!(ed["keys"], json!(["Ctrl+/", "Left"]));
    assert_eq!(save["params"]["name"], "mine");
    assert!(save["params"].get("previous").is_none(), "a copy");
    // A module taken out of the set: its changes are not saved
    let values = json!({"name": "mine", "modules": [], "key:alice/mux:left": ["n"]});
    let page = get(&c, "keymapStudio", json!({"id": "alice.keymap.base", "values": values}));
    assert_eq!(action(&page["actions"], "save")["params"]["keys"], json!({"bob/elsewhere": {"x": "Ctrl+x"}}));
    assert!(page["cards"].as_array().unwrap().is_empty());
    // Typed keys (a terminal's editor): one that is not a key is said there, Apply waits
    let values = json!({"name": "mine", "edit": "alice/mux:left", "draftText": "Hyper+x"});
    let ed = get(&c, "keymapStudio", json!({"values": values}))["editor"].clone();
    assert!(ed["text"]["error"].is_object());
    assert_eq!(ed["apply"]["enabled"], false);
}

// MARK: Doctor

#[test]
fn doctor_items_hints_and_actions() {
    let c = ctx();
    let page = get(&c, "doctor", json!({}));
    let sections: Vec<&str> = page["sections"].as_array().unwrap().iter().map(|s| s["id"].as_str().unwrap()).collect();
    assert_eq!(sections, ["requirements", "nixos", "macos"]);
    assert_eq!(page["issues"], 3);
    let req = &page["sections"][0]["items"];
    let nix = &req[0];
    assert_eq!(nix["status"], "ok");
    assert_eq!(ids(&nix["actions"]), ["install", "setPath"]);
    assert_eq!(action(&nix["actions"], "install")["method"], "ui.terminal");
    assert_eq!(nix["expanded"], false);
    let qemu = &req[1];
    assert_eq!(qemu["hint"]["key"], "Needed for NixOS guests: install omaflake's QEMU, or enter a path.");
    assert!(qemu.get("detail").is_none(), "a missing item says it all in its hint");
    assert_eq!((qemu["expandable"].clone(), qemu["expanded"].clone()), (json!(true), json!(true)));
    let set = action(&qemu["actions"], "setPath");
    assert_eq!((set["params"].clone(), set["ask"][0]["kind"].clone()), (json!({"item": "qemu"}), json!("file")));
    let mac = &page["sections"][2]["items"];
    assert_eq!(mac[0]["item"], "ipsw");
    assert_eq!(mac[0]["busy"], true, "j4 downloads");
    assert_eq!(mac[0]["download"]["text"]["text"], "1.0 GB / 18.0 GB");
    assert_eq!(action(&mac[0]["actions"], "pause")["params"], json!({"id": "j4"}));
    assert!(mac[1]["hint"]["text"].as_str().unwrap().starts_with("The base's user alex differs from macUser sam"));
    assert_eq!(mac[2]["detail"]["key"], "%@ free, about %@ needed");
    assert_eq!(page["update"]["text"]["key"], "Up to date – checked %@");
    assert_eq!(ids(&page["update"]["actions"]), ["checkNow"]);
    // QEMU is missing: "Set Up for NixOS" comes first (plan B160)
    assert_eq!(ids(&page["actions"]), ["setup", "check"]);
    let setup = action(&page["actions"], "setup");
    assert_eq!((setup["method"].clone(), setup["primary"].clone()), (json!("setup.nixos"), json!(true)));
    assert!(setup["confirm"].is_object());
}

/// Nix installed, its volume not at /nix (a restart without /etc/fstab): Mount …, never Install …
#[test]
fn doctor_offers_to_mount_the_nix_store() {
    use omaflake_core::models::{PrerequisiteItem as I, PrerequisiteStatus as S};
    use omaflake_vm::prerequisites::Prerequisites;
    let mut c = ctx();
    let mut nix = fx::prerequisite(I::Nix, S::Missing);
    nix.detail = format!("{} (mounted at /Volumes/Nix Store)", Prerequisites::NIX_NOT_MOUNTED);
    nix.install = Some("sudo sh -c '…'".into());
    c.doctor.as_mut().unwrap().prerequisites[0] = nix;
    let page = get(&c, "doctor", json!({}));
    let item = &page["sections"][0]["items"][0];
    assert_eq!(item["item"], "nix");
    let ids = ids(&item["actions"]);
    assert!(ids.contains(&"mountNix".to_string()) && !ids.contains(&"installNix".to_string()), "{ids:?}");
    let mount = action(&item["actions"], "mountNix");
    assert_eq!(mount["method"], "builder.mountNix");
    assert_eq!(mount["confirm"]["title"]["key"], "Mount the Nix Store?");
    assert!(
        item["hint"]["key"].as_str().unwrap().starts_with("Nix is installed, but its volume is not mounted at /nix")
    );
}

/// Apple offers a newer macOS than the IPSW here; a download that failed at once says why at the row (plan B146)
#[test]
fn doctor_newer_ipsw_and_a_failed_download() {
    use omaflake_core::models::{PrerequisiteItem as I, PrerequisiteStatus as S};
    use omaflake_vm::prerequisites::Prerequisites;
    let mut c = ctx();
    let mut ipsw = fx::prerequisite(I::Ipsw, S::Limited);
    ipsw.hint = Prerequisites::IPSW_NEWER.into();
    c.doctor.as_mut().unwrap().macos_preflight[0] = ipsw;
    c.jobs.retain(|j| j.id != "j4");
    let page = get(&c, "doctor", json!({}));
    let row = &page["sections"][2]["items"][0];
    assert!(row["hint"]["key"].as_str().unwrap().starts_with("A newer macOS is available from Apple."));
    assert_eq!(action(&row["actions"], "download")["label"]["key"], "Download");
    let j5 = c.jobs.iter_mut().find(|j| j.id == "j5").unwrap();
    j5.state = JobState::Failed;
    j5.error = Some("Not enough space for the download: 20.0 GB free, about 28.6 GB needed".into());
    let page = get(&c, "doctor", json!({}));
    let row = &page["sections"][2]["items"][0];
    assert_eq!(row["hint"]["key"], "Download failed: %@");
    assert_eq!(row["expanded"], true);
}

#[test]
fn doctor_linux_builder_tasks() {
    use omaflake_core::models::{PrerequisiteItem as I, PrerequisiteStatus as S};
    let mut c = ctx();
    let builder = fx::prerequisite(I::LinuxBuilder, S::Ok);
    c.doctor.as_mut().unwrap().prerequisites.push(builder);
    let page = get(&c, "doctor", json!({}));
    let item = page["sections"][0]["items"].as_array().unwrap().iter().find(|i| i["item"] == "linuxBuilder").unwrap();
    // j13 (apply) runs: the tasks wait, the row says which runs
    assert_eq!(item["busy"], true);
    assert_eq!(item["task"]["text"], "BuilderApply");
    assert_eq!(ids(&item["actions"]), ["cleanUp", "apply", "guide"]);
    assert_eq!(action(&item["actions"], "apply")["enabled"], false);
    c.jobs.retain(|j| j.id != "j13");
    let page = get(&c, "doctor", json!({}));
    let item = page["sections"][0]["items"].as_array().unwrap().iter().find(|i| i["item"] == "linuxBuilder").unwrap();
    let apply = action(&item["actions"], "apply");
    // This Mac's nix-darwin system is not omaflake's: applying replaces it
    assert_eq!(apply["params"], json!({"force": true}));
    assert_eq!(apply["confirm"]["button"]["key"], "Replace and Apply");
}

/// A Linux host's Doctor (plan B124): no macOS section, its own host and QEMU texts, KVM with the fix, Nix installed
/// from a terminal (no administrator dialog)
#[test]
fn doctor_on_a_linux_host() {
    use omaflake_core::models::{PrerequisiteItem as I, PrerequisiteStatus as S};
    use omaflake_vm::prerequisites::Prerequisites;
    let mut c = ctx();
    c.host = HostOs::Linux;
    let dto = |p: &omaflake_vm::prerequisites::Prerequisite| {
        let mut d = crate::model::prerequisite_dto(p);
        d.title = crate::model::requirement_title_on(p.item, HostOs::Linux).into();
        d
    };
    let report = c.doctor.as_mut().unwrap();
    report.prerequisites = vec![
        dto(&Prerequisites::linux_host_item("6.12.1", "x86_64")),
        dto(&Prerequisites::kvm_item(omaflake_vm::qemu_host::KvmState::NoAccess, false)),
        fx::prerequisite(I::Nix, S::Missing),
        fx::prerequisite(I::Qemu, S::Limited),
    ];
    report.prerequisites[2].install = Some(Prerequisites::INSTALL_NIX_LINUX.into());
    let page = get(&c, "doctor", json!({}));
    let sections: Vec<&str> = page["sections"].as_array().unwrap().iter().map(|s| s["id"].as_str().unwrap()).collect();
    assert_eq!(sections, ["requirements", "nixos"]);
    let item = |id: &str| page["sections"][0]["items"].as_array().unwrap().iter().find(|i| i["item"] == id).unwrap();
    assert_eq!(item("host")["title"]["key"], "Linux with x86_64 or aarch64");
    assert_eq!(item("host")["status"], "ok");
    let kvm = item("kvm");
    assert_eq!(
        (kvm["status"].as_str(), kvm["title"]["key"].as_str()),
        (Some("limited"), Some("KVM (hardware virtualization)"))
    );
    assert!(kvm["hint"]["key"].as_str().unwrap().starts_with("Add yourself to the group kvm, then log in again."));
    let fix = action(&kvm["actions"], "install");
    assert_eq!(fix["method"], "ui.terminal");
    assert_eq!(fix["params"]["line"], Prerequisites::INSTALL_KVM_GROUP);
    // Nix: the installer in a terminal, not the Mac's administrator dialog
    assert_eq!(action(&item("nix")["actions"], "install")["method"], "ui.terminal");
    assert!(item("qemu")["hint"]["key"].as_str().unwrap().contains("nixpkgs#qemu"));
    let set_path = action(&item("qemu")["actions"], "setPath");
    assert_eq!(set_path["ask"][0]["prompt"]["key"], "The qemu-system-* binary");
}

#[test]
fn doctor_omaf_command() {
    use omaflake_core::models::PrerequisiteStatus as S;
    let cli_item = |c: &Ctx| {
        let page = get(c, "doctor", json!({}));
        page["sections"][0]["items"].as_array().unwrap().iter().find(|i| i["item"] == "cli").unwrap().clone()
    };
    let mut c = ctx();
    // missing: Install … with what it creates and the administrator; optional, so no issue
    let item = cli_item(&c);
    assert_eq!(item["status"], "missing");
    assert_eq!(ids(&item["actions"]), ["installCli"]);
    let install = action(&item["actions"], "installCli");
    assert_eq!(install["method"], "doctor.installCli");
    assert_eq!(install["confirm"]["text"]["args"][0], "/usr/local/bin/omaf");
    assert!(install["confirm"]["text"]["key"].as_str().unwrap().ends_with("macOS asks for an administrator."));
    assert_eq!(get(&c, "doctor", json!({}))["issues"], 3);
    // a file that is not omaflake's is in the way: Install is disabled and the hint says so
    c.doctor.as_mut().unwrap().cli.as_mut().unwrap().blocked = true;
    let item = cli_item(&c);
    assert_eq!(action(&item["actions"], "installCli")["enabled"], false);
    assert_eq!(item["hint"]["key"], "%@ is there and is not omaflake's – remove or rename it, then install.");
    // installed and found: ok, only Uninstall …
    {
        let d = c.doctor.as_mut().unwrap();
        let cli = d.cli.as_mut().unwrap();
        (cli.blocked, cli.installed) = (false, true);
        d.prerequisites.last_mut().unwrap().status = S::Ok;
    }
    let item = cli_item(&c);
    assert_eq!((item["expandable"].clone(), item["expanded"].clone()), (json!(true), json!(false)));
    assert_eq!(ids(&item["actions"]), ["uninstallCli"]);
    let uninstall = action(&item["actions"], "uninstallCli");
    assert_eq!(
        (uninstall["method"].clone(), uninstall["confirm"]["destructive"].clone()),
        (json!("doctor.uninstallCli"), json!(true))
    );
    // Linux: the link in ~/.local/bin, its folder not on the PATH
    {
        let d = c.doctor.as_mut().unwrap();
        let cli = d.cli.as_mut().unwrap();
        (cli.link, cli.on_path, cli.admin) = ("/home/u/.local/bin/omaf".into(), false, false);
        d.prerequisites.last_mut().unwrap().status = S::Limited;
    }
    let item = cli_item(&c);
    assert_eq!(
        item["hint"]["text"],
        "Add /home/u/.local/bin to your PATH in your shell's profile (export PATH=\"/home/u/.local/bin:$PATH\")."
    );
    assert_eq!(ids(&item["actions"]), ["installCli", "uninstallCli"]);
    assert!(
        !action(&item["actions"], "installCli")["confirm"]["text"]["key"].as_str().unwrap().contains("administrator")
    );
    // while it runs, both wait
    c.jobs.push(fx::job("j99", JobKind::CliInstall, JobState::Running, None));
    let item = cli_item(&c);
    assert_eq!(item["busy"], true);
    assert_eq!(action(&item["actions"], "uninstallCli")["enabled"], false);
}

#[test]
fn mac_base_page() {
    let c = ctx();
    let page = get(&c, "macBase", json!({}));
    // The guest user comes from a credential – the default one; no password is asked (plan B139)
    assert_eq!(page["fields"][0]["id"], "credential");
    assert_eq!(page["fields"][0]["value"], "c-1");
    assert_eq!(page["base"]["tone"], "warning");
    let create = action(&page["actions"], "create");
    assert!(create.get("ask").is_none());
    assert_eq!(create["enabled"], false, "the IPSW downloads");
    assert_eq!(ids(&page["ipsw"]["actions"]), ["pause"]);
    let mut c = ctx();
    c.jobs.retain(|j| j.id != "j4");
    let page = get(&c, "macBase", json!({"values": {"ipsw": "/x/UniversalMac.ipsw", "credential": "c-1"}}));
    assert_eq!(page["ipsw"]["text"]["text"], "UniversalMac.ipsw");
    assert_eq!(ids(&page["ipsw"]["actions"]), ["useApple", "chooseIpsw"]);
    let create = action(&page["actions"], "create");
    assert_eq!(create["params"], json!({"credential": "c-1", "ipsw": "/x/UniversalMac.ipsw"}));
    assert_eq!(create["enabled"], true);
    // Without a credential: create one first
    let mut none = c.clone();
    none.credentials.clear();
    none.settings.default_credential = None;
    let empty = get(&none, "macBase", json!({}));
    assert_eq!(ids(&empty["actions"]), ["newCredential", "create"]);
    assert_eq!(action(&empty["actions"], "create")["enabled"], false);
    assert_eq!(page["log"]["job"], "j6", "the base's creation is a job like any other");
    assert_eq!(page["log"]["from"], 0);
    // The IPSW is shown once: in its line, set with ui.field on this page
    assert!(page["fields"].as_array().unwrap().iter().all(|f| f["id"] != "ipsw"));
    let choose = action(&page["ipsw"]["actions"], "chooseIpsw");
    assert_eq!(choose["params"], json!({"page": "macBase", "params": {}, "field": "ipsw", "valueParam": "ipsw"}));
    assert_eq!(action(&page["ipsw"]["actions"], "useApple")["params"]["value"], Value::Null);
    let credential = action(&page["fields"], "credential");
    assert_eq!(
        (credential["param"].clone(), credential["valueParam"].clone()),
        (json!("credential"), json!("credential"))
    );
    assert_eq!(create["primary"], true);
    // Every base with Create Again and Remove (plan B166); one before omaflake's own key says so
    let rows = page["bases"].as_array().unwrap();
    assert_eq!(rows.len(), 2);
    assert_eq!(
        (rows[0]["name"].clone(), rows[0]["build"].clone(), rows[0]["version"].clone(), rows[0]["credential"].clone()),
        (json!("mac-base-26A434"), json!("26A434"), json!("27.0.1"), json!("Work"))
    );
    assert_eq!(rows[0]["ownKey"], true);
    assert!(rows[0].get("hint").is_none());
    assert_eq!(ids(&rows[0]["actions"]), ["recreate", "remove"]);
    let again = action(&rows[0]["actions"], "recreate");
    assert_eq!(
        (again["method"].clone(), again["params"].clone()),
        (
            json!("macos.installBase"),
            json!({"credential": "c-1", "replace": "mac-base-26A434", "ipsw": "/x/UniversalMac.ipsw"})
        )
    );
    assert!(again["confirm"].is_object());
    assert_eq!(rows[1]["ownKey"], false);
    assert!(rows[1]["hint"]["text"]["key"].as_str().unwrap().starts_with("Made before omaflake's own SSH key"));
    // An image build uses it: neither Create Again nor Remove now
    assert_eq!(action(&rows[1]["actions"], "remove")["enabled"], false);
    assert_eq!(action(&rows[1]["actions"], "recreate")["enabled"], false);
}

#[test]
fn a_vm_shows_its_cores_and_memory_as_fields() {
    let c = ctx();
    let page = get(&c, "vms", json!({}));
    for row in page["rows"].as_array().unwrap() {
        let fields = row["detail"]["fields"].as_array().unwrap();
        // NixOS VMs: their displays too (plan B171); macOS VMs have one
        if row["vm"]["kind"] == "nixos" {
            assert_eq!(ids(&row["detail"]["fields"]), ["cpus", "memoryGb", "diskGb", "displays"]);
            assert_eq!((fields[3]["min"].clone(), fields[3]["max"].clone()), (json!(1), json!(4)));
        } else {
            assert_eq!(ids(&row["detail"]["fields"]), ["cpus", "memoryGb", "diskGb"]);
        }
        // The disk only grows (plan B164): its smallest value is the disk it has now – a larger one not made yet
        // may go back (plan B205)
        assert_eq!(fields[2]["min"], row["vm"]["diskGBNow"]);
        assert_eq!(fields[2]["max"], json!(omaflake_vm::instance_store::InstanceStore::MAX_DISK_GB));
        let name = row["name"].clone();
        let running = row["vm"]["status"] == "running";
        for f in fields.iter() {
            assert_eq!(f["kind"], "number");
            assert_eq!(f["set"]["method"], "vms.set");
            assert_eq!(f["set"]["params"], json!({"name": name}));
            assert_eq!(f["set"]["param"], f["id"]);
            // The disk also while it runs: it grows at the next start
            let stopped_only = f["id"] != "diskGb";
            assert_eq!(f["enabled"], !(running && stopped_only) && row["vm"]["busy"] == false);
        }
        assert_eq!((fields[0]["min"].clone(), fields[1]["min"].clone()), (json!(1), json!(2)));
        assert_eq!((fields[0]["max"].clone(), fields[1]["max"].clone()), (json!(10), json!(30)));
    }
}

// MARK: Settings

#[test]
fn settings_fields_store_themselves() {
    let c = ctx();
    // The sources are a tab of the catalog (plan B147)
    let sources = get(&c, "sources", json!({}));
    assert_eq!(sources["title"]["key"], "Recipe Sources");
    let rows = &sources["sources"]["rows"];
    assert_eq!(rows[0]["actions"][0]["enabled"], false, "the first source cannot move up");
    assert_eq!(rows[1]["badges"][0]["help"]["key"], "Private – token in the Keychain");
    assert_eq!(
        action(&rows[1]["actions"], "enabled")["params"],
        json!({"id": "url:https://example.org/catalog.json", "enabled": true})
    );
    let page = get(&c, "settings", json!({}));
    assert!(page.get("sources").is_none());
    let dev = action(&page["general"]["fields"], "developerMode");
    assert_eq!(dev["set"], json!({"method": "settings.set", "params": {}, "param": "developerMode"}));
    assert_eq!(dev["value"], true);
    // This Mac: only its keyboard – language, region, time zone and the guests' keyboards are a locale's, the
    // defaults are set in their own places (plan B141)
    let ids: Vec<&str> =
        page["guest"]["fields"].as_array().unwrap().iter().map(|f| f["id"].as_str().unwrap()).collect();
    assert_eq!(ids, ["hostKeyboard"]);
    let keyboard = action(&page["guest"]["fields"], "hostKeyboard");
    assert_eq!(keyboard["set"]["param"], "hostKeyboard");
    assert_eq!(keyboard["choices"][0]["label"]["text"], "As the Mac says – ch");
    // A VM runs: the data folder stays
    let df = &page["dataFolder"];
    assert_eq!(action(&df["actions"], "move")["reason"]["key"], "Stop all VMs before moving the data folder.");
    assert_eq!(action(&df["actions"], "move")["confirm"]["title"]["args"][0], json!({"param": "target"}));
    // The new source's form: private only for GitHub, the token is asked when sent
    assert_eq!(sources["sources"]["addAction"]["enabled"], false);
    let page = get(&c, "sources", json!({"values": {"input": "acme/recipes", "private": true}}));
    let add = &page["sources"]["addAction"];
    assert_eq!(add["params"], json!({"input": "acme/recipes", "private": true}));
    assert_eq!(add["ask"][0]["param"], "token");
    assert_eq!(page["sources"]["add"]["fields"].as_array().unwrap().len(), 2);
    let page = get(&c, "sources", json!({"values": {"input": "https://example.org/c.json", "private": true}}));
    assert_eq!(page["sources"]["addAction"]["params"]["private"], false);
    assert!(settings::looks_like_github("https://github.com/a/b") && !settings::looks_like_github("~/recipes"));
}

// MARK: Home, activity, import

#[test]
fn home_tabs_and_header() {
    let c = ctx();
    let page = get(&c, "home", json!({}));
    assert_eq!(page["actions"][0]["badge"], 3);
    assert_eq!(action(&page["actions"], "quit")["confirm"]["text"]["args"][0], "research");
    assert_eq!(
        page["tabs"][0]["badge"],
        json!({"kind": "count", "count": 1, "tone": "success", "help": {"key": "Running", "text": "Running"}})
    );
    let tab = |id: &str| page["tabs"].as_array().unwrap().iter().find(|t| t["id"] == id).unwrap().clone();
    assert_eq!(tab("images")["badge"]["kind"], "working");
    assert_eq!(tab("recipes")["badge"]["kind"], "dot");
    assert!(tab("activity").get("badge").is_none(), "unseen activity is the UI's");
    assert_eq!(page["firstTab"], "vms");
}

/// The recipe studio's catalog a page at a time (plan B148): five modules, Next and Previous, a page that is gone
#[test]
fn recipe_studio_pages_through_the_catalog() {
    let mut c = ctx();
    let wezterm = c.modules.offered.iter().chain(c.modules.parts.iter()).find(|p| p.reference == "omaflake/wezterm");
    let wezterm = wezterm.cloned().unwrap();
    for i in 0..10 {
        let mut m = wezterm.clone();
        m.reference = format!("zoe/term{i:02}");
        m.id = format!("zoe.module.term{i:02}");
        m.title = format!("Term {i:02}");
        c.modules.offered.push(m);
    }
    let page = |n: Value| get(&c, "recipeStudio", json!({"values": {"page": n}}));
    let first = page(json!(null));
    let cat = &first["catalog"];
    assert_eq!(cat["rows"].as_array().unwrap().len(), 5);
    assert_eq!((cat["pages"]["index"].as_u64(), cat["pages"]["count"].as_u64()), (Some(0), Some(3)));
    assert_eq!(cat["pages"]["text"]["text"], "1–5 of 12");
    assert!(cat["pages"].get("previous").is_none());
    assert_eq!(cat["pages"]["next"]["params"]["value"], 1);
    let last = page(json!(2));
    assert_eq!(last["catalog"]["rows"].as_array().unwrap().len(), 2);
    assert_eq!(last["catalog"]["pages"]["text"]["text"], "11–12 of 12");
    assert!(last["catalog"]["pages"].get("next").is_none());
    assert_eq!(page(json!(9))["catalog"]["pages"]["index"], 2, "a page that is gone is the last one");
    // Another search starts on the first page
    let other = get(&c, "recipeStudio", json!({"values": {"page": 2, "pageSearch": "", "search": "term"}}));
    assert_eq!(other["catalog"]["pages"]["index"], 0);
    // Typing: six suggestions at most
    let typed = get(&c, "recipeStudio", json!({"values": {"search": "term"}}));
    assert_eq!(typed["catalog"]["suggest"].as_array().unwrap().len(), 6);
    // Two authors: each is a chip (plan B144), and it filters
    let chips: Vec<String> = cat["tags"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["label"]["text"].as_str().unwrap_or_default().to_string())
        .collect();
    assert!(chips.contains(&"@zoe".to_string()) && chips.contains(&"@omaflake".to_string()), "{chips:?}");
    let zoe = get(&c, "recipeStudio", json!({"values": {"tags": ["@zoe"]}}));
    assert_eq!(zoe["catalog"]["pages"]["text"]["text"], "1–5 of 10");
}

/// The catalog tabs a page at a time (plan B148): search, chips (tags and capabilities), ten a page across those here
/// and those offered
#[test]
fn catalog_tabs_search_chips_and_pages() {
    let mut c = ctx();
    let wezterm = c.modules.offered.iter().chain(c.modules.parts.iter()).find(|p| p.reference == "omaflake/wezterm");
    let wezterm = wezterm.cloned().unwrap();
    for i in 0..12 {
        let mut m = wezterm.clone();
        m.reference = format!("zoe/term{i:02}");
        m.id = format!("zoe.module.term{i:02}");
        m.title = format!("Term {i:02}");
        m.tags = if i % 2 == 0 { vec!["even".into()] } else { vec![] };
        c.modules.offered.push(m);
    }
    let modules = |filter: Value| get(&c, "modules", json!({"filter": filter}));
    let first = modules(json!({}));
    let b = &first["browse"];
    assert_eq!(first["rows"].as_array().unwrap().len() + first["offered"].as_array().unwrap().len(), 10);
    assert_eq!((b["pages"]["index"].as_u64(), b["pages"]["count"].as_u64()), (Some(0), Some(2)));
    let next = &b["pages"]["next"];
    assert_eq!((next["method"].as_str(), &next["params"]["filter"]["page"]), (Some("ui.filter"), &json!(1)));
    assert_eq!(next["params"]["page"], "modules");
    let even = b["tags"].as_array().unwrap().iter().find(|t| t["id"] == "even").unwrap();
    assert_eq!((even["count"].as_u64(), even["on"].as_bool()), (Some(6), Some(false)));
    assert_eq!(even["action"]["params"]["filter"]["tags"], json!(["even"]));
    // A chip on: six; the search on top of it
    let tagged = modules(json!({"tags": ["even"]}));
    assert_eq!(tagged["offered"].as_array().unwrap().len(), 6);
    assert_eq!(tagged["count"], 6);
    assert!(tagged["browse"]["reset"].is_object());
    let searched = modules(json!({"tags": ["even"], "search": "term 04"}));
    assert_eq!(searched["offered"][0]["name"], "Term 04");
    // Nothing matches: said, with the way back
    let none = modules(json!({"search": "zzz"}));
    assert_eq!(none["empty"]["action"]["id"], "resetFilter");
    // The looks and the recipes of the catalog browse the same way
    assert!(get(&c, "looks", json!({}))["browse"]["pages"].is_object());
}

/// The Nix Store at the Doctor (plan B149): what it holds, and Clean Up (nix-collect-garbage) after a question
#[test]
fn doctor_cleans_up_the_nix_store() {
    let mut c = ctx();
    let mut space = crate::contract::prerequisite(
        omaflake_core::models::PrerequisiteItem::NixSpace,
        omaflake_core::models::PrerequisiteStatus::Ok,
    );
    (space.free_bytes, space.needed_bytes) = (Some(441_000_000_000), Some(30_000_000_000));
    c.doctor.as_mut().unwrap().nixos_preflight.push(space);
    let page = get(&c, "doctor", json!({}));
    let item = page["sections"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|s| s["items"].as_array().unwrap().clone())
        .find(|i| i["item"] == "nixSpace")
        .unwrap();
    assert_eq!(item["detail"]["key"], "%@ free, about %@ needed – the Nix Store holds %@");
    let clean = action(&item["actions"], "cleanUpNix");
    assert_eq!(clean["method"], "nix.cleanUp");
    assert!(clean["confirm"].is_object(), "asks first");
}

/// A builder that refuses the Mac's builds (plan B175): Repair … with a question, red; a running one offers a test build
#[test]
fn doctor_repairs_a_builder_that_refuses_the_builds() {
    use omaflake_core::models::{PrerequisiteItem as I, PrerequisiteStatus as S};
    use omaflake_vm::prerequisites::Prerequisites;
    let find = |page: &Value| {
        page["sections"]
            .as_array()
            .unwrap()
            .iter()
            .flat_map(|s| s["items"].as_array().unwrap().clone())
            .find(|i| i["item"] == "builderRunning")
            .unwrap()
    };
    let mut c = ctx();
    c.host = omaflake_core::views::HostOs::Macos;
    let mut running = crate::contract::prerequisite(I::BuilderRunning, S::Missing);
    running.detail = Prerequisites::BUILDER_REFUSES.into();
    c.doctor.as_mut().unwrap().nixos_preflight = vec![running];
    let item = find(&get(&c, "doctor", json!({})));
    let repair = action(&item["actions"], "repair");
    assert_eq!(repair["method"], "builder.repair");
    assert_eq!(repair["confirm"]["title"]["key"], "Give the Linux builder a new disk?");
    assert!(!ids(&item["actions"]).contains(&"check".to_string()));

    let mut c = ctx();
    c.host = omaflake_core::views::HostOs::Macos;
    c.doctor.as_mut().unwrap().nixos_preflight = vec![crate::contract::prerequisite(I::BuilderRunning, S::Ok)];
    let item = find(&get(&c, "doctor", json!({})));
    assert_eq!(action(&item["actions"], "check")["method"], "builder.check");
}

/// The look studio (plan B150): starts from omaflake's colours without a look here; colours are fields with the colour
/// kind; what was chosen goes into the look Save writes; hard-to-read colours are said
#[test]
fn look_studio_colours_preview_and_contrast() {
    let c = ctx();
    let page = get(&c, "lookStudio", json!({"values": {"name": "dusk"}}));
    assert_eq!(page["title"]["key"], "Look Studio");
    let ids: Vec<&str> = page["sections"].as_array().unwrap().iter().map(|s| s["id"].as_str().unwrap()).collect();
    assert_eq!(ids, ["colors", "terminal", "desktop", "editors", "macos"]);
    let bg = &page["sections"][0]["fields"][0];
    assert_eq!((bg["id"].as_str(), bg["kind"].as_str()), (Some("color.background"), Some("color")));
    assert_eq!(page["sections"][1]["fields"].as_array().unwrap().len(), 16);
    assert!(page["hints"].as_array().unwrap().is_empty(), "omaflake's colours read well");
    // A chosen colour: in the preview and in what Save writes; grey text on grey is said
    let values = json!({"name": "dusk", "color.text": "#555555", "color.background": "#444444", "neovim": "rose-pine:moon",
        "border.1": "#ff00ff", "macos.wallpaper": "black"});
    let page = get(&c, "lookStudio", json!({"values": values}));
    assert_eq!(page["preview"]["text"], "#555555");
    assert_eq!(page["hints"][0]["text"]["key"], "Text is hard to read on the background (contrast %@ – at least 4.5)");
    let look = &action(&page["actions"], "save")["params"]["look"];
    assert_eq!(look["colors"]["background"], "#444444");
    assert_eq!(look["neovim"], json!({"theme": "rose-pine", "variant": "moon"}));
    assert_eq!(look["desktop"]["border"], json!(["#3fd0e0", "#ff00ff"]));
    assert_eq!(look["macos"], json!({"wallpaper": "black"}));
    // The gradient is a switch: off goes back to one colour (and hides the second), on starts from the urgent colour
    let desktop = |page: &Value| page["sections"][2]["fields"].as_array().unwrap().clone();
    let ids = |page: &Value| desktop(page).iter().map(|f| f["id"].as_str().unwrap().to_string()).collect::<Vec<_>>();
    let mut off = values.clone();
    off["border.gradient"] = json!(false);
    let page = get(&c, "lookStudio", json!({"values": off}));
    assert_eq!(action(&page["actions"], "save")["params"]["look"]["desktop"]["border"], json!(["#3fd0e0"]));
    assert!(!ids(&page).contains(&"border.1".to_string()), "{:?}", ids(&page));
    assert_eq!(desktop(&page)[1]["value"], false);
    let one = get(&c, "lookStudio", json!({"values": {"name": "dusk"}}));
    assert_eq!(ids(&one)[..2], ["border.0", "border.gradient"]);
    let on = get(&c, "lookStudio", json!({"values": {"name": "dusk", "border.gradient": true}}));
    let border = &action(&on["actions"], "save")["params"]["look"]["desktop"]["border"];
    assert_eq!(border.as_array().unwrap().len(), 2);
    assert_eq!(ids(&on)[2], "border.1");
    // A colour that is not one: said at the field, Save waits; plain: no colours at all
    let page = get(&c, "lookStudio", json!({"values": {"name": "dusk", "color.accent": "teal"}}));
    assert!(page["sections"][0]["fields"][6]["error"].is_object());
    assert_eq!(action(&page["actions"], "save")["enabled"], false);
    let plain = get(&c, "lookStudio", json!({"values": {"name": "dusk", "plain": true}}));
    assert!(plain["sections"].as_array().unwrap().is_empty() && plain.get("preview").is_none());
    let look = &action(&plain["actions"], "save")["params"]["look"];
    assert!(look.get("colors").is_none() && look["plain"] == true);
}

/// The help switch (plan B148): off by default, the home page's action turns it on; a hint that only explains says so
#[test]
fn help_switch_on_the_home_page() {
    let mut c = ctx();
    let help = &get(&c, "home", json!({}))["help"];
    assert_eq!((help["on"].as_bool(), help["method"].as_str()), (Some(false), Some("settings.set")));
    assert_eq!(help["params"], json!({"help": true}));
    c.settings.help = true;
    let help = &get(&c, "home", json!({}))["help"];
    assert_eq!((help["on"].as_bool(), &help["params"]), (Some(true), &json!({"help": false})));
    let keys = get(&c, "keys", json!({"vm": "research"}));
    assert_eq!(keys["notes"][0]["help"], true, "explains: drawn only with help on");
    let warning =
        omaflake_core::views::common::Hint::new("warning", Text::new("x"), omaflake_core::views::common::Tone::Warning);
    assert!(serde_json::to_value(warning).unwrap().get("help").is_none(), "a warning is never help");
}

#[test]
fn activity_page_and_job_wording() {
    let c = ctx();
    let page = get(&c, "activity", json!({}));
    assert_eq!(page["entries"][0]["notification"]["title"]["key"], "VM ready");
    assert_eq!(action(&page["actions"], "clear")["method"], "activity.clear");
    assert_eq!(page["notifications"], json!(c.settings.notifications));
    for (p, params, title) in [
        ("doctor", json!({}), "Doctor"),
        ("settings", json!({}), "Settings"),
        ("newVm", json!({"image": "omaflake.nixos.dev@cedar-mango-lift"}), "New VM"),
        ("build", json!({"recipe": "omaflake.nixos.dev@velvet-tiger-orbit"}), "Build Image"),
        ("macBase", json!({}), "Create macOS Base"),
    ] {
        assert_eq!(get(&c, p, params)["title"]["key"], title);
    }
    let empty = activity::page(&[], true);
    assert_eq!(empty.head.empty.unwrap().text.key.as_deref(), Some("Nothing happened yet in this session."));
    let jobs = fx::jobs();
    let worded: Vec<Option<String>> = jobs.iter().map(|j| activity::job_ended(j).map(|(_, t, _)| t.text)).collect();
    assert_eq!(worded[2].as_deref(), Some("Image Build ready"), "{worded:?}");
    assert_eq!(worded[4].as_deref(), Some("macOS 27.0.1 downloaded"));
    assert_eq!(worded[7].as_deref(), Some("Export exported to /Volumes/Disk/research.omaflake-vm"));
    assert_eq!(worded[9].as_deref(), Some("Installed omaflake/nixos/minimal"));
    assert_eq!(worded[10].as_deref(), Some("Failed – see /data/logs/j11.log\nit went wrong"));
    assert_eq!(worded[0], None, "running");
    let (_, _, n) = activity::job_ended(&JobDto { state: JobState::Failed, ..jobs[0].clone() }).unwrap();
    assert_eq!(n.unwrap().body.text, "dev – the log is in the Images tab.");
}

#[test]
fn import_step_asks_about_what_is_here() {
    let vm = Inspection {
        kind: PackageKindDto::Vm,
        valid: true,
        reason: None,
        conflict: Some(ConflictDto {
            vm_name: Some("research".into()),
            suggested_name: Some("research-2".into()),
            image: None,
        }),
        network_volume: false,
    };
    let p = omaflake_core::views::import::ImportParams {
        path: "/x/research.omaflake-vm".into(),
        expect: None,
        external: false,
    };
    let page = serde_json::to_value(import::page(&p, vm.clone())).unwrap();
    assert_eq!(page["action"]["confirm"]["input"], json!({"param": "name", "default": "research-2"}));
    assert_eq!(page["action"]["confirm"]["title"]["text"], "“research” is here already");
    let image = Inspection {
        conflict: Some(ConflictDto { vm_name: None, suggested_name: None, image: Some("i".into()) }),
        ..vm.clone()
    };
    let page = serde_json::to_value(import::page(&p, image)).unwrap();
    assert_eq!(page["action"]["params"], json!({"path": "/x/research.omaflake-vm", "replace": true}));
    let plain = serde_json::to_value(import::page(&p, Inspection { conflict: None, ..vm.clone() })).unwrap();
    assert!(plain["action"].get("confirm").is_none());
    let ext = omaflake_core::views::import::ImportParams { external: true, ..p };
    let page =
        serde_json::to_value(import::page(&ext, Inspection { network_volume: true, conflict: None, ..vm.clone() }))
            .unwrap();
    assert_eq!(page["action"]["method"], "vms.useExternal");
    assert_eq!(page["action"]["confirm"]["title"]["key"], "Run the VM over the network?");
    let bad = Inspection {
        valid: false,
        reason: Some(Text::verbatim("Not a VM package (.omaflake-vm)")),
        conflict: None,
        ..vm
    };
    let page = serde_json::to_value(import::page(&ext, bad)).unwrap();
    assert_eq!(page["reason"]["text"], "research.omaflake-vm: Not a VM package (.omaflake-vm)");
    assert!(page.get("action").is_none());
}

// MARK: What the interfaces needed (plan B121)

#[test]
fn primary_actions_and_short_labels() {
    let mut c = ctx();
    let primaries = |actions: &Value| -> Vec<String> {
        actions.as_array().unwrap().iter().filter(|a| a["primary"] == true).map(|a| s(a, "id")).collect()
    };
    fn s(a: &Value, k: &str) -> String {
        a[k].as_str().unwrap().to_string()
    }
    let vms = get(&c, "vms", json!({}));
    assert_eq!(primaries(&vms["rows"][0]["actions"]), ["terminal"], "running: its terminal");
    let images = get(&c, "images", json!({}));
    assert_eq!(images["jobs"][0]["open"]["primary"], true, "a build row opens its page");
    assert_eq!(primaries(&images["rows"][0]["actions"]), ["doctor"], "blocked: the way to the Doctor");
    assert_eq!(primaries(&images["rows"][1]["actions"]), ["newVm"]);
    let recipes = get(&c, "recipes", json!({}));
    assert_eq!(primaries(&get(&c, "recipeCatalog", json!({}))["offered"][0]["actions"]), ["install"]);
    assert_eq!(recipes["updates"]["rows"][0]["action"]["primary"], true);
    let new_vm = get(&c, "newVm", json!({"image": "omaflake.nixos.dev@cedar-mango-lift"}));
    assert_eq!(primaries(&new_vm["actions"]), ["create"]);
    let settings = get(&c, "sources", json!({}));
    assert_eq!(settings["sources"]["addAction"]["primary"], true);
    assert!(settings["sources"]["rows"][0]["actions"].as_array().unwrap().iter().all(|a| a.get("primary").is_none()));
    c.vms[0].status = VmStatus::Stopped;
    c.doctor.as_mut().unwrap().start_blockers.nixos.clear();
    assert_eq!(primaries(&get(&c, "vms", json!({}))["rows"][0]["actions"]), ["startWindow"]);

    let home = get(&c, "home", json!({}));
    let short: Vec<Option<&str>> =
        home["actions"].as_array().unwrap().iter().map(|a| a["shortLabel"]["key"].as_str()).collect();
    assert_eq!(short, [Some("Doctor"), None, Some("Data Folder"), Some("Quit")]);
    // Credentials, locales and profiles are tabs of the workshop now (plan B147), not header buttons
    assert!(home["actions"].as_array().unwrap().iter().all(|a| a["params"]["page"] != "credentials"));
}

#[test]
fn form_fields_name_their_value_and_every_page_has_a_title() {
    let c = ctx();
    let new_vm = get(&c, "newVm", json!({"image": "omaflake.nixos.dev@cedar-mango-lift"}));
    for f in new_vm["sections"].as_array().unwrap().iter().flat_map(|s| s["fields"].as_array().unwrap()) {
        assert_eq!(f["valueParam"], f["id"], "{f}");
    }
    assert_eq!(action(&new_vm["sections"][1]["fields"], "memoryGB")["param"], "settings.memoryGB");
    let mac = get(&c, "newVm", json!({"image": "omaflake.macos.dev@stone-lamp"}));
    assert_eq!(action(&mac["sections"][1]["fields"], "diskGB")["valueParam"], "diskGB", "edited (plan B217)");
    let settings = get(&c, "sources", json!({"values": {"input": "acme/recipes"}}));
    let add: Vec<&str> = settings["sources"]["add"]["fields"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["valueParam"].as_str().unwrap())
        .collect();
    assert_eq!(add, ["input", "private"]);
    assert!(settings["general"]["fields"][0].get("valueParam").is_none(), "stored at once");

    for (p, params, title) in [
        ("home", json!({}), "omaflake"),
        ("vms", json!({}), "Virtual Machines"),
        ("vm", json!({"name": "research"}), "research"),
        ("images", json!({}), "Images"),
        ("image", json!({"name": "omaflake.macos.dev@stone-lamp"}), "omaflake.macos.dev@stone-lamp"),
        ("recipes", json!({}), "Build Images"),
        ("recipeCatalog", json!({}), "Recipes in your sources"),
        ("keymaps", json!({}), "Key Bindings"),
        ("sources", json!({}), "Recipe Sources"),
        ("activity", json!({}), "Activity"),
    ] {
        assert_eq!(get(&c, p, params)["title"]["text"], title);
    }
}

#[test]
fn recipes_say_what_they_show() {
    let mut c = ctx();
    let page = get(&c, "recipeCatalog", json!({}));
    assert!(page.get("offeredTitle").is_none(), "the tab says it: Recipes in your sources");
    assert!(page.get("loadingText").is_none() && page.get("labHint").is_none());
    c.fetching = true;
    c.recipes.lab_hidden = true;
    let page = get(&c, "recipeCatalog", json!({}));
    assert_eq!(page["loadingText"]["key"], "Looking into the recipe sources …");
    assert_eq!(page["labHint"]["text"]["key"], "Lab recipes are hidden – Developer Mode in Settings shows them.");
    assert_eq!(page["labHint"]["action"]["params"], json!({"page": "settings", "params": {}}));
    c.available.as_mut().unwrap().offered.clear();
    assert!(get(&c, "recipes", json!({})).get("offeredTitle").is_none());
}

#[test]
fn guides_and_logs_say_where_they_are() {
    let mut c = ctx();
    let builder = fx::prerequisite(
        omaflake_core::models::PrerequisiteItem::LinuxBuilder,
        omaflake_core::models::PrerequisiteStatus::Ok,
    );
    c.doctor.as_mut().unwrap().prerequisites.push(builder);
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("linux-builder.md"), "# Linux builder").unwrap();
    let guide_of = |c: &Ctx| {
        let page = get(c, "doctor", json!({}));
        let item = page["sections"][0]["items"]
            .as_array()
            .unwrap()
            .iter()
            .find(|i| i["item"] == "linuxBuilder")
            .unwrap()
            .clone();
        action(&item["actions"], "guide").clone()
    };
    let guide = guide_of(&c);
    assert_eq!(guide["method"], "ui.show");
    assert_eq!(guide["params"]["page"], "guide");
    assert_eq!(guide["params"]["params"]["url"], "https://omaflake.dev/linux-builder/");
    assert_eq!(guide["params"]["params"]["title"]["key"], "Linux Builder Guide");
    assert!(guide["params"]["params"].get("path").is_none(), "no app bundle here");
    c.guides = Some(dir.path().to_path_buf());
    let path = dir.path().join("linux-builder.md").to_string_lossy().into_owned();
    assert_eq!(guide_of(&c)["params"]["params"]["path"], path);

    // The licenses of what others made: only where the app or the package has the file
    let has = |c: &Ctx| ids(&get(c, "doctor", json!({}))["actions"]).contains(&"licenses".to_string());
    assert!(!has(&c));
    c.licenses = Some("/x/licenses.txt".into());
    assert!(has(&c));
    let page = get(&c, "doctor", json!({}));
    let licenses = action(&page["actions"], "licenses");
    assert_eq!((&licenses["method"], &licenses["params"]), (&json!("ui.open"), &json!({"path": "/x/licenses.txt"})));

    // The build page names its job and where its log starts
    c.jobs[0].log_lines = 5012;
    let page = get(&c, "build", json!({"recipe": "omaflake.nixos.dev@velvet-tiger-orbit"}));
    assert_eq!((page["log"]["job"].clone(), page["log"]["from"].clone()), (json!("j1"), json!(12)));
}

#[test]
fn linux_hosts_get_their_own_words() {
    let mut c = ctx();
    c.host = HostOs::Linux;
    let home = get(&c, "home", json!({}));
    assert_eq!(action(&home["actions"], "dataFolder")["label"]["key"], "Show Data Folder");
    let new_vm = get(&c, "newVm", json!({"image": "omaflake.nixos.dev@cedar-mango-lift"}));
    assert_eq!(
        action(&new_vm["sections"][2]["fields"], "volume")["help"]["key"],
        "A folder of this computer the VM shares – with other VMs too, if they have it. More in the Volumes tab."
    );
    let doctor = get(&c, "doctor", json!({}));
    assert_eq!(
        doctor["intro"]["key"],
        "omaflake uses what this computer already has. Set up missing parts here or enter their path."
    );
    let settings = get(&c, "settings", json!({}));
    let keyboard = action(&settings["guest"]["fields"], "hostKeyboard");
    assert_eq!(keyboard["choices"][0]["label"]["key"], "As the system says – %@");
    assert_eq!(
        get(&c, "sources", json!({}))["sources"]["rows"][1]["badges"][0]["help"]["key"],
        "Private – token stored (keyring or tokens.json)"
    );
    let images = get(&c, "images", json!({}));
    assert_eq!(action(&images["rows"][0]["actions"], "reveal")["label"]["key"], "Show in File Manager");
    let recipes = get(&c, "recipes", json!({"filter": {"otherSystems": true}}));
    assert_eq!(recipes["rows"][1]["actions"][1]["reason"]["key"], "Not for this computer – it is built for %@");
    // Every text that names the Mac, Finder or the Keychain has its other variant
    for page in [home, new_vm, doctor, settings, images, recipes] {
        let text = page.to_string();
        for word in ["Finder", "Keychain", "this Mac", "your Mac", "a Mac folder", "Like this Mac"] {
            assert!(!text.contains(word), "{word} in {text}");
        }
    }
}

#[test]
fn inspection_reasons_are_texts() {
    let bad = Inspection {
        kind: PackageKindDto::Image,
        valid: false,
        reason: Some(Text::verbatim("Not an image package (.omaflake-image)")),
        conflict: None,
        network_volume: false,
    };
    let v = serde_json::to_value(&bad).unwrap();
    assert_eq!(v["reason"], json!({"text": "Not an image package (.omaflake-image)"}));
    let p = omaflake_core::views::import::ImportParams {
        path: "/x/a.omaflake-image".into(),
        expect: None,
        external: false,
    };
    let page = serde_json::to_value(import::page(&p, bad)).unwrap();
    assert_eq!(page["reason"]["args"][1], json!({"text": "Not an image package (.omaflake-image)"}));
    assert_eq!(page["title"]["key"], "Import");
}

#[test]
fn every_page_reads_back_as_its_type() {
    // What the server sends, a Rust UI decodes with the same types
    let c = ctx();
    fn back<T: serde::de::DeserializeOwned + Serialize>(v: &Value) {
        let t: T = serde_json::from_value(v.clone()).unwrap();
        assert_eq!(&serde_json::to_value(t).unwrap(), v);
    }
    back::<omaflake_core::views::home::HomePage>(&get(&c, "home", json!({})));
    back::<omaflake_core::views::vms::VmsPage>(&get(&c, "vms", json!({})));
    back::<omaflake_core::views::images::ImagesPage>(&get(&c, "images", json!({})));
    back::<omaflake_core::views::recipes::RecipesPage>(&get(&c, "recipes", json!({})));
    back::<omaflake_core::views::new_vm::NewVmPage>(&get(
        &c,
        "newVm",
        json!({"image": "omaflake.nixos.dev@cedar-mango-lift"}),
    ));
    back::<omaflake_core::views::build::BuildPage>(&get(
        &c,
        "build",
        json!({"recipe": "omaflake.nixos.dev@velvet-tiger-orbit"}),
    ));
    back::<omaflake_core::views::doctor::DoctorPage>(&get(&c, "doctor", json!({})));
    back::<omaflake_core::views::doctor::MacBasePage>(&get(&c, "macBase", json!({})));
    back::<omaflake_core::views::settings::SettingsPage>(&get(&c, "settings", json!({})));
    back::<omaflake_core::views::activity::ActivityPage>(&get(&c, "activity", json!({})));
    back::<omaflake_core::views::vms::VmPage>(&get(&c, "vm", json!({"name": "research"})));
    back::<omaflake_core::views::images::ImagePage>(&get(
        &c,
        "image",
        json!({"name": "omaflake.macos.dev@stone-lamp"}),
    ));
    let e = build(&c, &PageRef { page: "nope".into(), params: json!({}) }).unwrap_err();
    assert_eq!(e.code, omaflake_core::protocol::INVALID_PARAMS);
}

// MARK: Through the server

mod server {
    use super::*;
    use crate::Server;
    use crate::events::tests::recorder;
    use crate::server::lock;
    use omaflake_vm::testing::temp_paths;

    #[test]
    fn views_get_subscribe_and_activity() {
        let (_dir, paths) = temp_paths();
        let (sink, got) = recorder();
        let server = Server::for_tests(paths, sink);
        server.call("initialize", json!({"apiVersion": 1})).unwrap();
        let vms = server.call("views.get", json!({"page": "vms"})).unwrap();
        assert_eq!(vms["empty"]["text"]["key"], "No VMs yet – create one from an image.");
        let home = server.call("views.get", json!({"page": "home", "params": {}})).unwrap();
        assert_eq!(home["firstTab"], "recipes");
        let e = server.call("views.get", json!({"page": "nope"})).unwrap_err();
        assert_eq!(e.code, omaflake_core::protocol::INVALID_PARAMS);
        let e = server.call("views.get", json!({"page": "vm", "params": {"name": "x"}})).unwrap_err();
        assert_eq!(e.kind, Some(omaflake_core::codes::NOT_FOUND));

        // Once the catalogs were looked into, the pages use them (this deadlocked: the catalogs' lock taken twice)
        lock(&server.inner.catalogs).fetched = true;
        let recipes = server.call("views.get", json!({"page": "recipes"})).unwrap();
        assert_eq!(recipes["catalogsLoaded"], true);

        // A refused action lands in the activity list, worded for every UI
        assert!(server.call("vms.remove", json!({"name": "ghost"})).is_err());
        let activity = server.call("views.get", json!({"page": "activity"})).unwrap();
        assert!(activity["entries"][0]["text"]["text"].as_str().unwrap().starts_with("ghost: "), "{activity}");
        assert_eq!(activity["entries"][0]["level"], "error");

        // Subscribed pages come at once and again when they change
        server
            .call(
                "views.subscribe",
                json!({"pages": [{"page": "activity"}, {"page": "vms", "params": {"filter": {"status": true}}}]}),
            )
            .unwrap();
        let wait = |n: usize| {
            for _ in 0..50 {
                if got.lock().unwrap().iter().filter(|(m, _)| m == "view.changed").count() >= n {
                    return;
                }
                std::thread::sleep(std::time::Duration::from_millis(100));
            }
            panic!("no view.changed: {:?}", got.lock().unwrap());
        };
        wait(2);
        server.call("activity.clear", json!({})).unwrap();
        wait(3);
        let sent = got.lock().unwrap().clone();
        let last = sent.iter().rev().find(|(m, _)| m == "view.changed").unwrap();
        assert_eq!(last.1["page"], "activity");
        assert_eq!(last.1["model"]["entries"], json!([]));
        let vms = sent.iter().find(|(m, p)| m == "view.changed" && p["page"] == "vms").unwrap();
        assert_eq!(vms.1["params"], json!({"filter": {"status": true}}));

        // Subscribing again: a page that stays (same params) is not sent again, a new one comes at once
        let count =
            |page: &str| got.lock().unwrap().iter().filter(|(m, p)| m == "view.changed" && p["page"] == page).count();
        let activity_before = count("activity");
        server.call("views.subscribe", json!({"pages": [{"page": "activity"}, {"page": "home"}]})).unwrap();
        for _ in 0..50 {
            if count("home") > 0 {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        assert_eq!(count("home"), 1);
        assert_eq!(count("activity"), activity_before);
        server.call("views.subscribe", json!({"pages": []})).unwrap();
        server.close(std::time::Duration::from_secs(5));
    }
}

// MARK: Credentials and bases (plan B137)

#[test]
fn credentials_are_rows_and_a_used_one_keeps_its_values() {
    let c = ctx();
    let page = get(&c, "credentials", json!({}));
    let work = &page["rows"][0];
    // A row as the other lists: lamp (in use), name, subtitle, the quick action; the rest when opened
    assert_eq!(work["lamp"]["state"], "on");
    assert_eq!(work["subtitle"]["text"], "alex · 1 image · 2 macOS bases");
    assert_eq!(work["usedBy"], json!(["omaflake.nixos.dev@cedar-mango-lift", "mac-base-26A434", "mac-base-25F71"]));
    assert_eq!(ids(&work["actions"]), ["copyPassword"]);
    assert_eq!(work["actions"][0]["enabled"], true);
    assert_eq!(ids(&work["detail"]["actions"]), ["edit", "password", "default", "remove"]);
    let remove = action(&work["detail"]["actions"], "remove");
    assert_eq!(remove["enabled"], false);
    assert_eq!(remove["reason"]["key"], "A macOS base was created from it – remove the base first");
    // A base's account keeps its password
    let password = action(&work["detail"]["actions"], "password");
    assert_eq!(password["enabled"], false);
    let edit = action(&work["detail"]["actions"], "edit");
    assert_eq!(edit["method"], "ui.show");
    assert_eq!(edit["params"], json!({"page": "credential", "params": {"id": "c-1"}}));
    // Its form: images use it – only the name can change, the other fields say why
    let form = get(&c, "credential", json!({"id": "c-1"}));
    assert!(form["locked"]["key"].as_str().unwrap().starts_with("Images or a macOS base use it"));
    let fields = form["fields"].as_array().unwrap();
    assert_eq!(fields[0]["enabled"], true);
    for f in &fields[1..] {
        assert_eq!(f["enabled"], false, "{}", f["id"]);
        assert_eq!(f["reason"]["key"], "In use – only the name can change");
    }
    let save = action(&form["actions"], "save");
    assert_eq!(save["params"], json!({"id": "c-1", "name": "Work"}));
    // A new one: every field, the password asked twice when it is created; a taken name is refused
    let form = get(&c, "credential", json!({"values": {"name": "work", "user": "Alex!"}}));
    let create = action(&form["actions"], "create");
    assert_eq!(create["enabled"], false);
    assert_eq!(form["fields"][0]["error"]["key"], "There is a credential \"%@\" already");
    assert_eq!(
        form["fields"][1]["error"]["key"],
        "Invalid user name \"%@\": a–z, 0–9, \"_\" and \"-\", not starting with \"-\", not only digits"
    );
    let form = get(&c, "credential", json!({"values": {"name": "Private", "user": "al", "email": "a@example.org"}}));
    let create = action(&form["actions"], "create");
    assert_eq!(create["enabled"], true);
    assert_eq!(create["params"]["email"], "a@example.org");
    assert_eq!(
        (create["ask"][0]["kind"].clone(), create["ask"][0]["repeat"].clone()),
        (json!("password"), json!(true))
    );
    assert_eq!(create["then"], "back");
    // Only the first credential starts from this computer's user; later ones from nothing (plan B139)
    assert_eq!(get(&c, "credential", json!({}))["fields"][1]["value"], "");
    let mut first = c.clone();
    first.credentials.clear();
    let form = get(&first, "credential", json!({}));
    assert_eq!(
        (form["fields"][1]["value"].clone(), form["fields"][2]["value"].clone()),
        (json!("alex"), json!("Alex Example"))
    );
}

#[test]
fn macos_bases_are_a_section_of_the_images_on_a_mac() {
    let mut c = ctx();
    let page = get(&c, "images", json!({}));
    let bases = &page["bases"];
    assert_eq!(bases["title"]["key"], "macOS Bases");
    let row = &bases["rows"][0];
    assert_eq!(row["name"], "mac-base-26A434");
    assert_eq!(row["badges"][0]["id"], "newest");
    assert!(row["subtitle"]["text"].as_str().unwrap().starts_with("macOS 26A434 · Work (alex)"));
    assert!(row["actions"].as_array().unwrap().iter().all(|a| a["id"] != "assign"));
    let remove = action(&row["actions"], "remove");
    assert_eq!((remove["enabled"].clone(), remove["method"].clone()), (json!(true), json!("macos.removeBase")));
    // An image build uses the older base (plan B166): it stays
    assert_eq!(action(&bases["rows"][1]["actions"], "remove")["enabled"], false);
    c.jobs.clear();
    // A base from before credentials: a warning and the way to assign one – the form takes the one with its user
    c.bases[0].credential = None;
    c.bases[0].credential_name = None;
    let page = get(&c, "images", json!({}));
    let row = &page["bases"]["rows"][0];
    assert!(row["badges"].as_array().unwrap().iter().any(|b| b["id"] == "no-credential"));
    let assign = action(&row["actions"], "assign");
    assert_eq!(assign["params"], json!({"page": "baseCredential", "params": {"name": "mac-base-26A434"}}));
    let form = get(&c, "baseCredential", json!({"name": "mac-base-26A434"}));
    assert_eq!(form["fields"][0]["value"], "c-1");
    let save = action(&form["actions"], "save");
    assert_eq!(save["params"], json!({"name": "mac-base-26A434", "credential": "c-1"}));
    assert_eq!((save["enabled"].clone(), save["then"].clone()), (json!(true), json!("back")));
    let mut other = c.clone();
    other.credentials[0].user = Some("sam".into());
    let form = get(&other, "baseCredential", json!({"name": "mac-base-26A434"}));
    assert_eq!(form["fields"][0]["error"]["key"], "The base's user is %@ – this credential has %@");
    assert_eq!(action(&form["actions"], "save")["enabled"], false);
    // None: the way to create one; Linux: no section
    c.bases.clear();
    assert_eq!(get(&c, "images", json!({}))["bases"]["empty"]["action"]["id"], "macBase");
    c.host = HostOs::Linux;
    assert!(get(&c, "images", json!({})).get("bases").is_none());
}

// MARK: Looks (plan B141)

#[test]
fn looks_are_a_tab_with_their_colours_usage_and_offers() {
    let mut c = ctx();
    let home = get(&c, "home", json!({}));
    let tabs: Vec<&str> = home["tabs"].as_array().unwrap().iter().map(|t| t["id"].as_str().unwrap()).collect();
    assert_eq!(
        tabs,
        [
            "vms",
            "images",
            "activity",
            "networks",
            "volumes",
            "recipes",
            "recipeStudio",
            "keymapStudio",
            "lookStudio",
            "recipeCatalog",
            "modules",
            "looks",
            "keymaps",
            "sources",
            "credentials",
            "locales",
            "profiles"
        ]
    );
    // Four groups (plan B147): run, build, find, who and how big
    let groups: Vec<&str> = home["groups"].as_array().unwrap().iter().map(|g| g["id"].as_str().unwrap()).collect();
    assert_eq!(groups, ["run", "workshop", "catalog", "profiles"]);
    let of = |g: &str| -> Vec<String> {
        home["tabs"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|t| t["group"] == g)
            .map(|t| t["id"].as_str().unwrap().to_string())
            .collect()
    };
    assert_eq!(of("workshop"), ["recipes", "recipeStudio", "keymapStudio", "lookStudio"]);
    assert_eq!(of("catalog"), ["recipeCatalog", "modules", "looks", "keymaps", "sources"]);
    assert_eq!(of("profiles"), ["credentials", "locales", "profiles"]);
    let page = get(&c, "looks", json!({}));
    assert_eq!(page["title"]["key"], "Looks");
    let rose = &page["rows"][0];
    assert_eq!(rose["name"], "Rosé Pine Dawn");
    assert_eq!(rose["subtitle"]["text"], "omaflake/rose-pine-dawn · light · 1 image");
    assert_eq!(ids(&rose["badges"]), ["default", "official"]);
    assert_eq!(rose["swatches"].as_array().unwrap().len(), 11);
    // The default needs no Make Default; a look of the catalog is copied in the look studio (plan B150)
    assert_eq!(ids(&rose["actions"]), ["studio"]);
    assert_eq!(action(&rose["actions"], "studio")["label"]["key"], "Copy to My Looks …");
    let remove = action(&rose["detail"]["actions"], "remove");
    assert_eq!(
        (remove["enabled"].clone(), remove["reason"]["key"].clone()),
        (json!(false), json!("Images are built with it – remove them first"))
    );
    // A local folder's look: Make Default as its quick action, removed there
    let local = &page["rows"][1];
    assert_eq!(ids(&local["actions"]), ["studio", "default"]);
    assert!(ids(&local["badges"]).iter().any(|b| b == "folder"));
    assert_eq!(action(&local["detail"]["actions"], "remove")["enabled"], false);
    // Offered: Install from its source
    assert_eq!(page["offeredTitle"]["key"], "In your sources");
    let install = action(&page["offered"][0]["actions"], "install");
    assert_eq!(install["params"], json!({"id": "omaflake.look.catppuccin", "source": "github:omaflake/catalog@main"}));
    // None installed: the tab says so, offers the recommended ones, and its badge warns
    c.looks.looks.clear();
    c.looks.offered.clear();
    let page = get(&c, "looks", json!({}));
    assert_eq!(page["empty"]["action"]["method"], "looks.installRecommended");
    let home = get(&c, "home", json!({}));
    let looks = home["tabs"].as_array().unwrap().iter().find(|t| t["id"] == "looks").unwrap();
    assert_eq!(looks["badge"]["tone"], "warning");
    assert_eq!(home["groups"][2]["attention"], true, "the catalog shows that a tab of it needs attention");
    // The build page can't build without a look
    c.jobs.clear();
    let build = get(&c, "build", json!({"recipe": "omaflake.nixos.dev@velvet-tiger-orbit"}));
    assert_eq!(action(&build["actions"], "build")["enabled"], false);
}

// MARK: Locales (plan B141)

#[test]
fn locales_are_rows_and_a_form_like_credentials() {
    let c = ctx();
    let page = get(&c, "locales", json!({}));
    let de = &page["rows"][0];
    assert_eq!(de["name"], "German");
    assert_eq!(de["subtitle"]["text"], "de_DE · de + ru · Europe/Berlin · 1 image");
    assert_eq!(ids(&de["detail"]["actions"]), ["edit", "default", "remove"]);
    assert_eq!(action(&de["detail"]["actions"], "remove")["enabled"], false);
    // Its form: images use it – only the name; a new one: three keyboard fields, the second and third optional
    let mut c = c;
    c.settings_answer = Some(crate::contract::settings_answer());
    let form = get(&c, "locale", json!({"id": "l-1"}));
    assert!(form["locked"].is_object());
    let fields: Vec<&str> = form["fields"].as_array().unwrap().iter().map(|f| f["id"].as_str().unwrap()).collect();
    assert_eq!(fields, ["name", "locale", "timeZone", "keyboard", "keyboard2", "keyboard3"]);
    let form = get(&c, "locale", json!({"values": {"name": "Russian", "keyboard": "ru", "keyboard2": "de"}}));
    let create = action(&form["actions"], "create");
    assert_eq!(create["params"]["keyboards"], json!(["ru", "de"]));
    assert_eq!(create["enabled"], true);
    let form = get(&c, "locale", json!({"values": {"name": "Twice", "keyboard": "de", "keyboard2": "de"}}));
    assert_eq!(action(&form["actions"], "create")["enabled"], false);
    // The build page offers the locales, the default preset
    c.jobs.clear();
    let build = get(&c, "build", json!({"recipe": "omaflake.nixos.dev@velvet-tiger-orbit"}));
    let locale = action(&build["fields"], "locale");
    assert_eq!(
        (locale["value"].clone(), locale["choices"][0]["label"]["text"].clone()),
        (json!("l-1"), json!("German – de + ru"))
    );
}

// MARK: Building blocks (plan B142)

#[test]
fn modules_tab_profiles_and_the_recipe_studio() {
    let c = ctx();
    // The Modules tab: the shape of the Looks tab
    let page = get(&c, "modules", json!({}));
    assert_eq!(page["title"]["key"], "Modules");
    let rows = page["rows"].as_array().unwrap();
    assert_eq!(rows.iter().map(|r| r["name"].as_str().unwrap()).collect::<Vec<_>>(), ["Hyprland"]);
    // Key bindings: a tab of their own (plan B147), each opening in the key binding studio
    let keymaps = get(&c, "keymaps", json!({}));
    assert_eq!(keymaps["title"]["key"], "Key Bindings");
    let set = &keymaps["rows"][0];
    assert_eq!(set["name"], "omaflake");
    assert_eq!(
        action(&set["actions"], "studio")["params"],
        json!({"page": "keymapStudio", "params": {"id": "omaflake.keymap.default"}})
    );
    assert_eq!(rows[0]["subtitle"]["text"], "omaflake/hyprland · 1.0.0 · NixOS module · 1 recipe");
    assert_eq!(ids(&rows[0]["actions"]), ["keys", "update"], "its keys as caps in the keys window (plan B148)");
    assert_eq!(
        action(&rows[0]["actions"], "keys")["params"]["params"],
        json!({"module": "omaflake/hyprland", "platform": "nixos"})
    );
    let remove = action(&rows[0]["detail"]["actions"], "remove");
    assert_eq!(remove["confirm"]["text"]["key"], "Recipes made of it cannot be built until it is back: %@");
    let vscode = page["offered"].as_array().unwrap().iter().find(|o| o["name"] == "VS Code").unwrap();
    assert_eq!(vscode["actions"][0]["method"], "modules.install");
    assert!(vscode["badges"].as_array().unwrap().iter().any(|b| b["id"] == "unfree"));
    // Profiles: the shape of the credentials; the form checks its name
    let profiles = get(&c, "profiles", json!({}));
    assert_eq!(profiles["rows"][0]["subtitle"]["text"], "2 CPU · 4 GB RAM");
    let form = get(&c, "profile", json!({"values": {"name": "small"}}));
    assert_eq!(action(&form["actions"], "create")["enabled"], false, "the name is taken (any case)");
    let form = get(&c, "profile", json!({"values": {"name": "Big", "cpus": 8, "memoryGB": 32}}));
    assert_eq!(action(&form["actions"], "create")["params"], json!({"name": "Big", "cpus": 8, "memoryGB": 32}));
    // The recipe studio (plan B147): a copy of dev – its modules that are here or offered are in the recipe
    let studio = get(&c, "recipeStudio", json!({"id": "omaflake.nixos.dev@velvet-tiger-orbit"}));
    assert_eq!(studio["title"]["key"], "Copy to My Recipes");
    let refs = |rows: &Value| -> Vec<String> {
        rows.as_array().unwrap().iter().map(|r| r["reference"].as_str().unwrap().to_string()).collect()
    };
    assert_eq!(refs(&studio["recipe"]["rows"]), ["omaflake/hyprland", "omaflake/wezterm"]);
    // The catalog shows them too, checked (plan B148); NixOS only: VS Code is macOS
    assert_eq!(refs(&studio["catalog"]["rows"]), ["omaflake/hyprland", "omaflake/wezterm"]);
    assert_eq!(studio["catalog"]["rows"][0]["inside"], true);
    assert_eq!(studio["catalog"]["count"]["text"], "2 modules");
    let save = action(&studio["actions"], "save");
    assert_eq!(save["params"]["modules"], json!(["omaflake/hyprland", "omaflake/wezterm"]));
    assert_eq!(save["params"]["keymaps"], json!(["omaflake/default"]));
    // Key binding sets as a list (plan B153): each taken out or moved; those not in it to add
    let km = &studio["keymaps"];
    assert_eq!(km["rows"][0]["reference"], "omaflake/default");
    assert_eq!(km["rows"][0]["remove"]["params"]["value"], json!([]));
    assert!(km["rows"][0].get("up").is_none() && km["add"].as_array().unwrap().is_empty());
    let none =
        get(&c, "recipeStudio", json!({"id": "omaflake.nixos.dev@velvet-tiger-orbit", "values": {"keymaps": []}}));
    assert_eq!(none["keymaps"]["empty"]["key"], "None – every module has its own keys");
    let add = &none["keymaps"]["add"][0];
    assert_eq!(
        (add["params"]["valueParam"].as_str(), &add["params"]["value"]),
        (Some("keymaps"), &json!(["omaflake/default"]))
    );
    assert_eq!(action(&none["actions"], "save")["params"]["keymaps"], json!([]));
    // Removing sets the whole list (ui.field on the page)
    let remove = &studio["recipe"]["rows"][1]["action"];
    assert_eq!(
        (remove["method"].clone(), remove["params"]["valueParam"].clone()),
        (json!("ui.field"), json!("modules"))
    );
    assert_eq!(remove["params"]["value"], json!(["omaflake/hyprland"]));
    assert_eq!(remove["params"]["params"], json!({"id": "omaflake.nixos.dev@velvet-tiger-orbit"}));
    // A new recipe with Hyprland only: it needs a terminal – said, with the one to add; WezTerm is in the catalog
    let new = get(&c, "recipeStudio", json!({"values": {"modules": ["omaflake/hyprland"]}}));
    assert_eq!(refs(&new["catalog"]["rows"]), ["omaflake/hyprland", "omaflake/wezterm"]);
    let wezterm = &new["catalog"]["rows"][1];
    assert_eq!(wezterm["inside"], false);
    let about: Vec<&str> =
        wezterm["details"].as_array().unwrap().iter().filter_map(|l| l["label"]["key"].as_str()).collect();
    assert!(about.contains(&"Provides") && about.contains(&"Source"), "{about:?}");
    assert!(wezterm["badges"].as_array().unwrap().iter().any(|b| b["id"] == "offered"));
    assert_eq!(wezterm["action"]["params"]["value"], json!(["omaflake/hyprland", "omaflake/wezterm"]));
    let need = &new["recipe"]["hints"][0];
    assert_eq!(need["text"]["key"], "%@ needs a %@");
    assert_eq!(need["action"]["label"]["text"], "Add WezTerm");
    assert_eq!(need["action"]["params"]["value"], json!(["omaflake/hyprland", "omaflake/wezterm"]));
    assert_eq!(need["action"]["params"]["params"], json!({}));
    // A search that matches nothing; Show all clears it and the chips
    let searched = get(&c, "recipeStudio", json!({"values": {"modules": ["omaflake/hyprland"], "search": "zzz"}}));
    assert_eq!(searched["catalog"]["empty"]["key"], "No module matches – change the search or the tags");
    assert_eq!(searched["catalog"]["reset"]["params"]["also"][0]["valueParam"], "tags");
    // Suggestions while typing: the title first; taking one adds it and ends the search
    let typed = get(&c, "recipeStudio", json!({"values": {"modules": ["omaflake/hyprland"], "search": "wez"}}));
    let first = &typed["catalog"]["suggest"][0];
    assert_eq!((first["reference"].as_str(), first["inside"].as_bool()), (Some("omaflake/wezterm"), Some(false)));
    assert_eq!(first["action"]["params"]["value"], json!(["omaflake/hyprland", "omaflake/wezterm"]));
    assert_eq!(first["action"]["params"]["also"][0]["valueParam"], "search");
    // Chips: tags and capabilities; one on narrows the list and goes back to the first page
    let filtered = get(&c, "recipeStudio", json!({"values": {"tags": ["desktop"]}}));
    assert_eq!(refs(&filtered["catalog"]["rows"]), ["omaflake/hyprland"]);
    let chip = filtered["catalog"]["tags"].as_array().unwrap().iter().find(|t| t["id"] == "desktop").unwrap();
    assert_eq!((chip["on"].as_bool(), &chip["action"]["params"]["value"]), (Some(true), &json!([])));
    assert_eq!(chip["action"]["params"]["also"][0]["valueParam"], "page");
    assert_eq!(filtered["title"]["key"], "Recipe Studio");
    let none = get(&c, "recipeStudio", json!({"values": {"name": "x"}}));
    assert_eq!(action(&none["actions"], "save")["reason"]["key"], "Choose at least one module");
    assert_eq!(none["recipe"]["empty"]["key"], "Add modules from the catalog – a desktop, a terminal, an editor …");
}

/// A module here that cannot be read (an older format) but its source offers: a row with a warning lamp that only
/// updates or goes, "Update All"; the warnings left are each tab's own, and before the sources were looked into they
/// offer to look (plan B156)
#[test]
fn unreadable_parts_are_updates() {
    let mut c = ctx();
    let mut shell = c.modules.parts[0].clone();
    shell.id = "omaflake.macos.shell".into();
    shell.reference = "omaflake/shell".into();
    shell.platform = Some(GuestKind::Macos);
    shell.title = "Terminal tools".into();
    shell.update = true;
    shell.broken = Some("module.toml has version 1 – too old for this omaflake".into());
    c.modules.parts.push(shell);
    c.modules.unreadable = vec![
        ("zoe.macos.old".into(), "module.toml has version 1".into()),
        ("zoe.keymap.old".into(), "keymap.toml has version 1".into()),
    ];
    let page = get(&c, "modules", json!({}));
    let row = page["rows"].as_array().unwrap().iter().find(|r| r["id"] == "omaflake.macos.shell").unwrap();
    assert_eq!(row["lamp"]["state"], "attention");
    let ids =
        |v: &Value| v.as_array().unwrap().iter().map(|a| a["id"].as_str().unwrap().to_string()).collect::<Vec<_>>();
    assert_eq!(ids(&row["actions"]), ["update"]);
    assert_eq!(ids(&row["detail"]["actions"]), ["update", "remove"]);
    assert_eq!(row["detail"]["info"][0]["value"]["text"], "module.toml has version 1 – too old for this omaflake");
    let all = page["actions"].as_array().unwrap().iter().find(|a| a["id"] == "updateAll").unwrap();
    let items = all["params"]["items"].as_array().unwrap();
    assert!(items.iter().any(|i| i["id"] == "omaflake.macos.shell"));
    // Each tab its own warnings
    let warn = |p: &Value| p["unreadable"].as_array().unwrap().len();
    assert_eq!(warn(&page), 1);
    assert_eq!(warn(&get(&c, "keymaps", json!({}))), 1);
    // Fetched: no way to look; not yet: "Look for an Update"
    assert!(page["unreadable"][0]["action"].is_null());
    c.modules.fetched = false;
    let unfetched = get(&c, "modules", json!({}));
    assert_eq!(unfetched["unreadable"][0]["action"]["method"], "modules.list");
    assert_eq!(unfetched["unreadable"][0]["action"]["params"]["fetch"], true);
}

/// The first start's questions (plan B144): a credential form – what to run, recipes and looks, who you are while there
/// is no credential (with the password asked), developer mode – and one Set Up
#[test]
fn welcome_asks_what_to_set_up() {
    let mut c = ctx();
    c.host = omaflake_core::views::HostOs::Macos;
    c.credentials.clear();
    c.host_user = "alex".into();
    let page = get(&c, "welcome", json!({"values": {"guests": "both"}}));
    assert_eq!(page["title"]["key"], "Welcome to omaflake");
    assert_eq!(ids(&page["fields"]), ["guests", "recommended", "user", "fullName", "lab"]);
    let set_up = action(&page["actions"], "setUp");
    assert_eq!(set_up["method"], "setup.welcome");
    assert_eq!(set_up["params"]["guests"], "both");
    assert_eq!(set_up["params"]["user"], "alex");
    assert_eq!(set_up["params"]["recommended"], true);
    assert_eq!(set_up["ask"][0]["param"], "password");
    assert_eq!(set_up["then"], "back");
    assert_eq!(action(&page["actions"], "later")["method"], "ui.back");
    // A user name the guests do not take: Set Up waits
    let bad = get(&c, "welcome", json!({"values": {"user": "Alex Smith"}}));
    assert_eq!(action(&bad["actions"], "setUp")["enabled"], false);
    // With a credential: no questions about who you are; on Linux nothing to choose but NixOS
    let mut linux = ctx();
    linux.host = omaflake_core::views::HostOs::Linux;
    let page = get(&linux, "welcome", json!({}));
    assert_eq!(ids(&page["fields"]), ["recommended", "lab"]);
    assert_eq!(action(&page["actions"], "setUp")["params"]["guests"], "nixos");
    assert!(action(&page["actions"], "setUp").get("ask").is_none_or(|a| a.as_array().is_none_or(Vec::is_empty)));
    // The Doctor offers the questions while there is no credential
    let doctor = get(&c, "doctor", json!({}));
    assert!(ids(&doctor["actions"]).contains(&"welcome".to_string()));
}

/// A builder disk made before its settings (plan B182): a warning, not a blocker, and New Disk … with a question
#[test]
fn doctor_offers_a_new_builder_disk() {
    use omaflake_core::models::{PrerequisiteItem as I, PrerequisiteStatus as S};
    use omaflake_vm::prerequisites::Prerequisites;
    let mut c = ctx();
    c.host = omaflake_core::views::HostOs::Macos;
    let mut running = crate::contract::prerequisite(I::BuilderRunning, S::Limited);
    running.detail = Prerequisites::BUILDER_SMALL_DISK.into();
    c.doctor.as_mut().unwrap().nixos_preflight = vec![running];
    let page = get(&c, "doctor", json!({}));
    let item = page["sections"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|s| s["items"].as_array().unwrap().clone())
        .find(|i| i["item"] == "builderRunning")
        .unwrap();
    let new_disk = action(&item["actions"], "newDisk");
    assert_eq!(new_disk["method"], "builder.repair");
    assert_eq!(new_disk["confirm"]["button"]["key"], "New Disk");
}

// MARK: Volumes (plan B187)

#[test]
fn volumes_tab_and_forms() {
    use omaflake_core::types::{VmVolumeDto, VolumeDto, VolumeVmDto};
    let mut c = ctx();
    let vm = c.vms[0].name.clone();
    c.vms[0].volumes = vec![VmVolumeDto {
        volume: "projects".into(),
        mount: "Code".into(),
        named: true,
        folder: "/data/share/projects".into(),
    }];
    c.volumes = vec![VolumeDto {
        name: "projects".into(),
        folder: "/data/share/projects".into(),
        custom: false,
        vms: vec![VolumeVmDto { vm: vm.clone(), mount: "Code".into() }],
        vault: false,
        unlocked: false,
    }];
    let page = get(&c, "volumes", json!({}));
    assert_eq!(page["title"]["key"], "Volumes");
    let row = &page["rows"][0];
    assert_eq!(row["name"], "projects");
    let item = &row["detail"]["items"][0];
    assert_eq!(item["subtitle"]["text"], "/Volumes/Code · named for this VM");
    assert_eq!(ids(&item["actions"]), [format!("rename-{vm}"), format!("detach-{vm}")]);
    let add = &row["detail"]["add"];
    assert_eq!(add["actions"].as_array().unwrap().len(), c.vms.len() - 1, "the VMs without it");
    assert_eq!(ids(&row["detail"]["actions"]), ["reveal", "remove"]);

    let form = get(&c, "volume", json!({"values": {"name": "projects"}}));
    assert_eq!(form["fields"][0]["error"]["key"], "There is a volume \"%@\" already");
    let ok = get(&c, "volume", json!({"values": {"name": "music", "path": "/x/Music"}}));
    assert_eq!(action(&ok["actions"], "create")["params"], json!({"name": "music", "path": "/x/Music"}));

    let mount = get(&c, "volumeMount", json!({"volume": "projects", "vm": vm, "values": {}}));
    assert_eq!(mount["fields"][0]["value"], "Code");
    assert_eq!(mount["fields"][0]["placeholder"]["text"], "projects", "the folder's name");
    let back = get(&c, "volumeMount", json!({"volume": "projects", "vm": vm, "values": {"as": ""}}));
    assert_eq!(action(&back["actions"], "save")["params"], json!({"volume": "projects", "vm": vm, "as": ""}));
    let bad = get(&c, "volumeMount", json!({"volume": "projects", "vm": vm, "values": {"as": ".x"}}));
    assert_eq!(action(&bad["actions"], "save")["enabled"], false);
    // New VM: the volumes there are to choose
    let new_vm =
        get(&c, "newVm", json!({"image": "omaflake.nixos.dev@cedar-mango-lift", "values": {"volume": "projects"}}));
    let choices = &action(&new_vm["sections"][2]["fields"], "volume")["choices"];
    assert_eq!(choices.as_array().unwrap().len(), 3);
    assert_eq!(action(&new_vm["actions"], "create")["params"]["volumes"], json!([{"volume": "projects"}]));
}

/// A vault (plan B188): "Unlock …" asks its password while it is locked; "Lock" is refused while a VM that has it
/// runs; the form's switch makes "Create …" ask a password twice and drops the folder
#[test]
fn vaults_in_the_volumes_tab() {
    use omaflake_core::types::{VolumeDto, VolumeVmDto};
    let mut c = ctx();
    let vm = c.vms[0].name.clone();
    c.vms[0].status = VmStatus::Running;
    let vault = |unlocked: bool| VolumeDto {
        name: "secret".into(),
        folder: "/data/share/secret".into(),
        custom: false,
        vms: vec![VolumeVmDto { vm: vm.clone(), mount: "secret".into() }],
        vault: true,
        unlocked,
    };
    c.volumes = vec![vault(false)];
    let row = &get(&c, "volumes", json!({}))["rows"][0];
    assert_eq!(row["badges"][0]["label"]["key"], "locked");
    assert_eq!(ids(&row["detail"]["actions"]), ["unlock", "reveal", "remove"]);
    let unlock = action(&row["detail"]["actions"], "unlock");
    assert_eq!(unlock["method"], "volumes.unlock");
    assert_eq!(unlock["ask"][0]["kind"], "password");
    assert_eq!(unlock["ask"][0]["param"], "password");
    c.volumes = vec![vault(true)];
    let row = &get(&c, "volumes", json!({}))["rows"][0];
    assert_eq!(ids(&row["detail"]["actions"]), ["lock", "reveal", "remove"]);
    assert_eq!(action(&row["detail"]["actions"], "lock")["enabled"], false, "its VM runs");
    assert_eq!(action(&row["detail"]["actions"], "remove")["enabled"], false, "locked first");

    let form = get(&c, "volume", json!({"values": {"name": "keys", "vault": true, "path": "/x"}}));
    let names: Vec<&str> = form["fields"].as_array().unwrap().iter().map(|f| f["id"].as_str().unwrap()).collect();
    assert_eq!(names, ["name", "vault"], "a vault has no folder of the user's");
    let create = action(&form["actions"], "create");
    assert_eq!(create["params"], json!({"name": "keys", "vault": true}));
    assert_eq!(create["ask"][0]["kind"], "password");
    assert_eq!(create["ask"][0]["repeat"], true);
}

// MARK: Module fields (plan B206)

/// The dev recipe with a module that asks for a seed at the build, a runner's URL and token for a VM
fn ctx_with_fields() -> Ctx {
    use omaflake_core::types::{FieldType, FieldWhen, ModuleFieldDto, ModuleFieldsDto};
    let f = |name: &str, kind: FieldType, when: FieldWhen, required: bool| ModuleFieldDto {
        name: name.into(),
        kind,
        when,
        title: name.to_uppercase(),
        title_de: None,
        help: None,
        help_de: None,
        placeholder: None,
        placeholder_de: None,
        required,
        default: None,
        options: vec![],
        min: None,
        max: None,
        step: None,
        accept: vec![],
        keep: false,
    };
    let mut c = ctx();
    let dev = c.recipes.recipes.iter_mut().find(|r| r.id == "omaflake.nixos.dev@velvet-tiger-orbit").unwrap();
    dev.parts.as_mut().unwrap().fields = vec![ModuleFieldsDto {
        module: "omaflake.nixos.github-runner".into(),
        reference: "omaflake/github-runner".into(),
        title: "Runner".into(),
        command: Some("github-runner-setup".into()),
        fields: vec![
            f("seed", FieldType::Text, FieldWhen::Build, false),
            ModuleFieldDto {
                placeholder: Some("my-org or my-org/my-repo".into()),
                ..f("url", FieldType::Text, FieldWhen::Always, true)
            },
            f("token", FieldType::Secret, FieldWhen::Always, true),
            f("count", FieldType::Number, FieldWhen::Create, false),
        ],
    }];
    // The model gives its images the recipe's fields (`RecipeCache::fields_for`)
    let fields = dev.parts.as_ref().unwrap().fields.clone();
    for i in c.images.iter_mut().filter(|i| i.recipe == "omaflake.nixos.dev@velvet-tiger-orbit") {
        i.module_fields = fields.clone();
    }
    c
}

#[test]
fn new_vm_asks_its_modules_fields() {
    let c = ctx_with_fields();
    let image = "omaflake.nixos.dev@cedar-mango-lift";
    let page = get(&c, "newVm", json!({"image": image}));
    let section = page["sections"].as_array().unwrap().iter().find(|s| s["title"]["text"] == "Runner").unwrap();
    let ids: Vec<&str> = section["fields"].as_array().unwrap().iter().map(|f| f["id"].as_str().unwrap()).collect();
    assert_eq!(
        ids,
        [
            "field:omaflake/github-runner:url",
            "field:omaflake/github-runner:token",
            "field:omaflake/github-runner:count"
        ],
        "for a VM only – the build's seed is not here"
    );
    // A module's example in the empty field, instead of "Needed"
    assert_eq!(section["fields"][0]["placeholder"]["text"], "my-org or my-org/my-repo");
    let token = &section["fields"][1];
    assert_eq!(
        (token["kind"].clone(), token["param"].clone()),
        (json!("secret"), json!("fields.omaflake/github-runner.token"))
    );
    // Required ones empty: not yet
    let create = action(&page["actions"], "create");
    assert_eq!(create["enabled"], false);
    assert_eq!(create["reason"]["key"], "%@ needs a value");
    // Given: created with them; the secret's value is never the field's
    let values = json!({"field:omaflake/github-runner:url": "https://github.com/o", "field:omaflake/github-runner:token": "t1",
                        "field:omaflake/github-runner:count": 3});
    let page = get(&c, "newVm", json!({"image": image, "values": values}));
    let create = action(&page["actions"], "create");
    assert_eq!(create["enabled"], true);
    assert_eq!(
        create["params"]["fields"],
        json!({"omaflake/github-runner": {"url": "https://github.com/o", "token": "t1", "count": 3}})
    );
    let section = page["sections"].as_array().unwrap().iter().find(|s| s["title"]["text"] == "Runner").unwrap();
    assert_eq!(section["fields"][1]["value"], "");
    assert_eq!(section["fields"][1]["placeholder"]["key"], "•••••••• (typed)");
    // A wrong value: said at the field
    let bad = get(&c, "newVm", json!({"image": image, "values": {"field:omaflake/github-runner:count": "x"}}));
    let section = bad["sections"].as_array().unwrap().iter().find(|s| s["title"]["text"] == "Runner").unwrap();
    assert!(section["fields"][2]["error"].is_object());
}

#[test]
fn the_build_asks_its_build_fields() {
    let mut c = ctx_with_fields();
    // No build running: the form is shown
    c.jobs.clear();
    let recipe = "omaflake.nixos.dev@velvet-tiger-orbit";
    let page = get(&c, "build", json!({"recipe": recipe}));
    let seed = page["fields"].as_array().unwrap().iter().find(|f| f["id"] == "field:omaflake/github-runner:seed");
    assert!(seed.is_some(), "the build field");
    assert!(page["fields"].as_array().unwrap().iter().all(|f| f["id"] != "field:omaflake/github-runner:url"));
    assert!(
        page["notes"]
            .as_array()
            .unwrap()
            .iter()
            .any(|n| n["text"]["key"].as_str().is_some_and(|k| k.contains("built into the image")))
    );
    let typed = get(&c, "build", json!({"recipe": recipe, "values": {"field:omaflake/github-runner:seed": "blue"}}));
    let build = action(&typed["actions"], "build");
    assert_eq!(build["params"]["fields"], json!({"omaflake/github-runner": {"seed": "blue"}}));
}

#[test]
fn a_vms_settings_are_its_always_fields() {
    let c = ctx();
    // The macOS VM's runner has no token yet: its row says so, its detail has Settings …
    let vms = get(&c, "vms", json!({}));
    let work = vms["rows"].as_array().unwrap().iter().find(|r| r["name"] == "work").unwrap();
    assert!(work["badges"].as_array().unwrap().iter().any(|b| b["id"] == "setup"));
    assert_eq!(
        action(&work["detail"]["actions"], "settings")["params"],
        json!({"page": "vmSettings", "params": {"name": "work"}})
    );
    let page = get(&c, "vmSettings", json!({"name": "work"}));
    assert_eq!(page["fields"][0]["id"], "field:omaflake/github-runner:token");
    let save = action(&page["actions"], "save");
    assert_eq!(save["enabled"], false, "the token is needed");
    let typed = get(&c, "vmSettings", json!({"name": "work", "values": {"field:omaflake/github-runner:token": "t2"}}));
    let save = action(&typed["actions"], "save");
    assert_eq!(save["enabled"], true);
    assert_eq!(save["method"], "vms.settings");
    assert_eq!(save["params"]["fields"], json!({"omaflake/github-runner": {"token": "t2"}}));
}

#[test]
fn runners_on_github_are_a_row_per_organisation() {
    use omaflake_core::types::{FieldType, FieldWhen};
    let mut c = ctx_with_fields();
    let runners = omaflake_core::types::ModuleFieldDto {
        name: "runners".into(),
        kind: FieldType::GithubRunners,
        when: FieldWhen::Always,
        title: "Runners".into(),
        title_de: None,
        help: None,
        help_de: None,
        placeholder: None,
        placeholder_de: None,
        required: false,
        default: None,
        options: vec![],
        min: None,
        max: None,
        step: None,
        accept: vec![],
        keep: false,
    };
    for i in c.images.iter_mut().filter(|i| i.recipe == "omaflake.nixos.dev@velvet-tiger-orbit") {
        i.module_fields[0].fields = vec![runners.clone()];
    }
    let image = "omaflake.nixos.dev@cedar-mango-lift";
    // Signed in (the fixture's acme with a group, tools without): a count each, a group only where there is a choice
    let page = get(&c, "newVm", json!({"image": image}));
    let section = page["sections"].as_array().unwrap().iter().find(|s| s["title"]["text"] == "Runner").unwrap();
    let ids: Vec<&str> = section["fields"].as_array().unwrap().iter().map(|f| f["id"].as_str().unwrap()).collect();
    assert_eq!(
        ids,
        [
            "field:omaflake/github-runner:runners:acme:count",
            "field:omaflake/github-runner:runners:acme:group",
            "field:omaflake/github-runner:runners:tools:count"
        ]
    );
    assert_eq!(action(&page["actions"], "create")["params"]["fields"], json!(null), "no runners chosen – nothing");
    let values = json!({"field:omaflake/github-runner:runners:acme:count": 2,
                        "field:omaflake/github-runner:runners:acme:group": "macos",
                        "field:omaflake/github-runner:runners:tools:count": "1"});
    let page = get(&c, "newVm", json!({"image": image, "values": values}));
    assert_eq!(
        action(&page["actions"], "create")["params"]["fields"],
        json!({"omaflake/github-runner": {"runners": [
            {"org": "acme", "group": "macos", "count": 2}, {"org": "tools", "count": 1}
        ]}}),
        "rows of org, group and count – never a token"
    );
    // Not signed in: where to sign in, no rows
    c.github.login = None;
    c.github.orgs.clear();
    let page = get(&c, "newVm", json!({"image": image}));
    let section = page["sections"].as_array().unwrap().iter().find(|s| s["title"]["text"] == "Runner").unwrap();
    assert_eq!(section["fields"][0]["kind"], "info");
    assert_eq!(
        section["fields"][0]["value"]["key"],
        "Sign in to GitHub first – Settings → GitHub – to choose the organisations for runners."
    );
}

#[test]
fn settings_has_github() {
    let mut c = ctx();
    let page = get(&c, "settings", json!({}));
    assert_eq!(page["github"]["lines"][0]["key"], "Signed in as %@");
    let ids: Vec<&str> =
        page["github"]["actions"].as_array().unwrap().iter().map(|a| a["id"].as_str().unwrap()).collect();
    assert_eq!(ids, ["install", "refresh", "signOut"]);
    c.github.login = None;
    let page = get(&c, "settings", json!({}));
    assert_eq!(action(&page["github"]["actions"], "signIn")["method"], "github.login");
    c.github.available = false;
    let page = get(&c, "settings", json!({}));
    assert!(page.get("github").is_none(), "no app, nobody signed in: no section");
}
