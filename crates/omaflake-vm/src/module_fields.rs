// SPDX-License-Identifier: AGPL-3.0-or-later
//! What a module asks for (plan B206) – module.toml `[[fields]]` and `[setup]` (module/v4). A field has a `type` (text,
//! secret, file, choice, number, switch; module/v5: github-runners, plan B212) and a `when`:
//!
//! - `build`: asked on the build page; the value is built into the image – part of what the image is (image.json
//!   `fields`, a rebuild asks for the same, another value is another image), visible to everyone who has the image. It
//!   reaches the Nix module as data (`omaflake.fields.<name>`), never as code. A secret never is a build field; a file
//!   for the build is a fixed-output path of the Nix Store with its hash (module/v3's `[[files]]`, `needed_files`).
//! - `create`: asked once in the New VM form, handed to the VM at its first start.
//! - `always`: asked in the New VM form and later in the VM's settings; handed to the VM at once while it runs, else
//!   at its next start.
//!
//! A VM's values never reach Nix: omaflake hands them to the module's `[setup] command` in the guest over SSH, as one
//! JSON object on standard input (`<command> --omaflake-setup`) – every value in its own type, a file as its path in
//! the guest (copied there first) – never on a command line, in a log or in the activity. The values are kept in the
//! VM's `setup.json` (schema setup/v1), a secret in the Keychain or the Secret Service (`Tokens`, account
//! `vm-field:<VM's omaflake ID>:<module>:<field>`) until its command took it – longer only with `keep`. All of it goes
//! with the VM (`forget_vm`).
//!
//! A `github-runners` field (module/v5, plan B212) keeps rows of organisation, runner group and count. Its command gets
//! each row with a registration token omaflake mints on the host just before (`RunnerTokens`), and a row of count 0
//! with a removal token for an organisation whose runners went (fewer runners: the row has both); no token is kept.

use crate::file_format::FormatFiles;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::backend::VmBackend;
use crate::cancellation::Cancellation;
use crate::file_format::write_atomic;
use crate::shell::{RunOptions, Shell};
use crate::source_tokens::Tokens;
use omaflake_core::codes;
use omaflake_core::error::Result;
use omaflake_core::file_format::{FileFormat, Step};
use omaflake_core::instances::InstanceConfig;
use omaflake_core::needed_files::NeededFile;
use omaflake_core::time::Date;
use omaflake_core::types::{FieldType, FieldWhen, GithubRunnerRow, ModuleFieldDto, ModuleFieldsDto, VmModuleDto};
use omaflake_core::vm_err;

/// The argument the command is called with: "the values are on standard input"
pub const SETUP_ARGUMENT: &str = "--omaflake-setup";
/// The variable that holds the VM's name for the `[setup]` command
pub const VM_NAME_VARIABLE: &str = "OMAFLAKE_VM";
/// The variable that holds the host's short name (up to its first dot) for the `[setup]` command
pub const HOST_NAME_VARIABLE: &str = "OMAFLAKE_HOST";
/// How long omaflake waits in the guest for the command to be there (the system activating)
const WAIT_FOR_COMMAND: Duration = Duration::from_secs(180);
/// How long the guest may take to answer SSH after a start
const WAIT_FOR_SSH: Duration = Duration::from_secs(180);
/// Where a file field's file goes in the guest, below the guest user's home
const GUEST_FOLDER: &str = ".omaflake/fields";

/// One `[[fields]]` entry of module.toml
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ModuleField {
    pub name: String,
    #[serde(rename = "type")]
    pub kind: FieldType,
    pub when: FieldWhen,
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title_de: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub help: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub help_de: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub placeholder: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub placeholder_de: Option<String>,
    #[serde(default)]
    pub required: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default: Option<Value>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub options: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub step: Option<i64>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub accept: Vec<String>,
    #[serde(default)]
    pub keep: bool,
    // A file for the build (module/v3's `[[files]]`): its name in the Nix Store and its hash, where it may be
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub store: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hash: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mode: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub from: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub search: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
}

/// module.toml `[setup]`
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModuleSetup {
    /// A command on the guest's PATH (`github-runner-setup`)
    pub command: String,
}

