// SPDX-License-Identifier: AGPL-3.0-or-later
//! The tunnels at run time (plan B224): what each running VM opens (`networks::tunnels`) goes to whatever holds its
//! agent link – omaf-runner for macOS guests, the bridge for NixOS guests – as the control command `tunnels`; the link
//! welcomes its agent again with the new lists. Tunnels from this computer into a NixOS guest are QEMU `hostfwd`s on
//! its user network, added and removed over QMP; into a macOS guest omaf-runner listens itself (the `host` list).
//!
//! `apply` runs after every change of the tunnels and the networks, and when the core service sees a VM start or stop
//! or a Docker VM's published ports change (`Server::keep_tunnels`).

use std::collections::{BTreeMap, BTreeSet};
use std::time::Duration;

use serde_json::{Value, json};

use crate::backend::Backends;
use crate::diagnostics::{control_request, relay_socket};
use crate::instance_store::InstanceStore;
use crate::networks::Networks;
use crate::paths::Paths;
use crate::qmp_client::QmpClient;
use omaflake_core::error::Result;
use omaflake_core::instances::InstanceConfig;
use omaflake_core::models::{GuestKind, VmStatus};

/// A NixOS guest's address on QEMU's user network (QEMU's default `10.0.2.15`)
pub const QEMU_GUEST: &str = "10.0.2.15";

/// B180's forwards of each VM become tunnels once (instance.json keeps no forwards afterwards); a port already taken
/// by a tunnel of that VM is left
pub fn adopt_forwards(store: &InstanceStore, networks: &Networks) -> Result<()> {
    for mut c in store.list().into_iter().filter(|c| !c.forwards.is_empty()) {
        for f in &c.forwards {
            let _ = networks.add_tunnel(&c.name, &f.vm, f.port, f.to);
        }
        c.forwards.clear();
        store.save(&c)?;
    }
    Ok(())
}

/// The running VMs, and the published ports of those whose agent reports any
fn running(
    paths: &Paths,
    backends: &Backends,
) -> (Vec<InstanceConfig>, BTreeMap<String, Vec<omaflake_core::agent_protocol::AgentPort>>) {
    let store = InstanceStore::new(paths.clone(), "qemu-img");
    let mut published = BTreeMap::new();
    let running: Vec<InstanceConfig> = store
        .list()
        .into_iter()
        .filter(|c| backends.backend_for(c).is_ok_and(|b| b.status(c) == VmStatus::Running))
        .collect();
    for c in &running {
        if let Some(ports) = backends
            .backend_for(c)
            .ok()
            .and_then(|b| b.agent_state(c))
            .and_then(|s| s.published)
            .filter(|p| !p.is_empty())
        {
            published.insert(c.name.clone(), ports);
        }
    }
    (running, published)
}

/// The forwards `c` opens from its first welcome (its tunnels to other VMs; the core sends relays and changes later)
pub fn forwards_at_start(paths: &Paths, c: &InstanceConfig) -> Vec<omaflake_core::agent_protocol::AgentForward> {
    let networks = Networks::new(paths.clone());
    let _ = adopt_forwards(&InstanceStore::new(paths.clone(), "qemu-img"), &networks);
    let Ok(resolved) = networks.resolve(&published(paths)) else { return vec![] };
    networks.plan(&resolved, &c.name, None).map(|p| p.forwards).unwrap_or_default()
}

/// The published ports of the running Docker VMs (for the pages)
pub fn published(paths: &Paths) -> BTreeMap<String, Vec<omaflake_core::agent_protocol::AgentPort>> {
    Backends::new(paths.clone()).map(|b| running(paths, &b).1).unwrap_or_default()
}

/// What `apply` could not do
#[derive(Debug, Default)]
pub struct Applied {
    /// One line per VM
    pub problems: Vec<String>,
    /// A VM was not ready (no control socket, no NAT address yet): worth trying again soon
    pub retry: bool,
}

