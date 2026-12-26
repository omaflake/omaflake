// SPDX-License-Identifier: AGPL-3.0-or-later
//! Contract tests of the API's JSON (docs/api.md): a representative value of every result, event and error the server
//! sends is serialized and compared with the golden files in `crates/omaflake-service/testdata/api/` – the same files
//! the Swift app's tests decode with its DTOs (Tests/OmaflakeKitTests/APIContractTests.swift). A change of a shape
//! breaks one side's test instead of a client.
//!
//! The params files (`*.params.json`) go the other way: what a client sends, parsed here with the server's types.
//!
//! Regenerate after a deliberate change: `OMAF_UPDATE_GOLDEN=1 cargo test -p omaflake-service contract`, then run the
//! Swift tests and update docs/api.md.

use std::collections::BTreeMap;
use std::path::PathBuf;

use serde::Serialize;
use serde_json::{Value, json};

use super::protocol;
use omaflake_core::codes;
use omaflake_core::models::RecipeSourceKind;
use omaflake_core::models::{DisplayMode, GuestKind, NetworkMode, StopResult, VmStatus};
use omaflake_core::models::{PrerequisiteItem, PrerequisiteStatus};
use omaflake_core::protocol::RpcError;
use omaflake_core::time::parse_date;
use omaflake_core::types::*;
use omaflake_vm::agent_protocol::AgentState;

fn dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("testdata/api")
}

pub(crate) fn date(s: &str) -> omaflake_core::time::Date {
    parse_date(s).unwrap()
}

/// Every golden file: (file name without `.json`, its JSON)
fn goldens() -> Vec<(&'static str, Value)> {
    fn v<T: Serialize>(t: T) -> Value {
        serde_json::to_value(t).unwrap()
    }
    let vm = vm_full();
    let vm_list = VmList {
        vms: vec![vm.clone(), vm_mac()],
        unreadable: vec![Unreadable { name: "old".into(), reason: "written by a newer omaflake (version 9)".into() }],
    };
    let image_list = ImageList {
        images: vec![image(false), image_old()],
        unreadable: vec![Unreadable { name: "broken".into(), reason: "image.json is damaged".into() }],
    };
    let recipes = recipe_list();
    let doctor = doctor();
    let jobs = jobs();
    vec![
        ("initialize.result", v(initialize_result())),
        (
            "authors.list",
            v(AuthorsAnswer {
                authors: vec![AuthorKeyDto {
                    author: "alice".into(),
                    fingerprint: "SHA256:3QU/x0Zh6+PbRREkMCH/1ZdNJwmOY8qjnDXjbBjPemY".into(),
                    key: "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIN1hpFjvtFmTUtGMy5YezJWshitTnZz67WVCRDwI1hjv".into(),
                    seen: Some(date("2026-12-16T10:00:00Z")),
                    shipped: false,
                }],
            }),
        ),
        ("settings.get", v(settings_answer())),
        ("settings.set", v(settings_answer().settings)),
        (
            "updates.check",
            v(UpdateAnswer {
                state: UpdateState::Available,
                release: Some(ReleaseDto {
                    version: "0.2.0".into(),
                    url: "https://example.org/omaflake-0.2.0.zip".into(),
                    sha256: Some("ab12".into()),
                    notes: Some("Faster builds".into()),
                    page: Some("https://example.org/releases/0.2.0".into()),
                }),
            }),
        ),
        ("updates.check.upToDate", v(UpdateAnswer { state: UpdateState::UpToDate, release: None })),
        ("vms.list", v(&vm_list)),
        ("vms.get", v(&vm)),
        ("vms.stop", v(StopAnswer { result: StopResult::Powerdown })),
        ("vms.set", v(VmSetAnswer { vm: vm_mac(), takes_effect_at_next_start: true })),
        (
            "vms.ssh",
            v(SshAnswer {
                argv: vec!["ssh".into(), "-p".into(), "2201".into(), "alex@127.0.0.1".into()],
                shell_line: "ssh -p 2201 alex@127.0.0.1".into(),
            }),
        ),
        ("vms.agent", agent()),
        ("vms.log", v(LogLines { lines: vec!["<<< NixOS Stage 1 >>>".into(), "login:".into()] })),
        ("vms.wait", v(WaitAnswer { via: Via::Agent })),
        ("vms.share", v(PathAnswer { path: "/data/share/research".into() })),
        ("vms.nextName", v(NameAnswer { name: "dev-2".into() })),
        ("vms.limits", v(Limits { mac_max: 2, mac_running: vec!["work".into()] })),
        ("images.list", v(&image_list)),
        ("images.get", v(image(true))),
        ("recipes.list", v(&recipes)),
        ("recipes.available", v(available())),
        ("recipes.removeLine", v(LineRemoval { removed: vec!["omaflake.nixos.dev@old".into()], kept: vec![] })),
        ("recipes.pruneVersions", v(Pruned { removed: vec!["omaflake.nixos.dev@old".into()] })),
        ("sources.list", v(vec![source_official(), source_private()])),
        ("sources.add", v(SourceAdded { source: source_private(), note: "acme/recipes: 3 recipes".into() })),
        (
            "sources.check",
            v(SourceChecks {
                results: BTreeMap::from([
                    ("github:omaflake/catalog@main".into(), SourceCheck { ok: true, note: "12 recipes".into() }),
                    ("url:https://example.org/catalog.json".into(), SourceCheck { ok: false, note: "HTTP 404".into() }),
                ]),
            }),
        ),
        (
            "packages.inspect",
            v(Inspection {
                kind: PackageKindDto::Vm,
                valid: true,
                reason: None,
                conflict: Some(ConflictDto {
                    vm_name: Some("research".into()),
                    suggested_name: Some("research-2".into()),
                    image: None,
                }),
                network_volume: false,
            }),
        ),
        (
            "packages.inspect.invalid",
            v(Inspection {
                kind: PackageKindDto::Image,
                valid: false,
                reason: Some(omaflake_core::text::Text::verbatim("Not an image package (.omaflake-image)")),
                conflict: None,
                network_volume: true,
            }),
        ),
        ("doctor.check", v(&doctor)),
        ("jobs.list", v(&jobs)),
        ("jobs.log", v(JobLog { lines: vec!["building '/nix/store/x.drv'".into()], next: 1 })),
        // Events (params)
        ("event.vms.changed", v(&vm_list)),
        ("event.vm.ended", v(VmEnded { name: "research".into(), requested: false })),
        ("event.vm.ready", v(VmReady { name: "research".into(), via: Via::Ssh })),
        ("event.images.changed", v(&image_list)),
        ("event.recipes.changed", v(&recipes)),
        ("event.jobs.changed", v(JobChanged { job: jobs[0].clone() })),
        ("event.job.log", v(JobLines { id: "j1".into(), lines: vec!["[2/5 built]".into(), "copying".into()] })),
        ("event.doctor.changed", v(&doctor)),
        ("event.message", v(Message { text: "Older recipe versions removed: 2".into(), level: Level::Info })),
        // Errors: the whole response
        (
            "error.vm-running",
            // A keyed message: `data.text` next to the kind (api.md §3)
            protocol::response_err(
                json!(7),
                &RpcError::from(omaflake_core::vm_err!(
                    codes::VM_RUNNING,
                    "{} is running – shut it down first",
                    "research"
                )),
            ),
        ),
        (
            "error.network-volume",
            protocol::response_err(
                json!(8),
                &RpcError::server(None, "x.omaflake-vm is on a network volume.")
                    .with_data("networkVolume", json!(true)),
            ),
        ),
    ]
}