/// A field's name: a JSON key and Nix attribute a shell script reads easily – a–z, 0–9 and "_", starting with a letter
fn field_name(name: &str) -> bool {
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

/// The longest text value omaflake takes (a token, a URL, a seed)
const MAX_TEXT: usize = 4096;

impl ModuleField {
    /// For the VM (create and always) – the others are build fields
    pub fn for_vm(&self) -> bool {
        self.when != FieldWhen::Build
    }

    /// A build field that is built into the image as a value (not a file)
    pub fn build_value(&self) -> bool {
        self.when == FieldWhen::Build && self.kind != FieldType::File
    }

    pub fn dto(&self) -> ModuleFieldDto {
        ModuleFieldDto {
            name: self.name.clone(),
            kind: self.kind,
            when: self.when,
            title: self.title.clone(),
            title_de: self.title_de.clone(),
            help: self.help.clone(),
            help_de: self.help_de.clone(),
            placeholder: self.placeholder.clone(),
            placeholder_de: self.placeholder_de.clone(),
            required: self.required,
            default: self.default.clone(),
            options: self.options.clone(),
            min: self.min,
            max: self.max,
            step: self.step,
            accept: self.accept.clone(),
            keep: self.keep,
        }
    }

    /// A file for the build as `needed_files` knows it
    pub fn needed_file(&self) -> Option<NeededFile> {
        if self.kind != FieldType::File || self.when != FieldWhen::Build {
            return None;
        }
        Some(NeededFile {
            name: self.store.clone()?,
            hash: self.hash.clone()?,
            mode: self.mode.clone().unwrap_or_else(|| "recursive".into()),
            title: self.title.clone(),
            from: self.from.clone(),
            search: self.search.clone(),
            url: self.url.clone(),
        })
    }

    /// module/v3's `[[files]]` entry as a file field of the build (its name as the store name)
    pub fn of_file(f: &NeededFile) -> ModuleField {
        let name: String = f
            .name
            .to_lowercase()
            .chars()
            .map(|c| if c.is_ascii_lowercase() || c.is_ascii_digit() { c } else { '_' })
            .collect();
        ModuleField {
            name,
            kind: FieldType::File,
            when: FieldWhen::Build,
            title: f.title().to_string(),
            title_de: None,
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
            store: Some(f.name.clone()),
            hash: Some(f.hash.clone()),
            mode: Some(f.mode.clone()),
            from: f.from.clone(),
            search: f.search.clone(),
            url: f.url.clone(),
        }
    }

    /// What is wrong with the entry (None: fine)
    fn problem(&self) -> Option<String> {
        let n = &self.name;
        if !field_name(n) {
            return Some(format!("fields: name \"{n}\" is not 1–32 characters a–z, 0–9, \"_\""));
        }
        if self.title.trim().is_empty() {
            return Some(format!("fields: \"{n}\" needs a title"));
        }
        let file_keys = self.store.is_some()
            || self.hash.is_some()
            || self.mode.is_some()
            || !self.from.is_empty()
            || !self.search.is_empty()
            || self.url.is_some();
        match (self.kind, self.when) {
            // A secret in an image would be visible to everyone who has the image – and in the Nix Store
            (FieldType::Secret, FieldWhen::Build) => {
                return Some(format!(
                    "fields: the secret \"{n}\" is never built into an image – when = \"create\" or \"always\""
                ));
            }
            (FieldType::GithubRunners, FieldWhen::Build) => {
                return Some(format!(
                    "fields: the runners \"{n}\" belong to a VM, never to an image – when = \"create\" or \"always\""
                ));
            }
            (FieldType::File, FieldWhen::Build) => {
                if self.store.is_none() || self.hash.is_none() {
                    // OPEN (plan B206): a file for the build without a hash, added as it is
                    return Some(format!("fields: the file \"{n}\" for the build needs its store name and hash"));
                }
                if let Some(p) = self.needed_file().and_then(|f| f.problem()) {
                    return Some(p.replacen("files:", &format!("fields: \"{n}\":"), 1));
                }
            }
            _ if file_keys => {
                return Some(format!(
                    "fields: \"{n}\" – store, hash, mode, from, search and url are for a file of the build"
                ));
            }
            _ => {}
        }
        if matches!(self.kind, FieldType::Secret | FieldType::File | FieldType::GithubRunners) && self.default.is_some()
        {
            return Some(format!("fields: the {} \"{n}\" cannot have a default", self.kind.as_str()));
        }
        if self.keep && self.kind != FieldType::Secret {
            return Some(format!("fields: \"{n}\" – keep is for secrets (other values are kept anyway)"));
        }
        if !self.accept.is_empty() && self.kind != FieldType::File {
            return Some(format!("fields: \"{n}\" – accept is for files"));
        }
        if let Some(e) = self.accept.iter().find(|e| e.is_empty() || !e.chars().all(|c| c.is_ascii_alphanumeric())) {
            return Some(format!("fields: \"{n}\" – accept \"{e}\" is a file extension without the dot"));
        }
        match self.kind {
            FieldType::Choice if self.options.is_empty() => {
                return Some(format!("fields: the choice \"{n}\" needs options"));
            }
            FieldType::Choice => {}
            _ if !self.options.is_empty() => return Some(format!("fields: \"{n}\" – options are for a choice")),
            _ => {}
        }
        let numeric = self.min.is_some() || self.max.is_some() || self.step.is_some();
        if numeric && self.kind != FieldType::Number {
            return Some(format!("fields: \"{n}\" – min, max and step are for a number"));
        }
        if let (Some(a), Some(b)) = (self.min, self.max)
            && a > b
        {
            return Some(format!("fields: \"{n}\" – min is above max"));
        }
        if self.step.is_some_and(|s| s < 1) {
            return Some(format!("fields: \"{n}\" – step is 1 or more"));
        }
        if let Some(d) = &self.default
            && let Err(e) = self.check(d)
        {
            return Some(format!("fields: the default of \"{n}\" – {e}"));
        }
        None
    }

    /// The value as this field takes it – a number or switch also from its text (the CLI's `--set`); `Ok(None)`: no
    /// value (empty)
    pub fn check(&self, v: &Value) -> std::result::Result<Option<Value>, String> {
        let text = |v: &Value| v.as_str().map(str::trim).map(str::to_string);
        match self.kind {
            FieldType::Text | FieldType::Secret | FieldType::File => {
                let Some(s) = v.as_str() else { return Err("a text is needed".into()) };
                let s = if self.kind == FieldType::Secret { s.to_string() } else { s.trim().to_string() };
                if s.is_empty() {
                    return Ok(None);
                }
                if s.len() > MAX_TEXT || s.chars().any(|c| c.is_control() && c != '\t') {
                    return Err(format!("at most {MAX_TEXT} characters on one line"));
                }
                if self.kind == FieldType::File {
                    let ext = Path::new(&s).extension().and_then(|e| e.to_str()).unwrap_or_default().to_lowercase();
                    if !self.accept.is_empty() && !self.accept.iter().any(|a| a.eq_ignore_ascii_case(&ext)) {
                        return Err(format!("a file of {}", self.accept.join(", ")));
                    }
                }
                Ok(Some(Value::String(s)))
            }
            FieldType::Choice => {
                let Some(s) = text(v) else { return Err("one of the options is needed".into()) };
                if s.is_empty() {
                    return Ok(None);
                }
                if self.options.contains(&s) {
                    Ok(Some(Value::String(s)))
                } else {
                    Err(format!("one of {}", self.options.join(", ")))
                }
            }
            FieldType::Number => {
                let n = match v {
                    Value::Number(n) => n.as_i64(),
                    Value::String(s) if s.trim().is_empty() => return Ok(None),
                    Value::String(s) => s.trim().parse::<i64>().ok(),
                    _ => None,
                };
                let Some(n) = n else { return Err("a whole number is needed".into()) };
                if self.min.is_some_and(|m| n < m) || self.max.is_some_and(|m| n > m) {
                    let (a, b) = (self.min.map(|m| m.to_string()), self.max.map(|m| m.to_string()));
                    return Err(format!("from {} to {}", a.as_deref().unwrap_or("…"), b.as_deref().unwrap_or("…")));
                }
                Ok(Some(Value::from(n)))
            }
            FieldType::GithubRunners => {
                runner_rows(v).map(|rows| (!rows.is_empty()).then(|| serde_json::to_value(rows).unwrap_or(Value::Null)))
            }
            FieldType::Switch => match v {
                Value::Bool(b) => Ok(Some(Value::Bool(*b))),
                Value::String(s) => match s.trim() {
                    "" => Ok(None),
                    "true" | "on" | "yes" | "1" => Ok(Some(Value::Bool(true))),
                    "false" | "off" | "no" | "0" => Ok(Some(Value::Bool(false))),
                    _ => Err("on or off (true or false)".into()),
                },
                _ => Err("on or off (true or false)".into()),
            },
        }
    }
}

/// A `github-runners` value's rows (plan B212): a list of `{org, group, count}`, or as the CLI types it,
/// "org[:count[:group]]" separated by commas. Rows of count 0 go, an organisation once; checked.
pub fn runner_rows(v: &Value) -> std::result::Result<Vec<GithubRunnerRow>, String> {
    let mut rows: Vec<GithubRunnerRow> = match v {
        Value::Null => Vec::new(),
        Value::String(s) => {
            let mut rows = Vec::new();
            for part in s.split(',').map(str::trim).filter(|p| !p.is_empty()) {
                let mut it = part.splitn(3, ':');
                let org = it.next().unwrap_or_default().trim().to_string();
                let count = match it.next().map(str::trim).filter(|c| !c.is_empty()) {
                    Some(c) => c.parse::<i64>().map_err(|_| format!("\"{part}\": org[:count[:group]]"))?,
                    None => 1,
                };
                let group = it.next().map(|g| g.trim().to_string()).filter(|g| !g.is_empty());
                rows.push(GithubRunnerRow { org, group, count });
            }
            rows
        }
        Value::Array(_) => serde_json::from_value(v.clone()).map_err(|_| "rows of org, group and count".to_string())?,
        _ => return Err("rows of org, group and count".into()),
    };
    let mut seen = BTreeSet::new();
    for r in &mut rows {
        r.org = r.org.trim().to_string();
        crate::github::check_org(&r.org).map_err(|_| format!("\"{}\" is not a GitHub organisation", r.org))?;
        if !seen.insert(r.org.to_lowercase()) {
            return Err(format!("{} is there twice", r.org));
        }
        if !(0..=crate::github::MAX_RUNNERS).contains(&r.count) {
            return Err(format!("{}: from 0 to {} runners", r.org, crate::github::MAX_RUNNERS));
        }
        r.group = r.group.take().map(|g| g.trim().to_string()).filter(|g| !g.is_empty() && g != "Default");
        if r.group.as_ref().is_some_and(|g| g.len() > 64 || g.chars().any(char::is_control)) {
            return Err(format!("{}: a runner group of at most 64 characters", r.org));
        }
    }
    rows.retain(|r| r.count > 0);
    Ok(rows)
}

/// Mints the runners' short-lived tokens on the host (plan B212; `github::Github`, a fake in tests)
pub trait RunnerTokens {
    fn registration_token(&self, org: &str) -> Result<String>;
    fn remove_token(&self, org: &str) -> Result<String>;
}

impl RunnerTokens for crate::github::Github {
    fn registration_token(&self, org: &str) -> Result<String> {
        crate::github::Github::registration_token(self, org)
    }
    fn remove_token(&self, org: &str) -> Result<String> {
        crate::github::Github::remove_token(self, org)
    }
}

/// What a `github-runners` field hands its command: every row with a fresh registration token, and for an
/// organisation with fewer runners than the VM had (none: a row of count 0) a removal token
pub fn runners_input(now: &[GithubRunnerRow], before: &[GithubRunnerRow], mint: &dyn RunnerTokens) -> Result<Value> {
    let mut out = Vec::new();
    for r in now {
        let mut row = serde_json::json!({"org": r.org, "group": r.group.clone().unwrap_or_else(|| "Default".into()), "count": r.count});
        row["token"] = Value::String(mint.registration_token(&r.org)?);
        if before.iter().any(|b| b.org.eq_ignore_ascii_case(&r.org) && b.count > r.count) {
            row["remove_token"] = Value::String(mint.remove_token(&r.org)?);
        }
        out.push(row);
    }
    for b in before.iter().filter(|b| !now.iter().any(|r| r.org.eq_ignore_ascii_case(&b.org))) {
        out.push(serde_json::json!({"org": b.org, "count": 0, "remove_token": mint.remove_token(&b.org)?}));
    }
    Ok(Value::Array(out))
}

/// What is wrong with a module's fields and setup (None: fine) – checked when the module is read
pub fn problem(fields: &[ModuleField], setup: Option<&ModuleSetup>) -> Option<String> {
    if let Some(setup) = setup
        && !command_name(&setup.command)
    {
        return Some(format!("setup: command \"{}\" is not one word of a–z, A–Z, 0–9 and \"._+-\"", setup.command));
    }
    let mut seen = BTreeSet::new();
    for f in fields {
        if let Some(p) = f.problem() {
            return Some(p);
        }
        if !seen.insert(f.name.as_str()) {
            return Some(format!("fields: \"{}\" twice", f.name));
        }
        if f.for_vm() && setup.is_none() {
            return Some(format!(
                "fields: \"{}\" is for a VM (when = \"{}\") – the module needs a [setup] command to take it",
                f.name,
                if f.when == FieldWhen::Create { "create" } else { "always" }
            ));
        }
    }
    None
}

/// A module's fields as the API shows them (None: it has none)
pub fn dto(module: &crate::modules::Module) -> Option<ModuleFieldsDto> {
    if module.fields.is_empty() {
        return None;
    }
    Some(ModuleFieldsDto {
        module: module.id.clone(),
        reference: module.reference(),
        title: module.title.clone(),
        command: module.setup.as_ref().map(|s| s.command.clone()),
        fields: module.fields.iter().map(ModuleField::dto).collect(),
    })
}

/// The key a form keeps a field's value under ("field:omaflake/github-runner:url")
pub fn value_key(module: &str, field: &str) -> String {
    format!("field:{module}:{field}")
}

/// The form values of the fields (`value_key`) by module and field
pub fn form_values(values: &BTreeMap<String, Value>) -> BTreeMap<String, BTreeMap<String, Value>> {
    let mut out: BTreeMap<String, BTreeMap<String, Value>> = BTreeMap::new();
    for (k, v) in values {
        if let Some((module, field)) = k.strip_prefix("field:").and_then(|r| r.rsplit_once(':')) {
            out.entry(module.to_string()).or_default().insert(field.to_string(), v.clone());
        }
    }
    out
}

/// The field a reference names: "<module>/<field>" with the module as "author/name" or "name", or only "<field>" when
/// one module has it
pub fn find_field<'a>(
    modules: &'a [ModuleFieldsDto],
    reference: &str,
) -> std::result::Result<(&'a ModuleFieldsDto, &'a ModuleFieldDto), String> {
    let (module, field) = match reference.rsplit_once('/') {
        Some((m, f)) => (Some(m), f),
        None => (None, reference),
    };
    let hits: Vec<_> = modules
        .iter()
        .filter(|m| {
            module.is_none_or(|x| m.reference == x || m.reference.rsplit('/').next() == Some(x) || m.module == x)
        })
        .flat_map(|m| m.fields.iter().filter(|f| f.name == field).map(move |f| (m, f)))
        .collect();
    match hits.as_slice() {
        [one] => Ok(*one),
        [] => Err(format!("no field {reference}")),
        _ => Err(format!(
            "{reference} is in several modules – say which: {}",
            hits.iter().map(|(m, f)| format!("{}/{}", m.reference, f.name)).collect::<Vec<_>>().join(", ")
        )),
    }
}

