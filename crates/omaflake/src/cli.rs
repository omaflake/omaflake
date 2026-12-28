// SPDX-License-Identifier: AGPL-3.0-or-later
//! The command line of `omaf` (port of the swift-argument-parser declarations in Sources/omaf/*.swift), read by
//! `kernoid-runtime`'s `cli`: the same commands, options, flags, defaults and help texts. Names follow
//! swift-argument-parser's (camelCase properties → kebab-case options, value names as the property names); `--x/--no-x`
//! inversions are a pair of flags of which the last one wins.
//!
//! testdata/ holds the interface as text and many command lines with what they are read as (`main.rs`, tests).

use kernoid_runtime::commands;

commands! {
    /// Clean NixOS and macOS VMs from Nix recipes.
    pub struct Cli {
        #[arg(command)]
        pub command: Command,
    }
}

commands! {
    pub enum Command {
        // "flavors": the name before the rename (plan B92)
        /// Recipes from your sources: list them, install and remove them (spec §11.3).
        #[command(alias = "flavors")]
        Recipes {
            #[arg(flatten)]
            args: Recipes,
        },
        /// Where recipes come from: GitHub repositories (also private), HTTPS folders and local folders.
        Sources(Option<SourcesCommand>),
        /// Build a recipe's image (NixOS: nix build <flake>#images.<recipe>; macOS: from a base, spec §6.5).
        Build {
            #[arg(flatten)]
            args: Build,
        },
        /// Credentials: who you are in a guest – user, full name, e-mail and a password, kept for macOS bases and
        /// builds.
        Credentials(Option<CredentialsCommand>),
        /// Looks: how the guests look – install them from your sources, remove them, choose the default.
        Looks(Option<LooksCommand>),
        /// Locales: where a guest lives – language and region, time zone, one to three keyboards.
        Locales(Option<LocalesCommand>),
        /// Modules and key bindings: what recipes are made of – install them from your sources, remove them.
        Modules(Option<ModulesCommand>),
        /// Authors' keys: the key of each author's first valid signature – recipes and parts signed with it are shown
        /// as verified.
        Authors(Option<AuthorsCommand>),
        /// Your own catalog: start one from omaflake's template, make a key to sign its entries (plan B216).
        Catalog(CatalogCommand),
        /// GitHub: sign in with omaflake's GitHub App, for runner VMs – omaflake makes their registration tokens.
        Github(Option<GithubCommand>),
        /// Profiles: CPU cores and RAM a new VM gets – create them, choose the default.
        Profiles(Option<ProfilesCommand>),
        // Plan B170, spec §11.12
        /// Networks between VMs: each member gets a second network card on a switch omaflake runs (its own NAT stays).
        #[command(alias = "net")]
        Networks(Option<NetworksCommand>),
        // Plan B224
        /// Tunnels: a VM's port on the localhost of another VM or of this computer – made by hand, or a Docker VM's
        /// published ports for every other member of its networks.
        Tunnels(Option<TunnelsCommand>),
        // Plan B187
        /// Volumes: folders of this computer that VMs share – a VM has none, one or several, each at /Volumes/<name> in
        /// the guest.
        #[command(alias = "vol")]
        Volumes(Option<VolumesCommand>),
        /// Files modules need to be built, which nobody may pass on (Xcode): which are there, and adding one to the Nix
        /// Store.
        Files(Option<FilesCommand>),
        /// macOS bases: install from Apple's IPSW with a credential, or assign one.
        #[command(name = "macos")]
        MacOs(MacOsCommand),
        /// Built images (Vorlagen): list them, remove one.
        Images(Option<ImagesCommand>),
        /// Create an instance (NixOS: overlay on the current image; macOS: APFS clone of it).
        New {
            #[arg(flatten)]
            args: New,
        },
        /// Change an instance's sound, microphone, clipboard, camera and MIDI (from its next start).
        Set {
            #[arg(flatten)]
            args: Set,
        },
        /// Start an instance (without a window by default).
        Start {
            #[arg(flatten)]
            args: Start,
        },
        /// Shut down cleanly; force off after the timeout.
        Stop {
            #[arg(flatten)]
            args: Stop,
        },
        /// Reset: delete the instance's state and start over from its image.
        Reset {
            #[arg(flatten)]
            args: DestroyArg,
        },
        /// Upgrade to the recipe's current image (the old state is deleted; --keep: a running VM keeps its files).
        Upgrade {
            #[arg(flatten)]
            args: UpgradeArgs,
        },
        // Plan B206
        /// The values of a VM's modules that can change after it was created – a runner's URL and token: asked here,
        /// handed to the module in the VM over SSH (at once while it runs, else at its next start), never written to
        /// Nix or a log.
        Settings {
            #[arg(flatten)]
            args: SettingsArgs,
        },
        /// Delete an instance (its share folder stays).
        #[command(name = "rm")]
        Remove {
            #[arg(flatten)]
            args: DestroyArg,
        },
        /// Instances with status.
        List {
            #[arg(flatten)]
            args: List,
        },
        /// Copy a VM, an image or a recipe as a package into a folder (an external disk, a NAS, a local folder).
        ///
        /// A VM goes back to the same person (it carries their user, keys and data); recipes are what people share.
        /// Packages are folders the Finder shows as one file – copying one by hand is just as good.
        Export(ExportCommand),
        /// Import a package (.omaflake-vm, .omaflake-image, .omaflake-recipe) or a folder of recipes – always as a copy
        /// into the data folder.
        ///
        /// A VM comes back as the same VM; when its name is taken, import it under another --name (a second VM with its
        /// own SSH port and macOS machine identity). The same image or recipes that are here already are replaced only
        /// with --replace. The source is never changed. To run a VM from where it is instead: omaf external add.
        Import {
            #[arg(flatten)]
            args: Import,
        },
        /// VMs that run from where their package is (an external disk, a stick, a NAS, a folder).
        External(Option<ExternalCommand>),
        /// Connect via SSH as the guest user (requires ssh-agent or a key).
        #[command(name = "ssh")]
        Ssh {
            #[arg(flatten)]
            args: Ssh,
        },
        /// Wait until the instance's SSH server responds.
        Wait {
            #[arg(flatten)]
            args: Wait,
        },
        /// Show what the VM's omaflake agent reports (NixOS guests): hello and status.
        Agent {
            #[arg(flatten)]
            args: Agent,
        },
        /// Check a running VM's features (agent, SSH, clipboard, share folder, network, sound, …) and write a log.
        Diagnose {
            #[arg(flatten)]
            args: Diagnose,
        },
        /// Show the instance's serial console.
        Log {
            #[arg(flatten)]
            args: Log,
        },
        /// Show/set settings in ~/.omaflake/config.json.
        Config {
            #[arg(flatten)]
            args: Config,
        },
        /// Check what this computer brings and whether NixOS and macOS images can be built (preflight).
        Doctor {
            #[arg(flatten)]
            args: Doctor,
        },
        /// Linux builder: apply omaflake's builder host, clean up its disk (runs sudo).
        Builder(BuilderCommand),
        // New in the Rust CLI (docs/api.md §1)
        /// Serve the core API (JSON-RPC 2.0, one object per line) on stdin/stdout, or with --socket as the core service
        /// every interface shares (docs/api.md).
        Serve {
            #[arg(flatten)]
            args: Serve,
        },
        // Plan B120
        /// The core service (omaf serve --socket): install it as a user agent, start, stop, status.
        Service(ServiceCommand),
        // New in the Rust CLI (docs/api.md §1)
        /// Run a single core API request and print its result as JSON (docs/api.md).
        Call {
            #[arg(flatten)]
            args: Call,
        },
        // Plan B121
        /// The terminal interface: VMs, images, recipes, builds, the Doctor and settings, as in the app.
        ///
        /// A client of the core service (started on demand; a server in this process when it cannot be reached). Keys:
        /// Tab pages, j/k move, Enter the row's default action, 1-9 its actions, a all of them, Space details, /
        /// filter, Esc back, ? help, q quit. Colours: truecolor with COLORTERM=truecolor, else 256; none with NO_COLOR.
        /// Nerd Font symbols with --nerd-font or OMAF_NERD_FONT=1.
        Ui {
            #[arg(flatten)]
            args: Ui,
        },
        // Plan B119/B121
        /// Running VMs and builds in one line; --waybar: JSON for a waybar custom module.
        Status {
            #[arg(flatten)]
            args: Status,
        },
        /// The licenses of what others made and is in omaf.
        Licenses,
        // Plan B126: what `omaf-runner bridge` is on a Mac, for a Linux host – started by the core next to QEMU
        /// Agent, clipboard, camera and MIDI bridge between this Linux host and a VM (started by omaf).
        #[command(hide)]
        Bridge {
            #[arg(flatten)]
            args: Bridge,
        },
        // Spec §11.12: started by omaf before a member VM starts
        /// Run the switch of a network (started by omaf; ends a minute after its last VM).
        #[command(hide)]
        NetworkSwitch {
            #[arg(flatten)]
            args: NetworkSwitch,
        },
    }
}