fn initialize_result() -> InitializeResult {
    InitializeResult {
        api_version: API_VERSION,
        omaf_version: "0.1.0".into(),
        host: Host { system: "aarch64-darwin".into(), os: "macOS 27.0.1".into() },
        data_folder: "/data".into(),
        config_file: "/data/config.json".into(),
        core: Some(CoreIdentity {
            executable: "/Applications/omaflake.app/Contents/MacOS/omaf".into(),
            size: 41_943_040,
            modified: date("2026-11-22T08:00:00.250Z"),
        }),
    }
}

pub(crate) fn settings_answer() -> SettingsAnswer {
    SettingsAnswer {
        settings: SettingsDto {
            developer_mode: true,
            check_for_updates: true,
            notifications: false,
            keep_recipe_versions: false,
            allow_unverified_authors: false,
            help: false,
            volumes_in_finder: true,
            volumes_folder: None,
            volumes_name: None,
            volumes_folder_in_use: "/Users/jane/.omaflake/volumes.localized".into(),
            default_credential: Some("c-1".into()),
            default_look: Some("omaflake.look.rose-pine-dawn".into()),
            host_keyboard: Some("ch".into()),
            default_locale: Some("l-1".into()),
            flake: Some("/src/omaflake/nix".into()),
            qemu: None,
            nix: None,
            runner: None,
            flake_in_use: Some("/src/omaflake/nix".into()),
            data_folder: "/data".into(),
        },
        guest_defaults: GuestValues {
            user: Some("mac".into()),
            full_name: Some("Mac User".into()),
            email: None,
            time_zone: Some("Europe/Zurich".into()),
            locale: Some("de_CH.UTF-8".into()),
            keyboard: Some("ch".into()),
            look: None,
        },
        choices: Choices {
            time_zones: vec!["Europe/Berlin".into(), "Europe/Zurich".into()],
            locales: vec!["de_CH.UTF-8".into(), "en_US.UTF-8".into()],
            keyboards: vec![
                Keyboard { code: "ch".into(), locale: "de_CH".into() },
                Keyboard { code: "us".into(), locale: "en_US".into() },
            ],
            looks: vec![
                Look { name: "omaflake".into(), title: "omaflake".into() },
                Look { name: "rose-pine-dawn".into(), title: "Rosé Pine Dawn".into() },
            ],
        },
        is_default_data_folder: false,
    }
}

pub(crate) fn agent() -> Value {
    let state: AgentState = serde_json::from_value(json!({
        "hello": {"agent": "omaflake-agent 0.1.0", "protocol": {"min": 1, "max": 1}, "osName": "NixOS"},
        "helloAt": "2026-10-20T08:00:18Z",
        "protocolVersion": 1,
        "status": {"load": [0.5, 0.4, 0.3], "memory": {"total": 8000000000_u64, "available": 6000000000_u64}},
        "statusAt": "2026-10-20T08:01:00Z"
    }))
    .unwrap();
    serde_json::to_value(state).unwrap()
}

pub(crate) fn vm_full() -> Vm {
    Vm {
        name: "research".into(),
        recipe: "omaflake.nixos.dev@velvet-tiger-orbit".into(),
        image: "omaflake.nixos.dev@cedar-mango-lift".into(),
        kind: GuestKind::Nixos,
        system: "aarch64-linux".into(),
        status: VmStatus::Running,
        busy: false,
        cpus: 4,
        memory_gb: 8,
        disk_gb: 64,
        disk_gb_now: Some(64),
        network: NetworkMode::Shared,
        share: true,
        share_path: Some("/data/share/research".into()),
        volumes: vec![omaflake_core::types::VmVolumeDto {
            volume: "research".into(),
            mount: "research".into(),
            named: false,
            folder: "/data/share/research".into(),
        }],
        ephemeral: false,
        ssh_port: Some(2201),
        user: "alex".into(),
        audio: true,
        microphone: false,
        clipboard: true,
        camera: false,
        midi: false,
        displays: 2,
        display: DisplayMode::Gpu,
        created: date("2026-10-20T08:00:00Z"),
        identity: Some("amber".into()),
        omaflake_id: "vm:research:amber-lake-quiet-otter-lamp-river-stone-cloud-maple-ocean-tiger-velvet".into(),
        label: "research".into(),
        address: None,
        agent: Some(agent()),
        accelerator: None,
        location: Some("/Volumes/Disk/research.omaflake-vm".into()),
        latest_image: Some("omaflake.nixos.dev@mint-river-cloud".into()),
        upgradable: true,
        modules: vec![],
    }
}

