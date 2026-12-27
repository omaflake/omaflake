// SPDX-License-Identifier: AGPL-3.0-or-later
//! Handing a module's values to a VM (plan B206): a field's kinds, checks and what the VM's setup.json holds are
//! `omaflake_core::module_fields`; here setup.json is read and written, secrets go to the Keychain or the Secret
//! Service, and the values into the guest over SSH.

use std::collections::BTreeMap;
use std::path::Path;
use std::time::Duration;

use serde_json::Value;

use crate::backend::VmBackend;
use crate::cancellation::Cancellation;
use crate::file_format::{FormatFiles, write_atomic};
use crate::shell::{RunOptions, Shell};
use crate::source_tokens::{Removed, Tokens};
use omaflake_core::error::{Error, Result};
use omaflake_core::instances::InstanceConfig;
use omaflake_core::module_fields::{
    RunnerTokens, SETUP_ARGUMENT, SetupState, account, command_name, copy_line, guest_file_name, remote_line,
    runner_rows, runners_input,
};
use omaflake_core::types::{FieldType, FieldWhen, ModuleFieldDto, ModuleFieldsDto, VmModuleDto};
use omaflake_core::{codes, vm_err};

/// How long the guest may take to answer SSH after a start
const WAIT_FOR_SSH: Duration = Duration::from_secs(180);

/// A VM's setup.json (`SetupState`) on the disk
pub trait SetupFile: Sized {
    /// The VM's values; none when there is no file (or none this omaflake reads)
    fn read(instance_dir: &Path) -> SetupState;
    /// Writes it; one that is there and cannot be read is not written over
    fn write(&self, instance_dir: &Path) -> Result<()>;
    /// After a reset or upgrade (a fresh disk): the VM has none of the values any more – they are handed over again
    fn forget_applied(instance_dir: &Path) -> Result<()>;
}

impl SetupFile for SetupState {
    fn read(instance_dir: &Path) -> SetupState {
        std::fs::read(Self::path(instance_dir))
            .ok()
            .and_then(|d| Self::FILE_FORMAT.decode::<SetupState>(&d).ok())
            .map(|(s, _)| s)
            .unwrap_or_default()
    }

    fn write(&self, instance_dir: &Path) -> Result<()> {
        let file = Self::path(instance_dir);
        Self::FILE_FORMAT.check_intact(&file)?;
        write_atomic(&file, &Self::FILE_FORMAT.encode(self)?)
    }

    fn forget_applied(instance_dir: &Path) -> Result<()> {
        let mut state = Self::read(instance_dir);
        if state.modules.values().all(|m| m.applied.is_none()) {
            return Ok(());
        }
        for m in state.modules.values_mut() {
            m.applied = None;
            m.applied_values.clear();
        }
        state.write(instance_dir)
    }
}

impl RunnerTokens for crate::github::Github {
    fn registration_token(&self, org: &str) -> Result<String> {
        crate::github::Github::registration_token(self, org)
    }
    fn remove_token(&self, org: &str) -> Result<String> {
        crate::github::Github::remove_token(self, org)
    }
}

fn label(vm: &InstanceConfig, module: &str, field: &str) -> String {
    format!("omaflake VM {} – {module} {field}", vm.name)
}

/// The organisations a VM was given runners in (plan B212): every `github-runners` value its commands took
pub fn runner_orgs(instance_dir: &Path) -> Vec<String> {
    let state = SetupState::read(instance_dir);
    let mut orgs: Vec<String> = state
        .modules
        .values()
        .filter(|m| m.applied.is_some())
        .flat_map(|m| m.applied_values.values())
        .filter(|v| v.is_array())
        .filter_map(|v| runner_rows(v).ok())
        .flatten()
        .map(|r| r.org)
        .collect();
    orgs.sort();
    orgs.dedup();
    orgs
}

