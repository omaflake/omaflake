// SPDX-License-Identifier: AGPL-3.0-or-later
//! Values a module needs after a VM started (plan B206) – module.toml `[[inputs]]` and `[setup]` (module/v4): a
//! runner's URL and registration token, an auth key, a licence key. They belong to a VM, not to a recipe or an image –
//! a recipe is the same for everyone, an image is shared and exported, and the Nix Store is readable by everyone – so
//! they never reach Nix: the user gives them for a running VM ("Set up …", `omaf setup`), and omaflake hands them to
//! the module's command in the guest over SSH, as one JSON object on standard input – never on a command line, in a log
//! or in the activity.
//!
//! An input with `keep` is kept for the VM: a secret in the Keychain or the Secret Service (`Tokens`, account
//! `vm-setup:<VM's omaflake ID>:<module>:<input>`), a plain value in the VM's `setup.json`; both go with the VM
//! (`forget_vm`). `setup.json` (schema setup/v1) says which module was set up when and which inputs are kept – their
//! names, never a secret. `run = "every-start"` runs the command again at every start, with the kept values.
//!
//! The command is called as `<command> --omaflake-setup`: it reads the JSON object (every value a string), does its
//! work and exits 0 when it is done; what it writes goes to the job's log. omaflake waits in the guest until the
//! command is there (the system may still be activating right after SSH answers – seen with macOS guests, plan B206).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::backend::VmBackend;
use crate::cancellation::Cancellation;
use crate::error::Result;
use crate::file_format::{FileFormat, Step, write_atomic};
use crate::models::InstanceConfig;
use crate::shell::{RunOptions, Shell};
use crate::source_tokens::Tokens;
use crate::vm_err;
use omaflake_sdk::codes;
use omaflake_sdk::time::Date;
use omaflake_sdk::types::{ModuleInputDto, ModuleSetupDto, SetupRun, VmSetupDto};

/// The argument the command is called with: "the values are on standard input"
pub const SETUP_ARGUMENT: &str = "--omaflake-setup";
/// How long omaflake waits in the guest for the command to be there (the system activating)
const WAIT_FOR_COMMAND: Duration = Duration::from_secs(180);
/// How long the guest may take to answer SSH after a start
const WAIT_FOR_SSH: Duration = Duration::from_secs(180);

/// One `[[inputs]]` entry of module.toml
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModuleInput {
    pub name: String,
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title_de: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub help: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub help_de: Option<String>,
    #[serde(default)]
    pub secret: bool,
    #[serde(default)]
    pub keep: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default: Option<String>,
}

impl ModuleInput {
    pub fn dto(&self) -> ModuleInputDto {
        ModuleInputDto {
            name: self.name.clone(),
            title: self.title.clone(),
            title_de: self.title_de.clone(),
            help: self.help.clone(),
            help_de: self.help_de.clone(),
            secret: self.secret,
            keep: self.keep,
            default: self.default.clone(),
        }
    }
}

/// module.toml `[setup]`
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModuleSetup {
    /// A command on the guest's PATH (`github-runner-setup`)
    pub command: String,
    #[serde(default)]
    pub run: SetupRun,
}

/// An input's name: a JSON key a shell script can read easily – a–z, 0–9 and "_", starting with a letter
fn input_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 32
        && name.starts_with(|c: char| c.is_ascii_lowercase())
        && name.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
}

/// A command's name: one word omaflake can put into a shell line without quoting
fn command_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && name.starts_with(|c: char| c.is_ascii_alphanumeric())
        && name.chars().all(|c| c.is_ascii_alphanumeric() || "._+-".contains(c))
}