/// Sends each running VM its tunnels
pub fn apply(paths: &Paths) -> Result<Applied> {
    let store = InstanceStore::new(paths.clone(), "qemu-img");
    let networks = Networks::new(paths.clone());
    adopt_forwards(&store, &networks)?;
    let backends = Backends::new(paths.clone())?;
    let (running, published) = running(paths, &backends);
    let resolved = networks.resolve(&published)?;
    let mut out = Applied::default();
    for c in &running {
        let nat = match c.guest_kind() {
            GuestKind::Macos => backends.vz().ok().and_then(|v| v.address(c)),
            GuestKind::Nixos => Some(QEMU_GUEST.to_string()),
        };
        let plan = networks.plan(&resolved, &c.name, nat.as_deref())?;
        let host: Vec<Value> = match c.guest_kind() {
            GuestKind::Macos => match &nat {
                Some(nat) => plan.host.iter().map(|(p, t)| json!({"port": p, "to": format!("{nat}:{t}")})).collect(),
                None if !plan.host.is_empty() => {
                    out.problems.push(format!("{}: no NAT address yet – tunnels from this computer wait", c.name));
                    out.retry = true;
                    vec![]
                }
                None => vec![],
            },
            GuestKind::Nixos => {
                if let Err(e) = HostForwards::new(paths, c).sync(&plan.host) {
                    out.problems.push(format!("{}: {}", c.name, e.message()));
                }
                vec![]
            }
        };
        let request = json!({"command": "tunnels", "forwards": plan.forwards, "relays": plan.relays, "host": host});
        match control_request(&relay_socket(paths, c), &request, Duration::from_secs(5)) {
            // An older runner or bridge does not know the command: its VM gets its tunnels at its next start
            Ok(answer) => {
                if let Some(e) = answer.get("error").and_then(Value::as_str) {
                    out.problems.push(format!("{}: {e}", c.name));
                }
            }
            Err(e) => {
                out.problems.push(format!("{}: {e}", c.name));
                out.retry = true;
            }
        }
    }
    Ok(out)
}

/// Tunnels from this computer into a running NixOS guest: `hostfwd`s on its user network `n0`, kept in
/// `run/hostfwd.json` (port here → its port) so a change removes the old ones
struct HostForwards {
    file: std::path::PathBuf,
    qmp: std::path::PathBuf,
}

impl HostForwards {
    fn new(paths: &Paths, c: &InstanceConfig) -> HostForwards {
        let ip = paths.instance(&c.name);
        HostForwards { file: ip.run.join("hostfwd.json"), qmp: ip.qmp_socket() }
    }

    fn sync(&self, wanted: &[(u16, u16)]) -> Result<()> {
        let have: BTreeSet<(u16, u16)> =
            std::fs::read(&self.file).ok().and_then(|d| serde_json::from_slice(&d).ok()).unwrap_or_default();
        let wanted: BTreeSet<(u16, u16)> = wanted.iter().copied().collect();
        if have == wanted {
            return Ok(());
        }
        let mut q = QmpClient::connect(&self.qmp, QmpClient::DEFAULT_TIMEOUT)?;
        let mut now = have.clone();
        for (port, _) in have.difference(&wanted) {
            Self::monitor(&mut q, &format!("hostfwd_remove n0 tcp:127.0.0.1:{port}"))?;
            now.retain(|(p, _)| p != port);
        }
        let mut failed = None;
        for (port, to) in wanted.difference(&have) {
            match Self::monitor(&mut q, &format!("hostfwd_add n0 tcp:127.0.0.1:{port}-:{to}")) {
                Ok(()) => {
                    now.insert((*port, *to));
                }
                Err(e) => failed = Some(e),
            }
        }
        let _ = crate::file_format::write_atomic(&self.file, &serde_json::to_vec(&now).unwrap_or_default());
        failed.map_or(Ok(()), Err)
    }

    /// One HMP command; QEMU answers its errors as text – and `hostfwd_remove` its success too ("host forwarding rule
    /// for … removed"; "… not found": gone already, which is as good)
    fn monitor(q: &mut QmpClient, line: &str) -> Result<()> {
        let answer = q.execute_with("human-monitor-command", Some(json!({"command-line": line})))?;
        match answer.as_str().map(str::trim).filter(|s| !s.is_empty()) {
            Some(text) if !Self::done(line, text) => Err(omaflake_core::vm_err!("QEMU: {}: {}", line, text)),
            _ => Ok(()),
        }
    }

    fn done(line: &str, text: &str) -> bool {
        line.starts_with("hostfwd_remove") && (text.ends_with("removed") || text.ends_with("not found"))
    }
}

#[cfg(test)]
mod tests {
    use super::HostForwards;

    /// What QEMU 11 answers (seen 2026-12-18): nothing when a forward was added, a line when one was removed
    #[test]
    fn qemu_answers() {
        let remove = "hostfwd_remove n0 tcp:127.0.0.1:19090";
        assert!(HostForwards::done(remove, "host forwarding rule for tcp:127.0.0.1:19090 removed"));
        assert!(HostForwards::done(remove, "host forwarding rule for tcp:127.0.0.1:19090 not found"));
        assert!(!HostForwards::done("hostfwd_add n0 tcp:127.0.0.1:80-:80", "could not set up host forwarding rule"));
    }
}
