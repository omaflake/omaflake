// SPDX-License-Identifier: AGPL-3.0-or-later
//! SSH trust inside a network (plan B186, item 1): the members of a network trust each other's keys – `ssh
//! docker.dev.local` from one member to another works without a password or a host key question.
//!
//! Each VM gets a key pair of its own (`~/.ssh/id_ed25519`, made the first time it is needed). When a member becomes
//! reachable after a start, joins or leaves, omaflake reads the keys of the network's running members over SSH and
//! writes, in each of them, a block it owns into `~/.ssh/authorized_keys` (the other members' keys) and into
//! `~/.ssh/known_hosts` (their host keys under `<vm>.<network>.local` and their network address). A stopped member is
//! brought up to date at its own next start; a VM that left loses the block. Nothing is kept on the Mac: the guests'
//! files are the state, so a reset VM simply makes a new key and gets it trusted again.
//!
//! Lines outside the block are the user's and stay as they are.

use std::collections::{BTreeMap, BTreeSet};

use crate::backend::Backends;
use crate::networks::Networks;
use crate::shell::{RunOptions, Shell};
use omaflake_core::instances::InstanceConfig;
use omaflake_core::models::VmStatus;

/// The lines around omaflake's block in `authorized_keys` and `known_hosts`
pub const BEGIN: &str = "# omaflake network trust – begin (written by omaflake, plan B186; edits here are replaced)";
pub const END: &str = "# omaflake network trust – end";

/// A member's keys: its user key (what goes into the others' `authorized_keys`) and its host key ("ssh-ed25519 AAAA…")
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MemberKeys {
    pub user: String,
    pub host: String,
}

/// The command that makes the VM's own key when it has none, then prints `user <key>` and `host <key>`
pub fn keys_command() -> String {
    [
        "umask 077",
        "mkdir -p ~/.ssh",
        "[ -f ~/.ssh/id_ed25519 ] || ssh-keygen -q -t ed25519 -N '' -C \"$(id -un)@omaflake\" -f ~/.ssh/id_ed25519",
        "printf 'user %s\\n' \"$(cat ~/.ssh/id_ed25519.pub)\"",
        "printf 'host %s\\n' \"$(cat /etc/ssh/ssh_host_ed25519_key.pub)\"",
    ]
    .join("; ")
}

/// "ssh-ed25519 <base64>" of a line, without its comment – None for anything else (so nothing of a guest's answer
/// reaches another guest's shell but a key)
pub fn clean_key(line: &str) -> Option<String> {
    let mut parts = line.split_whitespace();
    let kind = parts.next()?;
    let blob = parts.next()?;
    let kinds = ["ssh-ed25519", "ecdsa-sha2-nistp256", "ecdsa-sha2-nistp384", "ecdsa-sha2-nistp521", "ssh-rsa"];
    let blob_ok = !blob.is_empty() && blob.bytes().all(|b| b.is_ascii_alphanumeric() || b"+/=".contains(&b));
    (kinds.contains(&kind) && blob_ok).then(|| format!("{kind} {blob}"))
}

/// `keys_command`'s output
pub fn parse_keys(out: &str) -> Option<MemberKeys> {
    let mut user = None;
    let mut host = None;
    for line in out.lines() {
        if let Some(rest) = line.strip_prefix("user ") {
            user = clean_key(rest);
        } else if let Some(rest) = line.strip_prefix("host ") {
            host = clean_key(rest);
        }
    }
    Some(MemberKeys { user: user?, host: host? })
}

/// A peer as one member sees it: the network they share, the peer's name and address there, and its keys
#[derive(Debug, Clone)]
pub struct Peer {
    pub vm: String,
    pub network: String,
    pub address: std::net::Ipv4Addr,
    pub keys: MemberKeys,
}

/// The block's lines for one member: `authorized_keys` (each peer's user key once, its name as comment) and
/// `known_hosts` (`<vm>.<network>.local,<address> <host key>` per shared network)
pub fn block_lines(peers: &[Peer]) -> (Vec<String>, Vec<String>) {
    let mut authorized = BTreeMap::new();
    let mut known = BTreeSet::new();
    for p in peers {
        authorized.entry(p.keys.user.clone()).or_insert_with(|| format!("{} {}@omaflake", p.keys.user, p.vm));
        known.insert(format!("{}.{}.local,{} {}", p.vm, p.network, p.address, p.keys.host));
    }
    (authorized.into_values().collect(), known.into_iter().collect())
}

