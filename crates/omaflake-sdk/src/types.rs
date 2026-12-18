// SPDX-License-Identifier: AGPL-3.0-or-later
//! The API's types (docs/api.md §2–§7) – the stable contract, kept apart from the core's internal types so a change
//! inside the core never changes what clients see. JSON: camelCase, optional fields left out when unset, times ISO
//! 8601 UTC in whole seconds, sizes in bytes, paths absolute.
//!
//! Plain string enums the core's own models use too (`GuestKind`, `VmStatus`, `NetworkMode`, `DisplayMode`,
//! `StopResult`, `PrerequisiteItem`, `PrerequisiteStatus`, `RecipeSourceKind`) are in [`crate::models`];
//! `tests::core_enums_keep_their_names` pins their spelling so a change there breaks a test instead of the clients.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::models::{
    DisplayMode, GuestKind, NetworkMode, PrerequisiteItem, PrerequisiteStatus, RecipeSourceKind, StopResult, VmStatus,
};
use crate::text::Text;
use crate::time::Date;

/// The API version this server speaks (api.md §2)
pub const API_VERSION: u32 = 1;

// MARK: Session

/// `initialize` params
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InitializeParams {
    #[serde(default)]
    pub client: Option<String>,
    #[serde(default)]
    pub client_version: Option<String>,
    #[serde(default)]
    pub api_version: Option<u32>,
    /// The UI's language ("en", "de", …) – recipe descriptions in it where a recipe has one
    #[serde(default)]
    pub language: Option<String>,
    /// The app's update feed URL (Info.plist `OMUpdateFeedURL`) – `updates.check` reads it
    #[serde(default)]
    pub update_feed: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InitializeResult {
    pub api_version: u32,
    pub omaf_version: String,
    pub host: Host,
    pub data_folder: String,
    pub config_file: String,
    /// Which core this is (plan B165): a UI with its own `omaf` compares it and replaces a service of another one
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub core: Option<CoreIdentity>,
}

/// The running `omaf`: its resolved path, size and modification time (plan B165) – two cores of the same version
/// still differ (an app replaced in place)
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CoreIdentity {
    pub executable: String,
    pub size: u64,
    #[serde(with = "crate::time::iso8601_fractional")]
    pub modified: Date,
}

impl CoreIdentity {
    /// The executable at `path` (resolved), None when it cannot be read
    pub fn of(path: &std::path::Path) -> Option<CoreIdentity> {
        let path = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
        let meta = std::fs::metadata(&path).ok()?;
        Some(CoreIdentity {
            executable: path.to_string_lossy().into_owned(),
            size: meta.len(),
            // In milliseconds, as it travels – so a core compares equal with what it said in `initialize`
            modified: crate::time::whole_millis(crate::time::from_system_time(meta.modified().ok()?)?),
        })
    }

    /// This process's executable – as it is on disk now
    pub fn current() -> Option<CoreIdentity> {
        CoreIdentity::of(&std::env::current_exe().ok()?)
    }

    /// This process's executable as it was when the process started (its first call; `Server::new` makes it). A
    /// service must answer this: asked later, after its app was replaced in place, `current` reads the new file and
    /// an old service passes for the new one – the app then keeps it (2026-11-27: a new 0.8.1 build talked to the
    /// service of the 0.8.1 build before and showed its colours)
    pub fn at_start() -> Option<CoreIdentity> {
        static AT_START: std::sync::OnceLock<Option<CoreIdentity>> = std::sync::OnceLock::new();
        AT_START.get_or_init(CoreIdentity::current).clone()
    }
}

/// `service.restart`: the service ends once these jobs (waiting or running) are done – at once when 0
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ServiceRestart {
    pub jobs: usize,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Host {
    /// "aarch64-darwin", "aarch64-linux", …
    pub system: String,
    /// "macOS 27.0.1", "NixOS 26.05", …
    pub os: String,
}

// MARK: Jobs

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum JobKind {
    Build,
    MacosInstall,
    IpswDownload,
    BuilderInstallNix,
    /// Mount the Nix Store volume at /nix again and restore what mounts it at startup (`builder.mountNix`)
    BuilderMountNix,
    BuilderSetup,
    BuilderApply,
    BuilderCleanUp,
    /// Remove a Nix install the installer left half done (`builder.uninstallNix`, plan B160)
    BuilderUninstallNix,
    /// Add the user to Nix's trusted-users (`builder.trust`) – for a Nix omaflake did not install
    BuilderTrust,
    /// Does the Linux builder accept this Mac's builds? (`builder.check`, plan B175)
    BuilderCheck,
    /// Give the Linux builder a new disk when it refuses the Mac's builds (`builder.repair`, plan B175)
    BuilderRepair,
    /// Upgrade a running VM in place: the newer image's system copied in and switched to (`vms.upgrade {keep}`, plan
    /// B178)
    VmUpgrade,
    /// Install or update omaflake's QEMU (`qemu.install`, `nix profile`)
    QemuInstall,
    /// Set up everything NixOS guests need, one step after the other (`setup.nixos`, plan B160)
    Setup,
    /// Remove what nothing uses from this computer's Nix Store (`nix.cleanUp`, `nix-collect-garbage`, plan B149)
    NixCleanUp,
    /// Install or uninstall the `omaf` command (`doctor.installCli`, `doctor.uninstallCli`)
    CliInstall,
    Import,
    Export,
    DataMove,
    RecipeInstall,
    /// Install looks (`looks.install`, `looks.installRecommended`, plan B141)
    LookInstall,
    /// Install a module or key binding set (`modules.install`, plan B142)
    ModuleInstall,
    /// A running VM's diagnosis (`diagnostics.run`, plan B162)
    Diagnostics,
    /// Add a file a module needs to the Nix Store – unpacked, checked against its hash (`files.add`, plan B198)
    FileAdd,
    /// Hand a VM its modules' values – a runner's URL and token, a background (`vms.setup`, plan B206)
    VmSetup,
    /// Sign in to GitHub with omaflake's GitHub App: waits until the code is typed at GitHub (`github.login`, plan
    /// B212)
    GithubSignIn,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum JobState {
    Queued,
    Checking,
    Running,
    Finished,
    Failed,
    Cancelled,
}

impl JobState {
    /// Waiting or running
    pub fn is_active(self) -> bool {
        matches!(self, JobState::Queued | JobState::Checking | JobState::Running)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct JobProgress {
    /// Step of `total` (builds; 0 = no steps known)
    pub step: u32,
    pub total: u32,
    pub title: String,
    /// Units of the current step (bytes of a download, items of a copy)
    pub done: i64,
    pub of: i64,
    /// 0…1 overall
    pub fraction: f64,
}

/// A job (api.md §5)
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct JobDto {
    pub id: String,
    pub kind: JobKind,
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recipe: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub guest_kind: Option<GuestKind>,
    pub state: JobState,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub progress: Option<JobProgress>,
    #[serde(default, skip_serializing_if = "Option::is_none", with = "crate::time::iso8601::option")]
    pub started: Option<Date>,
    #[serde(default, skip_serializing_if = "Option::is_none", with = "crate::time::iso8601::option")]
    pub finished: Option<Date>,
    /// When the job last wrote a line (a stalled build shows it)
    #[serde(default, skip_serializing_if = "Option::is_none", with = "crate::time::iso8601::option")]
    pub last_output: Option<Date>,
    /// Lines so far (`jobs.log` reads them)
    pub log_lines: usize,
    /// Routine lines left out of the log (still in `logFile`)
    pub hidden_lines: usize,
    /// The newest line – what the job does now (the Doctor shows it in the row, plan B160)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_line: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub log_file: Option<String>,
    /// It can still be cancelled
    pub cancellable: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// `error` as a text (docs/api.md §3, §10.2) when it has a key – a UI shows it in its language
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error_text: Option<Text>,
}

// MARK: Job results (`result` of an ended job, per kind)

/// `build`
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BuildResult {
    pub image: String,
    /// Older images of its line removed (plan B52)
    pub removed: Vec<String>,
}

/// `recipe-install`
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InstallResult {
    /// The recipe versions written (empty: it was up to date)
    pub installed: Vec<String>,
}

/// `import`
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImportResult {
    pub kind: PackageKindDto,
    /// The VM's or the image's name; recipe ids for recipes (empty: nothing new)
    pub names: Vec<String>,
    pub notes: Vec<String>,
}

/// `export`
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExportResult {
    /// The package written
    pub path: String,
}

/// `data-move`
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DataMoveResult {
    pub data_folder: String,
}

/// `ipsw-download`
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IpswResult {
    pub file: String,
    pub version: String,
}

/// `macos-install`
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BaseResult {
    /// The base's folder
    pub base: String,
    /// It was there already
    pub existing: bool,
    /// Its first boot finished (it can build images)
    pub ready: bool,
}

/// `cli-install`: the link, and whether it is there now (installed) or was removed
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CliResult {
    pub link: String,
    pub installed: bool,
    /// What it did, in English
    pub message: String,
}

/// `builder-install-nix`, `builder-mount-nix`, `builder-setup`, `builder-apply`, `builder-clean-up`
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MessageResult {
    /// What it did, in English ("Linux builder: 18G → 28G free")
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct JobLog {
    pub lines: Vec<String>,
    /// The `from` of the next call
    pub next: usize,
}

// MARK: Events

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VmEnded {
    pub name: String,
    /// It was stopped through this server
    pub requested: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VmReady {
    pub name: String,
    pub via: Via,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct JobChanged {
    pub job: JobDto,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct JobLines {
    pub id: String,
    pub lines: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Level {
    Info,
    Warning,
    Error,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Message {
    pub text: String,
    pub level: Level,
}

/// How a VM answered: its agent reported in, or SSH answers
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Via {
    Agent,
    Ssh,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PackageKindDto {
    Vm,
    Image,
    Recipe,
}

// MARK: Errors and lists

/// A file this omaflake cannot read (too old, too new, damaged; plan B114)
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Unreadable {
    /// The VM, image or recipe it belongs to
    pub name: String,
    pub reason: String,
}

/// How many words omaflake IDs show, per kind (plan B111)
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct IdLengths {
    pub recipe: usize,
    pub image: usize,
    pub vm: usize,
}

// MARK: VMs

/// A VM (api.md §4.1)
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Vm {
    pub name: String,
    pub recipe: String,
    pub image: String,
    pub kind: GuestKind,
    pub system: String,
    pub status: VmStatus,
    /// An action on it is in progress in this server
    pub busy: bool,
    pub cpus: u32,
    #[serde(rename = "memoryGB")]
    pub memory_gb: u32,
    #[serde(rename = "diskGB")]
    pub disk_gb: u32,
    /// How large its disk is now (plan B205) – less than `diskGB` until the next start makes it larger; `diskGB` may
    /// go back down to it. Left out while it has no disk yet
    #[serde(rename = "diskGBNow", default, skip_serializing_if = "Option::is_none")]
    pub disk_gb_now: Option<u32>,
    pub network: NetworkMode,
    pub share: bool,
    /// The folder of its first volume – when `share` is on
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub share_path: Option<String>,
    /// Its volumes (plan B187)
    #[serde(default)]
    pub volumes: Vec<VmVolumeDto>,
    pub ephemeral: bool,
    /// NixOS guests: the forwarded SSH port
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ssh_port: Option<u16>,
    /// The guest user (SSH)
    pub user: String,
    pub audio: bool,
    pub microphone: bool,
    pub clipboard: bool,
    pub camera: bool,
    /// The host's MIDI devices in the VM (plan B161)
    pub midi: bool,
    /// NixOS guests: monitors, each in a window of its own (plan B171); 1 for macOS guests
    pub displays: u32,
    /// How a plain start (`vms.start` with `display: auto`) shows it
    pub display: DisplayMode,
    #[serde(with = "crate::time::iso8601")]
    pub created: Date,
    /// Its omaflake ID words (spec §11.11), as many as `idLengths.vm`
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub identity: Option<String>,
    /// Its whole omaflake ID (all words; UIs shorten it to `idLengths.vm`)
    pub omaflake_id: String,
    /// As the UI shows it
    pub label: String,
    /// macOS guests while running: NAT address
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub address: Option<String>,
    /// What the omaflake agent last reported (spec §11.9; the agent.json shape), while running
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent: Option<Value>,
    /// NixOS guests while running: QEMU's accelerator ("hvf", "kvm", or "tcg" – emulated, many times slower; plan B124)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub accelerator: Option<String>,
    /// The package's place when it runs from outside the data folder (plan B108)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub location: Option<String>,
    /// The newest image of its recipe's line
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub latest_image: Option<String>,
    pub upgradable: bool,
    /// Its modules' values (plan B206): what they ask for, what was given, whether the VM has it
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub modules: Vec<VmModuleDto>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VmList {
    pub vms: Vec<Vm>,
    pub unreadable: Vec<Unreadable>,
}

/// The runtime values of a recipe – what `vms.create` takes
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RecipeSettings {
    pub kind: GuestKind,
    pub cpus: u32,
    #[serde(rename = "memoryGB")]
    pub memory_gb: u32,
    #[serde(rename = "diskGB")]
    pub disk_gb: u32,
    pub network: NetworkMode,
    pub share: bool,
    pub ephemeral: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub audio: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub microphone: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clipboard: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub camera: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub midi: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display: Option<DisplayMode>,
    /// NixOS guests: monitors (plan B171); None = one
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub displays: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StopAnswer {
    pub result: StopResult,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VmSetAnswer {
    pub vm: Vm,
    pub takes_effect_at_next_start: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SshAnswer {
    pub argv: Vec<String>,
    pub shell_line: String,
}

/// `vms.wait`
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct WaitAnswer {
    pub via: Via,
}

/// `vms.log`
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LogLines {
    pub lines: Vec<String>,
}

/// `vms.share`
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PathAnswer {
    pub path: String,
}

/// `vms.nextName`
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NameAnswer {
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Limits {
    pub mac_max: usize,
    pub mac_running: Vec<String>,
}

// MARK: Images

/// A built image (api.md §4.2)
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImageDto {
    pub name: String,
    pub recipe: String,
    /// The recipe source it was built from (its id), when known
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    pub kind: GuestKind,
    pub system: String,
    pub revision: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub store_path: Option<String>,
    #[serde(with = "crate::time::iso8601")]
    pub created: Date,
    pub line: String,
    pub path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size_bytes: Option<i64>,
    /// Its omaflake ID as short as it can be
    pub label: String,
    /// Its whole omaflake ID (all words)
    pub omaflake_id: String,
    /// VM names using it
    pub instances: Vec<String>,
    /// It is the newest of its line
    pub current: bool,
    /// Its recipe evaluates to something else now (plan B73/B82); left out while that is not known (the freshness
    /// check runs `nix eval` in the background, and a recipe version that is gone has nothing to compare with)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub outdated: Option<bool>,
    /// The guest look it was built with (plan B135); left out for an image from before looks
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub look: Option<String>,
    /// The credential it was built with (its ID, plan B137); left out: this computer's values
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub credential: Option<String>,
    /// That credential's name when it was built
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub credential_name: Option<String>,
    /// The locale it was built with (its ID, plan B141) and its name then; left out: this computer's values
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub locale: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub locale_name: Option<String>,
    /// macOS: built from an unchained base (plan B184) – System Integrity Protection is off in it and its VMs;
    /// left out when false
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub unchained: bool,
    /// The modules' build fields it was built with (plan B206), by module ("author/name") and field
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub fields: BTreeMap<String, BTreeMap<String, Value>>,
    /// What its modules ask for when a VM is made of it (plan B206): its recipe's while that version is here, else what
    /// it kept at its build
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub module_fields: Vec<ModuleFieldsDto>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ImageList {
    pub images: Vec<ImageDto>,
    pub unreadable: Vec<Unreadable>,
}

// MARK: Recipes

/// One version of a recipe line (plan B111)
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VersionDto {
    pub id: String,
    pub source: String,
    #[serde(default, skip_serializing_if = "Option::is_none", with = "crate::time::iso8601::option")]
    pub added: Option<Date>,
    /// The line's newest version
    pub newest: bool,
    /// In a local folder source (edited in place, not a downloaded copy)
    pub live: bool,
    /// Images built from it
    pub images: Vec<String>,
    /// Its omaflake ID as short as it can be (`idLengths.recipe` words)
    pub label: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InstalledDto {
    pub source: String,
    pub version: String,
    #[serde(with = "crate::time::iso8601")]
    pub installed: Date,
}

/// A recipe (api.md §4.3): the recipe.toml values plus what omaflake knows about it
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RecipeDto {
    pub id: String,
    pub base: String,
    pub qualified: String,
    pub display_name: String,
    pub label: String,
    pub kind: GuestKind,
    pub systems: Vec<String>,
    pub runs_here: bool,
    pub cpus: u32,
    #[serde(rename = "memoryGB")]
    pub memory_gb: u32,
    #[serde(rename = "diskGB")]
    pub disk_gb: u32,
    pub network: NetworkMode,
    pub share: bool,
    pub ephemeral: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub author: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub audio: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub microphone: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clipboard: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub camera: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub midi: Option<bool>,
    /// In the session's language where the recipe has it
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    pub lab: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display: Option<DisplayMode>,
    pub tags: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub license: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub homepage: Option<String>,
    /// The source id it comes from
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    pub line: String,
    /// What tells it apart from a recipe of the same author/kind/name (plan B110)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub distinction: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub folder: Option<String>,
    /// Downloaded ones: from where, which version, when
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub installed: Option<InstalledDto>,
    /// Its line's current image
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image: Option<String>,
    /// The recipe changed since that image was built (plan B73/B82)
    pub outdated: bool,
    /// Its line's versions, newest first
    pub versions: Vec<VersionDto>,
    /// What it is made of (recipe v2, plan B142); None when its recipe.toml cannot be read
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parts: Option<RecipePartsDto>,
    /// The author's signature (plan B211): None when it has none (or one not valid for its content)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub signature: Option<SignatureDto>,
}

/// What a recipe is made of (plan B142): its modules (and whether each is here in a version it allows), its suggested
/// look and key binding sets, every key it binds, and what is wrong – `issues` that `block` a build (a part missing)
/// or are warnings (a need no module provides, incompatible modules, keys that overlap or break the key rule)
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RecipePartsDto {
    pub modules: Vec<ModuleUseDto>,
    /// The suggested look ("omaflake/omaflake"), and the installed look's id when it is here
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub look: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub look_id: Option<String>,
    pub keymaps: Vec<String>,
    pub bindings: Vec<crate::models::Binding>,
    pub issues: Vec<crate::models::Issue>,
    /// Modules that are not free software
    pub unfree: Vec<String>,
    pub requirements: crate::models::Requirements,
    pub locales: crate::models::LocaleRules,
    /// Files its modules need to be built, which nobody may pass on (plan B198: Xcode)
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub files: Vec<NeededFileDto>,
    /// What its modules ask for, at the build or for a VM (module.toml `[[fields]]`, plan B206)
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub fields: Vec<ModuleFieldsDto>,
}

/// A file a module needs to be built (module.toml `[[files]]`, module/v3, plan B198): a fixed-output path of the Nix
/// Store, filled once from a file of this computer – found by itself in the places the module names, or chosen
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NeededFileDto {
    /// The module's id ("omaflake.macos.xcode")
    pub module: String,
    /// Its name in the Nix Store ("Xcode.app")
    pub name: String,
    /// What it is, for people ("Xcode 27.2")
    pub title: String,
    /// Its path in the Nix Store (known from its name and hash)
    pub store_path: String,
    /// It is in the Nix Store
    pub present: bool,
    /// Not in the Nix Store, but found on this computer: what the build will add
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub found: Option<String>,
    /// The file names it looks for ("Xcode_27.2.xip", "Xcode.app")
    pub from: Vec<String>,
    /// Where it can be downloaded
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
}

/// What a module field holds (module.toml `[[fields]]` `type`, module/v4, plan B206)
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum FieldType {
    /// A line of text
    Text,
    /// A text that is never shown, logged or built into an image (a token, a key) – never `when = "build"`
    Secret,
    /// A file of this computer: for a build a fixed-output path of the Nix Store (Xcode); for a VM copied into it,
    /// the command gets its path in the guest
    File,
    /// One of `options`
    Choice,
    /// A whole number, within `min` and `max`
    Number,
    /// On or off
    Switch,
    /// Self-hosted GitHub runners through omaflake's GitHub App (module/v5, plan B212): rows of organisation, runner
    /// group and count (`GithubRunnerRow`); the setup command gets them with a fresh registration token per
    /// organisation – omaflake mints it on the host, the VM keeps none. Only `when = "always"` or `"create"`.
    GithubRunners,
}

/// One row of a `github-runners` field (plan B212): runners of one organisation
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GithubRunnerRow {
    pub org: String,
    /// The runner group; None: "Default"
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group: Option<String>,
    /// How many runners (1–8)
    pub count: i64,
}

impl FieldType {
    pub fn as_str(self) -> &'static str {
        match self {
            FieldType::Text => "text",
            FieldType::Secret => "secret",
            FieldType::File => "file",
            FieldType::Choice => "choice",
            FieldType::Number => "number",
            FieldType::Switch => "switch",
            FieldType::GithubRunners => "github-runners",
        }
    }
}

/// When a module field is given (module.toml `[[fields]]` `when`, module/v4, plan B206)
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum FieldWhen {
    /// On the build page: the value is built into the image – part of what the image is, visible to everyone who has it
    Build,
    /// Once, in the New VM form: handed to the VM at its first start
    Create,
    /// In the New VM form and later in the VM's settings: handed to the VM at once while it runs, else at its next start
    Always,
}

/// A value a module asks for (module.toml `[[fields]]`, module/v4, plan B206)
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModuleFieldDto {
    /// Its key – in the JSON the module's command reads, in the Nix module's `omaflake.fields` ("url", "seed")
    pub name: String,
    #[serde(rename = "type")]
    pub kind: FieldType,
    pub when: FieldWhen,
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title_de: Option<String>,
    /// What it is for, where to get it
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub help: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub help_de: Option<String>,
    /// An example in the empty field ("my-org or my-org/my-repo"); none: the form says whether it is needed
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub placeholder: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub placeholder_de: Option<String>,
    /// Needs a value (a default counts)
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub required: bool,
    /// The value while none is given (not for secrets and files)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default: Option<Value>,
    /// A choice's values
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub options: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub step: Option<i64>,
    /// A file's extensions ("png", "jpg"); empty: any
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub accept: Vec<String>,
    /// A secret kept for the VM after its command took it (in the Keychain or Secret Service); else it is forgotten
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub keep: bool,
}

impl ModuleFieldDto {
    pub fn title_in(&self, language: Option<&str>) -> &str {
        match (language, &self.title_de) {
            (Some("de"), Some(t)) => t,
            _ => &self.title,
        }
    }

    pub fn help_in(&self, language: Option<&str>) -> Option<&str> {
        match (language, &self.help_de) {
            (Some("de"), Some(h)) => Some(h),
            _ => self.help.as_deref(),
        }
    }

    pub fn placeholder_in(&self, language: Option<&str>) -> Option<&str> {
        match (language, &self.placeholder_de) {
            (Some("de"), Some(p)) => Some(p),
            _ => self.placeholder.as_deref(),
        }
    }
}

/// One module's fields in a recipe (plan B206)
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModuleFieldsDto {
    /// The module's id ("omaflake.macos.github-runner")
    pub module: String,
    /// The module as the recipe names it ("omaflake/github-runner") – the key of its values in the API
    pub reference: String,
    /// The module's title ("GitHub Actions runner")
    pub title: String,
    /// The command in the guest that takes the VM's values (module.toml `[setup].command`)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub command: Option<String>,
    pub fields: Vec<ModuleFieldDto>,
}

/// A VM's values of one module (plan B206): what it was given, and whether the VM has them yet
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VmModuleDto {
    pub module: String,
    pub reference: String,
    pub title: String,
    /// When its command last took the values; None: not yet (since the VM was created, reset or upgraded)
    #[serde(default, skip_serializing_if = "Option::is_none", with = "crate::time::iso8601::option")]
    pub applied: Option<Date>,
    /// Values wait to be handed to the VM (at once while it runs, else at its next start)
    pub pending: bool,
    /// Required fields without a value (names) – nothing is handed over until they have one
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub missing: Vec<String>,
    /// The values given (never a secret's)
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub values: BTreeMap<String, Value>,
    /// The secrets it has a value for (names)
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub secrets: Vec<String>,
    /// Its fields for a VM (`create` and `always`)
    pub fields: Vec<ModuleFieldDto>,
}

/// A module as a recipe uses it
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModuleUseDto {
    /// "omaflake/latex", with the versions the recipe allows ("omaflake/latex ≥ 1.0.0")
    pub reference: String,
    /// The module here: its title and version (None: not here, or not in a version the recipe allows)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub provides: Vec<String>,
    /// The modes of its program (module.toml `[modes]`, plan B147)
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub modes: BTreeMap<String, crate::models::ModuleMode>,
}

/// `recipes.list` and the `recipes.changed` event
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RecipeList {
    pub recipes: Vec<RecipeDto>,
    pub lines: BTreeMap<String, Vec<VersionDto>>,
    pub id_lengths: IdLengths,
    #[serde(rename = "qemuGL")]
    pub qemu_gl: bool,
    pub unreadable: Vec<Unreadable>,
    /// Lab recipes are left out (developer mode off and no `all`)
    pub lab_hidden: bool,
}

/// A recipe source (api.md §4.4)
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SourceDto {
    pub id: String,
    pub kind: RecipeSourceKind,
    pub location: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    pub display_name: String,
    pub enabled: bool,
    pub private: bool,
    pub official: bool,
    /// A private repository's token is in the system keychain (false for public sources)
    pub has_token: bool,
}

/// An entry of a source's catalog.json (spec §11.3) plus where it comes from
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CatalogRecipeDto {
    pub id: String,
    pub author: String,
    pub kind: GuestKind,
    pub name: String,
    /// In the session's language where the catalog has it
    pub description: String,
    pub tags: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub license: Option<String>,
    pub lab: bool,
    pub systems: Vec<String>,
    /// What is in it (recipe v2, plan B142): its modules, suggested look and key binding sets, as references with the
    /// versions they allow ("omaflake/latex ≥ 1.0.0")
    pub modules: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub look: Option<String>,
    pub keymaps: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub homepage: Option<String>,
    pub version: String,
    /// The recipe's files as catalog.json lists them
    pub files: Vec<CatalogFileDto>,
    pub source: String,
    pub runs_here: bool,
    /// The author's signature (plan B211): None when it has none (or one not valid for its content)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub signature: Option<SignatureDto>,
}

/// An author's signature of a recipe or part (plan B211): valid for its content. Shown as "verified" when the key is
/// the one known for its author (the first seen, `authors.list`); it changes nothing else.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SignatureDto {
    /// The signing key's fingerprint, as `ssh-keygen -l` shows it ("SHA256:…")
    pub fingerprint: String,
    /// The key known for its author; false: valid, but another key than theirs
    pub known: bool,
}

/// An organisation omaflake's GitHub App is installed in (plan B212), with its runner groups
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GithubOrgDto {
    pub login: String,
    /// "Default" first; others only on GitHub Team and above
    #[serde(default)]
    pub groups: Vec<String>,
}

/// A device flow under way (plan B212): the code to type at `verificationUri` until `expires`
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GithubPendingDto {
    pub user_code: String,
    pub verification_uri: String,
    #[serde(with = "crate::time::iso8601")]
    pub expires: crate::time::Date,
}

/// `github.status` (plan B212): the sign-in with omaflake's GitHub App
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GithubStatusDto {
    /// This omaflake has a GitHub App (its client ID)
    pub available: bool,
    /// Who is signed in; None: nobody
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub login: Option<String>,
    /// The organisations the app is installed in
    #[serde(default)]
    pub orgs: Vec<GithubOrgDto>,
    /// When they were read
    #[serde(default, skip_serializing_if = "Option::is_none", with = "crate::time::iso8601::option")]
    pub checked: Option<crate::time::Date>,
    /// A sign-in waiting for its code
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pending: Option<GithubPendingDto>,
    /// Where the app is installed in more organisations
    pub install_url: String,
}

/// A key known for an author (`authors.list`, plan B211): the first valid signature's
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AuthorKeyDto {
    pub author: String,
    /// "SHA256:…"
    pub fingerprint: String,
    /// "ssh-ed25519 AAAA…"
    pub key: String,
    /// When it was first seen; none for a key that ships with omaflake
    #[serde(default, with = "crate::time::iso8601::option", skip_serializing_if = "Option::is_none")]
    pub seen: Option<Date>,
    /// It ships with omaflake: only this key counts for the author, and it cannot be forgotten
    #[serde(default)]
    pub shipped: bool,
}

/// `authors.list`
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AuthorsAnswer {
    pub authors: Vec<AuthorKeyDto>,
}

/// A file of a catalog entry
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CatalogFileDto {
    /// Relative to the recipe's folder
    pub path: String,
    pub size: u64,
    pub sha256: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecipeUpdate {
    /// The installed recipe that has a newer version
    pub id: String,
    pub recipe: CatalogRecipeDto,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Available {
    pub offered: Vec<CatalogRecipeDto>,
    pub updates: Vec<RecipeUpdate>,
    pub suggested: Vec<CatalogRecipeDto>,
    pub errors: BTreeMap<String, String>,
}

/// `recipes.pruneVersions`
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Pruned {
    /// The recipe versions removed
    pub removed: Vec<String>,
}

/// `recipes.removeLine`
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LineRemoval {
    /// The versions removed
    pub removed: Vec<String>,
    /// The versions kept (images use them, or they live in a local folder)
    pub kept: Vec<String>,
}

/// `sources.check`
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SourceChecks {
    /// Source id → its check
    pub results: BTreeMap<String, SourceCheck>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SourceAdded {
    pub source: SourceDto,
    pub note: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SourceCheck {
    pub ok: bool,
    pub note: String,
}

// MARK: Doctor

/// One check of the Doctor (api.md §4.4)
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PrerequisiteDto {
    pub item: PrerequisiteItem,
    pub status: PrerequisiteStatus,
    /// What the check is about, in English (UIs translate by `item`)
    pub title: String,
    pub required: bool,
    pub detail: String,
    pub hint: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub install: Option<String>,
    pub settable_path: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub free_bytes: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub needed_bytes: Option<i64>,
    /// The Nix Store's size where it is a volume of its own (plan B149)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub used_bytes: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_user: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected_user: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MacOsReleaseDto {
    pub version: String,
    pub build: String,
    pub url: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bytes: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct PerKind<T> {
    pub nixos: T,
    pub macos: T,
}

/// `doctor.check` and the `doctor.changed` event
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DoctorReport {
    pub prerequisites: Vec<PrerequisiteDto>,
    pub nixos_preflight: Vec<PrerequisiteDto>,
    pub macos_preflight: Vec<PrerequisiteDto>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub latest_release: Option<MacOsReleaseDto>,
    pub build_blockers: PerKind<Vec<PrerequisiteDto>>,
    pub start_blockers: PerKind<Vec<PrerequisiteDto>>,
    /// Items that need attention (the Doctor's warning badge)
    pub issues: usize,
    /// Something every feature needs is missing
    pub requirements_missing: bool,
    /// A macOS base exists (needed to build macOS images)
    pub has_mac_base: bool,
    /// The guest user of the macOS base
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mac_base_user: Option<String>,
    /// This Mac's nix-darwin system comes from omaflake's image flake – `builder.apply` without `force` refuses to
    /// replace one that does not
    pub builder_system_is_omaflakes: bool,
    /// The `omaf` command's link: what `doctor.installCli` creates and `doctor.uninstallCli` removes
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cli: Option<CliLinkDto>,
    #[serde(with = "crate::time::iso8601")]
    pub checked: Date,
}

/// The `omaf` command's link (plan B122)
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CliLinkDto {
    /// Where Install puts it: `/usr/local/bin/omaf` (macOS), `~/.local/bin/omaf` (Linux)
    pub link: String,
    /// This omaflake's `omaf`, the link's target; absent when the core does not run as `omaf` (no Install)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<String>,
    /// omaflake's link is there (Uninstall)
    pub installed: bool,
    /// A file that is not omaflake's is in the way (Install refuses)
    pub blocked: bool,
    /// The link's folder is on the user's PATH
    pub on_path: bool,
    /// Install and Uninstall ask for an administrator (macOS)
    pub admin: bool,
}

// MARK: Settings and updates

/// config.json's settings with their defaults applied (api.md §7 `settings.get`)
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SettingsDto {
    pub developer_mode: bool,
    pub check_for_updates: bool,
    pub notifications: bool,
    pub keep_recipe_versions: bool,
    /// Recipes whose author did not sign them carry no warning (plan B211); off by default
    #[serde(default)]
    pub allow_unverified_authors: bool,
    /// The help switch (plan B148): explanations shown
    pub help: bool,
    /// The volumes in the Mac's Finder: `~/omaflake` with a link to each, in the sidebar (plan B200)
    #[serde(default = "yes")]
    pub volumes_in_finder: bool,
    /// Where that folder goes (plan B200); left out: the data folder
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub volumes_folder: Option<String>,
    /// Its name in the Finder; left out: "omaflake volumes" ("omaflake Platten" in German)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub volumes_name: Option<String>,
    /// The folder itself, as it is now (`<volumesFolder or data folder>/volumes.localized`)
    #[serde(default)]
    pub volumes_folder_in_use: String,
    /// This computer's keyboard (plan B141): the physical one, preset for new locales; left out: as the system says
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub host_keyboard: Option<String>,
    /// The locale new images get unless another is chosen (`locales.list`); left out: none – this computer's values
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_locale: Option<String>,
    /// The credential new images get unless another is chosen (`credentials.list`); left out: there is none
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_credential: Option<String>,
    /// The look new images get unless another is chosen (`looks.list`, plan B141); left out: none is installed
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_look: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub flake: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub qemu: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub nix: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub runner: Option<String>,
    /// The image flake in use (the setting, `VM_FLAKE` or the bundled one)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub flake_in_use: Option<String>,
    pub data_folder: String,
}

/// Guest values: the overrides in config.json (each optional) or this computer's (`guestDefaults`, all set)
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GuestValues {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub full_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub email: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub time_zone: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub locale: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub keyboard: Option<String>,
    /// Before settings v4 the guests' look (plan B135); now always unset – the default look is `defaultLook`, an
    /// installed look's id (plan B141)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub look: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Keyboard {
    pub code: String,
    /// The locale whose name it carries ("de_CH")
    pub locale: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Choices {
    pub time_zones: Vec<String>,
    pub locales: Vec<String>,
    pub keyboards: Vec<Keyboard>,
    /// The guests' looks (plan B135)
    #[serde(default)]
    pub looks: Vec<Look>,
}

/// A macOS base (`bases.list`, plan B137)
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BaseDto {
    /// "mac-base-26A434"
    pub name: String,
    pub path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub os_build: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user: Option<String>,
    /// Installed completely
    pub ready: bool,
    /// New macOS images are built from it
    pub newest: bool,
    #[serde(default, skip_serializing_if = "Option::is_none", with = "crate::time::iso8601::option")]
    pub created: Option<Date>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size_bytes: Option<i64>,
    /// The credential its user was created from or assigned (plan B139); None: not known yet
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub credential: Option<String>,
    /// That credential's name when it was set
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub credential_name: Option<String>,
    /// omaflake's own SSH key is in the guest (plan B160, B166) – false for bases from before it
    #[serde(default)]
    pub own_key: bool,
    /// The macOS version ("27.0.1") when it was known at creation
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    /// An active job uses it (a macOS image build, or a new base replacing it): it cannot be removed now
    #[serde(default)]
    pub in_use: bool,
    /// An unchained base (`mac-unchained-…`, plan B184): System Integrity Protection is off in it and in every image
    /// and VM made from it; left out when false
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub unchained: bool,
}

/// A look omaflake can use (`looks.list`, plan B141): installed from a source, or in a local folder source
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LookDto {
    /// `"<author>.look.<name>"`
    pub id: String,
    /// `"<author>/<name>"`
    pub reference: String,
    pub author: String,
    pub name: String,
    pub title: String,
    pub description: String,
    pub tags: Vec<String>,
    /// "dark" | "light"; None for a plain look
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub appearance: Option<String>,
    pub plain: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub swatches: Option<crate::models::Swatches>,
    /// `RecipeSource::id`
    pub source: String,
    pub source_name: String,
    /// By omaflake from its own catalog
    pub official: bool,
    /// In the data folder (false: a local folder source's, used as it is there)
    pub installed: bool,
    /// Its source offers a newer version
    pub update: bool,
    pub is_default: bool,
    /// Installed but cannot be read (why); then the rest is its source's entry, and `update` replaces it
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub broken: Option<String>,
    /// The images built with it
    pub images: Vec<String>,
    /// The author's signature (plan B211): None when it has none (or one not valid for its content)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub signature: Option<SignatureDto>,
}

/// A module or a key binding set – here, or offered by a source's catalog (`modules.list`, plan B142)
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PartDto {
    /// `"<author>.<platform>.<name>"` (a module) or `"<author>.keymap.<name>"`
    pub id: String,
    /// `"<author>/<name>"`
    pub reference: String,
    /// "module" | "keymap"
    pub kind: String,
    /// A module's platform
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub platform: Option<GuestKind>,
    pub title: String,
    pub description: String,
    pub version: String,
    pub tags: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub provides: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub needs: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub enhances: Vec<String>,
    /// A module's actions with their default keys; a key binding set's keys (`"<module> <action>"` → key)
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub keys: BTreeMap<String, String>,
    pub unfree: bool,
    pub source: String,
    pub source_name: String,
    pub official: bool,
    /// In the data folder (false: a local folder source's – or, offered, not here)
    pub installed: bool,
    /// Its source offers a newer version
    pub update: bool,
    /// Installed but cannot be read (why – an older format, say); then the rest is its source's entry, and `update`
    /// replaces it
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub broken: Option<String>,
    /// Installed, but its files are not what was installed (changed by hand, or mixed up by an install); `update` then
    /// installs it again
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub changed: bool,
    /// The recipes here made of it (their names)
    pub recipes: Vec<String>,
    /// The author's signature (plan B211): None when it has none (or one not valid for its content)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub signature: Option<SignatureDto>,
}

/// `modules.list` (plan B142): the modules and key binding sets here, what the catalogs fetched last offer besides
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModulesAnswer {
    pub parts: Vec<PartDto>,
    pub offered: Vec<PartDto>,
    /// (id, why it cannot be read)
    pub unreadable: Vec<(String, String)>,
    pub fetched: bool,
}

/// A look a source's catalog offers that is not here (`looks.list`)
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OfferedLookDto {
    pub id: String,
    pub reference: String,
    pub author: String,
    pub name: String,
    pub title: String,
    pub description: String,
    pub tags: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub appearance: Option<String>,
    pub plain: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub swatches: Option<crate::models::Swatches>,
    pub source: String,
    pub source_name: String,
    pub official: bool,
    /// The author's signature (plan B211): None when it has none (or one not valid for its content)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub signature: Option<SignatureDto>,
}

/// `looks.list`
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LooksAnswer {
    pub looks: Vec<LookDto>,
    /// What the sources' catalogs offer besides – empty while they were not fetched in this session
    pub offered: Vec<OfferedLookDto>,
    /// Looks here that cannot be read: (id, message)
    pub unreadable: Vec<(String, String)>,
    /// The catalogs were fetched in this session
    pub fetched: bool,
}

/// A volume (`volumes.list`, plan B187): a folder of this computer that VMs share
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VolumeDto {
    pub name: String,
    /// Its folder on this computer
    pub folder: String,
    /// A folder the user chose (not `share/<name>` in the data folder)
    pub custom: bool,
    /// The VMs that have it, with the name they see it under
    pub vms: Vec<VolumeVmDto>,
    /// A vault (plan B188): an encrypted container, its files at its folder only while it is unlocked
    #[serde(default)]
    pub vault: bool,
    #[serde(default)]
    pub unlocked: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VolumeVmDto {
    pub vm: String,
    /// The name in the VM: it sees the volume at `/Volumes/<mount>`
    pub mount: String,
}

/// A volume of a VM (plan B187)
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VmVolumeDto {
    pub volume: String,
    /// The name in the VM: `/Volumes/<mount>`
    pub mount: String,
    /// The user named it (otherwise it is the folder's name)
    pub named: bool,
    pub folder: String,
}

/// A network between VMs (`networks.list`, plan B170, spec §11.12)
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NetworkDto {
    pub name: String,
    /// "10.231.1.0/24"
    pub subnet: String,
    /// The switch's own address (`.1`)
    pub switch_address: String,
    /// Its switch runs
    pub running: bool,
    pub members: Vec<NetworkMemberDto>,
}

/// A tunnel (plan B224) as `tunnels.list` gives it: made by hand, or automatic from a Docker VM's published ports
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TunnelDto {
    pub id: String,
    /// A VM, or "mac" – this computer
    pub from: String,
    pub to: String,
    pub port: u16,
    pub to_port: u16,
    pub on: bool,
    /// "open", "off", "conflict" (its port is taken on that side) or "noNetwork" (the VMs share none)
    pub state: String,
    /// Made from a Docker VM's published ports
    pub auto: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub container: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub network: Option<String>,
}

/// A VM in a network
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NetworkMemberDto {
    pub vm: String,
    pub address: String,
    pub mac: String,
    /// Its card is connected to the running switch
    pub connected: bool,
    /// Bytes from the VM / to the VM since the switch started
    pub rx_bytes: u64,
    pub tx_bytes: u64,
}

/// A profile (`profiles.list`, plan B142): CPU cores and RAM a new VM gets
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProfileDto {
    pub id: String,
    pub name: String,
    pub cpus: u32,
    #[serde(rename = "memoryGB")]
    pub memory_gb: u32,
    pub is_default: bool,
}

/// A locale (`locales.list`, plan B141): language and region, time zone, the guest's keyboards
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LocaleDto {
    pub id: String,
    pub name: String,
    pub locale: String,
    pub time_zone: String,
    pub keyboards: Vec<String>,
    pub is_default: bool,
    /// The images built with it
    pub images: Vec<String>,
}

/// A credential (plan B137) – `credentials.list`; its password never leaves the secret store
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CredentialDto {
    pub id: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub full_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub email: Option<String>,
    /// A password is stored (macOS builds need none asked)
    pub has_password: bool,
    /// It is the settings' default
    pub is_default: bool,
}

/// `credentials.add` / `credentials.update`: the credential and, when a password went to a file, where (no keyring)
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CredentialAnswer {
    pub credential: CredentialDto,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Look {
    pub name: String,
    /// "Rosé Pine Dawn"
    pub title: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SettingsAnswer {
    pub settings: SettingsDto,
    pub guest_defaults: GuestValues,
    pub choices: Choices,
    pub is_default_data_folder: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReleaseDto {
    pub version: String,
    pub url: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sha256: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notes: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub page: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum UpdateState {
    NoFeed,
    UpToDate,
    Available,
    Off,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpdateAnswer {
    pub state: UpdateState,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub release: Option<ReleaseDto>,
}

// MARK: Packages

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConflictDto {
    /// A VM of that name is here already
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vm_name: Option<String>,
    /// The first free name to import it under instead
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub suggested_name: Option<String>,
    /// The same image is here already
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Inspection {
    pub kind: PackageKindDto,
    pub valid: bool,
    /// Why it is not valid – a text of the views (docs/api.md §10.2; the core's English message has no key yet)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<crate::text::Text>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub conflict: Option<ConflictDto>,
    pub network_volume: bool,
}

fn yes() -> bool {
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn s<T: Serialize>(v: T) -> Value {
        serde_json::to_value(v).unwrap()
    }

    #[test]
    fn core_enums_keep_their_names() {
        assert_eq!(s(GuestKind::Macos), json!("macos"));
        assert_eq!(s(VmStatus::Running), json!("running"));
        assert_eq!(s(NetworkMode::Isolated), json!("isolated"));
        assert_eq!(s(DisplayMode::Gpu), json!("gpu"));
        assert_eq!(s(StopResult::AlreadyStopped), json!("alreadyStopped"));
        assert_eq!(s(StopResult::ForcedOff), json!("forcedOff"));
        assert_eq!(s(PrerequisiteItem::BuilderRunning), json!("builderRunning"));
        assert_eq!(s(PrerequisiteItem::SshKey), json!("sshKey"));
        assert_eq!(s(PrerequisiteStatus::Limited), json!("limited"));
        assert_eq!(s(RecipeSourceKind::Github), json!("github"));
        assert_eq!(s(RecipeSourceKind::Url), json!("url"));
        assert_eq!(s(JobKind::BuilderCleanUp), json!("builder-clean-up"));
        assert_eq!(s(JobKind::NixCleanUp), json!("nix-clean-up"));
        assert_eq!(s(JobKind::FileAdd), json!("file-add"));
        assert_eq!(s(JobKind::CliInstall), json!("cli-install"));
        assert_eq!(s(JobKind::MacosInstall), json!("macos-install"));
        assert_eq!(s(JobKind::Diagnostics), json!("diagnostics"));
        assert_eq!(s(UpdateState::NoFeed), json!("noFeed"));
    }

    #[test]
    fn job_leaves_out_what_is_unset() {
        let job = JobDto {
            id: "j1".into(),
            kind: JobKind::Build,
            title: "Build dev".into(),
            recipe: Some("omaflake.nixos.dev".into()),
            guest_kind: Some(GuestKind::Nixos),
            state: JobState::Queued,
            progress: None,
            started: None,
            finished: None,
            last_output: None,
            log_lines: 0,
            hidden_lines: 0,
            last_line: None,
            log_file: None,
            cancellable: true,
            result: None,
            error: None,
            error_text: None,
        };
        assert_eq!(
            s(&job),
            json!({"id": "j1", "kind": "build", "title": "Build dev", "recipe": "omaflake.nixos.dev",
                   "guestKind": "nixos", "state": "queued", "logLines": 0, "hiddenLines": 0, "cancellable": true})
        );
        let back: JobDto = serde_json::from_value(s(&job)).unwrap();
        assert_eq!(back, job);
    }

    #[test]
    fn vm_uses_the_documented_keys() {
        let vm = Vm {
            name: "research".into(),
            recipe: "omaflake.nixos.dev@a".into(),
            image: "omaflake.nixos.dev@b".into(),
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
            share_path: Some("/s".into()),
            volumes: vec![],
            ephemeral: false,
            ssh_port: Some(2201),
            user: "alex".into(),
            audio: true,
            microphone: false,
            clipboard: true,
            camera: false,
            midi: false,
            displays: 1,
            display: DisplayMode::Gpu,
            created: crate::time::parse_date("2026-10-20T08:00:00Z").unwrap(),
            identity: Some("amber-lake".into()),
            omaflake_id: "vm:research:amber-lake".into(),
            label: "research".into(),
            address: None,
            agent: None,
            accelerator: None,
            location: None,
            latest_image: Some("omaflake.nixos.dev@c".into()),
            upgradable: true,
            modules: vec![],
        };
        let v = s(&vm);
        for key in ["memoryGB", "diskGB", "sshPort", "sharePath", "omaflakeId", "latestImage"] {
            assert!(v.get(key).is_some(), "{key}");
        }
        assert_eq!(v["created"], json!("2026-10-20T08:00:00Z"));
        assert!(v.get("address").is_none() && v.get("agent").is_none());
        let settings: RecipeSettings = serde_json::from_value(json!({"kind": "nixos", "cpus": 2, "memoryGB": 4,
            "diskGB": 20, "network": "none", "share": false, "ephemeral": true}))
        .unwrap();
        assert_eq!(settings.memory_gb, 4);
        assert_eq!(s(&settings).get("audio"), None);
    }
}
