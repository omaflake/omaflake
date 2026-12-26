// SPDX-License-Identifier: AGPL-3.0-or-later
//! Tunnels (plan B224): a VM's port on the localhost of another VM or of this computer. Those made by hand are kept in
//! `networks.json` (v2); a Docker VM's published ports become tunnels to every other member of its networks by
//! themselves – made from what its agent reports, never stored; only those switched off are (`off`).
//!
//! What a running VM has to open follows from them (`plan`): **forwards** (its agent listens on `127.0.0.1:<port>` and
//! connects to the target's address on a network both are in, as B180's), **relays** (a tunnel into it: its agent
//! listens on its own address there and passes on to its loopback, so services bound to `127.0.0.1` are reached) and
//! **host listeners** (a tunnel from this computer: the runner or QEMU listens on `127.0.0.1:<port>`).

use std::collections::{BTreeMap, BTreeSet};

use omaflake_core::codes;
use omaflake_core::networks::{AUTO, HOST, Network, Tunnel};
use serde::Serialize;

use super::Networks;
use crate::agent_protocol::{AgentForward, AgentPort, AgentRelay};
use omaflake_core::error::Result;
use omaflake_core::vm_err;

/// Whether an automatic tunnel's id (`auto:<docker vm>:<port>:<member>`) names `vm` on either side
pub(crate) fn auto_involves(id: &str, vm: &str) -> bool {
    parse_auto(id).is_some_and(|(docker, _, member)| docker == vm || member == vm)
}

fn parse_auto(id: &str) -> Option<(&str, u16, &str)> {
    let rest = id.strip_prefix(AUTO)?;
    let mut parts = rest.splitn(3, ':');
    let docker = parts.next()?;
    let port = parts.next()?.parse().ok()?;
    let member = parts.next()?;
    Some((docker, port, member))
}

/// How a tunnel stands
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum TunnelState {
    /// Opened (or opened as soon as both sides run)
    Open,
    /// Switched off
    Off,
    /// Its port is taken by an earlier tunnel on the same side
    Conflict,
    /// The two VMs share no network
    NoNetwork,
}

/// A tunnel with what it amounts to
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Resolved {
    pub tunnel: Tunnel,
    pub state: TunnelState,
    /// The network it goes through (between VMs)
    pub network: Option<String>,
    /// An automatic tunnel's container
    pub container: Option<String>,
}

/// What a running VM opens (`Networks::plan`)
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct VmPlan {
    pub forwards: Vec<AgentForward>,
    pub relays: Vec<AgentRelay>,
    /// Tunnels from this computer into it: (port here, its port)
    pub host: Vec<(u16, u16)>,
}

impl Networks {
    /// The tunnels made by hand
    pub fn tunnels(&self) -> Result<Vec<Tunnel>> {
        Ok(self.read()?.tunnels)
    }

    /// A new tunnel: `to`'s port `to_port` on the localhost of `from` (a VM or `HOST`) at `port`
    pub fn add_tunnel(&self, from: &str, to: &str, port: u16, to_port: u16) -> Result<Tunnel> {
        if port == 0 || to_port == 0 {
            return Err(vm_err!("A tunnel's ports are 1 to 65535"));
        }
        if from == to {
            return Err(vm_err!("A tunnel goes from one VM to another (or from this computer)"));
        }
        if to == HOST || to.is_empty() || from.is_empty() {
            return Err(vm_err!("A tunnel goes into a VM"));
        }
        let mut file = self.read()?;
        if let Some(t) = file.tunnels.iter().find(|t| t.from == from && t.port == port) {
            return Err(vm_err!(codes::EXISTS, "Port {} is taken by tunnel {} already", port, t.id));
        }
        let n = file.tunnels.iter().filter_map(|t| t.id.strip_prefix('t')?.parse::<u32>().ok()).max().unwrap_or(0);
        let tunnel = Tunnel { id: format!("t{}", n + 1), from: from.into(), to: to.into(), port, to_port, on: true };
        file.tunnels.push(tunnel.clone());
        self.write(&file)?;
        Ok(tunnel)
    }

    /// Removes a tunnel made by hand (an automatic one is switched off instead)
    pub fn remove_tunnel(&self, id: &str) -> Result<()> {
        if id.starts_with(AUTO) {
            return Err(vm_err!("An automatic tunnel comes from a Docker VM's ports – switch it off instead"));
        }
        let mut file = self.read()?;
        let before = file.tunnels.len();
        file.tunnels.retain(|t| t.id != id);
        if file.tunnels.len() == before {
            return Err(vm_err!(codes::NOT_FOUND, "No tunnel \"{}\"", id));
        }
        self.write(&file)
    }

