// SPDX-License-Identifier: AGPL-3.0-or-later
//! Module fields on the command line (plan B206): `omaf settings <vm>` – the values of a VM's modules that can change
//! after it was created (a runner's URL and token, a background) –, and `--set` of `omaf new` and `omaf build`. A value
//! is "<module>/<field>=<value>" ("github-runner/url=https://github.com/o") or "<field>=<value>" when one module has
//! the field. A secret never goes on a command line (it would be in the shell's history): it is asked hidden in a
//! terminal, or read from standard input with `--stdin <field>`.

use std::collections::BTreeMap;
use std::io::{IsTerminal, Write};

use serde_json::{Value, json};

use omaflake_client::codes;
use omaflake_client::types::{FieldType, FieldWhen, JobState, ModuleFieldDto, ModuleFieldsDto, RecipeList, Vm};
use omaflake_core::Error;
use omaflake_core::module_fields::find_field;

use super::service;
use crate::util::{Outcome, pad, read_line};

/// Values by module ("author/name") and field
pub type Values = BTreeMap<String, BTreeMap<String, Value>>;

/// The module fields of a recipe (by its ID), as the service knows them
pub fn fields_of_recipe(recipe: &str) -> Result<Vec<ModuleFieldsDto>, Error> {
    let list: RecipeList = service::rpc_as("recipes.list", json!({}))?;
    Ok(list.recipes.into_iter().find(|r| r.id == recipe).and_then(|r| r.parts).map(|p| p.fields).unwrap_or_default())
}

/// `--set` and `--stdin` as values of the fields with `when` among `whens` (checked by the service)
pub fn parse(
    modules: &[ModuleFieldsDto],
    whens: &[FieldWhen],
    set: &[String],
    stdin: Option<&str>,
    hint: &str,
) -> Result<Values, Error> {
    let only: Vec<ModuleFieldsDto> = modules
        .iter()
        .map(|m| {
            let mut m = m.clone();
            m.fields.retain(|f| whens.contains(&f.when));
            m
        })
        .filter(|m| !m.fields.is_empty())
        .collect();
    let mut values = Values::new();
    for pair in set {
        let (k, v) =
            pair.split_once('=').ok_or_else(|| Error::new(format!("--set {pair}: write <field>=<value> – {hint}")))?;
        let (m, f) = find_field(&only, k.trim()).map_err(|e| Error::new(format!("--set {pair}: {e} – {hint}")))?;
        if f.kind == FieldType::Secret {
            return Err(Error::new(format!(
                "{k} is a secret – not on the command line (it would be in the shell's history): --stdin {k}, or let \
                 omaf ask in a terminal"
            )));
        }
        values.entry(m.reference.clone()).or_default().insert(f.name.clone(), json!(v));
    }
    if let Some(k) = stdin {
        let (m, f) = find_field(&only, k.trim()).map_err(|e| Error::new(format!("--stdin {k}: {e} – {hint}")))?;
        let v = read_line().unwrap_or_default();
        values.entry(m.reference.clone()).or_default().insert(f.name.clone(), json!(v));
    }
    Ok(values)
}

/// Asks in a terminal for each field of `fields` not given yet (`ask(field)`: whether to ask it); Return keeps the
/// value offered
pub fn ask(
    modules: &[ModuleFieldsDto],
    values: &mut Values,
    ask: &dyn Fn(&ModuleFieldsDto, &ModuleFieldDto) -> bool,
) -> Result<(), Error> {
    for m in modules {
        for f in &m.fields {
            if values.get(&m.reference).is_some_and(|v| v.contains_key(&f.name)) || !ask(m, f) {
                continue;
            }
            if let Some(help) = &f.help {
                println!("  {help}");
            }
            let label = format!("{} – {}", m.title, f.title);
            let value = if f.kind == FieldType::Secret {
                crate::tty::read_passphrase(&format!("{label}: "))?
            } else {
                let offered = f.default.as_ref().map(|d| match d {
                    Value::String(s) => s.clone(),
                    other => other.to_string(),
                });
                let choices = if f.kind == FieldType::GithubRunners {
                    " (org[:count[:group]], … – omaf github login first)".to_string()
                } else if f.options.is_empty() {
                    String::new()
                } else {
                    format!(" ({})", f.options.join(", "))
                };
                let hint = offered.map(|d| format!(" [{d}]")).unwrap_or_default();
                print!("{label}{choices}{hint}: ");
                let _ = std::io::stdout().flush();
                read_line().unwrap_or_default()
            };
            if !value.trim().is_empty() {
                values.entry(m.reference.clone()).or_default().insert(f.name.clone(), json!(value));
            }
        }
    }
    Ok(())
}