commands! {
    pub struct NetworkSwitch {
        #[arg(value_name = "network")]
        pub network: String,
        /// The data folder
        #[arg(long, value_name = "folder")]
        pub data: std::path::PathBuf,
    }
}

commands! {
    pub enum NetworksCommand {
        /// The networks, their subnets and members.
        List,
        /// Create a network (10.231.<n>.0/24).
        Create {
            #[arg(flatten)]
            args: NetworkRef,
        },
        /// Remove a network (its members lose that card at their next start).
        #[command(name = "rm")]
        Remove {
            #[arg(flatten)]
            args: NetworkRef,
        },
        /// A network's members, addresses and – while its switch runs – traffic.
        Show {
            #[arg(flatten)]
            args: NetworkRef,
        },
        /// Add a VM to a network (its card appears at the VM's next start).
        Join {
            #[arg(flatten)]
            args: NetworkMember,
        },
        /// Take a VM out of a network (from its next start).
        Leave {
            #[arg(flatten)]
            args: NetworkMember,
        },
    }
}

commands! {
    pub enum TunnelsCommand {
        /// The tunnels: from, to, ports, and whether each is open.
        List,
        /// A tunnel: <to>'s port on the localhost of <from> (a VM, or "mac" for this computer).
        Add {
            #[arg(flatten)]
            args: TunnelAdd,
        },
        /// Remove a tunnel made by hand (an automatic one is switched off instead).
        #[command(name = "rm")]
        Remove {
            #[arg(flatten)]
            args: TunnelRef,
        },
        /// Switch a tunnel on.
        On {
            #[arg(flatten)]
            args: TunnelRef,
        },
        /// Switch a tunnel off – also an automatic one.
        Off {
            #[arg(flatten)]
            args: TunnelRef,
        },
    }
}

commands! {
    pub struct TunnelAdd {
        /// Where the port opens: a VM in a network with <to>, or "mac" (this computer)
        #[arg(value_name = "from")]
        pub from: String,
        /// The VM whose port it is
        #[arg(value_name = "to")]
        pub to: String,
        /// <port> or <port here>:<its port>, e.g. 5432 or 15432:5432
        #[arg(value_name = "port")]
        pub port: String,
    }
}

commands! {
    pub struct TunnelRef {
        /// As omaf tunnels list shows it (t1, auto:docker:5432:dev)
        #[arg(value_name = "id")]
        pub id: String,
    }
}

commands! {
    pub struct NetworkRef {
        /// Its name (lowercase letters, digits, dashes)
        #[arg(value_name = "network")]
        pub network: String,
    }
}

commands! {
    pub struct NetworkMember {
        #[arg(value_name = "network")]
        pub network: String,
        #[arg(value_name = "vm")]
        pub vm: String,
    }
}

commands! {
    pub enum FilesCommand {
        /// The files the modules here need: in the Nix Store, found on this computer, or missing.
        List,
        /// Add a file a module needs to the Nix Store: a download (.xip, .zip), a folder or an app – checked against
        /// the module's hash; without a path: found where the module looks.
        Add {
            #[arg(flatten)]
            args: FileAdd,
        },
    }
}

commands! {
    pub struct FileAdd {
        /// The module (omaflake/xcode) – or a recipe that has it (macos/xcode)
        #[arg(value_name = "module")]
        pub module: String,
        /// The file, folder or archive (default: found where the module looks)
        #[arg(value_name = "path")]
        pub path: Option<String>,
    }
}

commands! {
    pub enum VolumesCommand {
        /// The volumes, their folders and VMs.
        List,
        /// Create a volume: a folder ~/.omaflake/share/<name>, or one you choose (--path).
        Create {
            #[arg(flatten)]
            args: VolumeCreate,
        },
        /// Remove a volume: out of its VMs and forgotten – its folder and files stay.
        #[command(name = "rm")]
        Remove {
            #[arg(flatten)]
            args: VolumeRef,
        },
        /// Give a VM a volume (from its next start).
        Attach {
            #[arg(flatten)]
            args: VolumeOfVm,
        },
        /// Take a volume out of a VM (from its next start; the folder stays).
        Detach {
            #[arg(flatten)]
            args: VolumeOfVmPlain,
        },
        /// Change the name a VM sees a volume under (/Volumes/<name>; without --as: the folder's name).
        Rename {
            #[arg(flatten)]
            args: VolumeOfVm,
        },
        /// Unlock a vault: its files at its folder, for its VMs and the Finder (asks its password).
        Unlock {
            #[arg(flatten)]
            args: VaultRef,
        },
        /// Lock a vault: its files away until it is unlocked again (not while a VM that has it runs).
        Lock {
            #[arg(flatten)]
            args: VolumeRef,
        },
    }
}