    /// Switches a tunnel on or off – one made by hand or an automatic one
    pub fn set_tunnel(&self, id: &str, on: bool) -> Result<()> {
        let mut file = self.read()?;
        if parse_auto(id).is_some() {
            file.off.retain(|o| o != id);
            if !on {
                file.off.push(id.into());
                file.off.sort();
            }
        } else {
            let Some(t) = file.tunnels.iter_mut().find(|t| t.id == id) else {
                return Err(vm_err!(codes::NOT_FOUND, "No tunnel \"{}\"", id));
            };
            t.on = on;
        }
        self.write(&file)
    }

    /// Every tunnel – by hand first, in the order made, then the automatic ones from `published` (Docker VM → its
    /// published ports) – with its state. A port is a conflict when an earlier tunnel opens it on the same side.
    pub fn resolve(&self, published: &BTreeMap<String, Vec<AgentPort>>) -> Result<Vec<Resolved>> {
        let file = self.read()?;
        Ok(resolve(&file.networks, &file.tunnels, &file.off, published))
    }

    /// What a running VM opens: its forwards, its relays (`nat` – its address on its NAT, for tunnels from this
    /// computer) and the tunnels from this computer into it
    pub fn plan(&self, resolved: &[Resolved], vm: &str, nat: Option<&str>) -> Result<VmPlan> {
        Ok(plan(&self.list()?, resolved, vm, nat))
    }
}

fn shared<'a>(networks: &'a [Network], a: &str, b: &str) -> Option<&'a Network> {
    networks.iter().find(|n| n.members.contains_key(a) && n.members.contains_key(b))
}

pub(crate) fn resolve(
    networks: &[Network],
    tunnels: &[Tunnel],
    off: &[String],
    published: &BTreeMap<String, Vec<AgentPort>>,
) -> Vec<Resolved> {
    let mut all: Vec<(Tunnel, Option<String>)> = tunnels.iter().map(|t| (t.clone(), None)).collect();
    let mut seen = BTreeSet::new();
    for (docker, ports) in published {
        for p in ports {
            for n in networks.iter().filter(|n| n.members.contains_key(docker)) {
                for member in n.members.keys().filter(|m| *m != docker) {
                    let id = Tunnel::auto_id(docker, p.port, member);
                    if seen.insert(id.clone()) {
                        let on = !off.contains(&id);
                        let tunnel =
                            Tunnel { id, from: member.clone(), to: docker.clone(), port: p.port, to_port: p.port, on };
                        all.push((tunnel, Some(p.container.clone())));
                    }
                }
            }
        }
    }
    let mut taken: BTreeSet<(String, u16)> = BTreeSet::new();
    all.into_iter()
        .map(|(tunnel, container)| {
            let network = if tunnel.from == HOST { None } else { shared(networks, &tunnel.from, &tunnel.to) };
            let state = if !tunnel.on {
                TunnelState::Off
            } else if tunnel.from != HOST && network.is_none() {
                TunnelState::NoNetwork
            } else if !taken.insert((tunnel.from.clone(), tunnel.port)) {
                TunnelState::Conflict
            } else {
                TunnelState::Open
            };
            Resolved { network: network.map(|n| n.name.clone()), tunnel, state, container }
        })
        .collect()
}