/// A VM with every optional field left out
pub(crate) fn vm_mac() -> Vm {
    Vm {
        name: "work".into(),
        recipe: "omaflake.macos.dev@ocean-maple".into(),
        image: "omaflake.macos.dev@stone-lamp".into(),
        kind: GuestKind::Macos,
        system: "aarch64-darwin".into(),
        status: VmStatus::Stopped,
        busy: true,
        cpus: 6,
        memory_gb: 16,
        disk_gb: 100,
        disk_gb_now: Some(80),
        network: NetworkMode::Isolated,
        share: false,
        share_path: None,
        volumes: vec![],
        ephemeral: true,
        ssh_port: None,
        user: "alex".into(),
        audio: false,
        microphone: true,
        clipboard: false,
        camera: true,
        midi: true,
        displays: 1,
        display: DisplayMode::Window,
        created: date("2026-10-21T12:30:00Z"),
        identity: None,
        omaflake_id: "vm:work:?".into(),
        label: "work".into(),
        address: None,
        agent: None,
        accelerator: None,
        location: None,
        latest_image: None,
        upgradable: false,
        modules: vec![omaflake_core::types::VmModuleDto {
            module: "omaflake.macos.github-runner".into(),
            reference: "omaflake/github-runner".into(),
            title: "GitHub Actions runner".into(),
            applied: None,
            pending: true,
            missing: vec!["token".into()],
            values: BTreeMap::from([("url".into(), json!("https://github.com/omaflake"))]),
            secrets: vec![],
            fields: vec![omaflake_core::types::ModuleFieldDto {
                name: "token".into(),
                kind: omaflake_core::types::FieldType::Secret,
                when: omaflake_core::types::FieldWhen::Always,
                title: "Registration token".into(),
                title_de: Some("Registrierungstoken".into()),
                help: None,
                help_de: None,
                placeholder: None,
                placeholder_de: None,
                required: true,
                default: None,
                options: vec![],
                min: None,
                max: None,
                step: None,
                accept: vec![],
                keep: false,
            }],
        }],
    }
}

pub(crate) fn image(size: bool) -> ImageDto {
    ImageDto {
        name: "omaflake.nixos.dev@cedar-mango-lift".into(),
        recipe: "omaflake.nixos.dev@velvet-tiger-orbit".into(),
        source: Some("github:omaflake/catalog@main".into()),
        kind: GuestKind::Nixos,
        system: "aarch64-linux".into(),
        revision: "abc123-dirty".into(),
        store_path: Some("/nix/store/abc-nixos-disk-image".into()),
        created: date("2026-10-21T10:00:00Z"),
        line: "omaflake.nixos.dev@github:omaflake/catalog@main".into(),
        path: "/data/images/omaflake.nixos.dev@cedar-mango-lift".into(),
        size_bytes: size.then_some(12_345_678_901),
        label: "image:omaflake/nixos/dev:cedar".into(),
        omaflake_id: "image:omaflake/nixos/dev:cedar-mango-lift-amber-lake-quiet-otter-lamp-river-stone-cloud-maple"
            .into(),
        instances: vec!["research".into()],
        current: true,
        outdated: Some(false),
        look: Some("omaflake".into()),
        credential: Some("c-1".into()),
        credential_name: Some("Work".into()),
        locale: Some("l-1".into()),
        locale_name: Some("German".into()),
        unchained: false,
        fields: BTreeMap::from([("omaflake/seeded".into(), BTreeMap::from([("seed".into(), json!("blue-river"))]))]),
        module_fields: vec![],
    }
}

/// An image with every optional field left out
pub(crate) fn image_old() -> ImageDto {
    ImageDto {
        name: "omaflake.macos.dev@stone-lamp".into(),
        recipe: "omaflake.macos.dev@ocean-maple".into(),
        source: None,
        kind: GuestKind::Macos,
        system: "aarch64-darwin".into(),
        revision: "nogit".into(),
        store_path: None,
        created: date("2026-10-19T07:00:00Z"),
        line: "omaflake.macos.dev@".into(),
        path: "/data/images/omaflake.macos.dev@stone-lamp".into(),
        size_bytes: None,
        label: "image:omaflake/macos/dev:stone".into(),
        omaflake_id: "image:omaflake/macos/dev:stone-lamp".into(),
        instances: vec![],
        current: false,
        outdated: None,
        look: None,
        credential: None,
        credential_name: None,
        locale: None,
        locale_name: None,
        unchained: false,
        fields: BTreeMap::new(),
        module_fields: vec![],
    }
}

pub(crate) fn version(id: &str, newest: bool, live: bool, images: &[&str]) -> VersionDto {
    VersionDto {
        id: id.into(),
        source: "github:omaflake/catalog@main".into(),
        added: (!live).then(|| date("2026-10-20T08:00:00Z")),
        newest,
        live,
        images: images.iter().map(|s| s.to_string()).collect(),
        label: format!("recipe:omaflake/nixos/dev:{}", id.split('@').nth(1).unwrap_or("?").split('-').next().unwrap()),
    }
}