/// The command that puts `authorized` and `known` as omaflake's block into the two files (an empty list: no block).
/// Every line comes from `block_lines` – keys `clean_key` let through, names of VMs and networks (a–z, 0–9, -) and
/// addresses – so none holds a quote.
pub fn write_command(authorized: &[String], known: &[String]) -> String {
    let file = |name: &str, lines: &[String]| {
        let block = if lines.is_empty() {
            String::new()
        } else {
            let quoted: Vec<String> = [BEGIN.to_string()]
                .iter()
                .chain(lines)
                .chain([END.to_string()].iter())
                .map(|l| format!("'{l}'"))
                .collect();
            format!(" printf '%s\\n' {};", quoted.join(" "))
        };
        format!(
            "f=~/.ssh/{name}; touch \"$f\"; {{ awk -v b='{BEGIN}' -v e='{END}' '$0==b{{s=1;next}} $0==e{{s=0;next}} !s' \"$f\";{block} }} > \"$f.omaflake\" && mv \"$f.omaflake\" \"$f\""
        )
    };
    format!("umask 077; mkdir -p ~/.ssh; {}; {}", file("authorized_keys", authorized), file("known_hosts", known))
}

/// Runs `command` in a running VM over SSH; its stdout, or None (not running, no SSH, the command failed)
fn run_in(backends: &Backends, c: &InstanceConfig, command: &str) -> Option<String> {
    let backend = backends.backend_for(c).ok()?;
    if backend.status(c) != VmStatus::Running {
        return None;
    }
    let mut args = backend.ssh_arguments(c, &[command.to_string()]);
    if args.len() > 1 {
        args.splice(1..1, ["-o", "BatchMode=yes", "-o", "ConnectTimeout=10"].map(String::from));
    }
    let (exe, rest) = args.split_first()?;
    let r = Shell::run(exe, rest, &RunOptions::default()).ok()?;
    (r.status == 0).then_some(r.stdout)
}

/// Brings `vms` and their running peers up to date: each gets the block for the running members of its networks.
/// Returns the VMs written, for the log. Keys are read once per call.
pub fn refresh(backends: &Backends, vms: &[String]) -> Vec<String> {
    let networks = Networks::new(backends.store.paths.clone());
    let Ok(all) = networks.list() else { return Vec::new() };
    // Who is to be written: the VMs asked for and every member of a network they are in
    let mut targets: BTreeSet<String> = vms.iter().cloned().collect();
    for n in &all {
        if n.members.keys().any(|m| vms.contains(m)) {
            targets.extend(n.members.keys().cloned());
        }
    }
    let mut keys: BTreeMap<String, Option<MemberKeys>> = BTreeMap::new();
    let mut keys_of = |vm: &str| -> Option<MemberKeys> {
        keys.entry(vm.to_string())
            .or_insert_with(|| {
                let c = backends.store.load(vm).ok()?;
                parse_keys(&run_in(backends, &c, &keys_command())?)
            })
            .clone()
    };
    let mut written = Vec::new();
    for vm in &targets {
        let Ok(c) = backends.store.load(vm) else { continue };
        // Only running VMs (the keys answer): a stopped one is written at its own next start
        if keys_of(vm).is_none() {
            continue;
        }
        let mut peers = Vec::new();
        for n in all.iter().filter(|n| n.members.contains_key(vm)) {
            for (other, host) in n.members.iter().filter(|(m, _)| *m != vm) {
                if let Some(k) = keys_of(other) {
                    peers.push(Peer { vm: other.clone(), network: n.name.clone(), address: n.address(*host), keys: k });
                }
            }
        }
        let (authorized, known) = block_lines(&peers);
        if run_in(backends, &c, &write_command(&authorized, &known)).is_some() {
            written.push(vm.clone());
        }
    }
    written
}