/// Deletes the VM's secrets in the Keychain or Secret Service (when the VM is removed); setup.json goes with its folder.
/// At the first that cannot be deleted it ends with an error, and setup.json names those still there for the next try.
/// `Removed::NotFound` when that is so for one of them.
pub fn forget_vm(vm: &InstanceConfig, instance_dir: &Path, tokens: &Tokens) -> Result<Removed> {
    let mut state = SetupState::read(instance_dir);
    let mut done = Ok(Removed::Gone);
    let mut some = false;
    'all: for (module, m) in &mut state.modules {
        while let Some(name) = m.secrets.last().cloned() {
            match tokens.remove_account(&account(vm, module, &name)) {
                Ok(Removed::Gone) => {}
                Ok(Removed::NotFound) => done = Ok(Removed::NotFound),
                Err(e) => {
                    done = Err(e);
                    break 'all;
                }
            }
            m.secrets.pop();
            m.new_secrets.retain(|s| s != &name);
            some = true;
        }
    }
    if some {
        state.write(instance_dir)?;
    }
    done
}

/// Stores values for the VM (checked with `check_values`): a plain value in setup.json, a secret in the store. A value
/// given replaces the one there; `clear` names fields to empty (back to their default). Once the store refuses, it is
/// not asked again: the error names the secrets that are as they were, all the rest is saved. `Removed::NotFound` when
/// that is so for a secret emptied.
pub fn store_values(
    vm: &InstanceConfig,
    instance_dir: &Path,
    modules: &[ModuleFieldsDto],
    values: &BTreeMap<String, BTreeMap<String, Value>>,
    clear: &BTreeMap<String, Vec<String>>,
    tokens: &Tokens,
) -> Result<Removed> {
    let mut state = SetupState::read(instance_dir);
    let mut removed = Removed::Gone;
    let mut refused: Option<Error> = None;
    let mut unchanged: Vec<String> = Vec::new();
    for m in modules {
        let given = values.get(&m.reference);
        let cleared = clear.get(&m.reference);
        if given.is_none() && cleared.is_none() {
            continue;
        }
        let st = state.modules.entry(m.reference.clone()).or_default();
        let stored = st.secrets.clone();
        let mut keep = |f: &ModuleFieldDto, secret: Option<&str>| {
            if refused.is_none() {
                let account = account(vm, &m.reference, &f.name);
                refused = match secret {
                    Some(_) => tokens.set_account(&account, &label(vm, &m.reference, &f.name), secret).err(),
                    None => match tokens.remove_account(&account) {
                        Ok(r) => {
                            if stored.contains(&f.name) && r == Removed::NotFound {
                                removed = r;
                            }
                            None
                        }
                        Err(e) => Some(e),
                    },
                };
            }
            if refused.is_some() {
                unchanged.push(format!("{} – {}", m.title, f.title));
            }
            refused.is_none()
        };
        for f in m.fields.iter().filter(|f| f.when != FieldWhen::Build) {
            if let Some(v) = given.and_then(|g| g.get(&f.name)) {
                if f.kind == FieldType::Secret {
                    let secret = v.as_str().unwrap_or_default();
                    if !keep(f, Some(secret)) {
                        continue;
                    }
                    if !st.secrets.contains(&f.name) {
                        st.secrets.push(f.name.clone());
                    }
                    if !st.new_secrets.contains(&f.name) {
                        st.new_secrets.push(f.name.clone());
                    }
                } else {
                    st.values.insert(f.name.clone(), v.clone());
                }
            } else if cleared.is_some_and(|c| c.contains(&f.name)) {
                if f.kind == FieldType::Secret {
                    if !keep(f, None) {
                        continue;
                    }
                    st.secrets.retain(|s| s != &f.name);
                    st.new_secrets.retain(|s| s != &f.name);
                } else {
                    st.values.remove(&f.name);
                }
            }
        }
    }
    state.write(instance_dir)?;
    match refused {
        Some(e) => Err(vm_err!("{} Not changed: {}. Everything else is saved.", sentence(&e), unchanged.join(", "))),
        None => Ok(removed),
    }
}

fn sentence(e: &Error) -> String {
    let text = e.message();
    if text.ends_with('.') { text.to_string() } else { format!("{text}.") }
}

// MARK: Handing them over

/// This computer's host name (empty when the system has none)
pub fn host_name() -> String {
    let mut buf = [0u8; 256];
    // SAFETY: the buffer is valid for its length; gethostname writes at most that many bytes
    if unsafe { libc::gethostname(buf.as_mut_ptr().cast(), buf.len()) } != 0 {
        return String::new();
    }
    let end = buf.iter().position(|&b| b == 0).unwrap_or(buf.len());
    String::from_utf8_lossy(&buf[..end]).into_owned()
}