/// Checks `given` (by module and field) against the modules' fields with `when` among `whens`: every value its type,
/// no field that is not there. Empty values are left out.
pub fn check_values(
    modules: &[ModuleFieldsDto],
    given: &BTreeMap<String, BTreeMap<String, Value>>,
    whens: &[FieldWhen],
) -> Result<BTreeMap<String, BTreeMap<String, Value>>> {
    let mut out: BTreeMap<String, BTreeMap<String, Value>> = BTreeMap::new();
    for (module, values) in given {
        let Some(m) = modules.iter().find(|m| &m.reference == module) else {
            return Err(vm_err!("The recipe has no module {} with fields", module));
        };
        for (name, v) in values {
            let Some(f) = m.fields.iter().find(|f| &f.name == name && whens.contains(&f.when)) else {
                return Err(vm_err!("{} has no field {} here", m.title, name));
            };
            let field = field_of(f);
            match field.check(v) {
                Ok(Some(v)) => {
                    out.entry(module.clone()).or_default().insert(name.clone(), v);
                }
                Ok(None) => {}
                Err(e) => return Err(vm_err!("{} – {}: {}", m.title, f.title, e)),
            }
        }
    }
    Ok(out)
}

/// A field's DTO as the core's field (to check a value)
pub fn field_of(f: &ModuleFieldDto) -> ModuleField {
    ModuleField {
        name: f.name.clone(),
        kind: f.kind,
        when: f.when,
        title: f.title.clone(),
        title_de: f.title_de.clone(),
        help: f.help.clone(),
        help_de: f.help_de.clone(),
        placeholder: f.placeholder.clone(),
        placeholder_de: f.placeholder_de.clone(),
        required: f.required,
        default: f.default.clone(),
        options: f.options.clone(),
        min: f.min,
        max: f.max,
        step: f.step,
        accept: f.accept.clone(),
        keep: f.keep,
        store: None,
        hash: None,
        mode: None,
        from: vec![],
        search: vec![],
        url: None,
    }
}