/// Removes the block from a VM that left its last network with peers – `refresh` only writes members
pub fn clear(backends: &Backends, vm: &str) {
    let Ok(c) = backends.store.load(vm) else { return };
    let networks = Networks::new(backends.store.paths.clone());
    if networks.of_vm(vm).iter().any(|n| n.members.len() > 1) {
        refresh(backends, &[vm.to_string()]);
    } else {
        let _ = run_in(backends, &c, &write_command(&[], &[]));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const A: &str = "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIN1hpFjvtFmTUtGMy5YezJWshitTnZz67WVCRDwI1hjv";
    const B: &str = "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIOtherOtherOtherOtherOtherOtherOtherOther";

    #[test]
    fn only_keys_pass() {
        assert_eq!(clean_key(&format!("{A} alice@omaflake")).as_deref(), Some(A));
        assert_eq!(clean_key("ssh-ed25519 AAAA'; rm -rf ~; '"), None);
        assert_eq!(clean_key("command=\"x\" ssh-ed25519 AAAA"), None);
        assert_eq!(clean_key("ssh-ed25519"), None);
        let keys = parse_keys(&format!("user {A} admin@omaflake\nhost {B} root@vm\n")).unwrap();
        assert_eq!(keys, MemberKeys { user: A.into(), host: B.into() });
        assert_eq!(parse_keys(&format!("user {A}\n")), None, "no host key, no member");
    }

    #[test]
    fn a_block_per_member() {
        let peer = |vm: &str, network: &str, host: u8, user: &str| Peer {
            vm: vm.into(),
            network: network.into(),
            address: std::net::Ipv4Addr::new(10, 231, 1, host),
            keys: MemberKeys { user: user.into(), host: B.into() },
        };
        // docker shares two networks with this member: its key once, its host key under both names
        let (authorized, known) =
            block_lines(&[peer("docker", "dev", 10, A), peer("docker", "lab", 10, A), peer("mac", "dev", 11, B)]);
        assert_eq!(authorized, vec![format!("{A} docker@omaflake"), format!("{B} mac@omaflake")]);
        assert_eq!(
            known,
            vec![
                format!("docker.dev.local,10.231.1.10 {B}"),
                format!("docker.lab.local,10.231.1.10 {B}"),
                format!("mac.dev.local,10.231.1.11 {B}"),
            ]
        );
    }

    /// The command keeps the user's lines, replaces omaflake's block, and removes it when there is nothing to trust
    #[test]
    fn the_block_replaces_only_itself() {
        let home = tempfile::tempdir().unwrap();
        let ssh = home.path().join(".ssh");
        std::fs::create_dir_all(&ssh).unwrap();
        std::fs::write(ssh.join("authorized_keys"), format!("{B} mine\n{BEGIN}\nold line\n{END}\nafter\n")).unwrap();
        let sh = |cmd: String| {
            let r = std::process::Command::new("/bin/sh").arg("-c").arg(cmd).env("HOME", home.path()).status().unwrap();
            assert!(r.success());
        };
        sh(write_command(&[format!("{A} docker@omaflake")], &[format!("docker.dev.local,10.231.1.10 {B}")]));
        let authorized = std::fs::read_to_string(ssh.join("authorized_keys")).unwrap();
        assert_eq!(authorized, format!("{B} mine\nafter\n{BEGIN}\n{A} docker@omaflake\n{END}\n"));
        let known = std::fs::read_to_string(ssh.join("known_hosts")).unwrap();
        assert_eq!(known, format!("{BEGIN}\ndocker.dev.local,10.231.1.10 {B}\n{END}\n"));
        sh(write_command(&[], &[]));
        assert_eq!(std::fs::read_to_string(ssh.join("authorized_keys")).unwrap(), format!("{B} mine\nafter\n"));
        assert_eq!(std::fs::read_to_string(ssh.join("known_hosts")).unwrap(), "");
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(ssh.join("authorized_keys")).unwrap().permissions().mode();
        assert_eq!(mode & 0o077, 0, "only the user may read it");
    }

    #[test]
    fn keys_command_makes_a_key_once() {
        let home = tempfile::tempdir().unwrap();
        // No /etc/ssh host key in a test: only the user key part
        let cmd = keys_command().replace("/etc/ssh/ssh_host_ed25519_key.pub", "~/.ssh/id_ed25519.pub");
        let run = || {
            let out =
                std::process::Command::new("/bin/sh").arg("-c").arg(&cmd).env("HOME", home.path()).output().unwrap();
            assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
            parse_keys(&String::from_utf8_lossy(&out.stdout)).unwrap()
        };
        let first = run();
        assert!(first.user.starts_with("ssh-ed25519 "));
        assert_eq!(run(), first, "the key is made once");
    }
}