/// What is wrong with a module's inputs and setup (None: fine) – checked when the module is read
pub fn problem(inputs: &[ModuleInput], setup: Option<&ModuleSetup>) -> Option<String> {
    let Some(setup) = setup else {
        return (!inputs.is_empty()).then(|| "inputs: a module with inputs needs [setup]".to_string());
    };
    if !command_name(&setup.command) {
        return Some(format!("setup: command \"{}\" is not one word of a–z, A–Z, 0–9 and \"._+-\"", setup.command));
    }
    let mut seen = std::collections::BTreeSet::new();
    for i in inputs {
        if !input_name(&i.name) {
            return Some(format!("inputs: name \"{}\" is not 1–32 characters a–z, 0–9, \"_\"", i.name));
        }
        if !seen.insert(i.name.as_str()) {
            return Some(format!("inputs: \"{}\" twice", i.name));
        }
        if i.title.trim().is_empty() {
            return Some(format!("inputs: \"{}\" needs a title", i.name));
        }
        if i.secret && i.default.is_some() {
            return Some(format!("inputs: the secret \"{}\" cannot have a default", i.name));
        }
        if setup.run == SetupRun::EveryStart && !i.keep {
            return Some(format!(
                "inputs: \"{}\" – a setup that runs at every start needs every input kept (keep = true)",
                i.name
            ));
        }
    }
    None
}

/// A module's setup as the API shows it
pub fn dto(module: &crate::modules::Module) -> Option<ModuleSetupDto> {
    let setup = module.setup.as_ref()?;
    Some(ModuleSetupDto {
        module: module.id.clone(),
        title: module.title.clone(),
        command: setup.command.clone(),
        run: setup.run,
        inputs: module.inputs.iter().map(ModuleInput::dto).collect(),
    })
}

// MARK: setup.json

static SETUP_STEPS: [Step; 1] = [|_| Ok(())];

/// One module's record in setup.json
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModuleDone {
    /// When it was last set up; None: not since the VM was reset (what is kept stays)
    #[serde(default, skip_serializing_if = "Option::is_none", with = "omaflake_sdk::time::iso8601::option")]
    pub at: Option<Date>,
    /// The inputs kept for the VM (names)
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub kept: Vec<String>,
    /// The kept plain values (never a secret)
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub values: BTreeMap<String, String>,
}

/// `<instance>/setup.json`: which modules were set up when, and what is kept (plan B206)
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SetupState {
    #[serde(default)]
    pub modules: BTreeMap<String, ModuleDone>,
}

impl SetupState {
    pub const FILE: &'static str = "setup.json";
    pub const FILE_FORMAT: FileFormat = FileFormat::new("setup", "setup.json", 1, &SETUP_STEPS);

    pub fn path(instance_dir: &Path) -> PathBuf {
        instance_dir.join(Self::FILE)
    }

    /// The VM's state; nothing set up when there is no file (or none this omaflake reads)
    pub fn read(instance_dir: &Path) -> SetupState {
        std::fs::read(Self::path(instance_dir))
            .ok()
            .and_then(|d| Self::FILE_FORMAT.decode::<SetupState>(&d).ok())
            .map(|(s, _)| s)
            .unwrap_or_default()
    }

    pub fn write(&self, instance_dir: &Path) -> Result<()> {
        let file = Self::path(instance_dir);
        Self::FILE_FORMAT.check_intact(&file)?;
        write_atomic(&file, &Self::FILE_FORMAT.encode(self)?)
    }

    /// After a reset (a fresh disk): nothing is set up any more, what is kept stays for the next setup
    pub fn forget_done(instance_dir: &Path) -> Result<()> {
        let mut state = Self::read(instance_dir);
        if state.modules.values().all(|d| d.at.is_none()) {
            return Ok(());
        }
        for d in state.modules.values_mut() {
            d.at = None;
        }
        state.write(instance_dir)
    }

    /// The VM's setup per module of its recipe, as the API shows it
    pub fn dtos(&self, setup: &[ModuleSetupDto]) -> Vec<VmSetupDto> {
        setup
            .iter()
            .map(|s| {
                let done = self.modules.get(&s.module);
                VmSetupDto {
                    module: s.module.clone(),
                    title: s.title.clone(),
                    run: s.run,
                    done: done.and_then(|d| d.at),
                    kept: done.map(|d| d.kept.clone()).unwrap_or_default(),
                    inputs: s
                        .inputs
                        .iter()
                        .map(|i| {
                            let mut i = i.clone();
                            if let Some(v) = done.and_then(|d| d.values.get(&i.name)) {
                                i.default = Some(v.clone());
                            }
                            i
                        })
                        .collect(),
                }
            })
            .collect()
    }
}

// MARK: Kept secrets