// MARK: setup.json

static SETUP_STEPS: [Step; 2] = [|_| Ok(()), |_| Ok(())];

/// One module's values for a VM in setup.json
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModuleState {
    /// The values given (never a secret's)
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub values: BTreeMap<String, Value>,
    /// The secrets in the Keychain or Secret Service (names)
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub secrets: Vec<String>,
    /// Secrets given since the command last ran (names)
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub new_secrets: Vec<String>,
    /// When the command last took the values; None: not yet since the VM was created, reset or upgraded
    #[serde(default, skip_serializing_if = "Option::is_none", with = "omaflake_core::time::iso8601::option")]
    pub applied: Option<Date>,
    /// The values it took then
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub applied_values: BTreeMap<String, Value>,
}

/// `<instance>/setup.json`: the VM's values of its modules' fields (plan B206) – never a secret's
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct SetupState {
    #[serde(default)]
    pub modules: BTreeMap<String, ModuleState>,
}

impl SetupState {
    pub const FILE: &'static str = "setup.json";
    pub const FILE_FORMAT: FileFormat = FileFormat::new("setup", "setup.json", 1, &SETUP_STEPS);

    pub fn path(instance_dir: &Path) -> PathBuf {
        instance_dir.join(Self::FILE)
    }