pub(crate) fn recipe_list() -> RecipeList {
    let versions = vec![
        version("omaflake.nixos.dev@velvet-tiger-orbit", true, false, &["omaflake.nixos.dev@cedar-mango-lift"]),
        version("omaflake.nixos.dev@amber-oak-lamp", false, false, &[]),
    ];
    let full = RecipeDto {
        signature: None,
        id: "omaflake.nixos.dev@velvet-tiger-orbit".into(),
        base: "omaflake.nixos.dev".into(),
        qualified: "omaflake/nixos/dev".into(),
        display_name: "dev".into(),
        label: "recipe:omaflake/nixos/dev:velvet".into(),
        kind: GuestKind::Nixos,
        systems: vec!["aarch64-linux".into()],
        runs_here: true,
        cpus: 4,
        memory_gb: 8,
        disk_gb: 64,
        network: NetworkMode::Shared,
        share: true,
        ephemeral: false,
        user: Some("alex".into()),
        name: Some("dev".into()),
        author: Some("omaflake".into()),
        audio: Some(true),
        microphone: Some(false),
        clipboard: Some(true),
        camera: Some(false),
        midi: Some(true),
        description: Some("Entwicklungsumgebung".into()),
        lab: false,
        display: Some(DisplayMode::Gpu),
        tags: vec!["dev".into(), "gui".into()],
        license: Some("MIT".into()),
        homepage: Some("https://omaflake.dev".into()),
        source: Some("github:omaflake/catalog@main".into()),
        line: "omaflake.nixos.dev@github:omaflake/catalog@main".into(),
        distinction: Some("velvet".into()),
        folder: Some("/data/recipes/omaflake.nixos.dev@velvet-tiger-orbit".into()),
        installed: Some(InstalledDto {
            source: "github:omaflake/catalog@main".into(),
            version: "3".into(),
            installed: date("2026-10-20T08:00:00Z"),
        }),
        image: Some("omaflake.nixos.dev@cedar-mango-lift".into()),
        outdated: true,
        versions: versions.clone(),
        parts: Some(recipe_parts()),
    };
    // Only what is always there
    let lab = RecipeDto {
        signature: None,
        id: "lab.macos.base@ocean-maple".into(),
        base: "lab.macos.base".into(),
        qualified: "lab/macos/base".into(),
        display_name: "base".into(),
        label: "recipe:lab/macos/base:ocean".into(),
        kind: GuestKind::Macos,
        systems: vec!["aarch64-darwin".into()],
        runs_here: false,
        cpus: 4,
        memory_gb: 8,
        disk_gb: 80,
        network: NetworkMode::None,
        share: false,
        ephemeral: true,
        user: None,
        name: None,
        author: None,
        audio: None,
        microphone: None,
        clipboard: None,
        camera: None,
        midi: None,
        description: None,
        lab: true,
        display: None,
        tags: vec![],
        license: None,
        homepage: None,
        source: None,
        line: "lab.macos.base@".into(),
        distinction: None,
        folder: None,
        installed: None,
        image: None,
        outdated: false,
        versions: vec![],
        parts: None,
    };
    RecipeList {
        recipes: vec![lab, full],
        lines: BTreeMap::from([("omaflake.nixos.dev@github:omaflake/catalog@main".to_string(), versions)]),
        id_lengths: IdLengths { recipe: 1, image: 1, vm: 1 },
        qemu_gl: true,
        unreadable: vec![Unreadable { name: "acme.nixos.x".into(), reason: "recipe.toml: unknown key".into() }],
        lab_hidden: false,
    }
}

/// What the dev recipe is made of: Hyprland and WezTerm here, Neovim missing; a key that breaks the rule
pub(crate) fn recipe_parts() -> RecipePartsDto {
    use omaflake_core::models::{Binding, Issue, LocaleRules, Requirements};
    let binding = |module: &str, action: &str, title: &str, key: &str| Binding {
        module: module.into(),
        action: action.into(),
        title: title.into(),
        title_de: None,
        keys: vec![key.into()],
        context: "desktop".into(),
        modes: vec![],
        after: None,
        does: None,
        own: false,
        from: None,
    };
    RecipePartsDto {
        modules: vec![
            ModuleUseDto {
                reference: "omaflake/hyprland".into(),
                title: Some("Hyprland".into()),
                version: Some("1.0.0".into()),
                provides: vec!["desktop".into()],
                modes: Default::default(),
            },
            ModuleUseDto {
                reference: "omaflake/wezterm".into(),
                title: Some("WezTerm".into()),
                version: Some("1.0.0".into()),
                provides: vec!["terminal".into()],
                modes: Default::default(),
            },
            ModuleUseDto {
                reference: "omaflake/zellij".into(),
                title: Some("Zellij".into()),
                version: Some("2.0.0".into()),
                provides: vec!["multiplexer".into()],
                modes: [
                    ("locked", "Locked", Some("Gesperrt"), true),
                    ("normal", "Unlocked", None, false),
                    ("pane", "Pane", None, false),
                ]
                .into_iter()
                .map(|(id, title, de, start)| {
                    let mode =
                        omaflake_core::models::ModuleMode { title: title.into(), title_de: de.map(Into::into), start };
                    (id.to_string(), mode)
                })
                .collect(),
            },
            ModuleUseDto {
                reference: "omaflake/neovim ≥ 1.0.0".into(),
                title: None,
                version: None,
                provides: vec![],
                modes: Default::default(),
            },
        ],
        look: Some("omaflake/omaflake".into()),
        look_id: Some("omaflake.look.omaflake".into()),
        keymaps: vec!["omaflake/default".into()],
        bindings: vec![
            binding("omaflake/hyprland", "terminal", "Open a terminal", "Super+Return"),
            Binding {
                modes: vec!["normal".into(), "pane".into()],
                does: Some("Quit".into()),
                ..binding("omaflake/zellij", "quit", "Quit Zellij", "Ctrl+q")
            },
            Binding {
                context: "omaflake/zellij".into(),
                modes: vec!["locked".into()],
                after: Some("normal".into()),
                ..binding("omaflake/zellij", "unlock", "Unlock", "Ctrl+g")
            },
            Binding {
                context: "omaflake/zellij".into(),
                modes: vec!["normal".into()],
                after: Some("pane".into()),
                ..binding("omaflake/zellij", "pane-mode", "Pane mode", "p")
            },
            Binding {
                context: "omaflake/zellij".into(),
                title_de: Some("Neuer Bereich".into()),
                modes: vec!["pane".into()],
                after: Some("locked".into()),
                does: Some("NewPane".into()),
                from: Some("omaflake/default".into()),
                ..binding("omaflake/zellij", "new-pane", "New pane", "n")
            },
            Binding {
                context: "omaflake/zellij".into(),
                modes: vec!["pane".into()],
                does: Some("MoveFocus \"Left\"".into()),
                keys: vec!["h".into(), "Left".into()],
                ..binding("omaflake/zellij", "focus-left", "Focus left", "h")
            },
            binding("omaflake/hyprland", "float", "Float the window", "t"),
        ],
        issues: vec![
            Issue::MissingModule { reference: "omaflake/neovim ≥ 1.0.0".into(), have: None },
            Issue::KeyRule { binding: Box::new(binding("omaflake/hyprland", "float", "Float the window", "t")) },
        ],
        unfree: vec![],
        requirements: Requirements { cpus: 4, memory_gb: 8, disk_gb: 40 },
        locales: LocaleRules { rtl: Some(false), languages: vec![] },
        files: vec![],
        fields: vec![],
    }
}