/// What `omaf settings <vm> --list` shows
fn show(vm: &Vm) {
    if vm.modules.is_empty() {
        println!("{} has no module settings.", vm.name);
        return;
    }
    for m in &vm.modules {
        let state = if !m.missing.is_empty() {
            format!("needs {}", m.missing.join(", "))
        } else if m.pending && vm.status == omaflake_client::models::VmStatus::Running {
            format!("new values – not handed over yet: omaf settings {} again", vm.name)
        } else if m.pending {
            "new values – handed over at the next start".into()
        } else {
            match m.applied {
                Some(at) => format!("set up {}", crate::util::local_date(&at, "%Y-%m-%d %H:%M")),
                None => String::new(),
            }
        };
        println!("{}{}  {}", pad(&m.reference, 30), pad(&m.title, 26), state);
        for f in &m.fields {
            let value = if f.kind == FieldType::Secret {
                if m.secrets.contains(&f.name) { "(kept)".to_string() } else { String::new() }
            } else {
                match m.values.get(&f.name).or(f.default.as_ref()) {
                    Some(Value::String(s)) => s.clone(),
                    // Runners on GitHub (plan B212): as --set takes them
                    Some(v @ Value::Array(_)) if f.kind == FieldType::GithubRunners => runner_text(v),
                    Some(v) => v.to_string(),
                    None => String::new(),
                }
            };
            let when = if f.when == FieldWhen::Create { " (at creation)" } else { "" };
            println!("    {}{}{when}  {value}", pad(&f.name, 14), pad(&f.title, 26));
        }
    }
}

/// A `github-runners` value as `--set` takes it: "org:count[:group], …"
fn runner_text(v: &Value) -> String {
    let rows: Vec<omaflake_client::types::GithubRunnerRow> = serde_json::from_value(v.clone()).unwrap_or_default();
    rows.iter()
        .map(|r| match &r.group {
            Some(g) => format!("{}:{}:{g}", r.org, r.count),
            None => format!("{}:{}", r.org, r.count),
        })
        .collect::<Vec<_>>()
        .join(", ")
}

pub fn run(name: &str, set: &[String], stdin: Option<&str>, clear: &[String], list: bool) -> Outcome {
    let vm: Vm = service::rpc_as("vms.get", json!({"name": name}))?;
    if list {
        show(&vm);
        return Ok(());
    }
    let modules: Vec<ModuleFieldsDto> = vm
        .modules
        .iter()
        .map(|m| ModuleFieldsDto {
            module: m.module.clone(),
            reference: m.reference.clone(),
            title: m.title.clone(),
            command: None,
            fields: m.fields.clone(),
        })
        .collect();
    if !modules.iter().any(|m| m.fields.iter().any(|f| f.when == FieldWhen::Always)) {
        return Err(Error::with_code(codes::NOT_FOUND, format!("{name} has no module settings that can change")).into());
    }
    let hint = format!("omaf settings {name} --list");
    let mut values = parse(&modules, &[FieldWhen::Always], set, stdin, &hint)?;
    let mut cleared: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for c in clear {
        let (m, f) = find_field(&modules, c).map_err(|e| Error::new(format!("--clear {c}: {e} – {hint}")))?;
        cleared.entry(m.reference.clone()).or_default().push(f.name.clone());
    }
    // In a terminal and nothing given: every field asked, one after the other – Return keeps what it has
    if set.is_empty() && stdin.is_none() && clear.is_empty() && std::io::stdin().is_terminal() {
        println!("Settings of {name} – Return keeps a value");
        let current = |m: &ModuleFieldsDto, f: &ModuleFieldDto| -> ModuleFieldDto {
            let mut f = f.clone();
            if let Some(v) = vm.modules.iter().find(|x| x.reference == m.reference).and_then(|x| x.values.get(&f.name))
            {
                f.default = Some(v.clone());
            }
            f
        };
        let offered: Vec<ModuleFieldsDto> = modules
            .iter()
            .map(|m| {
                let mut x = m.clone();
                x.fields = m.fields.iter().filter(|f| f.when == FieldWhen::Always).map(|f| current(m, f)).collect();
                x
            })
            .collect();
        ask(&offered, &mut values, &|_, _| true)?;
    }
    // Nothing changed: a running VM still waiting for its values gets them again (the last handing over failed)
    let vm: Vm = if values.is_empty() && cleared.is_empty() {
        let waiting = vm.status == omaflake_client::models::VmStatus::Running
            && vm.modules.iter().any(|m| m.pending && m.missing.is_empty());
        if !waiting {
            println!("Nothing changed.");
            return Ok(());
        }
        vm
    } else {
        service::rpc_as("vms.settings", json!({"name": name, "fields": values, "clear": cleared, "apply": false}))?
    };
    let running = vm.status == omaflake_client::models::VmStatus::Running;
    match vm.modules.iter().find(|m| !m.missing.is_empty()) {
        Some(m) => println!("Saved – {} still needs {}.", m.title, m.missing.join(", ")),
        None if running && vm.modules.iter().any(|m| m.pending) => {
            let job = service::rpc_job("vms.setup", json!({"name": name}), &mut service::to_stderr)?;
            match job.state {
                JobState::Finished => println!("Saved and handed to {name}."),
                JobState::Cancelled => return Err(Error::with_code(codes::CANCELLED, "Cancelled").into()),
                _ => {
                    let why = job.error.unwrap_or_else(|| "Handing the values over failed".into());
                    let log = job.log_file.map(|f| format!(" (log: {f})")).unwrap_or_default();
                    return Err(Error::new(format!("Saved, but {why}{log}")).into());
                }
            }
        }
        None if vm.modules.iter().any(|m| m.pending) => println!("Saved – handed to {name} at its next start."),
        None => println!("Saved."),
    }
    Ok(())
}