    /// The VM's values; none when there is no file (or none this omaflake reads)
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

    /// After a reset or upgrade (a fresh disk): the VM has none of the values any more – they are handed over again
    pub fn forget_applied(instance_dir: &Path) -> Result<()> {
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

    /// The VM's state per module with fields for a VM, as the API shows it
    pub fn dtos(&self, modules: &[ModuleFieldsDto]) -> Vec<VmModuleDto> {
        modules
            .iter()
            .filter(|m| m.fields.iter().any(|f| f.when != FieldWhen::Build))
            .map(|m| {
                let st = self.modules.get(&m.reference).cloned().unwrap_or_default();
                let fields: Vec<ModuleFieldDto> =
                    m.fields.iter().filter(|f| f.when != FieldWhen::Build).cloned().collect();
                VmModuleDto {
                    module: m.module.clone(),
                    reference: m.reference.clone(),
                    title: m.title.clone(),
                    applied: st.applied,
                    pending: st.applied.is_none() || st.values != st.applied_values || !st.new_secrets.is_empty(),
                    missing: missing(&fields, &st),
                    values: st.values,
                    secrets: st.secrets,
                    fields,
                }
            })
            .collect()
    }
}

/// The required fields without a value: a secret has one while it is kept or new, or when its command took one
/// before (the runner registered – a token is needed only to register again)
pub fn missing(fields: &[ModuleFieldDto], st: &ModuleState) -> Vec<String> {
    fields
        .iter()
        .filter(|f| f.required && f.default.is_none())
        .filter(|f| match f.kind {
            FieldType::Secret => !st.secrets.contains(&f.name) && st.applied.is_none(),
            _ => !st.values.contains_key(&f.name),
        })
        .map(|f| f.name.clone())
        .collect()
}

// MARK: Secrets

/// The Keychain / Secret Service account of a secret – the VM's whole omaflake ID, so a renamed or another VM of the
/// same name never gets it
pub fn account(vm: &InstanceConfig, module: &str, field: &str) -> String {
    format!(
        "vm-field:{}:{module}:{field}",
        omaflake_core::omaflake_id::OmaflakeId::vm(vm, omaflake_core::omaflake_id::OmaflakeId::LENGTH)
    )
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

/// Deletes the VM's secrets in the Keychain or Secret Service (when the VM is removed); setup.json goes with its folder
pub fn forget_vm(vm: &InstanceConfig, instance_dir: &Path, tokens: &Tokens) {
    let state = SetupState::read(instance_dir);
    for (module, m) in &state.modules {
        for name in &m.secrets {
            let _ = tokens.set_account(&account(vm, module, name), "", None);
        }
    }
}

/// Stores values for the VM (checked with `check_values`): a plain value in setup.json, a secret in the store. A value
/// given replaces the one there; `clear` names fields to empty (back to their default).
pub fn store_values(
    vm: &InstanceConfig,
    instance_dir: &Path,
    modules: &[ModuleFieldsDto],
    values: &BTreeMap<String, BTreeMap<String, Value>>,
    clear: &BTreeMap<String, Vec<String>>,
    tokens: &Tokens,
) -> Result<()> {
    let mut state = SetupState::read(instance_dir);
    for m in modules {
        let given = values.get(&m.reference);
        let cleared = clear.get(&m.reference);
        if given.is_none() && cleared.is_none() {
            continue;
        }
        let st = state.modules.entry(m.reference.clone()).or_default();
        for f in m.fields.iter().filter(|f| f.when != FieldWhen::Build) {
            if let Some(v) = given.and_then(|g| g.get(&f.name)) {
                if f.kind == FieldType::Secret {
                    let secret = v.as_str().unwrap_or_default();
                    tokens.set_account(
                        &account(vm, &m.reference, &f.name),
                        &label(vm, &m.reference, &f.name),
                        Some(secret),
                    )?;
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
                    let _ = tokens.set_account(&account(vm, &m.reference, &f.name), "", None);
                    st.secrets.retain(|s| s != &f.name);
                    st.new_secrets.retain(|s| s != &f.name);
                } else {
                    st.values.remove(&f.name);
                }
            }
        }
    }
    state.write(instance_dir)
}

// MARK: Handing them over

/// The line the guest's shell runs: wait until the command is on the PATH, then run it with `SETUP_ARGUMENT`, the VM's
/// name in `VM_NAME_VARIABLE` and the host's in `HOST_NAME_VARIABLE` – a NixOS guest's host name is its recipe's, the
/// same in every VM of an image, so a command that names something after the VM (a runner) needs these
pub fn remote_line(command: &str, vm: &str, host: &str) -> String {
    let tries = WAIT_FOR_COMMAND.as_secs() / 2;
    let clean = |s: &str| -> String { s.chars().filter(|c| c.is_ascii_alphanumeric() || "_-".contains(*c)).collect() };
    let (vm, host) = (clean(vm), clean(host.split('.').next().unwrap_or_default()));
    format!(
        "sh -c 'i=0; while ! command -v {command} >/dev/null 2>&1; do i=$((i+1)); if [ \"$i\" -ge {tries} ]; then echo \"omaflake: {command} is not in this VM – was its image built from an older recipe?\" >&2; exit 127; fi; sleep 2; done; exec env {VM_NAME_VARIABLE}={vm} {HOST_NAME_VARIABLE}={host} {command} {SETUP_ARGUMENT}'"
    )
}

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

/// A file name the guest's shell takes without quoting
fn guest_file_name(path: &str) -> String {
    let name = Path::new(path).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let clean: String =
        name.chars().map(|c| if c.is_ascii_alphanumeric() || "._-".contains(c) { c } else { '_' }).collect();
    let clean = clean.trim_start_matches('.').to_string();
    if clean.is_empty() { "file".into() } else { clean }
}

/// The line that writes a file field's file (standard input) into the guest and prints its path there
pub fn copy_line(module: &str, field: &str, file: &str) -> String {
    let module: String = module.chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' { c } else { '_' }).collect();
    let dir = format!("\"$HOME\"/{GUEST_FOLDER}/{module}/{field}");
    let name = guest_file_name(file);
    format!("sh -c 'rm -rf {dir} && mkdir -p {dir} && cat > {dir}/{name} && cd {dir} && printf %s \"$PWD/{name}\"'")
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
            FieldType::Secret => st
                .secrets
                .contains(&f.name)
                .then(|| tokens.get_account(&account(vm, &module.reference, &f.name)))
                .flatten()
                .map(Value::String),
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
            let _ = tokens.set_account(&account(vm, &module.reference, &f.name), "", None);
            st.secrets.retain(|s| s != &f.name);
        }
    }
    state.write(instance_dir)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn field(name: &str, kind: FieldType, when: FieldWhen) -> ModuleField {
        let mut f = field_of(&ModuleFieldDto {
            name: name.into(),
            kind,
            when,
            title: name.to_uppercase(),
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
        });
        if kind == FieldType::Choice {
            f.options = vec!["a".into(), "b".into()];
        }
        f
    }