commands! {
    pub struct VaultRef {
        #[arg(value_name = "vault")]
        pub volume: String,
        /// Read the password from standard input (one line)
        #[arg(long)]
        pub stdin: bool,
    }
}

commands! {
    pub struct VolumeRef {
        /// Its name (lowercase letters, digits, dashes)
        #[arg(value_name = "volume")]
        pub volume: String,
    }
}

commands! {
    pub struct VolumeCreate {
        /// Its name (lowercase letters, digits, dashes)
        #[arg(value_name = "volume")]
        pub volume: String,
        /// An existing folder on this computer (default: ~/.omaflake/share/<name>)
        #[arg(long, value_name = "folder")]
        pub path: Option<String>,
        /// A vault: encrypted with a password (asked twice; kept nowhere), its files at its folder only while it is
        /// unlocked
        #[arg(long, conflicts = "path")]
        pub vault: bool,
        /// Read the vault's password from standard input (one line)
        #[arg(long, requires = "vault")]
        pub stdin: bool,
    }
}

commands! {
    pub struct VolumeOfVm {
        #[arg(value_name = "volume")]
        pub volume: String,
        #[arg(value_name = "vm")]
        pub vm: String,
        /// The name in the VM: /Volumes/<name> (default: the folder's name)
        #[arg(long = "as", value_name = "name")]
        pub mount: Option<String>,
    }
}

commands! {
    pub struct VolumeOfVmPlain {
        #[arg(value_name = "volume")]
        pub volume: String,
        #[arg(value_name = "vm")]
        pub vm: String,
    }
}

commands! {
    pub struct Bridge {
        /// Unix socket of the VM's agent port
        #[arg(long, value_name = "agent")]
        pub agent: std::path::PathBuf,
        /// File for what the agent reports
        #[arg(long, value_name = "agent-state")]
        pub agent_state: std::path::PathBuf,
        /// Carry the clipboard (the VM's switch)
        #[arg(long)]
        pub clipboard: bool,
        /// Carry the camera (the VM's switch)
        #[arg(long)]
        pub camera: bool,
        /// Send a test pattern instead of the camera
        #[arg(long)]
        pub camera_test_pattern: bool,
        /// Carry this host's MIDI devices (the VM's switch)
        #[arg(long, requires = "vm_name")]
        pub midi: bool,
        /// The VM's name, for its MIDI ports ("omaflake <name>")
        #[arg(long, value_name = "name")]
        pub vm_name: Option<String>,
        /// Control socket: status, the VM's diagnosis, MIDI state
        #[arg(long, value_name = "socket")]
        pub control: Option<std::path::PathBuf>,
        /// A port of another VM on the guest's localhost (again for more)
        #[arg(long = "forward", value_name = "port=address:port")]
        pub forwards: Vec<String>,
    }
}

commands! {
    pub struct Ui {
        /// Nerd Font symbols (the terminal's font has them; also OMAF_NERD_FONT=1)
        #[arg(long)]
        pub nerd_font: bool,
        /// Mouse: click selects, the wheel moves (the terminal's text selection needs Shift then)
        #[arg(long)]
        pub mouse: bool,
        /// A server in this process instead of the core service (its jobs end with the TUI)
        #[arg(long)]
        pub in_process: bool,
    }
}

commands! {
    pub struct Status {
        /// As waybar custom-module JSON: text, tooltip, class, alt, percentage
        #[arg(long)]
        pub waybar: bool,
        /// Keep printing a line whenever it changes (waybar: exec without interval)
        #[arg(long)]
        pub follow: bool,
    }
}

commands! {
    // MARK: - Recipes & images
    pub struct Recipes {
        #[arg(command, alone)]
        pub command: Option<RecipesCommand>,
        /// `omaf recipes [--all] …` = `omaf recipes list …` (Swift `defaultSubcommand`)
        #[arg(flatten)]
        pub list: RecipesList,
    }
}

commands! {
    pub enum RecipesCommand {
        /// The recipes omaflake can build (installed and in local folders) and the state of their images.
        List {
            #[arg(flatten)]
            args: RecipesList,
        },
        /// Each recipe's versions per line (source and author/kind/name), newest first, and the images built from them.
        Versions {
            #[arg(flatten)]
            args: RecipesVersions,
        },
        /// What the remote sources offer (fetches their catalogs), and what is installed or has an update.
        Available {
            #[arg(flatten)]
            args: RecipesAvailable,
        },
        /// Download a recipe from the first source that has it, with the modules, key bindings and look it is made of;
        /// also updates it.
        Install {
            #[arg(flatten)]
            args: RecipesInstall,
        },
        /// What a recipe is made of: its modules, look, key bindings, keys, and what is wrong or missing.
        Show {
            #[arg(flatten)]
            args: RecipesShow,
        },
        /// Remove a version of a downloaded, imported or kept recipe, or with --all every version of its line.
        ///
        /// A version images are built from stays while they are there; a local folder's recipe is changed in its
        /// folder.
        Remove {
            #[arg(flatten)]
            args: RecipesRemove,
        },
    }
}

commands! {
    pub struct RecipesList {
        /// Also lab recipes (development; shown by default in developer mode)
        #[arg(long)]
        pub all: bool,
        /// Also recipes for other architectures (they cannot be built here)
        #[arg(long)]
        pub all_systems: bool,
        /// With each recipe's description
        #[arg(long)]
        pub long: bool,
        /// Evaluate each recipe and mark images it has outgrown (a few seconds per recipe)
        #[arg(long)]
        pub check: bool,
    }
}

commands! {
    pub struct RecipesVersions {
        /// Only this recipe (<name>, <kind>/<name>, <author>/<kind>/<name>)
        #[arg(value_name = "recipe")]
        pub recipe: Option<String>,
    }
}

commands! {
    pub struct RecipesAvailable {
        /// Also lab recipes
        #[arg(long)]
        pub all: bool,
        /// Also recipes for other architectures
        #[arg(long)]
        pub all_systems: bool,
    }
}

commands! {
    pub struct RecipesInstall {
        /// <author>/<kind>/<name>, e.g. omaflake/nixos/neovim-minimal
        #[arg(value_name = "recipe")]
        pub recipe: String,
    }
}

commands! {
    pub struct RecipesShow {
        /// <name>, <kind>/<name>, <author>/<kind>/<name> or its omaflake ID
        #[arg(value_name = "recipe")]
        pub recipe: String,
        /// Install what is missing (modules, key bindings, its look) from your sources
        #[arg(long)]
        pub install: bool,
    }
}

commands! {
    pub enum ModulesCommand {
        /// The modules and key bindings here, with the recipes made of them.
        List,
        /// What your sources offer besides (looks into their catalogs).
        Available,
        /// Install a module (<author>/<platform>/<name>, e.g. omaflake/nixos/zathura) or key bindings (<author>/<name>)
        /// from your sources.
        Install {
            #[arg(flatten)]
            args: ModuleRef,
        },
        /// Remove an installed module or key bindings (recipes made of it cannot be built then).
        #[command(name = "rm")]
        Remove {
            #[arg(flatten)]
            args: ModuleRef,
        },
    }
}

