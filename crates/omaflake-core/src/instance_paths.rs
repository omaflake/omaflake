// SPDX-License-Identifier: AGPL-3.0-or-later
//! Where a VM's files are, as paths: its package and what exists only while it runs. (The data folder these are in:
//! `omaflake_vm::paths`.)

use std::path::PathBuf;

/// The extension of an image's package ("omaflake-image")
pub const IMAGE_PACKAGE: &str = "omaflake-image";

/// A VM's files. `dir` is its package (`<name>.omaflake-vm`, plan B108) – what makes the VM and travels with it:
/// instance.json, the disks, UEFI variables, known host keys, for NixOS maybe its own image. `run` holds what only
/// exists while it runs on this Mac – sockets, pid, logs, lock, the agent's report – so a package on a stick carries
/// none of it and every Mac has its own.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstancePaths {
    pub dir: PathBuf,
    pub run: PathBuf,
}

impl InstancePaths {
    /// The names of the runtime files – to move them out of a package of the older layout
    pub const RUNTIME_NAMES: [&'static str; 14] = [
        "qemu.pid",
        "qmp.sock",
        "qga.sock",
        "serial.log",
        "qemu.log",
        ".lock",
        "runner.sock",
        "runner.pid",
        "runner.log",
        "clip.sock",
        "cam.sock",
        "bridge.log",
        "agent.sock",
        "agent.json",
    ];

    /// `run` None = the package itself (the layout before plan B108)
    pub fn new(dir: PathBuf, run: Option<PathBuf>) -> Self {
        let run = run.unwrap_or_else(|| dir.clone());
        InstancePaths { dir, run }
    }

    pub fn config(&self) -> PathBuf {
        self.dir.join("instance.json")
    }
    pub fn disk(&self) -> PathBuf {
        self.dir.join("disk.qcow2")
    }
    pub fn efivars(&self) -> PathBuf {
        self.dir.join("efivars.fd")
    }
    pub fn known_hosts(&self) -> PathBuf {
        self.dir.join("known_hosts")
    }
    /// NixOS: the image the overlay is built on, inside the package (exported and external VMs carry it)
    pub fn embedded_image(&self) -> PathBuf {
        self.dir.join(format!("image.{}", IMAGE_PACKAGE))
    }
    /// macOS guests (spec §5): clone of the image folder
    pub fn vm(&self) -> PathBuf {
        self.dir.join("vm")
    }

    // Runtime
    pub fn pid_file(&self) -> PathBuf {
        self.run.join("qemu.pid")
    }
    pub fn qmp_socket(&self) -> PathBuf {
        self.run.join("qmp.sock")
    }
    pub fn qga_socket(&self) -> PathBuf {
        self.run.join("qga.sock")
    }
    pub fn serial_log(&self) -> PathBuf {
        self.run.join("serial.log")
    }
    pub fn qemu_log(&self) -> PathBuf {
        self.run.join("qemu.log")
    }
    pub fn lock_file(&self) -> PathBuf {
        self.run.join(".lock")
    }
    pub fn runner_socket(&self) -> PathBuf {
        self.run.join("runner.sock")
    }
    pub fn runner_pid(&self) -> PathBuf {
        self.run.join("runner.pid")
    }
    pub fn runner_log(&self) -> PathBuf {
        self.run.join("runner.log")
    }
    // Guest integration (clipboard, camera): the port's socket and the bridge process' log
    pub fn clip_socket(&self) -> PathBuf {
        self.run.join("clip.sock")
    }
    pub fn camera_socket(&self) -> PathBuf {
        self.run.join("cam.sock")
    }
    pub fn bridge_log(&self) -> PathBuf {
        self.run.join("bridge.log")
    }
    /// The QEMU bridge's control socket (`omaf-runner bridge` / `omaf bridge --control`, plan B162): the diagnosis
    /// relayed to the agent, the host's MIDI state
    pub fn bridge_socket(&self) -> PathBuf {
        self.run.join("bridge.sock")
    }
    // omaflake agent (spec §11.9): the port's socket and what the agent last reported (AgentState)
    /// omaf-runner's end of the VM's card on its i-th network (spec §11.12): the switch answers to this path
    pub fn network_socket(&self, i: usize) -> PathBuf {
        self.run.join(format!("lan{i}.sock"))
    }
    pub fn agent_socket(&self) -> PathBuf {
        self.run.join("agent.sock")
    }
    pub fn agent_state(&self) -> PathBuf {
        self.run.join("agent.json")
    }
    /// The accelerator the running QEMU was started with ("hvf", "kvm", "tcg"; plan B124)
    pub fn accel_file(&self) -> PathBuf {
        self.run.join("accel")
    }
}