    fn setup() -> Option<ModuleSetup> {
        Some(ModuleSetup { command: "github-runner-setup".into() })
    }

    #[test]
    fn problems() {
        let text = field("url", FieldType::Text, FieldWhen::Always);
        assert_eq!(problem(&[], None), None);
        assert_eq!(problem(std::slice::from_ref(&text), setup().as_ref()), None);
        assert!(problem(std::slice::from_ref(&text), None).unwrap().contains("[setup]"));
        // A build field needs no command; a secret is never one
        assert_eq!(problem(&[field("seed", FieldType::Text, FieldWhen::Build)], None), None);
        let p = problem(&[field("token", FieldType::Secret, FieldWhen::Build)], setup().as_ref()).unwrap();
        assert!(p.contains("never built into an image"), "{p}");
        // A file for the build needs its store name and hash
        let p = problem(&[field("xcode", FieldType::File, FieldWhen::Build)], None).unwrap();
        assert!(p.contains("store name and hash"), "{p}");
        let bad = ModuleSetup { command: "rm -rf /".into() };
        assert!(problem(&[], Some(&bad)).unwrap().contains("not one word"));
        assert!(problem(&[field("Url", FieldType::Text, FieldWhen::Build)], None).unwrap().contains("a–z"));
        assert!(problem(&[text.clone(), text.clone()], setup().as_ref()).unwrap().contains("twice"));
        let mut secret = field("token", FieldType::Secret, FieldWhen::Always);
        secret.default = Some(json!("x"));
        assert!(problem(&[secret], setup().as_ref()).unwrap().contains("cannot have a default"));
        let mut kept = text.clone();
        kept.keep = true;
        assert!(problem(&[kept], setup().as_ref()).unwrap().contains("keep is for secrets"));
        let mut choice = field("c", FieldType::Choice, FieldWhen::Build);
        choice.default = Some(json!("z"));
        assert!(problem(&[choice], None).unwrap().contains("one of a, b"));
        let mut n = field("n", FieldType::Number, FieldWhen::Build);
        n.min = Some(5);
        n.max = Some(1);
        assert!(problem(&[n], None).unwrap().contains("min is above max"));
    }