commands! {
    pub struct ModuleRef {
        /// <author>/<platform>/<name> (a module) or <author>/<name> (key bindings)
        #[arg(value_name = "module")]
        pub module: String,
    }
}

commands! {
    pub enum ProfilesCommand {
        /// The profiles (* = the default).
        List,
        /// Create a profile (the first one becomes the default).
        Add {
            #[arg(flatten)]
            args: ProfileArgs,
        },
        /// Change a profile: only the values given (VMs created with it keep theirs).
        Edit {
            #[arg(flatten)]
            args: ProfileArgs,
        },
        /// Delete a profile.
        #[command(name = "rm")]
        Remove {
            #[arg(flatten)]
            args: ProfileRef,
        },
        /// Make a profile the default for new VMs.
        Default {
            #[arg(flatten)]
            args: ProfileRef,
        },
    }
}

commands! {
    pub struct ProfileArgs {
        /// The profile's name (edit: its name or ID)
        #[arg(value_name = "name")]
        pub name: String,
        /// edit: a new name
        #[arg(long, value_name = "name")]
        pub rename: Option<String>,
        /// CPU cores (add: 4 by default)
        #[arg(long, value_name = "cpus")]
        pub cpus: Option<u32>,
        /// RAM in GiB (add: 8 by default)
        #[arg(long, value_name = "memory")]
        pub memory: Option<u32>,
    }
}

commands! {
    pub struct ProfileRef {
        /// Its name or ID
        #[arg(value_name = "profile")]
        pub profile: String,
    }
}

commands! {
    pub struct RecipesRemove {
        /// <author>/<kind>/<name>, or its omaflake ID (omaf recipes versions) when there are several
        #[arg(value_name = "recipe")]
        pub recipe: String,
        /// Every version of the recipe's line (source and author/kind/name)
        #[arg(long)]
        pub all: bool,
    }
}

commands! {
    pub enum SourcesCommand {
        /// The sources in their order.
        List,
        /// Add a source: a GitHub repository (https://github.com/owner/repo, owner/repo), the HTTPS URL of a
        /// catalog.json, or a folder.
        Add {
            #[arg(flatten)]
            args: SourcesAdd,
        },
        /// Remove a source (its token goes from the Keychain or keyring; installed recipes stay).
        Remove {
            #[arg(flatten)]
            args: SourceRef,
        },
        /// Switch a source on.
        Enable {
            #[arg(flatten)]
            args: SourceRef,
        },
        /// Switch a source off (a local folder's recipes are no longer offered; installed ones stay).
        Disable {
            #[arg(flatten)]
            args: SourceRef,
        },
        /// Check that every source can be read.
        Check,
    }
}

commands! {
    pub struct SourcesAdd {
        /// GitHub repository, HTTPS URL or folder
        #[arg(value_name = "location")]
        pub location: String,
        /// A private GitHub repository: read a fine-grained token (Contents: Read-only) from stdin
        #[arg(long)]
        pub private: bool,
        /// GitHub: the branch (default main)
        #[arg(long, value_name = "branch")]
        pub branch: Option<String>,
        /// Put it first (earlier sources win when two have the same recipe)
        #[arg(long)]
        pub first: bool,
    }
}

commands! {
    pub struct SourceRef {
        /// Number in omaf sources, or the source's ID
        #[arg(value_name = "source")]
        pub source: String,
    }
}

commands! {
    pub struct Build {
        /// Recipe: its name (e.g. dev), or <kind>/<name> when a NixOS and a macOS recipe share it (e.g. macos/minimal)
        #[arg(value_name = "recipe")]
        pub recipe: String,
        /// A value of one of its modules' build fields (plan B206), built into the image – <module>/<field>=<value> or
        /// <field>=<value>; never a secret
        #[arg(long, value_name = "field=value")]
        pub set: Vec<String>,
        /// macOS: base folder (default: the credential's newest ~/.omaflake/bases/mac-base-*)
        #[arg(long, value_name = "base")]
        pub base: Option<String>,
        /// macOS: from the credential's newest unchained base (omaf macos unchain) – the image and its VMs run with
        /// System Integrity Protection off
        #[arg(long, conflicts = "base")]
        pub unchained: bool,
        /// macOS: keep a failed build folder for inspection instead of deleting it
        #[arg(long)]
        pub keep_failed: bool,
        /// macOS: show the build VM in a window – to see where it waits (NixOS: ignored)
        #[arg(long)]
        pub window: bool,
        /// Show every line of the build log, also the disk image tool's routine ones
        #[arg(long)]
        pub verbose: bool,
        /// Who you are in the guest – a credential's name or ID (default: the default credential; omaf credentials).
        /// macOS: the image is built on that credential's newest base
        #[arg(long, value_name = "credential")]
        pub credential: Option<String>,
        /// The guest's look: an installed look's name or <author>/<name> (default: the default look; omaf looks)
        #[arg(long, value_name = "look")]
        pub look: Option<String>,
        /// Language, time zone and keyboards: a locale's name or ID (default: the default locale; omaf locales)
        #[arg(long, value_name = "locale")]
        pub locale: Option<String>,
    }
}

commands! {
    pub enum LocalesCommand {
        /// The locales (* = the default).
        List,
        /// Create a locale (the first one becomes the default).
        Add {
            #[arg(flatten)]
            args: LocaleArgs,
        },
        /// Change a locale: only the values given (while images use it: only --rename).
        Edit {
            #[arg(flatten)]
            args: LocaleArgs,
        },
        /// Delete a locale (not while images are built with it).
        #[command(name = "rm")]
        Remove {
            #[arg(flatten)]
            args: LocaleRef,
        },
        /// Make a locale the default for new images.
        Default {
            #[arg(flatten)]
            args: LocaleRef,
        },
    }
}

commands! {
    pub struct LocaleArgs {
        /// The locale's name (edit: its name or ID)
        #[arg(value_name = "name")]
        pub name: String,
        /// edit: a new name
        #[arg(long, value_name = "name")]
        pub rename: Option<String>,
        /// Language and region, e.g. de_DE.UTF-8 (add: this computer's by default)
        #[arg(long, value_name = "locale")]
        pub locale: Option<String>,
        /// Time zone, e.g. Europe/Berlin (add: this computer's by default)
        #[arg(long, value_name = "zone")]
        pub time_zone: Option<String>,
        /// One to three keyboards, the first the default: e.g. de,ru (add: this computer's keyboard by default)
        #[arg(long, value_name = "keyboards")]
        pub keyboards: Option<String>,
    }
}

commands! {
    pub struct LocaleRef {
        /// Its name or ID
        #[arg(value_name = "locale")]
        pub locale: String,
    }
}