#[allow(clippy::too_many_arguments)]
/// Hands the VM `vm` the values of one module: copies its files in, runs its command with all its values, then
/// remembers what it took and forgets a secret it does not keep. `log` gets the command's output, line by line.
pub fn apply(
    vm: &InstanceConfig,
    instance_dir: &Path,
    backend: &dyn VmBackend,
    module: &VmModuleDto,
    command: &str,
    tokens: &Tokens,
    runners: &dyn RunnerTokens,
    cancel: &Cancellation,
    log: &dyn Fn(&str),
) -> Result<()> {
    if !command_name(command) {
        return Err(vm_err!("Not a command: {}", command));
    }
    if !module.missing.is_empty() {
        return Err(vm_err!("{} needs {} first", module.title, module.missing.join(", ")));
    }
    if !backend.wait_for_ssh(vm, WAIT_FOR_SSH) {
        return Err(vm_err!(codes::VM_STOPPED, "{} does not answer over SSH – is it running?", vm.name));
    }
    let state = SetupState::read(instance_dir);
    let st = state.modules.get(&module.reference).cloned().unwrap_or_default();
    let ssh = |line: String, input: &[u8]| -> Result<crate::shell::ShellResult> {
        let argv = backend.ssh_arguments(vm, &[line]);
        let (exe, args) = argv.split_first().ok_or_else(|| vm_err!("No ssh command"))?;
        Shell::run(exe, args, &RunOptions { input: Some(input), cancel: Some(cancel), ..Default::default() })
    };
    let mut input = serde_json::Map::new();
    for f in &module.fields {
        let value = match f.kind {
            FieldType::Secret if st.has_secret(f) => {
                let secret = tokens.get_account(&account(vm, &module.reference, &f.name))?;
                let secret = secret.ok_or_else(|| {
                    vm_err!(
                        "{} – {}: this value is not stored on this computer any more – enter it again",
                        module.title,
                        f.title
                    )
                })?;
                Some(Value::String(secret))
            }
            FieldType::Secret => None,
            FieldType::File => match st.values.get(&f.name).and_then(Value::as_str) {
                Some(path) => {
                    let data =
                        std::fs::read(path).map_err(|e| vm_err!("{} – {}: {} ({})", module.title, f.title, path, e))?;
                    log(&format!("Copy {} into {}", guest_file_name(path), vm.name));
                    let r = ssh(copy_line(&module.reference, &f.name, path), &data)?;
                    if r.status != 0 {
                        return Err(vm_err!("Could not copy {} into {}: {}", path, vm.name, r.stderr.trim()));
                    }
                    Some(Value::String(r.stdout.trim().to_string()))
                }
                None => None,
            },
            FieldType::GithubRunners => {
                let rows = |v: Option<&Value>| v.map(runner_rows).transpose().map(Option::unwrap_or_default);
                let now = rows(st.values.get(&f.name)).map_err(|e| vm_err!("{}: {}", f.title, e))?;
                // What the VM was given last – nothing after a fresh disk
                let before = if st.applied.is_some() {
                    rows(st.applied_values.get(&f.name)).unwrap_or_default()
                } else {
                    vec![]
                };
                if now.is_empty() && before.is_empty() {
                    None
                } else {
                    log(&format!("Runner tokens from GitHub for {}", vm.name));
                    Some(runners_input(&now, &before, runners)?)
                }
            }
            _ => st.values.get(&f.name).cloned().or_else(|| f.default.clone()),
        };
        input.insert(f.name.clone(), value.unwrap_or(Value::Null));
    }
    let data = serde_json::to_vec(&input).map_err(|e| vm_err!("{e}"))?;
    log(&format!("{command} {SETUP_ARGUMENT} in {}", vm.name));
    let result = ssh(remote_line(command, &vm.name, &host_name()), &data)?;
    for line in result.stdout.lines().chain(result.stderr.lines()) {
        log(line);
    }
    if result.status != 0 {
        let last = result.stderr.lines().rev().chain(result.stdout.lines().rev()).find(|l| !l.trim().is_empty());
        return Err(vm_err!(
            "{} failed in {} (exit {}){}",
            command,
            vm.name,
            result.status,
            last.map(|l| format!(": {l}")).unwrap_or_default()
        ));
    }
    // Taken: remembered; a secret it does not keep is forgotten
    let mut state = SetupState::read(instance_dir);
    let st = state.modules.entry(module.reference.clone()).or_default();
    st.applied = Some(omaflake_core::time::now());
    st.applied_values = st.values.clone();
    st.new_secrets.clear();
    for f in module.fields.iter().filter(|f| f.kind == FieldType::Secret && !f.keep) {
        if st.secrets.contains(&f.name) {
            // The guest has it already: one that cannot be removed now stays named here, and goes the next time
            match tokens.remove_account(&account(vm, &module.reference, &f.name)) {
                Ok(removed) => {
                    st.secrets.retain(|s| s != &f.name);
                    if let Some(note) = removed.note() {
                        log(&format!("{} – {}: {note}", module.title, f.title));
                    }
                }
                Err(e) => log(&format!("{} – {}: {e}", module.title, f.title)),
            }
        }
    }
    state.write(instance_dir)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::source_tokens::StoreError;
    use omaflake_core::module_fields::{ModuleField, SetupState, account};
    use serde_json::json;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex};

    fn runner() -> Vec<ModuleFieldsDto> {
        let fields = json!([
            {"name": "url", "type": "text", "when": "always", "title": "URL", "required": true},
            {"name": "token", "type": "secret", "when": "always", "title": "TOKEN", "required": true},
            {"name": "seed", "type": "text", "when": "build", "title": "SEED"}
        ]);
        let fields: Vec<ModuleField> = serde_json::from_value(fields).unwrap();
        vec![ModuleFieldsDto {
            module: "omaflake.macos.github-runner".into(),
            reference: "omaflake/github-runner".into(),
            title: "Runner".into(),
            command: Some("github-runner-setup".into()),
            fields: fields.iter().map(ModuleField::dto).collect(),
        }]
    }

    /// A keyring that can be locked
    #[derive(Clone, Default)]
    struct Keyring {
        items: Arc<Mutex<BTreeMap<String, String>>>,
        locked: Arc<AtomicBool>,
        asked: Arc<AtomicUsize>,
    }
    impl Keyring {
        fn unlocked(&self) -> std::result::Result<std::sync::MutexGuard<'_, BTreeMap<String, String>>, StoreError> {
            self.asked.fetch_add(1, Ordering::Relaxed);
            if self.locked.load(Ordering::Relaxed) { Err(StoreError::Locked) } else { Ok(self.items.lock().unwrap()) }
        }
    }
    impl crate::source_tokens::SecretStore for Keyring {
        fn place(&self) -> crate::source_tokens::TokenPlace {
            crate::source_tokens::TokenPlace::Keyring
        }
        fn get(&self, a: &str) -> std::result::Result<Option<String>, StoreError> {
            Ok(self.unlocked()?.get(a).cloned())
        }
        fn has(&self, a: &str) -> std::result::Result<bool, StoreError> {
            Ok(self.items.lock().unwrap().contains_key(a))
        }
        fn set(&self, a: &str, _: &str, t: &str) -> std::result::Result<(), StoreError> {
            self.unlocked()?.insert(a.into(), t.into());
            Ok(())
        }
        fn delete(&self, a: &str) -> std::result::Result<(), StoreError> {
            self.unlocked()?.remove(a);
            Ok(())
        }
    }

    /// What is stored or removed is saved, what is not is named, and the next try does the rest
    #[test]
    fn a_locked_keyring_says_what_is_unchanged() {
        let dir = tempfile::tempdir().unwrap();
        let keyring = Keyring::default();
        let tokens = Tokens { store: Box::new(keyring.clone()), file: None };
        let d: omaflake_core::recipes::RecipeDefaults = serde_json::from_str(r#"{"systems":["aarch64-linux"],"cpus":2,"memory_gb":4,"disk_gb":40,"network":"shared","share":false,"ephemeral":false}"#).unwrap();
        let vm = InstanceConfig::new("r", "f", "i", "/i", "aarch64-linux", &d, 2222, omaflake_core::time::now());
        let fields: Vec<ModuleField> = serde_json::from_value(json!([
            {"name": "url", "type": "text", "when": "always", "title": "URL"},
            {"name": "a", "type": "secret", "when": "always", "title": "A"},
            {"name": "b", "type": "secret", "when": "always", "title": "B"}
        ]))
        .unwrap();
        let mut modules = runner();
        modules[0].fields = fields.iter().map(ModuleField::dto).collect();
        let module = modules[0].reference.clone();
        let store = |values: Value, clear: &[&str]| {
            let values = BTreeMap::from([(module.clone(), serde_json::from_value(values).unwrap())]);
            let clear = BTreeMap::from([(module.clone(), clear.iter().map(|c| c.to_string()).collect())]);
            store_values(&vm, dir.path(), &modules, &values, &clear, &tokens)
        };
        let state = || SetupState::read(dir.path()).modules[&module].clone();
        store(json!({"a": "1", "b": "2"}), &[]).unwrap();
        keyring.locked.store(true, Ordering::Relaxed);
        keyring.asked.store(0, Ordering::Relaxed);
        let error = store(json!({"url": "https://x", "b": "3"}), &["a"]).unwrap_err();
        assert!(error.message().contains("Not changed: Runner – A, Runner – B."), "{error}");
        assert_eq!(keyring.asked.load(Ordering::Relaxed), 1, "the user is asked to unlock it once");
        assert_eq!(state().values["url"], json!("https://x"));
        assert_eq!(state().secrets, ["a", "b"]);
        // Removing the VM: refused, and nothing is forgotten that is still there
        assert!(forget_vm(&vm, dir.path(), &tokens).is_err());
        assert_eq!(state().secrets, ["a", "b"]);
        keyring.locked.store(false, Ordering::Relaxed);
        store(json!({"b": "3"}), &["a"]).unwrap();
        assert_eq!(state().secrets, ["b"]);
        assert_eq!(keyring.items.lock().unwrap().values().collect::<Vec<_>>(), ["3"]);
        forget_vm(&vm, dir.path(), &tokens).unwrap();
        assert!(keyring.items.lock().unwrap().is_empty() && state().secrets.is_empty());
    }

    /// A VM's secrets in a keyring that cannot be reached: nothing is changed, and the VM is not removed without them.
    /// Forgotten, they are said to be missing instead, and the VM can go
    #[test]
    fn an_unreachable_keyring_keeps_the_vms_secrets() {
        let dir = tempfile::tempdir().unwrap();
        let file = crate::source_tokens::TokenFile::under(Some(dir.path().join("config")), dir.path());
        let on = Tokens { store: Box::new(Keyring::default()), file: Some(file.clone()) };
        let off = Tokens { store: Box::new(NoStore), file: Some(file) };
        let d: omaflake_core::recipes::RecipeDefaults = serde_json::from_str(r#"{"systems":["aarch64-linux"],"cpus":2,"memory_gb":4,"disk_gb":40,"network":"shared","share":false,"ephemeral":false}"#).unwrap();
        let vm = InstanceConfig::new("r", "f", "i", "/i", "aarch64-linux", &d, 2222, omaflake_core::time::now());
        let modules = runner();
        let module = modules[0].reference.clone();
        let values = |v: &str| BTreeMap::from([(module.clone(), BTreeMap::from([("token".to_string(), json!(v))]))]);
        let clear = BTreeMap::from([(module.clone(), vec!["token".to_string()])]);
        let secrets = || SetupState::read(dir.path()).modules[&module].secrets.clone();
        store_values(&vm, dir.path(), &modules, &values("t1"), &BTreeMap::new(), &on).unwrap();
        let error = store_values(&vm, dir.path(), &modules, &values("t2"), &BTreeMap::new(), &off).unwrap_err();
        assert!(error.message().starts_with("Not stored") && error.message().contains("Not changed: "), "{error}");
        assert!(store_values(&vm, dir.path(), &modules, &BTreeMap::new(), &clear, &off).is_err());
        assert!(forget_vm(&vm, dir.path(), &off).is_err());
        assert_eq!(secrets(), ["token"]);
        assert_eq!(on.get_account(&account(&vm, &module, "token")).unwrap().as_deref(), Some("t1"));
        assert_eq!(off.forget_keyring().unwrap(), 1);
        assert_eq!(forget_vm(&vm, dir.path(), &off).unwrap(), Removed::NotFound);
        assert!(secrets().is_empty());
    }

    /// A secret handed over and not to be kept, which could not be removed, is not handed over again
    #[test]
    fn a_used_secret_does_not_count() {
        let modules = runner();
        let token = modules[0].fields.iter().find(|f| f.name == "token").unwrap();
        let mut st = omaflake_core::module_fields::ModuleState {
            secrets: vec!["token".into()],
            new_secrets: vec!["token".into()],
            ..Default::default()
        };
        assert!(!token.keep && st.has_secret(token));
        st.new_secrets.clear();
        assert!(!st.has_secret(token));
        assert_eq!(omaflake_core::module_fields::missing(&modules[0].fields[1..2], &st), ["token"]);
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
    fn stored_missing_pending_and_forgotten() {
        let dir = tempfile::tempdir().unwrap();
        let tokens = Tokens {
            store: Box::new(NoStore),
            file: Some(crate::source_tokens::TokenFile::under(Some(dir.path().to_path_buf()), dir.path())),
        };
        let d: omaflake_core::recipes::RecipeDefaults = serde_json::from_str(r#"{"systems":["aarch64-linux"],"cpus":2,"memory_gb":4,"disk_gb":40,"network":"shared","share":false,"ephemeral":false}"#).unwrap();
        let vm = InstanceConfig::new("r", "f", "i", "/i", "aarch64-linux", &d, 2222, omaflake_core::time::now());
        let modules = runner();
        let module = "omaflake/github-runner";
        // Nothing given: both required fields missing, the build field is not the VM's
        let dto = &SetupState::read(dir.path()).dtos(&modules)[0];
        assert_eq!(dto.missing, vec!["url".to_string(), "token".to_string()]);
        assert_eq!(dto.fields.len(), 2);
        assert!(dto.pending);
        // Given: the URL in setup.json, the token in the store – never in the file
        let values = BTreeMap::from([(
            module.to_string(),
            BTreeMap::from([("url".to_string(), json!("https://github.com/o")), ("token".into(), json!("t1"))]),
        )]);
        store_values(&vm, dir.path(), &modules, &values, &BTreeMap::new(), &tokens).unwrap();
        let text = std::fs::read_to_string(SetupState::path(dir.path())).unwrap();
        assert!(text.contains("https://omaflake.dev/schema/setup/v2.json"));
        assert!(!text.contains("t1"), "never a secret's value");
        assert_eq!(tokens.get_account(&account(&vm, module, "token")).unwrap().as_deref(), Some("t1"));
        let dto = &SetupState::read(dir.path()).dtos(&modules)[0];
        assert!(dto.missing.is_empty() && dto.pending);
        assert_eq!(dto.secrets, vec!["token".to_string()]);
        // Taken by the command (what `apply` writes): not pending; the token not kept, yet no longer missing
        let mut state = SetupState::read(dir.path());
        let st = state.modules.get_mut(module).unwrap();
        st.applied = Some(omaflake_core::time::now());
        st.applied_values = st.values.clone();
        st.new_secrets.clear();
        st.secrets.clear();
        state.write(dir.path()).unwrap();
        let dto = &SetupState::read(dir.path()).dtos(&modules)[0];
        assert!(!dto.pending && dto.missing.is_empty());
        // Another URL: pending again; emptied: missing again
        let other = BTreeMap::from([(
            module.to_string(),
            BTreeMap::from([("url".to_string(), json!("https://github.com/p"))]),
        )]);
        store_values(&vm, dir.path(), &modules, &other, &BTreeMap::new(), &tokens).unwrap();
        assert!(SetupState::read(dir.path()).dtos(&modules)[0].pending);
        let clear = BTreeMap::from([(module.to_string(), vec!["url".to_string()])]);
        store_values(&vm, dir.path(), &modules, &BTreeMap::new(), &clear, &tokens).unwrap();
        assert_eq!(SetupState::read(dir.path()).dtos(&modules)[0].missing, vec!["url".to_string()]);
        // A reset: handed over again; removing the VM forgets a kept secret
        SetupState::forget_applied(dir.path()).unwrap();
        assert!(SetupState::read(dir.path()).modules[module].applied.is_none());
        store_values(&vm, dir.path(), &modules, &values, &BTreeMap::new(), &tokens).unwrap();
        forget_vm(&vm, dir.path(), &tokens).unwrap();
        assert!(tokens.get_account(&account(&vm, module, "token")).unwrap().is_none());
    }
}