    #[test]
    fn values_in_their_type() {
        let mut n = field("n", FieldType::Number, FieldWhen::Build);
        n.min = Some(1);
        n.max = Some(10);
        assert_eq!(n.check(&json!(3)), Ok(Some(json!(3))));
        assert_eq!(n.check(&json!("4")), Ok(Some(json!(4))), "from the command line");
        assert!(n.check(&json!(11)).is_err());
        assert!(n.check(&json!("x")).is_err());
        assert_eq!(n.check(&json!("")), Ok(None));
        let s = field("s", FieldType::Switch, FieldWhen::Build);
        assert_eq!(s.check(&json!("on")), Ok(Some(json!(true))));
        assert_eq!(s.check(&json!(false)), Ok(Some(json!(false))));
        let c = field("c", FieldType::Choice, FieldWhen::Build);
        assert_eq!(c.check(&json!("b")), Ok(Some(json!("b"))));
        assert!(c.check(&json!("z")).is_err());
        let t = field("t", FieldType::Text, FieldWhen::Build);
        assert_eq!(t.check(&json!("  seed ")), Ok(Some(json!("seed"))));
        assert!(t.check(&json!("a\nb")).is_err(), "one line");
        let mut f = field("f", FieldType::File, FieldWhen::Always);
        f.accept = vec!["png".into()];
        assert!(f.check(&json!("/x/b.PNG")).is_ok());
        assert!(f.check(&json!("/x/b.jpg")).is_err());
    }

    fn runner() -> Vec<ModuleFieldsDto> {
        let mut url = field("url", FieldType::Text, FieldWhen::Always);
        url.required = true;
        let mut token = field("token", FieldType::Secret, FieldWhen::Always);
        token.required = true;
        let seed = field("seed", FieldType::Text, FieldWhen::Build);
        vec![ModuleFieldsDto {
            module: "omaflake.macos.github-runner".into(),
            reference: "omaflake/github-runner".into(),
            title: "Runner".into(),
            command: Some("github-runner-setup".into()),
            fields: vec![url.dto(), token.dto(), seed.dto()],
        }]
    }