pub(crate) fn catalog(id: &str, lab: bool) -> CatalogRecipeDto {
    let mut parts = id.split('.');
    CatalogRecipeDto {
        signature: None,
        id: id.into(),
        author: parts.next().unwrap().into(),
        kind: if parts.next() == Some("macos") { GuestKind::Macos } else { GuestKind::Nixos },
        name: parts.next().unwrap().into(),
        description: "A small NixOS".into(),
        tags: vec!["minimal".into()],
        license: (!lab).then(|| "MIT".into()),
        lab,
        systems: vec!["aarch64-linux".into()],
        modules: if lab { vec![] } else { vec!["omaflake/hyprland".into(), "omaflake/neovim ≥ 1.0.0".into()] },
        look: (!lab).then(|| "omaflake/omaflake".into()),
        keymaps: if lab { vec![] } else { vec!["omaflake/default".into()] },
        homepage: None,
        version: "2".into(),
        files: vec![CatalogFileDto { path: "recipe.toml".into(), size: 412, sha256: "9f86d081884c7d65".into() }],
        source: "github:omaflake/catalog@main".into(),
        runs_here: true,
    }
}

pub(crate) fn available() -> Available {
    Available {
        offered: vec![catalog("omaflake.nixos.minimal", false), catalog("lab.nixos.try", true)],
        updates: vec![RecipeUpdate {
            id: "omaflake.nixos.dev@velvet-tiger-orbit".into(),
            recipe: catalog("omaflake.nixos.dev", false),
        }],
        suggested: vec![catalog("omaflake.nixos.minimal", false)],
        errors: BTreeMap::from([("url:https://example.org/catalog.json".into(), "HTTP 404".into())]),
    }
}

pub(crate) fn source_official() -> SourceDto {
    SourceDto {
        id: "github:omaflake/catalog@main".into(),
        kind: RecipeSourceKind::Github,
        location: "omaflake/catalog".into(),
        branch: Some("main".into()),
        display_name: "omaflake/catalog".into(),
        enabled: true,
        private: false,
        official: true,
        has_token: false,
    }
}

pub(crate) fn source_private() -> SourceDto {
    SourceDto {
        id: "url:https://example.org/catalog.json".into(),
        kind: RecipeSourceKind::Url,
        location: "https://example.org/catalog.json".into(),
        branch: None,
        display_name: "example.org".into(),
        enabled: false,
        private: true,
        official: false,
        has_token: true,
    }
}

pub(crate) fn prerequisite(item: PrerequisiteItem, status: PrerequisiteStatus) -> PrerequisiteDto {
    PrerequisiteDto {
        item,
        status,
        title: super::model::requirement_title_on(item, omaflake_core::views::HostOs::Macos).into(),
        required: !matches!(item, PrerequisiteItem::Git | PrerequisiteItem::Cli),
        detail: "/opt/homebrew/bin/qemu-system-aarch64".into(),
        hint: "Install QEMU".into(),
        install: None,
        settable_path: matches!(item, PrerequisiteItem::Nix | PrerequisiteItem::Qemu | PrerequisiteItem::Flake),
        free_bytes: None,
        needed_bytes: None,
        // The Nix Store as a volume of its own (plan B149)
        used_bytes: (item == PrerequisiteItem::NixSpace).then_some(476_000_000_000),
        base_user: None,
        expected_user: None,
    }
}

pub(crate) fn doctor() -> DoctorReport {
    use PrerequisiteItem as I;
    use PrerequisiteStatus as S;
    let qemu = prerequisite(I::Qemu, S::Missing);
    let nix = PrerequisiteDto {
        install: Some("curl -sSfL https://install.determinate.systems/nix | sh -s -- install".into()),
        ..prerequisite(I::Nix, S::Ok)
    };
    let builder = prerequisite(I::BuilderRunning, S::Missing);
    let space = PrerequisiteDto {
        free_bytes: Some(20_000_000_000),
        needed_bytes: Some(40_000_000_000),
        ..prerequisite(I::MacSpace, S::Limited)
    };
    let base = PrerequisiteDto {
        base_user: Some("alex".into()),
        expected_user: Some("sam".into()),
        ..prerequisite(I::MacBase, S::Limited)
    };
    let cli = PrerequisiteDto {
        detail: "not on your PATH".into(),
        hint: "Optional: install the omaf command to use omaflake in a terminal".into(),
        install: Some("/Applications/omaflake.app/Contents/MacOS/omaf doctor --install-cli".into()),
        ..prerequisite(I::Cli, S::Missing)
    };
    DoctorReport {
        prerequisites: vec![nix, qemu.clone(), prerequisite(I::Git, S::Missing), cli],
        nixos_preflight: vec![builder.clone()],
        macos_preflight: vec![prerequisite(I::Ipsw, S::Ok), base.clone(), space],
        latest_release: Some(MacOsReleaseDto {
            version: "27.0.1".into(),
            build: "27A100".into(),
            url: "https://updates.example.org/x.ipsw".into(),
            bytes: Some(18_000_000_000),
        }),
        build_blockers: PerKind { nixos: vec![builder], macos: vec![base] },
        start_blockers: PerKind { nixos: vec![qemu], macos: vec![] },
        issues: 3,
        requirements_missing: true,
        has_mac_base: true,
        mac_base_user: Some("alex".into()),
        builder_system_is_omaflakes: false,
        cli: Some(CliLinkDto {
            link: "/usr/local/bin/omaf".into(),
            target: Some("/Applications/omaflake.app/Contents/MacOS/omaf".into()),
            installed: false,
            blocked: false,
            on_path: true,
            admin: true,
        }),
        checked: date("2026-10-23T09:41:00Z"),
    }
}

pub(crate) fn job(id: &str, kind: JobKind, state: JobState, result: Option<Value>) -> JobDto {
    let ended = !state.is_active();
    JobDto {
        id: id.into(),
        kind,
        title: format!("{kind:?}"),
        recipe: None,
        guest_kind: None,
        state,
        progress: None,
        started: (state != JobState::Queued).then(|| date("2026-10-23T09:00:00Z")),
        finished: ended.then(|| date("2026-10-23T09:05:00Z")),
        last_output: (state != JobState::Queued).then(|| date("2026-10-23T09:04:59Z")),
        log_lines: 3,
        hidden_lines: 0,
        last_line: None,
        log_file: Some(format!("/data/logs/{id}.log")),
        cancellable: !ended,
        error: (state == JobState::Failed).then(|| "it went wrong".into()),
        error_text: None,
        result,
    }
}