commands! {
    pub enum GithubCommand {
        /// Who is signed in and the organisations omaflake's GitHub App is installed in.
        Status,
        /// Sign in: shows a code to type at github.com/login/device and waits for it.
        Login,
        /// Read the organisations and their runner groups again (after installing the app in another).
        Refresh,
        /// Sign out: the tokens go from this computer.
        Logout,
    }
}

commands! {
    pub enum AuthorsCommand {
        /// The keys known for authors (from their first valid signature).
        List,
        /// Forget an author's keys – after they changed their key: the next valid signature's key becomes theirs.
        Forget {
            #[arg(flatten)]
            args: AuthorName,
        },
    }
}

commands! {
    pub enum CatalogCommand {
        /// A new catalog in a folder, from the official catalog's template (omaflake/catalog, template/) with your name
        /// in it.
        Init {
            #[arg(flatten)]
            args: CatalogInit,
        },
        /// An Ed25519 key just for signing your entries (ssh-keygen), and what to do with it.
        Keygen {
            #[arg(flatten)]
            args: CatalogKeygen,
        },
    }
}

commands! {
    pub struct CatalogInit {
        /// The new catalog's folder (new or empty)
        #[arg(value_name = "folder")]
        pub folder: std::path::PathBuf,
        /// Your author name: lowercase letters, digits and -
        #[arg(long, value_name = "author")]
        pub author: String,
        /// The catalog's name, as omaflake shows it (default: the author)
        #[arg(long, value_name = "name")]
        pub name: Option<String>,
        /// The template of another catalog: owner/repository[@branch] on GitHub, or a checkout
        #[arg(long, value_name = "catalog")]
        pub from: Option<String>,
    }
}

commands! {
    pub struct CatalogKeygen {
        /// Your author name, as in your catalog
        #[arg(value_name = "author")]
        pub author: String,
        /// Where the private key goes (default: ~/.ssh/omaflake-signing-<author>)
        #[arg(long, value_name = "file")]
        pub file: Option<std::path::PathBuf>,
    }
}

commands! {
    pub struct AuthorName {
        /// The author's name, as in <author>/<kind>/<name>
        #[arg(value_name = "author")]
        pub author: String,
    }
}

commands! {
    pub enum LooksCommand {
        /// The installed looks (* = the default).
        List,
        /// What your sources offer besides (looks into their catalogs).
        Available,
        /// Install a look from your sources: <author>/<name>, or "recommended" for omaflake's own and Catppuccin.
        Install {
            #[arg(flatten)]
            args: LookRef,
        },
        /// Remove an installed look (not while images are built with it).
        #[command(name = "rm")]
        Remove {
            #[arg(flatten)]
            args: LookRef,
        },
        /// Make a look the default for new images.
        Default {
            #[arg(flatten)]
            args: LookRef,
        },
    }
}

commands! {
    pub struct LookRef {
        /// <author>/<name>, its name or its title
        #[arg(value_name = "look")]
        pub look: String,
    }
}

commands! {
    pub enum CredentialsCommand {
        /// The credentials (* = the default).
        List,
        /// Create a credential (the first one becomes the default).
        Add {
            #[arg(flatten)]
            args: CredentialArgs,
        },
        /// Change a credential: only the values given (an empty value clears it).
        Edit {
            #[arg(flatten)]
            args: CredentialArgs,
        },
        /// Delete a credential and its stored password (its images keep its name).
        #[command(name = "rm")]
        Remove {
            #[arg(flatten)]
            args: CredentialRef,
        },
        /// Make a credential the default for new images and macOS bases.
        Default {
            #[arg(flatten)]
            args: CredentialRef,
        },
        /// Copy a credential's password to the clipboard (after Touch ID or the login password; cleared after 90 s).
        #[command(name = "copy-password")]
        CopyPassword {
            #[arg(flatten)]
            args: CredentialRef,
        },
        /// Linux, when the keyring is gone for good: forget which passwords and tokens are in it – credentials', recipe
        /// sources', modules' and GitHub's. What is in it stays there; from then on they can be entered again or removed.
        #[command(name = "forget-keyring")]
        ForgetKeyring {
            /// Do not ask (scripts: without a terminal nothing is asked anyway)
            #[arg(short = 'y', long)]
            yes: bool,
        },
    }
}

commands! {
    pub struct CredentialArgs {
        /// The credential's name (edit: its name or ID)
        #[arg(value_name = "name")]
        pub name: String,
        /// edit: a new name
        #[arg(long, value_name = "name")]
        pub rename: Option<String>,
        /// User in the guests (the first credential: this computer's by default)
        #[arg(long, value_name = "user")]
        pub user: Option<String>,
        /// Full name (git, the account)
        #[arg(long, value_name = "full-name")]
        pub full_name: Option<String>,
        /// E-mail (git)
        #[arg(long, value_name = "email")]
        pub email: Option<String>,
        /// add: read the password from stdin instead of a prompt; edit: change the password (prompt, or stdin when not
        /// a terminal). It is kept in the keychain/keyring – macOS builds ask for none
        #[arg(long)]
        pub password: bool,
    }
}

commands! {
    pub struct CredentialRef {
        /// Its name or ID
        #[arg(value_name = "credential")]
        pub credential: String,
    }
}

commands! {
    pub enum ImagesCommand {
        /// Built images and the instances using them.
        List,
        /// Delete an image (refused while instances use it).
        #[command(name = "rm")]
        Remove {
            /// Image name as listed by omaf images, its omaflake ID, or the start of either
            #[arg(value_name = "name")]
            name: String,
        },
        /// Makes a second image, the same as this one but with System Integrity Protection off and omaflake Tools with
        /// omaflake's camera extension – without building anything. It needs you twice, in the VM's window: in macOS
        /// Recovery you type csrutil disable in the Terminal, and in System Settings you approve the camera extension.
        /// The copy is never its recipe's current image: omaf new <name> --image <copy> makes a VM from it. The image
        /// stays as it is; an unfinished copy continues. (omaf macos unchain does the same once for a base, for every
        /// image built from it with omaf build --unchained.)
        Unchain {
            /// Image name as listed by omaf images, its omaflake ID, or the start of either
            #[arg(value_name = "name")]
            name: String,
            /// Without omaflake Tools and the camera extension: only System Integrity Protection off
            #[arg(long)]
            no_tools: bool,
        },
    }
}

/// `--x` / `--no-x` (swift-argument-parser `inversion: .prefixedNo`): None when neither is given, else the last one
/// (the two flags override each other)
pub fn inverted(yes: bool, no: bool) -> Option<bool> {
    if yes {
        Some(true)
    } else if no {
        Some(false)
    } else {
        None
    }
}