    #[test]
    fn values_are_checked_against_the_fields() {
        let modules = runner();
        let given =
            |m: &str, f: &str, v: Value| BTreeMap::from([(m.to_string(), BTreeMap::from([(f.to_string(), v)]))]);
        let vm = [FieldWhen::Create, FieldWhen::Always];
        assert!(
            check_values(&modules, &given("omaflake/github-runner", "url", json!("https://github.com/o")), &vm).is_ok()
        );
        // A build field is not a VM's, a VM's not a build's; unknown modules and fields are refused
        assert!(check_values(&modules, &given("omaflake/github-runner", "seed", json!("x")), &vm).is_err());
        assert!(
            check_values(&modules, &given("omaflake/github-runner", "url", json!("x")), &[FieldWhen::Build]).is_err()
        );
        assert!(check_values(&modules, &given("omaflake/nope", "url", json!("x")), &vm).is_err());
        // Empty values are left out
        let out = check_values(&modules, &given("omaflake/github-runner", "url", json!(" ")), &vm).unwrap();
        assert!(out.is_empty());
        // A reference to a field: <module>/<field>, <name>/<field> or <field>
        assert_eq!(find_field(&modules, "url").unwrap().1.name, "url");
        assert_eq!(find_field(&modules, "github-runner/token").unwrap().1.name, "token");
        assert_eq!(find_field(&modules, "omaflake/github-runner/url").unwrap().1.name, "url");
        assert!(find_field(&modules, "nope").is_err());
        let form =
            BTreeMap::from([("field:omaflake/github-runner:url".to_string(), json!("u")), ("name".into(), json!("x"))]);
        assert_eq!(form_values(&form), given("omaflake/github-runner", "url", json!("u")));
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
        assert_eq!(tokens.get_account(&account(&vm, module, "token")).as_deref(), Some("t1"));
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
        forget_vm(&vm, dir.path(), &tokens);
        assert!(tokens.get_account(&account(&vm, module, "token")).is_none());
    }

    #[test]
    fn rows_of_runners_and_their_tokens() {
        let rows = runner_rows(&json!("acme:2:macos, tools, old:0")).unwrap();
        assert_eq!(
            rows,
            vec![
                GithubRunnerRow { org: "acme".into(), group: Some("macos".into()), count: 2 },
                GithubRunnerRow { org: "tools".into(), group: None, count: 1 }
            ]
        );
        assert_eq!(runner_rows(&json!([{"org": "acme", "group": "Default", "count": 1}])).unwrap()[0].group, None);
        assert!(runner_rows(&json!("acme, ACME")).unwrap_err().contains("twice"));
        assert!(runner_rows(&json!("a/b")).is_err() && runner_rows(&json!("acme:9")).is_err());
        let mut f = field("runners", FieldType::GithubRunners, FieldWhen::Always);
        assert_eq!(f.check(&json!("")).unwrap(), None);
        assert_eq!(f.check(&json!("acme:2")).unwrap(), Some(json!([{"org": "acme", "count": 2}])));
        assert!(problem(&[f.clone()], setup().as_ref()).is_none());
        f.when = FieldWhen::Build;
        assert!(problem(&[f], None).unwrap().contains("never to an image"));

        struct Mint;
        impl RunnerTokens for Mint {
            fn registration_token(&self, org: &str) -> Result<String> {
                Ok(format!("reg-{org}"))
            }
            fn remove_token(&self, org: &str) -> Result<String> {
                Ok(format!("rm-{org}"))
            }
        }
        let before = runner_rows(&json!("acme:3, gone:1")).unwrap();
        let now = runner_rows(&json!("acme:1:macos, new")).unwrap();
        assert_eq!(
            runners_input(&now, &before, &Mint).unwrap(),
            json!([
                {"org": "acme", "group": "macos", "count": 1, "token": "reg-acme", "remove_token": "rm-acme"},
                {"org": "new", "group": "Default", "count": 1, "token": "reg-new"},
                {"org": "gone", "count": 0, "remove_token": "rm-gone"}
            ])
        );
    }

    #[test]
    fn the_lines_in_the_guest() {
        let line = remote_line("github-runner-setup", "ci-x86", "mini-pc.fritz.box");
        assert!(line.starts_with("sh -c '"));
        assert!(line.contains("command -v github-runner-setup"));
        assert!(
            line.ends_with("exec env OMAFLAKE_VM=ci-x86 OMAFLAKE_HOST=mini-pc github-runner-setup --omaflake-setup'")
        );
        assert!(
            remote_line("c", "a'b; rm", "h$(x)").contains("env OMAFLAKE_VM=abrm OMAFLAKE_HOST=hx c "),
            "only a name's characters"
        );
        assert_eq!(line.matches('\'').count(), 2, "only the outer quotes");
        let copy = copy_line("omaflake/background", "image", "/tmp/pictures/My Pic's.png");
        assert_eq!(copy.matches('\'').count(), 2, "the file name needs no quotes: {copy}");
        assert!(copy.contains("omaflake_background/image/My_Pic_s.png"), "{copy}");
        assert_eq!(guest_file_name("/a/.hidden"), "hidden");
    }
}