pub(crate) fn jobs() -> Vec<JobDto> {
    fn r<T: Serialize>(t: T) -> Option<Value> {
        Some(serde_json::to_value(t).unwrap())
    }
    vec![
        JobDto {
            recipe: Some("omaflake.nixos.dev@velvet-tiger-orbit".into()),
            guest_kind: Some(GuestKind::Nixos),
            progress: Some(JobProgress {
                step: 3,
                total: 5,
                title: "Copying the image".into(),
                done: 120,
                of: 400,
                fraction: 0.62,
            }),
            hidden_lines: 37,
            last_line: None,
            ..job("j1", JobKind::Build, JobState::Running, None)
        },
        JobDto {
            recipe: Some("omaflake.macos.dev@ocean-maple".into()),
            guest_kind: Some(GuestKind::Macos),
            log_lines: 0,
            ..job("j2", JobKind::Build, JobState::Queued, None)
        },
        job(
            "j3",
            JobKind::Build,
            JobState::Finished,
            r(BuildResult {
                image: "omaflake.nixos.dev@cedar-mango-lift".into(),
                removed: vec!["omaflake.nixos.dev@old-image".into()],
            }),
        ),
        JobDto {
            guest_kind: Some(GuestKind::Macos),
            progress: Some(JobProgress {
                step: 0,
                total: 0,
                title: "Downloading macOS 27.0.1".into(),
                done: 1_000_000_000,
                of: 18_000_000_000,
                fraction: 0.055,
            }),
            ..job("j4", JobKind::IpswDownload, JobState::Running, None)
        },
        job(
            "j5",
            JobKind::IpswDownload,
            JobState::Finished,
            r(IpswResult { file: "/data/ipsw/27A100.ipsw".into(), version: "27.0.1".into() }),
        ),
        job(
            "j6",
            JobKind::MacosInstall,
            JobState::Finished,
            r(BaseResult { base: "/data/bases/mac-base-27A100".into(), existing: false, ready: true }),
        ),
        job(
            "j7",
            JobKind::Import,
            JobState::Finished,
            r(ImportResult {
                kind: PackageKindDto::Recipe,
                names: vec!["acme.nixos.x@amber".into()],
                notes: vec!["also installed acme.nixos.base".into()],
            }),
        ),
        job(
            "j8",
            JobKind::Export,
            JobState::Finished,
            r(ExportResult { path: "/Volumes/Disk/research.omaflake-vm".into() }),
        ),
        job(
            "j9",
            JobKind::DataMove,
            JobState::Finished,
            r(DataMoveResult { data_folder: "/Volumes/Disk/omaflake".into() }),
        ),
        JobDto {
            recipe: Some("omaflake.nixos.minimal".into()),
            ..job(
                "j10",
                JobKind::RecipeInstall,
                JobState::Finished,
                r(InstallResult { installed: vec!["omaflake.nixos.minimal@lamp-river".into()] }),
            )
        },
        job("j11", JobKind::BuilderInstallNix, JobState::Failed, None),
        job("j12", JobKind::BuilderSetup, JobState::Cancelled, None),
        job("j13", JobKind::BuilderApply, JobState::Checking, None),
        job(
            "j14",
            JobKind::BuilderCleanUp,
            JobState::Finished,
            r(MessageResult { message: "Linux builder: 18G → 28G free".into() }),
        ),
        job(
            "j15",
            JobKind::NixCleanUp,
            JobState::Finished,
            r(MessageResult { message: "Nix Store: 476.0 GB → 7.0 GB".into() }),
        ),
    ]
}