commands! {
    pub struct New {
        /// Instance name (a–z, 0–9, -)
        #[arg(value_name = "name")]
        pub name: String,
        /// A value for one of its modules (plan B206) – <module>/<field>=<value>, or <field>=<value> when one module
        /// has it; a secret is asked in a terminal or read with --stdin
        #[arg(long, value_name = "field=value")]
        pub set: Vec<String>,
        /// Read this module field – a secret, say – from standard input (one line)
        #[arg(long, value_name = "field")]
        pub stdin: Option<String>,
        /// Recipe: its name, or <kind>/<name> (e.g. macos/minimal)
        #[arg(short = 'r', long, value_name = "recipe")]
        pub recipe: Option<String>,
        /// From this image instead of a recipe's current one (also one imported from another computer)
        #[arg(long, value_name = "image", conflicts = "recipe", conflicts = "flavor")]
        pub image: Option<String>,
        /// --flavor / -f: the name before the rename (plan B92), not shown in the help
        #[arg(short = 'f', long = "flavor", value_name = "flavor", hide)]
        pub flavor: Option<String>,
        /// Ephemeral instance (changes are discarded on power-off)
        #[arg(long, overrides = "no_ephemeral")]
        pub ephemeral: bool,
        /// Not ephemeral, whatever the recipe says
        #[arg(long, overrides = "ephemeral")]
        pub no_ephemeral: bool,
        /// A volume of its own: the folder ~/.omaflake/share/<name> on this computer
        #[arg(long, overrides = "no_share")]
        pub share: bool,
        /// No volume of its own, whatever the recipe says
        #[arg(long, overrides = "share")]
        pub no_share: bool,
        /// Its own volume in this existing folder on this computer instead (implies --share)
        #[arg(long, value_name = "share-dir")]
        pub share_dir: Option<String>,
        /// A volume (made when there is none of that name), in the VM at /Volumes/<name> (default: its folder's name);
        /// repeatable, instead of a volume of its own – see omaf volumes
        #[arg(long = "volume", value_name = "volume[=name]")]
        pub volume: Vec<String>,
        /// Sound from the VM to this computer (default on)
        #[arg(long, overrides = "no_audio")]
        pub audio: bool,
        /// No sound from the VM
        #[arg(long, overrides = "audio")]
        pub no_audio: bool,
        /// This computer's microphone in the VM (default off; macOS asks for permission)
        #[arg(long, overrides = "no_microphone")]
        pub microphone: bool,
        /// Without this computer's microphone
        #[arg(long, overrides = "microphone")]
        pub no_microphone: bool,
        /// Clipboard shared with this computer (default on)
        #[arg(long, overrides = "no_clipboard")]
        pub clipboard: bool,
        /// Clipboard not shared
        #[arg(long, overrides = "clipboard")]
        pub no_clipboard: bool,
        /// This computer's camera in the VM, NixOS (default off; on only while an app uses it)
        #[arg(long, overrides = "no_camera")]
        pub camera: bool,
        /// Without this computer's camera
        #[arg(long, overrides = "camera")]
        pub no_camera: bool,
        /// This computer's MIDI devices in the VM, both ways (default off)
        #[arg(long, overrides = "no_midi")]
        pub midi: bool,
        /// Without this computer's MIDI devices
        #[arg(long, overrides = "midi")]
        pub no_midi: bool,
        /// Join this network between VMs (a second card; once per network, up to 4 – see omaf networks)
        #[arg(long = "join", value_name = "network")]
        pub join: Vec<String>,
        /// CPU cores and RAM from a profile (default: the default profile; omaf profiles); --cpus and --memory win
        #[arg(long, value_name = "profile")]
        pub profile: Option<String>,
        /// CPU cores
        #[arg(long, value_name = "cpus")]
        pub cpus: Option<u32>,
        /// RAM in GiB
        #[arg(long, value_name = "memory")]
        pub memory: Option<u32>,
        /// Disk size in GiB
        #[arg(long, value_name = "disk")]
        pub disk: Option<u32>,
        /// Network: shared | isolated | none
        #[arg(long, value_name = "network")]
        pub network: Option<String>,
        /// Displays, each in a window of its own (NixOS; 1 to 4, default 1)
        #[arg(long, value_name = "n")]
        pub displays: Option<u32>,
        /// Guest user for SSH (default: user from the recipe, otherwise your user here)
        #[arg(long, value_name = "user")]
        pub user: Option<String>,
    }
}

commands! {
    pub struct Set {
        #[arg(value_name = "name")]
        pub name: String,
        /// Sound from the VM to this computer
        #[arg(long, overrides = "no_audio")]
        pub audio: bool,
        /// No sound from the VM
        #[arg(long, overrides = "audio")]
        pub no_audio: bool,
        /// This computer's microphone in the VM (macOS asks for permission the first time)
        #[arg(long, overrides = "no_microphone")]
        pub microphone: bool,
        /// Without this computer's microphone
        #[arg(long, overrides = "microphone")]
        pub no_microphone: bool,
        /// Clipboard shared with this computer
        #[arg(long, overrides = "no_clipboard")]
        pub clipboard: bool,
        /// Clipboard not shared
        #[arg(long, overrides = "clipboard")]
        pub no_clipboard: bool,
        /// This computer's camera in the VM (NixOS; macOS asks for permission the first time)
        #[arg(long, overrides = "no_camera")]
        pub camera: bool,
        /// Without this computer's camera
        #[arg(long, overrides = "camera")]
        pub no_camera: bool,
        /// This computer's MIDI devices in the VM, both ways
        #[arg(long, overrides = "no_midi")]
        pub midi: bool,
        /// Without this computer's MIDI devices
        #[arg(long, overrides = "midi")]
        pub no_midi: bool,
        /// CPU cores from the next start (the VM must be stopped)
        #[arg(long, value_name = "n")]
        pub cpus: Option<u32>,
        /// Memory in GB from the next start (the VM must be stopped)
        #[arg(long, value_name = "GB")]
        pub memory: Option<u32>,
        /// Displays from the next start, each in a window of its own (NixOS; 1 to 4; the VM must be stopped)
        #[arg(long, value_name = "n")]
        pub displays: Option<u32>,
        /// A larger disk in GB (only larger; the VM must be stopped; the guest takes the space at its next start)
        #[arg(long, value_name = "GB")]
        pub disk: Option<u32>,
    }
}

commands! {
    pub struct UpgradeArgs {
        #[arg(value_name = "name")]
        pub name: String,
        /// In place: the running VM gets the new image's system and keeps its disk and files (images from 0.8.0 on)
        #[arg(long)]
        pub keep: bool,
    }
}

commands! {
    pub struct SettingsArgs {
        #[arg(value_name = "name")]
        pub name: String,
        /// A value that is not secret – <module>/<field>=<value>, or <field>=<value> when one module has it (several:
        /// --set a=1 --set b=2)
        #[arg(long, value_name = "field=value")]
        pub set: Vec<String>,
        /// Read this field – a secret, say – from standard input (one line)
        #[arg(long, value_name = "field")]
        pub stdin: Option<String>,
        /// Empty this field: back to its default; a kept secret is forgotten
        #[arg(long, value_name = "field")]
        pub clear: Vec<String>,
        /// The VM's module settings, their values and whether the VM has them
        #[arg(long)]
        pub list: bool,
    }
}