/// The Keychain / Secret Service account of a kept secret – the VM's whole omaflake ID, so a renamed or another VM of
/// the same name never gets it
pub fn account(vm: &InstanceConfig, module: &str, input: &str) -> String {
    format!(
        "vm-setup:{}:{module}:{input}",
        crate::omaflake_id::OmaflakeId::vm(vm, crate::omaflake_id::OmaflakeId::LENGTH)
    )
}

fn label(vm: &InstanceConfig, module: &str, input: &str) -> String {
    format!("omaflake VM {} – {module} {input}", vm.name)
}

/// Deletes what is kept for the VM – its secrets in the Keychain or Secret Service (when the VM is removed). Its
/// setup.json goes with its folder.
pub fn forget_vm(vm: &InstanceConfig, instance_dir: &Path, tokens: &Tokens) {
    let state = SetupState::read(instance_dir);
    for (module, done) in &state.modules {
        for input in &done.kept {
            if !done.values.contains_key(input) {
                let _ = tokens.set_account(&account(vm, module, input), "", None);
            }
        }
    }
}

// MARK: Running it

/// The values for a run: those given, then those kept, then the defaults – every input needs one. Returns the values
/// and what to keep (secrets for the store, plain values for setup.json).
pub fn values_for(
    vm: &InstanceConfig,
    setup: &ModuleSetupDto,
    given: &BTreeMap<String, String>,
    state: &SetupState,
    tokens: &Tokens,
) -> Result<BTreeMap<String, String>> {
    if let Some(unknown) = given.keys().find(|k| !setup.inputs.iter().any(|i| &i.name == *k)) {
        return Err(vm_err!("{} has no input \"{}\"", setup.title, unknown));
    }
    let kept = state.modules.get(&setup.module);
    let mut values = BTreeMap::new();
    for i in &setup.inputs {
        let value = given
            .get(&i.name)
            .filter(|v| !v.is_empty())
            .cloned()
            .or_else(|| {
                let k = kept.filter(|k| k.kept.contains(&i.name))?;
                if i.secret {
                    tokens.get_account(&account(vm, &setup.module, &i.name))
                } else {
                    k.values.get(&i.name).cloned()
                }
            })
            // An empty default makes it optional: "" is its value then
            .or_else(|| i.default.clone());
        match value {
            Some(v) => {
                values.insert(i.name.clone(), v);
            }
            None => return Err(vm_err!("{}: {} is needed", setup.title, i.title)),
        }
    }
    Ok(values)
}

/// The line the guest's shell runs: wait until the command is on the PATH, then run it with `SETUP_ARGUMENT`
pub fn remote_line(command: &str) -> String {
    let tries = WAIT_FOR_COMMAND.as_secs() / 2;
    format!(
        "sh -c 'i=0; while ! command -v {command} >/dev/null 2>&1; do i=$((i+1)); if [ \"$i\" -ge {tries} ]; then echo \"omaflake: {command} is not in this VM – was its image built from an older recipe?\" >&2; exit 127; fi; sleep 2; done; exec {command} {SETUP_ARGUMENT}'"
    )
}