pub(crate) fn plan(networks: &[Network], resolved: &[Resolved], vm: &str, nat: Option<&str>) -> VmPlan {
    let mut out = VmPlan::default();
    let mut relays = BTreeSet::new();
    for r in resolved.iter().filter(|r| r.state == TunnelState::Open) {
        let t = &r.tunnel;
        if t.from == vm {
            let Some(n) = r.network.as_ref().and_then(|name| networks.iter().find(|n| &n.name == name)) else {
                continue;
            };
            if let Some(address) = n.member_address(&t.to) {
                out.forwards.push(AgentForward { port: t.port, to: format!("{}:{}", address, t.to_port) });
            }
        }
        if t.to == vm {
            if t.from == HOST {
                out.host.push((t.port, t.to_port));
                if let Some(nat) = nat {
                    relays.insert(AgentRelay { address: nat.into(), port: t.to_port });
                }
            } else if let Some(address) =
                r.network.as_ref().and_then(|name| networks.iter().find(|n| &n.name == name)?.member_address(vm))
            {
                relays.insert(AgentRelay { address: address.to_string(), port: t.to_port });
            }
        }
    }
    out.relays = relays.into_iter().collect();
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn setup() -> (tempfile::TempDir, Networks) {
        let dir = tempfile::tempdir().unwrap();
        let n = Networks::new(crate::paths::Paths::new(dir.path(), None));
        n.create("dev").unwrap();
        for vm in ["docker", "mac1", "nix1"] {
            n.join("dev", vm).unwrap();
        }
        (dir, n)
    }

    fn port(p: u16, c: &str) -> AgentPort {
        AgentPort { port: p, address: "127.0.0.1".into(), container: c.into() }
    }

    #[test]
    fn made_by_hand_kept_and_numbered() {
        let (_d, n) = setup();
        let a = n.add_tunnel("mac1", "docker", 2375, 2375).unwrap();
        let b = n.add_tunnel(HOST, "nix1", 8080, 80).unwrap();
        assert_eq!((a.id.as_str(), b.id.as_str()), ("t1", "t2"));
        assert!(n.add_tunnel("mac1", "nix1", 2375, 22).is_err(), "the port is taken on that side");
        assert!(n.add_tunnel("mac1", "mac1", 1, 1).is_err());
        assert!(n.add_tunnel("mac1", HOST, 1, 1).is_err());
        n.set_tunnel("t1", false).unwrap();
        n.remove_tunnel("t2").unwrap();
        assert_eq!(n.tunnels().unwrap(), vec![Tunnel { on: false, ..a }]);
        assert!(n.remove_tunnel("t9").is_err());
        // the networks are written without losing the tunnels
        n.join("dev", "other").unwrap();
        assert_eq!(n.tunnels().unwrap().len(), 1);
        let text = std::fs::read_to_string(n.file()).unwrap();
        assert!(text.contains("networks/v2.json") && text.contains("\"toPort\" : 2375"), "{text}");
    }

    #[test]
    fn automatic_ones_from_published_ports() {
        let (_d, n) = setup();
        let published = BTreeMap::from([("docker".to_string(), vec![port(5432, "db")])]);
        let r = n.resolve(&published).unwrap();
        let ids: Vec<_> = r.iter().map(|r| r.tunnel.id.as_str()).collect();
        assert_eq!(ids, ["auto:docker:5432:mac1", "auto:docker:5432:nix1"]);
        assert!(r.iter().all(|r| r.state == TunnelState::Open && r.container.as_deref() == Some("db")));
        n.set_tunnel("auto:docker:5432:nix1", false).unwrap();
        let r = n.resolve(&published).unwrap();
        assert_eq!(r[1].state, TunnelState::Off);
        assert!(n.remove_tunnel("auto:docker:5432:nix1").is_err());
        // a VM that is gone takes its switched-off ones along
        n.forget_vm("nix1").unwrap();
        assert!(n.read().unwrap().off.is_empty());
    }

    #[test]
    fn conflicts_and_no_network() {
        let (_d, n) = setup();
        n.create("other").unwrap();
        n.join("other", "lonely").unwrap();
        n.add_tunnel("mac1", "nix1", 5432, 5432).unwrap();
        n.add_tunnel("mac1", "lonely", 22, 22).unwrap();
        let published = BTreeMap::from([("docker".to_string(), vec![port(5432, "db")])]);
        let r = n.resolve(&published).unwrap();
        let states: BTreeMap<_, _> = r.iter().map(|r| (r.tunnel.id.as_str(), r.state)).collect();
        assert_eq!(states["t1"], TunnelState::Open);
        assert_eq!(states["t2"], TunnelState::NoNetwork);
        assert_eq!(states["auto:docker:5432:mac1"], TunnelState::Conflict, "t1 opens 5432 in mac1 first");
        assert_eq!(states["auto:docker:5432:nix1"], TunnelState::Open);
    }

    #[test]
    fn what_each_vm_opens() {
        let (_d, n) = setup();
        n.add_tunnel("mac1", "docker", 2375, 2375).unwrap();
        n.add_tunnel(HOST, "docker", 15432, 5432).unwrap();
        let published = BTreeMap::from([("docker".to_string(), vec![port(5432, "db")])]);
        let r = n.resolve(&published).unwrap();
        let docker = n.get("dev").unwrap().member_address("docker").unwrap();
        let mac1 = n.plan(&r, "mac1", None).unwrap();
        assert_eq!(
            mac1.forwards,
            [
                AgentForward { port: 2375, to: format!("{docker}:2375") },
                AgentForward { port: 5432, to: format!("{docker}:5432") }
            ]
        );
        assert!(mac1.relays.is_empty() && mac1.host.is_empty());
        let d = n.plan(&r, "docker", Some("10.0.2.15")).unwrap();
        assert!(d.forwards.is_empty());
        assert_eq!(d.host, [(15432, 5432)]);
        let relays: Vec<_> = d.relays.iter().map(|r| format!("{}:{}", r.address, r.port)).collect();
        assert_eq!(relays, ["10.0.2.15:5432", format!("{docker}:2375").as_str(), format!("{docker}:5432").as_str()]);
    }
}
