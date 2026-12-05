// SPDX-License-Identifier: AGPL-3.0-or-later
//! `omaf setup` (plan B206): give a module in a running VM what it needs after the start – a runner's URL and token,
//! an auth key. The values go to the core service (`vms.setup`), which hands them to the module's command in the guest
//! over SSH on standard input – never on a command line or into a log. A secret is asked hidden in a terminal, or read
//! from standard input with `--stdin <input>`; what the module keeps for the VM is used when nothing is given.

use std::collections::BTreeMap;
use std::io::{IsTerminal, Write};

use serde_json::json;

use omaflake_core::Error;
use omaflake_sdk::codes;
use omaflake_sdk::types::{JobState, Vm, VmSetupDto};

use super::service;
use crate::util::{Outcome, pad, read_line};

/// The setup `module` means: its id, its name, or "<author>/<name>"; none: the VM's only one
fn pick<'a>(vm: &'a Vm, module: Option<&str>) -> Result<&'a VmSetupDto, Error> {
    let matches = |s: &VmSetupDto, m: &str| {
        let mut parts = s.module.splitn(3, '.');
        let (author, _, name) = (parts.next(), parts.next(), parts.next());
        s.module == m || name == Some(m) || author.zip(name).is_some_and(|(a, n)| format!("{a}/{n}") == m)
    };
    match module {
        Some(m) => vm.setup.iter().find(|s| matches(s, m)).ok_or_else(|| {
            Error::with_code(
                codes::NOT_FOUND,
                format!("{} has no module {m} to set up – omaf setup {}", vm.name, vm.name),
            )
        }),
        None => match vm.setup.as_slice() {
            [] => Err(Error::with_code(codes::NOT_FOUND, format!("{} has nothing to set up", vm.name))),
            [one] => Ok(one),
            _ => Err(Error::new(format!(
                "{} has several modules to set up – say which: omaf setup {} <module> ({})",
                vm.name,
                vm.name,
                vm.setup.iter().map(|s| s.module.as_str()).collect::<Vec<_>>().join(", ")
            ))),
        },
    }
}

/// What `omaf setup <vm>` shows without a terminal to ask in, or with `--list`
fn show(vm: &Vm) {
    if vm.setup.is_empty() {
        println!("{} has nothing to set up.", vm.name);
        return;
    }
    for s in &vm.setup {
        let state = match s.done {
            Some(at) => format!("set up {}", crate::util::local_date(&at, "%Y-%m-%d %H:%M")),
            None => "not set up yet".into(),
        };
        println!("{}{}  {}", pad(&s.module, 32), pad(&s.title, 26), state);
        for i in &s.inputs {
            let mut notes = Vec::new();
            if i.secret {
                notes.push("secret");
            }
            if s.kept.contains(&i.name) {
                notes.push("kept");
            }
            let notes = if notes.is_empty() { String::new() } else { format!(" ({})", notes.join(", ")) };
            println!("    {}{}{notes}", pad(&i.name, 14), i.title);
        }
    }
}

pub fn run(name: &str, module: Option<&str>, set: &[String], stdin: Option<&str>, list: bool) -> Outcome {
    let vm: Vm = service::rpc_as("vms.get", json!({"name": name}))?;
    if list {
        show(&vm);
        return Ok(());
    }
    let setup = pick(&vm, module)?;
    let mut values = BTreeMap::new();
    for pair in set {
        let (k, v) = pair
            .split_once('=')
            .ok_or_else(|| Error::new(format!("--set {pair}: write <input>=<value> – omaf setup {name} --list")))?;
        if setup.inputs.iter().any(|i| i.name == k && i.secret) {
            return Err(Error::new(format!(
                "{k} is a secret – not on the command line (it would be in the shell's history): --stdin {k}, or let \
                 omaf setup ask"
            ))
            .into());
        }
        values.insert(k.to_string(), v.to_string());
    }
    if let Some(k) = stdin {
        if !setup.inputs.iter().any(|i| i.name == k) {
            return Err(Error::new(format!("{} has no input {k}", setup.title)).into());
        }
        let v = read_line().unwrap_or_default();
        values.insert(k.to_string(), v);
    }
    // In a terminal: what is not given yet is asked, one after the other; Return keeps what is kept or offered
    if std::io::stdin().is_terminal() && stdin.is_none() {
        println!("Set up {} in {}", setup.title, vm.name);
        for i in &setup.inputs {
            if values.contains_key(&i.name) {
                continue;
            }
            if let Some(help) = &i.help {
                println!("  {help}");
            }
            let kept = setup.kept.contains(&i.name);
            let value = if i.secret {
                let hint = if kept { " (Return: the kept one)" } else { "" };
                crate::tty::read_passphrase(&format!("{}{hint}: ", i.title))?
            } else {
                let hint = i.default.as_deref().map(|d| format!(" [{d}]")).unwrap_or_default();
                print!("{}{hint}: ", i.title);
                let _ = std::io::stdout().flush();
                read_line().unwrap_or_default()
            };
            if !value.is_empty() {
                values.insert(i.name.clone(), value);
            }
        }
    }
    let job = service::rpc_job(
        "vms.setup",
        json!({"name": vm.name, "module": setup.module, "values": values}),
        &mut service::to_stderr,
    )?;
    match job.state {
        JobState::Finished => {
            if let Some(m) = job.result.as_ref().and_then(|r| r.get("message")).and_then(|m| m.as_str()) {
                println!("{m}.");
            }
            Ok(())
        }
        JobState::Cancelled => Err(Error::with_code(codes::CANCELLED, "Setup cancelled").into()),
        _ => {
            let why = job.error.unwrap_or_else(|| "The setup failed".into());
            let log = job.log_file.map(|f| format!(" (log: {f})")).unwrap_or_default();
            Err(Error::new(format!("{why}{log}")).into())
        }
    }
}