/// Runs a module's setup in the running VM `vm` with `values`, writes setup.json and keeps what the module keeps.
/// `log` gets the command's output, line by line.
#[allow(clippy::too_many_arguments)]
pub fn run(
    vm: &InstanceConfig,
    instance_dir: &Path,
    backend: &dyn VmBackend,
    setup: &ModuleSetupDto,
    values: &BTreeMap<String, String>,
    tokens: &Tokens,
    cancel: &Cancellation,
    log: &dyn Fn(&str),
) -> Result<()> {
    if !command_name(&setup.command) {
        return Err(vm_err!("Not a command: {}", setup.command));
    }
    if !backend.wait_for_ssh(vm, WAIT_FOR_SSH) {
        return Err(vm_err!(codes::VM_STOPPED, "{} does not answer over SSH – is it running?", vm.name));
    }
    let argv = backend.ssh_arguments(vm, &[remote_line(&setup.command)]);
    let (exe, args) = argv.split_first().ok_or_else(|| vm_err!("No ssh command"))?;
    let input = serde_json::to_vec(values).map_err(|e| vm_err!("{e}"))?;
    log(&format!("{} {SETUP_ARGUMENT} in {}", setup.command, vm.name));
    let result =
        Shell::run(exe, args, &RunOptions { input: Some(&input), cancel: Some(cancel), ..Default::default() })?;
    for line in result.stdout.lines().chain(result.stderr.lines()) {
        log(line);
    }
    if result.status != 0 {
        let last = result.stderr.lines().rev().chain(result.stdout.lines().rev()).find(|l| !l.trim().is_empty());
        return Err(vm_err!(
            "{} failed in {} (exit {}){}",
            setup.command,
            vm.name,
            result.status,
            last.map(|l| format!(": {l}")).unwrap_or_default()
        ));
    }
    // What to keep: secrets in the store, plain values in setup.json; what is no longer kept goes
    let mut state = SetupState::read(instance_dir);
    let mut done = ModuleDone { at: Some(omaflake_sdk::time::now()), kept: Vec::new(), values: BTreeMap::new() };
    for i in &setup.inputs {
        let Some(v) = values.get(&i.name) else { continue };
        let account = account(vm, &setup.module, &i.name);
        if i.keep {
            if i.secret {
                tokens.set_account(&account, &label(vm, &setup.module, &i.name), Some(v))?;
            } else {
                done.values.insert(i.name.clone(), v.clone());
            }
            done.kept.push(i.name.clone());
        } else if i.secret {
            let _ = tokens.set_account(&account, "", None);
        }
    }
    state.modules.insert(setup.module.clone(), done);
    state.write(instance_dir)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn input(name: &str) -> ModuleInput {
        ModuleInput {
            name: name.into(),
            title: name.to_uppercase(),
            title_de: None,
            help: None,
            help_de: None,
            secret: false,
            keep: false,
            default: None,
        }
    }

    fn setup(run: SetupRun) -> ModuleSetup {
        ModuleSetup { command: "github-runner-setup".into(), run }
    }

    #[test]
    fn problems() {
        assert_eq!(problem(&[], None), None);
        assert!(problem(&[input("url")], None).unwrap().contains("needs [setup]"));
        assert_eq!(problem(&[input("url")], Some(&setup(SetupRun::Once))), None);
        let bad = ModuleSetup { command: "rm -rf /".into(), run: SetupRun::Once };
        assert!(problem(&[], Some(&bad)).unwrap().contains("not one word"));
        assert!(problem(&[input("Url")], Some(&setup(SetupRun::Once))).unwrap().contains("a–z"));
        assert!(problem(&[input("url"), input("url")], Some(&setup(SetupRun::Once))).unwrap().contains("twice"));
        let mut secret = input("token");
        secret.secret = true;
        secret.default = Some("x".into());
        assert!(problem(&[secret.clone()], Some(&setup(SetupRun::Once))).unwrap().contains("cannot have a default"));
        secret.default = None;
        assert!(problem(&[secret.clone()], Some(&setup(SetupRun::EveryStart))).unwrap().contains("keep = true"));
        secret.keep = true;
        assert_eq!(problem(&[secret], Some(&setup(SetupRun::EveryStart))), None);
    }

    /// No system store: everything goes to the token file in the test's folder
    struct NoStore;
    impl crate::source_tokens::SecretStore for NoStore {
        fn place(&self) -> crate::source_tokens::TokenPlace {
            crate::source_tokens::TokenPlace::Keyring
        }
        fn get(&self, _: &str) -> std::result::Result<Option<String>, crate::source_tokens::StoreError> {
            Err(crate::source_tokens::StoreError::Unavailable)
        }
        fn has(&self, _: &str) -> std::result::Result<bool, crate::source_tokens::StoreError> {
            Err(crate::source_tokens::StoreError::Unavailable)
        }
        fn set(&self, _: &str, _: &str, _: &str) -> std::result::Result<(), crate::source_tokens::StoreError> {
            Err(crate::source_tokens::StoreError::Unavailable)
        }
        fn delete(&self, _: &str) -> std::result::Result<(), crate::source_tokens::StoreError> {
            Err(crate::source_tokens::StoreError::Unavailable)
        }
    }

    #[test]
    fn values_given_then_kept_then_defaults() {
        let dir = tempfile::tempdir().unwrap();
        let tokens = Tokens {
            store: Box::new(NoStore),
            file: Some(crate::source_tokens::TokenFile::under(Some(dir.path().to_path_buf()), dir.path())),
        };
        let d: crate::models::RecipeDefaults = serde_json::from_str(r#"{"systems":["aarch64-linux"],"cpus":2,"memory_gb":4,"disk_gb":40,"network":"shared","share":false,"ephemeral":false}"#).unwrap();
        let vm = InstanceConfig::new("r", "f", "i", "/i", "aarch64-linux", &d, 2222, omaflake_sdk::time::now());
        let mut token = input("token").dto();
        token.secret = true;
        token.keep = true;
        let mut url = input("url").dto();
        url.keep = true;
        let mut group = input("group").dto();
        group.default = Some(String::new());
        let setup = ModuleSetupDto {
            module: "omaflake.macos.github-runner".into(),
            title: "Runner".into(),
            command: "github-runner-setup".into(),
            run: SetupRun::Once,
            inputs: vec![url, token, group],
        };
        let mut state = SetupState::default();
        let given = |pairs: &[(&str, &str)]| pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
        // Nothing kept: the token is needed; an unknown input is refused
        let e = values_for(&vm, &setup, &given(&[("url", "https://github.com/o")]), &state, &tokens).unwrap_err();
        assert!(e.message().contains("TOKEN is needed"), "{}", e.message());
        assert!(values_for(&vm, &setup, &given(&[("nope", "x")]), &state, &tokens).is_err());
        // Given: used; the empty default makes group optional
        let v = values_for(&vm, &setup, &given(&[("url", "https://github.com/o"), ("token", "t1")]), &state, &tokens)
            .unwrap();
        assert_eq!(v["token"], "t1");
        assert_eq!(v["group"], "");
        // Kept (as `run` keeps them): a secret in the store, a plain value in setup.json
        tokens.set_account(&account(&vm, &setup.module, "token"), "l", Some("t2")).unwrap();
        state.modules.insert(
            setup.module.clone(),
            ModuleDone {
                at: None,
                kept: vec!["url".into(), "token".into()],
                values: BTreeMap::from([("url".into(), "https://github.com/k".into())]),
            },
        );
        let v = values_for(&vm, &setup, &given(&[]), &state, &tokens).unwrap();
        assert_eq!((v["url"].as_str(), v["token"].as_str()), ("https://github.com/k", "t2"));
        // Removing the VM forgets the kept secret
        state.write(dir.path()).unwrap();
        forget_vm(&vm, dir.path(), &tokens);
        assert!(tokens.get_account(&account(&vm, &setup.module, "token")).is_none());
    }

    #[test]
    fn the_remote_line_waits_for_the_command() {
        let line = remote_line("github-runner-setup");
        assert!(line.starts_with("sh -c '"));
        assert!(line.contains("command -v github-runner-setup"));
        assert!(line.ends_with("exec github-runner-setup --omaflake-setup'"));
        assert_eq!(line.matches('\'').count(), 2, "only the outer quotes");
    }

    #[test]
    fn setup_json_round_trip() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(SetupState::read(dir.path()), SetupState::default());
        let mut s = SetupState::default();
        s.modules.insert(
            "omaflake.macos.github-runner".into(),
            ModuleDone {
                at: Some("2026-12-05T10:00:00Z".parse().unwrap()),
                kept: vec!["url".into(), "token".into()],
                values: BTreeMap::from([("url".into(), "https://github.com/o".into())]),
            },
        );
        s.write(dir.path()).unwrap();
        let text = std::fs::read_to_string(SetupState::path(dir.path())).unwrap();
        assert!(text.contains("https://omaflake.dev/schema/setup/v1.json"));
        assert!(!text.contains("token\":"), "names only, never a secret's value");
        assert_eq!(SetupState::read(dir.path()), s);
        let dtos = s.dtos(&[ModuleSetupDto {
            module: "omaflake.macos.github-runner".into(),
            title: "GitHub Actions runner".into(),
            command: "github-runner-setup".into(),
            run: SetupRun::Once,
            inputs: vec![],
        }]);
        assert_eq!(dtos[0].kept, vec!["url".to_string(), "token".to_string()]);
        assert!(dtos[0].done.is_some());
    }
}