/// The page models (docs/api.md §10), in `testdata/api/views/`: every page from the views' test context
/// (`views::tests::ctx`, built from the fixtures above), the `view.changed` event and what a client sends
fn view_goldens() -> Vec<(&'static str, Value)> {
    use super::views::{build, import, tests::ctx};
    use omaflake_core::views::PageRef;
    let c = ctx();
    let page = |p: &str, params: Value| build(&c, &PageRef { page: p.into(), params }).unwrap();
    let mut failed = ctx();
    failed.jobs[0].state = JobState::Failed;
    let why = omaflake_core::vm_err!("Recipe \"{}\" is not in your recipes", "omaflake.nixos.dev");
    failed.jobs[0].error = Some(why.message().into());
    failed.jobs[0].error_text = Some(why.text().clone());
    let mut mac = ctx();
    mac.recipes.recipes[0].runs_here = true;
    let nets = super::views::tests::networks_ctx();
    let mut linux = ctx();
    linux.host = omaflake_core::views::HostOs::Linux;
    // A Linux host without usable KVM (VMs under TCG) and with a QEMU without 3D (plan B124)
    let mut linux_tcg = linux.clone();
    linux_tcg.vms[0].accelerator = Some("tcg".into());
    {
        use omaflake_core::models::{PrerequisiteItem as I, PrerequisiteStatus as S};
        use omaflake_vm::prerequisites::Prerequisites;
        let dto = |p: &omaflake_vm::prerequisites::Prerequisite| {
            let mut d = super::model::prerequisite_dto(p);
            d.title = super::model::requirement_title_on(p.item, omaflake_core::views::HostOs::Linux).into();
            d
        };
        let report = linux_tcg.doctor.as_mut().unwrap();
        let mut qemu = prerequisite(I::Qemu, S::Limited);
        qemu.title = super::model::requirement_title_on(I::Qemu, omaflake_core::views::HostOs::Linux).into();
        report.prerequisites = vec![
            dto(&Prerequisites::linux_host_item("6.12.1", "x86_64")),
            dto(&Prerequisites::kvm_item(omaflake_vm::qemu_host::KvmState::NoAccess, false)),
            prerequisite(I::Nix, S::Ok),
            qemu,
        ];
        report.macos_preflight.clear();
        report.build_blockers.macos.clear();
    }
    let mut no_download = ctx();
    no_download.jobs.retain(|j| j.id != "j4");
    let mut loading = ctx();
    loading.fetching = true;
    loading.recipes.lab_hidden = true;
    let inspection = Inspection {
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
    let import_params = omaflake_core::views::import::ImportParams {
        path: "/Volumes/Disk/research.omaflake-vm".into(),
        expect: None,
        external: false,
    };
    vec![
        ("home", page("home", json!({}))),
        ("vms", page("vms", json!({}))),
        ("vms.filtered", page("vms", json!({"filter": {"status": false, "kind": "nixos"}}))),
        ("vm", page("vm", json!({"name": "research"}))),
        ("images", page("images", json!({}))),
        ("image", page("image", json!({"name": "omaflake.macos.dev@stone-lamp"}))),
        ("recipes", page("recipes", json!({"filter": {"otherSystems": true}}))),
        ("newVm", page("newVm", json!({"image": "omaflake.nixos.dev@cedar-mango-lift"}))),
        ("newVm.macos", page("newVm", json!({"image": "omaflake.macos.dev@stone-lamp", "values": {"name": "Work"}}))),
        ("build", page("build", json!({"recipe": "omaflake.nixos.dev@velvet-tiger-orbit"}))),
        (
            "build.failed",
            build(
                &failed,
                &PageRef { page: "build".into(), params: json!({"recipe": "omaflake.nixos.dev@velvet-tiger-orbit"}) },
            )
            .unwrap(),
        ),
        (
            "build.macos",
            build(&mac, &PageRef { page: "build".into(), params: json!({"recipe": "lab.macos.base@ocean-maple"}) })
                .unwrap(),
        ),
        ("doctor", page("doctor", json!({}))),
        (
            "diagnostics",
            build(
                &super::views::tests::diagnosis_ctx(),
                &PageRef { page: "diagnostics".into(), params: json!({"name": "research"}) },
            )
            .unwrap(),
        ),
        (
            "diagnostics.macos",
            build(
                &super::views::tests::diagnosis_ctx(),
                &PageRef { page: "diagnostics".into(), params: json!({"name": "work"}) },
            )
            .unwrap(),
        ),
        ("credentials", page("credentials", json!({}))),
        ("looks", page("looks", json!({}))),
        ("locales", page("locales", json!({}))),
        ("locale", page("locale", json!({"values": {"name": "Russian", "keyboard": "ru", "keyboard2": "de"}}))),
        ("modules", page("modules", json!({}))),
        ("profiles", page("profiles", json!({}))),
        ("networks", build(&nets, &PageRef { page: "networks".into(), params: json!({}) }).unwrap()),
        ("network", page("network", json!({"values": {"name": "dev"}}))),
        (
            "networkMember",
            build(&nets, &PageRef { page: "networkMember".into(), params: json!({"network": "lab"}) }).unwrap(),
        ),
        ("profile", page("profile", json!({"values": {"name": "Big", "cpus": 8, "memoryGB": 32}}))),
        ("recipeStudio", page("recipeStudio", json!({"id": "omaflake.nixos.dev@velvet-tiger-orbit"}))),
        ("keymapStudio", page("keymapStudio", json!({"values": {"name": "mine"}}))),
        ("lookStudio", page("lookStudio", json!({"values": {"name": "dusk", "color.text": "#555555"}}))),
        (
            "keys.draft",
            page("keys", json!({"draft": {"platform": "nixos", "modules": ["omaflake/hyprland"], "name": "mine"}})),
        ),
        ("credential", page("credential", json!({}))),
        ("welcome", page("welcome", json!({"values": {"guests": "both"}}))),
        ("credential.edit", page("credential", json!({"id": "c-1"}))),
        ("credentials.linux", build(&linux, &PageRef { page: "credentials".into(), params: json!({}) }).unwrap()),
        ("baseCredential", page("baseCredential", json!({"name": "mac-base-26A434"}))),
        ("keys", page("keys", json!({"recipe": "omaflake.nixos.dev@velvet-tiger-orbit"}))),
        ("keys.vm", page("keys", json!({"vm": "research"}))),
        ("macBase", page("macBase", json!({}))),
        (
            "macBase.ipsw",
            build(
                &no_download,
                &PageRef {
                    page: "macBase".into(),
                    params: json!({"values": {"ipsw": "/Volumes/Disk/UniversalMac.ipsw"}}),
                },
            )
            .unwrap(),
        ),
        ("settings", page("settings", json!({}))),
        ("sources", page("sources", json!({"values": {"input": "acme/recipes", "private": true}}))),
        ("recipeCatalog", page("recipeCatalog", json!({}))),
        ("keymaps", page("keymaps", json!({}))),
        ("activity", page("activity", json!({}))),
        ("home.linux", build(&linux, &PageRef { page: "home".into(), params: json!({}) }).unwrap()),
        ("settings.linux", build(&linux, &PageRef { page: "settings".into(), params: json!({}) }).unwrap()),
        ("doctor.linux", build(&linux_tcg, &PageRef { page: "doctor".into(), params: json!({}) }).unwrap()),
        ("vm.linux", build(&linux_tcg, &PageRef { page: "vm".into(), params: json!({"name": "research"}) }).unwrap()),
        ("recipes.loading", build(&loading, &PageRef { page: "recipeCatalog".into(), params: json!({}) }).unwrap()),
        ("import", serde_json::to_value(import::page(&import_params, inspection)).unwrap()),
        (
            "event.view.changed",
            json!({"page": "vms", "params": {"filter": {"status": true}}, "model": page("vms", json!({"filter": {"status": true}}))}),
        ),
    ]
}

/// What a client sends: (file name, the JSON) – parsed here with the server's types
fn params_files() -> Vec<String> {
    vec!["initialize.params".into(), "vms.create.params".into()]
}

fn view_params_files() -> Vec<String> {
    vec!["views.get.params".into(), "views.subscribe.params".into()]
}

/// Compares (or with OMAF_UPDATE_GOLDEN writes) the golden files of `dir`; returns those that differ
fn compare(dir: &std::path::Path, goldens: Vec<(&'static str, Value)>) -> Vec<&'static str> {
    let update = std::env::var_os("OMAF_UPDATE_GOLDEN").is_some();
    std::fs::create_dir_all(dir).unwrap();
    let mut stale = Vec::new();
    for (name, value) in goldens {
        let file = dir.join(format!("{name}.json"));
        let text = serde_json::to_string_pretty(&value).unwrap() + "\n";
        if update {
            std::fs::write(&file, &text).unwrap();
            continue;
        }
        match std::fs::read_to_string(&file) {
            Ok(old) if serde_json::from_str::<Value>(&old).ok() == Some(value) => {}
            _ => stale.push(name),
        }
    }
    stale
}

#[test]
fn view_golden_files_match_the_types() {
    let stale = compare(&dir().join("views"), view_goldens());
    assert!(
        stale.is_empty(),
        "view golden files differ: {stale:?} – OMAF_UPDATE_GOLDEN=1 cargo test -p omaflake-service contract"
    );
}

#[test]
fn view_params_parse() {
    let read = |name: &str| -> Value {
        serde_json::from_str(&std::fs::read_to_string(dir().join("views").join(format!("{name}.json"))).unwrap())
            .unwrap()
    };
    let get: omaflake_core::views::PageRef = serde_json::from_value(read("views.get.params")).unwrap();
    assert_eq!(get.page, "newVm");
    #[derive(serde::Deserialize)]
    struct Sub {
        pages: Vec<omaflake_core::views::PageRef>,
    }
    let sub: Sub = serde_json::from_value(read("views.subscribe.params")).unwrap();
    assert_eq!(sub.pages.len(), 3);
    assert_eq!(sub.pages[0].params, json!({}), "params may be left out");
}

#[test]
fn golden_files_match_the_types() {
    let update = std::env::var_os("OMAF_UPDATE_GOLDEN").is_some();
    let dir = dir();
    std::fs::create_dir_all(&dir).unwrap();
    let mut stale = Vec::new();
    for (name, value) in goldens() {
        let file = dir.join(format!("{name}.json"));
        let text = serde_json::to_string_pretty(&value).unwrap() + "\n";
        if update {
            std::fs::write(&file, &text).unwrap();
            continue;
        }
        match std::fs::read_to_string(&file) {
            Ok(old) if serde_json::from_str::<Value>(&old).ok() == Some(value) => {}
            _ => stale.push(name),
        }
    }
    assert!(
        stale.is_empty(),
        "golden files differ from the API types: {stale:?} – if that is intended, run OMAF_UPDATE_GOLDEN=1 cargo test \
         -p omaflake-service contract, then the Swift tests, and update docs/api.md"
    );
}

#[test]
fn every_golden_file_is_known() {
    // A file nobody writes any more would keep the Swift side testing a shape the server no longer sends
    let known: Vec<String> =
        goldens().into_iter().map(|(n, _)| n.to_string()).chain(params_files()).map(|n| format!("{n}.json")).collect();
    for entry in std::fs::read_dir(dir()).unwrap().flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if entry.path().is_dir() && name == "views" {
            continue;
        }
        assert!(known.contains(&name), "testdata/api/{name} is not written by contract");
    }
    let known: Vec<String> = view_goldens()
        .into_iter()
        .map(|(n, _)| n.to_string())
        .chain(view_params_files())
        .map(|n| format!("{n}.json"))
        .collect();
    for entry in std::fs::read_dir(dir().join("views")).unwrap().flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        assert!(known.contains(&name), "testdata/api/views/{name} is not written by contract");
    }
}

#[test]
fn every_shown_page_is_served() {
    // A `ui.show` to a page `views.get` refuses leaves the UI loading forever (plan B138: "credential"); "guide" is
    // the UIs' own page
    fn shown(v: &Value, out: &mut Vec<String>) {
        match v {
            Value::Object(m) => {
                if m.get("method").and_then(Value::as_str) == Some("ui.show")
                    && let Some(p) = m.get("params").and_then(|p| p.get("page")).and_then(Value::as_str)
                {
                    out.push(p.to_string());
                }
                m.values().for_each(|x| shown(x, out));
            }
            Value::Array(a) => a.iter().for_each(|x| shown(x, out)),
            _ => {}
        }
    }
    let mut pages = Vec::new();
    for (_, value) in view_goldens() {
        shown(&value, &mut pages);
    }
    assert!(pages.iter().any(|p| p == "credential"));
    for p in pages {
        assert!(p == "guide" || super::views::PAGES.contains(&p.as_str()), "ui.show {p}: not in views::PAGES");
    }
}

#[test]
fn golden_values_read_back() {
    // What the server sends, it can also read (a Rust UI linking the API uses the same types)
    let check = |name: &str, value: Value| -> Result<(), String> {
        macro_rules! back {
            ($t:ty) => {{
                let parsed: $t = serde_json::from_value(value.clone()).map_err(|e| format!("{name}: {e}"))?;
                if serde_json::to_value(parsed).unwrap() != value {
                    return Err(format!("{name}: does not round-trip"));
                }
            }};
        }
        match name {
            "initialize.result" => back!(InitializeResult),
            "settings.get" => back!(SettingsAnswer),
            "vms.list" | "event.vms.changed" => back!(VmList),
            "vms.get" => back!(Vm),
            "images.list" | "event.images.changed" => back!(ImageList),
            "recipes.list" | "event.recipes.changed" => back!(RecipeList),
            "doctor.check" | "event.doctor.changed" => back!(DoctorReport),
            "jobs.list" => back!(Vec<JobDto>),
            "recipes.available" => back!(Available),
            _ => {}
        }
        Ok(())
    };
    for (name, value) in goldens() {
        check(name, value).unwrap();
    }
}

#[test]
fn client_params_parse() {
    let read = |name: &str| -> Value {
        serde_json::from_str(&std::fs::read_to_string(dir().join(format!("{name}.json"))).unwrap()).unwrap()
    };
    let init: InitializeParams = serde_json::from_value(read("initialize.params")).unwrap();
    assert_eq!(init.api_version, Some(API_VERSION));
    assert_eq!(init.language.as_deref(), Some("de"));
    assert_eq!(init.update_feed.as_deref(), Some("https://example.org/feed.json"));
    let create = read("vms.create.params");
    let settings: RecipeSettings = serde_json::from_value(create["settings"].clone()).unwrap();
    assert_eq!((settings.kind, settings.memory_gb, settings.disk_gb), (GuestKind::Nixos, 8, 64));
    assert_eq!((settings.audio, settings.display), (Some(true), None));
    assert_eq!(create["sharePath"], json!("/Volumes/Projects/research"));
    assert_eq!(create["start"], json!(true));
}