commands! {
    pub struct Start {
        #[arg(value_name = "name")]
        pub name: String,
        /// Open a window (NixOS: with 3D if the QEMU binary supports virtio-gpu-gl)
        #[arg(long)]
        pub window: bool,
        /// Without a window, whatever the recipe's display says
        #[arg(long)]
        pub headless: bool,
        /// Window without 3D (virtio-gpu-pci)
        #[arg(long)]
        pub no_gl: bool,
        /// OpenGL path: on (native OpenGL, default) | es (ANGLE, only GL 3.0 in the guest)
        #[arg(long, value_name = "gl", default = "on")]
        pub gl: String,
        /// Wait until SSH is ready
        #[arg(long, conflicts = "recovery")]
        pub wait: bool,
        /// macOS VMs: start into macOS Recovery, in a window (not for VMs that start from their image every time)
        #[arg(long, conflicts = "headless")]
        pub recovery: bool,
    }
}

commands! {
    pub struct Stop {
        #[arg(value_name = "name")]
        pub name: String,
        /// Seconds until forced power-off
        #[arg(long, value_name = "timeout", default = "60")]
        pub timeout: f64,
    }
}

commands! {
    /// A command that deletes an instance's state: asks first in a terminal
    pub struct DestroyArg {
        #[arg(value_name = "name")]
        pub name: String,
        /// Do not ask (scripts: without a terminal nothing is asked anyway)
        #[arg(short = 'y', long)]
        pub yes: bool,
    }
}

commands! {
    pub struct NameArg {
        #[arg(value_name = "name")]
        pub name: String,
    }
}

commands! {
    pub struct List {
        /// With each VM's omaflake ID and the recipe it comes from
        #[arg(long)]
        pub long: bool,
    }
}

commands! {
    pub struct Ssh {
        #[arg(value_name = "name")]
        pub name: String,
        /// Command to run in the guest (optional)
        #[arg(value_name = "command", trailing)]
        pub command: Vec<String>,
    }
}

commands! {
    /// Plan B122
    pub struct Doctor {
        /// Install the omaf command: a link to this omaf in /usr/local/bin (macOS, runs sudo) or ~/.local/bin (Linux)
        #[arg(long, conflicts = "uninstall_cli")]
        pub install_cli: bool,
        /// Remove omaflake's link of the omaf command again
        #[arg(long)]
        pub uninstall_cli: bool,
    }
}

commands! {
    pub struct Wait {
        #[arg(value_name = "name")]
        pub name: String,
        /// Seconds
        #[arg(long, value_name = "timeout", default = "300")]
        pub timeout: f64,
    }
}

commands! {
    pub struct Diagnose {
        #[arg(value_name = "name")]
        pub name: String,
    }
}

commands! {
    pub struct Agent {
        #[arg(value_name = "name")]
        pub name: String,
        /// Wait up to this many seconds for the agent's hello
        #[arg(long, value_name = "wait", default = "0")]
        pub wait: f64,
        /// Print the raw state (JSON)
        #[arg(long)]
        pub json: bool,
    }
}

commands! {
    pub struct Log {
        #[arg(value_name = "name")]
        pub name: String,
        /// Number of lines
        #[arg(short = 'n', value_name = "n", default = "40")]
        pub lines: u32,
        /// Keep following (tail -f)
        #[arg(short = 'f')]
        pub follow: bool,
        /// QEMU log instead of the serial console
        #[arg(long)]
        pub qemu: bool,
    }
}

commands! {
    pub struct Config {
        /// Move the data folder (images, instances, …) there – "default" = ~/.omaflake; VMs must be stopped
        #[arg(long, value_name = "home")]
        pub home: Option<String>,
        /// The image flake: a folder (e.g. <checkout>/nix) or a flake URL
        #[arg(long, value_name = "flake")]
        pub flake: Option<String>,
        /// Path to qemu-system-aarch64 on a Mac (e.g. a custom build from qemu/build.sh), qemu-system-x86_64 or
        /// -aarch64 on Linux
        #[arg(long, value_name = "qemu")]
        pub qemu: Option<String>,
        /// Path to omaf-runner signed by scripts/sign-runner.sh (default: next to omaf)
        #[arg(long, value_name = "runner")]
        pub runner: Option<String>,
        /// Path to the nix binary (default: PATH and the usual Nix locations)
        #[arg(long, value_name = "nix")]
        pub nix: Option<String>,
        /// This computer's keyboard (XKB name, e.g. de) – preset for new locales; empty: as the system says. The
        /// guests' language, time zone and keyboards are a locale's (omaf locales)
        #[arg(long, value_name = "keyboard")]
        pub host_keyboard: Option<String>,
        /// Keep older versions of a recipe when a newer one comes: on or off (default off; versions images use stay)
        #[arg(long, value_name = "keep-recipe-versions")]
        pub keep_recipe_versions: Option<String>,
        /// Recipes whose author has not signed them: off = they carry a warning (default), on = no warning – nothing
        /// else changes
        #[arg(long, value_name = "allow-unverified-authors")]
        pub allow_unverified_authors: Option<String>,
        /// macOS: a folder with every volume, with omaflake's icon and in the Finder's sidebar – on or off (default on)
        #[arg(long, value_name = "volumes-in-finder")]
        pub volumes_in_finder: Option<String>,
        /// macOS: the folder to keep that folder in (volumes.localized, with a link volumes) – "default" = the data
        /// folder
        #[arg(long, value_name = "volumes-folder")]
        pub volumes_folder: Option<String>,
        /// macOS: its name in the Finder and the sidebar – "default" = omaflake volumes (omaflake Platten in German)
        #[arg(long, value_name = "volumes-name")]
        pub volumes_name: Option<String>,
    }
}

commands! {
    pub enum BuilderCommand {
        /// Set up omaflake's Linux builder: runs as you (LaunchAgent), no nix-darwin, no sudo (two stages).
        Setup,
        /// Build omaflake's Linux builder again with its settings (nix-darwin: darwin-rebuild of #linux-builder).
        Apply {
            /// Also when this Mac's nix-darwin system is not omaflake's (it gets replaced)
            #[arg(long)]
            force: bool,
        },
        /// Remove unused store paths in the builder (free space before and after).
        #[command(name = "clean-up")]
        CleanUp,
        /// Check that the Linux builder accepts this Mac's builds (a tiny test build).
        Check,
        /// Give the Linux builder a new disk when it refuses this Mac's builds (nix-darwin's: through sudo).
        Repair {
            /// Also when the check passes
            #[arg(long)]
            force: bool,
        },
    }
}

commands! {
    // MARK: - Packages
    pub enum ExportCommand {
        /// A stopped VM → <folder>/<name>.omaflake-vm (NixOS: with its image).
        #[command(name = "vm")]
        Vm {
            #[arg(value_name = "name")]
            name: String,
            /// Target folder
            #[arg(value_name = "folder")]
            folder: String,
            /// macOS: also carry the image (needed to reset the VM where no image is)
            #[arg(long)]
            with_image: bool,
        },
        /// An image → <folder>/<name>.omaflake-image.
        Image {
            /// Image name as listed by omaf images
            #[arg(value_name = "name")]
            name: String,
            /// Target folder
            #[arg(value_name = "folder")]
            folder: String,
        },
        /// A recipe and those it requires → <folder>/<id>.omaflake-recipe.
        Recipe {
            /// Recipe: its name, <kind>/<name> or <author>/<kind>/<name>
            #[arg(value_name = "recipe")]
            recipe: String,
            /// Target folder
            #[arg(value_name = "folder")]
            folder: String,
        },
    }
}

commands! {
    pub struct Import {
        /// Package or recipe folder
        #[arg(value_name = "path")]
        pub path: String,
        /// VM: import it under this name (a second VM with its own identity)
        #[arg(long, value_name = "name")]
        pub name: Option<String>,
        /// Image or recipes: replace what is here already
        #[arg(long)]
        pub replace: bool,
    }
}

commands! {
    pub enum ExternalCommand {
        /// The external VMs and where they are.
        List,
        /// Run a VM package from where it is – nothing is copied (export it with omaf export vm first).
        Add {
            /// The .omaflake-vm package
            #[arg(value_name = "path")]
            path: String,
        },
        /// Stop listing an external VM (also while its place is not there); its package stays.
        Remove {
            #[arg(value_name = "name")]
            name: String,
        },
    }
}

commands! {
    // MARK: - macOS
    pub enum MacOsCommand {
        /// Download macOS from Apple and build a ready base ~/.omaflake/bases/mac-base-<build> – no manual steps.
        ///
        /// Steps: omaf-runner install (download of the latest supported IPSW unless --ipsw) → mac-fresh-<build> (never
        /// started, read-only) → APFS clone mac-base-<build> with a new identity → first boot (headless) with
        /// provisioning: user, automatic login and SSH, without the Setup Assistant → your SSH public keys
        /// (~/.ssh/*.pub) into the guest → shut down → read-only. Existing folders are reused, never overwritten.
        ///
        /// One base per macOS build and credential: the first of a build is mac-base-<build>, one for a further
        /// credential mac-base-<build>-<credential>.
        Install {
            #[arg(flatten)]
            args: MacInstall,
        },
        /// Assign a credential to a base created before bases kept theirs: its user and password, so macOS builds ask
        /// for none.
        Assign {
            #[arg(flatten)]
            args: MacAssign,
        },
        /// The macOS bases: build, credential, user, whether they know omaflake's own SSH key.
        Bases,
        /// Delete a macOS base for real – images and VMs made from it stay (they are copies); refused while an image
        /// build uses it.
        Remove {
            #[arg(flatten)]
            args: MacRemove,
        },
        /// Makes bases/mac-unchained-<…>, a copy of a ready base with System Integrity Protection off – for what a
        /// normal guest refuses, first of all omaflake's own camera extension while omaflake is not signed with a
        /// Developer ID. It needs you twice, in the VM's window: in macOS Recovery you type csrutil disable in the
        /// Terminal (only a person can), and in System Settings you approve the camera extension. Images built with
        /// omaf build --unchained, and their VMs, are unchained too. The base it is made from stays as it is; an
        /// unfinished one continues.
        Unchain {
            #[arg(flatten)]
            args: MacUnchain,
        },
    }
}

commands! {
    pub struct MacUnchain {
        /// The base's name, e.g. mac-base-26A434
        #[arg(value_name = "base")]
        pub base: String,
        /// Without omaflake Tools and the camera extension: only System Integrity Protection off
        #[arg(long)]
        pub no_tools: bool,
    }
}

commands! {
    pub struct MacRemove {
        /// The base's name, e.g. mac-base-26A434
        #[arg(value_name = "base")]
        pub base: String,
    }
}

commands! {
    pub struct MacAssign {
        /// The base's name, e.g. mac-base-26A434
        #[arg(value_name = "base")]
        pub base: String,
        /// The credential's name or ID – the one its user was created with
        #[arg(value_name = "credential")]
        pub credential: String,
    }
}

commands! {
    pub struct MacInstall {
        /// Local IPSW file (default: the latest supported by this Mac, from Apple)
        #[arg(long, value_name = "ipsw")]
        pub ipsw: Option<String>,
        /// CPU cores
        #[arg(long, value_name = "cpus", default = "4")]
        pub cpus: u32,
        /// RAM in GiB
        #[arg(long, value_name = "memory", default = "8")]
        pub memory: u32,
        /// Disk size in GiB (thin-provisioned)
        #[arg(long, value_name = "disk", default = "80")]
        pub disk: u32,
        /// The credential the guest user is created from – user, full name, password (default: the default credential;
        /// omaf credentials)
        #[arg(long, value_name = "credential")]
        pub credential: Option<String>,
        /// A base this one replaces (e.g. one made before omaflake's own SSH key): the new one is made first, the old
        /// one deleted once it is ready
        #[arg(long, value_name = "base")]
        pub replace: Option<String>,
        /// Stop after the clone, without the first boot
        #[arg(long)]
        pub no_first_boot: bool,
        /// Show the first boot in a window
        #[arg(long)]
        pub window: bool,
    }
}

commands! {
    // MARK: - API
    pub struct Call {
        /// The method, e.g. vm.list (docs/api.md)
        #[arg(value_name = "method")]
        pub method: String,
        /// Its params as one JSON value, e.g. '{"name":"dev"}' (default: none)
        #[arg(value_name = "params")]
        pub params: Option<String>,
        /// Through the core service (started when it does not run), on its socket or this one (--socket=<path>);
        /// without: in this process, without a session
        #[arg(long, value_name = "path", equals)]
        pub socket: Option<Option<std::path::PathBuf>>,
    }
}

commands! {
    pub struct Serve {
        /// Serve as the core service on a Unix socket (default: <data folder>/run/omaf.sock) instead of stdin/stdout; a
        /// path is given as --socket=<path>
        #[arg(long, value_name = "path", equals)]
        pub socket: Option<Option<std::path::PathBuf>>,
        /// With --socket: end when no client has been connected and no job has run for this long
        #[arg(long, value_name = "secs", requires = "socket")]
        pub idle_exit: Option<u64>,
    }
}

commands! {
    pub enum ServiceCommand {
        /// Install the service as a user agent (macOS: launchd; Linux: systemd --user) and start it.
        Install,
        /// Stop the user agent and remove it.
        Uninstall,
        /// Is the service installed and running; its socket, version and jobs.
        Status {
            /// As JSON
            #[arg(long)]
            json: bool,
        },
        /// Start the service unless it runs (the user agent if installed, else on its own until idle).
        Start {
            /// Print {socket, version, started} as JSON
            #[arg(long)]
            json: bool,
        },
        /// Stop the service once its jobs are done (service.restart).
        Stop,
    }
}
