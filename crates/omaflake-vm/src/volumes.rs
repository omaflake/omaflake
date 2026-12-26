// SPDX-License-Identifier: AGPL-3.0-or-later
//! Volumes (plan B187; German "Platten"): folders of this computer that VMs share. A VM has none, one or several, and
//! a volume may be in several VMs – the user decides, as with networks. Each is a folder: `share/<name>` in the data
//! folder by default, or one the user chose. A guest sees each of its volumes on its own at `/Volumes/<mount name>`,
//! the same path in macOS and NixOS guests: the mount name is the user's per VM, by default the name of the volume's
//! folder. It is the device's tag (a virtio-fs device of Virtualization.framework, a virtio-9p device of QEMU), and the
//! guest mounts every tag it finds there (vm-guest.nix; the macOS platform's launch daemon).
//!
//! `volumes.json` keeps the volumes the user made; a volume without a record is one at its default folder (every VM
//! from before volumes had one named after itself – `InstanceConfig::volume_names`), and a VM from before with a
//! folder of its own (`sharePath`) gives that folder to its volume. Removing a volume takes it out of its VMs and
//! forgets it – its folder, the user's files, always stays.
//!
//! A vault (plan B188) is a volume whose files live in an encrypted container in the data folder (`vaults/`): on macOS
//! an APFS sparse bundle with AES-256 (`hdiutil`), on Linux a gocryptfs folder. Only while it is unlocked – with its
//! password, in the app, `omaf ui` or `omaf volumes unlock` – are its files at its folder `share/<name>`; a VM that has
//! a locked vault does not start. It is locked by hand, and when the last running VM that has it is stopped. The
//! password is kept nowhere: whoever unlocks types it. The protection is against someone without the password at this
//! computer (the Finder, a VM's start), not against a session while the vault is unlocked.

use crate::file_format::FormatFiles;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::file_format::write_atomic;
use crate::instance_store::InstanceStore;
use crate::models::{InstanceConfig, VolumeMount};
use crate::paths::Paths;
use omaflake_core::codes;
use omaflake_core::error::{IoContext, Result};
use omaflake_core::file_format::{FileFormat, Step};
use omaflake_core::time::Date;
use omaflake_core::vm_err;

// v2 (0.9.4): `vault` (plan B188) – a field an older omaflake would ignore, and so show a vault's empty folder
static VOLUMES_STEPS: [Step; 2] = [|_| Ok(()), |_| Ok(())];

/// Most volumes a NixOS VM can have: one PCI slot each (qemu_command.rs `slot::VOLUMES`)
pub const MAX_PER_VM: usize = 8;
/// A volume's name (it is a folder's name in `share/`)
pub const MAX_NAME: usize = 31;
/// A mount name is a virtio-9p tag in NixOS guests: at most 31 bytes (Virtualization.framework takes 36)
pub const MAX_MOUNT: usize = 31;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Volume {
    /// Lowercase letters, digits and dashes – it is the folder's name in the guests
    pub name: String,
    /// The folder the user chose; None: `share/<name>` in the data folder
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    #[serde(with = "omaflake_core::time::iso8601")]
    pub created: Date,
    /// A vault (plan B188): its files are in an encrypted container, at its folder only while it is unlocked
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub vault: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
struct VolumesFile {
    #[serde(default)]
    volumes: Vec<Volume>,
}

/// A volume as the lists show it
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VolumeInfo {
    pub name: String,
    /// Its folder on this computer
    pub folder: PathBuf,
    /// The folder is one the user chose (not `share/<name>`)
    pub custom: bool,
    /// The VMs that have it
    pub vms: Vec<String>,
    /// A vault (plan B188)
    pub vault: bool,
    /// A vault's files are at its folder now
    pub unlocked: bool,
}

pub struct Volumes {
    paths: Paths,
}

impl Volumes {
    pub const FILE: &'static str = "volumes.json";
    pub const FILE_FORMAT: FileFormat = FileFormat::new("volumes", "volumes.json", 1, &VOLUMES_STEPS);
    /// Where every guest sees its volumes, each at `<GUEST_ROOT>/<mount name>`
    pub const GUEST_ROOT: &'static str = "/Volumes";

    pub fn new(paths: Paths) -> Volumes {
        Volumes { paths }
    }

    fn file(&self) -> PathBuf {
        self.paths.root.join(Self::FILE)
    }

    fn read(&self) -> VolumesFile {
        std::fs::read(self.file())
            .ok()
            .and_then(|d| Self::FILE_FORMAT.decode::<VolumesFile>(&d).ok())
            .map(|(f, _)| f)
            .unwrap_or_default()
    }

    fn write(&self, f: &VolumesFile) -> Result<()> {
        std::fs::create_dir_all(&self.paths.root).with_path(&self.paths.root)?;
        // `read` gave no volumes for a file it could not read: writing would forget every volume's own folder
        Self::FILE_FORMAT.check_intact(&self.file())?;
        write_atomic(&self.file(), &Self::FILE_FORMAT.encode(f)?)
    }

    /// 1 to 31 characters a–z, 0–9, "-", not starting with "-"
    pub fn validate_name(name: &str) -> Result<()> {
        let ok = !name.is_empty()
            && name.len() <= MAX_NAME
            && !name.starts_with('-')
            && name.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-');
        if !ok {
            return Err(vm_err!("Invalid volume name \"{name}\": 1–31 characters a–z, 0–9, \"-\""));
        }
        Ok(())
    }

    /// A name in the guest: 1 to 31 bytes, no "/", "," or "=", not starting with "." or a space, not ending in a space
    pub fn validate_mount(name: &str) -> Result<()> {
        let ok = !name.is_empty()
            && name.len() <= MAX_MOUNT
            && !name.starts_with(['.', ' '])
            && !name.ends_with(' ')
            && !name.chars().any(|c| c.is_control() || matches!(c, '/' | ',' | '=' | ':'));
        if !ok {
            return Err(vm_err!(
                "Invalid name in the VM \"{name}\": 1–31 bytes, no \"/\", \",\", \"=\" or \":\", not starting with \".\""
            ));
        }
        Ok(())
    }

    /// The name the guest sees a volume under: the one the user chose, else its folder's name (the volume's name when
    /// that is no valid one)
    pub fn mount_name(m: &VolumeMount, folder: &Path) -> String {
        if let Some(n) = &m.mount {
            return n.clone();
        }
        folder
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .filter(|n| Self::validate_mount(n).is_ok())
            .unwrap_or_else(|| m.volume.clone())
    }

    /// The name of a VM's own volume: the VM's name, cut to a volume name's length
    pub fn own_name(vm: &str) -> String {
        vm.chars().take(MAX_NAME).collect::<String>().trim_end_matches('-').to_string()
    }

    /// A volume's folder: its record's, else – for a VM's own volume from before volumes – that VM's `sharePath`, else
    /// `share/<name>`
    pub fn folder(&self, name: &str, instances: &[InstanceConfig]) -> PathBuf {
        if let Some(v) = self.read().volumes.into_iter().find(|v| v.name == name) {
            return v.path.map(PathBuf::from).unwrap_or_else(|| self.paths.share(name));
        }
        instances
            .iter()
            .find(|c| Self::own_name(&c.name) == name && c.share_path.is_some())
            .and_then(|c| c.share_path.clone())
            .map(PathBuf::from)
            .unwrap_or_else(|| self.paths.share(name))
    }

    /// Every volume: those the user made, those VMs have, and the folders in `share/` (each of them one)
    pub fn list(&self, instances: &[InstanceConfig]) -> Vec<VolumeInfo> {
        let records = self.read().volumes;
        let vaults: Vec<String> = records.iter().filter(|v| v.vault).map(|v| v.name.clone()).collect();
        let mut names: Vec<String> = records.into_iter().map(|v| v.name).collect();
        for c in instances {
            names.extend(c.volume_names());
        }
        if let Ok(entries) = std::fs::read_dir(self.paths.shares()) {
            for e in entries.flatten() {
                let n = e.file_name().to_string_lossy().into_owned();
                if e.path().is_dir() && Self::validate_name(&n).is_ok() {
                    names.push(n);
                }
            }
        }
        names.sort();
        names.dedup();
        names
            .into_iter()
            .map(|name| {
                let folder = self.folder(&name, instances);
                let vault = vaults.contains(&name);
                VolumeInfo {
                    vault,
                    unlocked: vault && Self::is_mount_point(&folder),
                    custom: folder != self.paths.share(&name),
                    vms: instances
                        .iter()
                        .filter(|c| c.volume_names().contains(&name))
                        .map(|c| c.name.clone())
                        .collect(),
                    folder,
                    name,
                }
            })
            .collect()
    }

    /// A VM's volumes for the API
    pub fn dtos_of(&self, c: &InstanceConfig, instances: &[InstanceConfig]) -> Vec<omaflake_core::types::VmVolumeDto> {
        c.volume_mounts()
            .into_iter()
            .map(|m| {
                let folder = self.folder(&m.volume, instances);
                omaflake_core::types::VmVolumeDto {
                    mount: Self::mount_name(&m, &folder),
                    named: m.mount.is_some(),
                    folder: folder.to_string_lossy().into_owned(),
                    volume: m.volume,
                }
            })
            .collect()
    }

    /// Every volume for the API (`volumes.list`)
    pub fn dtos(&self, instances: &[InstanceConfig]) -> Vec<omaflake_core::types::VolumeDto> {
        self.list(instances)
            .into_iter()
            .map(|v| omaflake_core::types::VolumeDto {
                vms: v
                    .vms
                    .iter()
                    .filter_map(|vm| instances.iter().find(|c| &c.name == vm))
                    .map(|c| omaflake_core::types::VolumeVmDto {
                        vm: c.name.clone(),
                        mount: c
                            .volume_mounts()
                            .iter()
                            .find(|m| m.volume == v.name)
                            .map(|m| Self::mount_name(m, &v.folder))
                            .unwrap_or_default(),
                    })
                    .collect(),
                name: v.name,
                folder: v.folder.to_string_lossy().into_owned(),
                custom: v.custom,
                vault: v.vault,
                unlocked: v.unlocked,
            })
            .collect()
    }

    /// A new volume; `path` a folder the user chose (it must exist), else `share/<name>` is made
    pub fn create(&self, name: &str, path: Option<&Path>, instances: &[InstanceConfig]) -> Result<VolumeInfo> {
        Self::validate_name(name)?;
        if self.list(instances).iter().any(|v| v.name == name) {
            return Err(vm_err!(codes::EXISTS, "There is a volume \"{name}\" already"));
        }
        if let Some(p) = path
            && !p.is_dir()
        {
            return Err(vm_err!(codes::NOT_FOUND, "No such folder: {}", p.display()));
        }
        let mut f = self.read();
        f.volumes.push(Volume {
            name: name.into(),
            path: path.map(|p| p.to_string_lossy().into_owned()),
            created: omaflake_core::time::now(),
            vault: false,
        });
        self.write(&f)?;
        let folder = self.folder(name, instances);
        std::fs::create_dir_all(&folder).with_path(&folder)?;
        Ok(VolumeInfo { name: name.into(), custom: path.is_some(), folder, vms: vec![], vault: false, unlocked: false })
    }

    // MARK: Vaults (plan B188)

    /// A vault's encrypted container in the data folder
    pub fn container(&self, name: &str) -> PathBuf {
        let ext = if cfg!(target_os = "macos") { "sparsebundle" } else { "gocryptfs" };
        self.paths.root.join("vaults").join(format!("{name}.{ext}"))
    }

    pub fn is_vault(&self, name: &str) -> bool {
        self.read().volumes.iter().any(|v| v.name == name && v.vault)
    }

    /// Something is mounted at `folder` (a vault unlocked): it is on another device than its parent folder
    fn is_mount_point(folder: &Path) -> bool {
        use std::os::unix::fs::MetadataExt;
        let (Ok(f), Some(Ok(p))) = (std::fs::metadata(folder), folder.parent().map(std::fs::metadata)) else {
            return false;
        };
        f.dev() != p.dev()
    }

    pub fn is_unlocked(&self, name: &str) -> bool {
        Self::is_mount_point(&self.paths.share(name))
    }

    /// A new vault: its container made with `password` and unlocked at `share/<name>`
    pub fn create_vault(&self, name: &str, password: &str, instances: &[InstanceConfig]) -> Result<VolumeInfo> {
        Self::validate_name(name)?;
        if self.list(instances).iter().any(|v| v.name == name) {
            return Err(vm_err!(codes::EXISTS, "There is a volume \"{name}\" already"));
        }
        if password.is_empty() {
            return Err(vm_err!("A vault needs a password"));
        }
        let container = self.container(name);
        if container.exists() {
            return Err(vm_err!(codes::EXISTS, "{} exists already", container.display()));
        }
        // volumes.json must take the record before there is a container without one
        Self::FILE_FORMAT.check_intact(&self.file())?;
        let dir = container.parent().expect("vaults/");
        std::fs::create_dir_all(dir).with_path(dir)?;
        vault_tool::create(&container, name, password)?;
        let mut f = self.read();
        f.volumes.push(Volume { name: name.into(), path: None, created: omaflake_core::time::now(), vault: true });
        self.write(&f)?;
        self.unlock(name, password)?;
        let folder = self.paths.share(name);
        Ok(VolumeInfo { name: name.into(), custom: false, folder, vms: vec![], vault: true, unlocked: true })
    }

    /// Puts a vault's files at its folder
    pub fn unlock(&self, name: &str, password: &str) -> Result<()> {
        if !self.is_vault(name) {
            return Err(vm_err!(codes::NOT_FOUND, "No vault \"{name}\""));
        }
        if self.is_unlocked(name) {
            return Ok(());
        }
        let folder = self.paths.share(name);
        std::fs::create_dir_all(&folder).with_path(&folder)?;
        vault_tool::unlock(&self.container(name), &folder, password)
    }

    /// Takes a vault's files away from its folder again – not while a running VM has it (`running`: those VMs)
    pub fn lock(&self, name: &str, running: &[String]) -> Result<()> {
        if !self.is_vault(name) {
            return Err(vm_err!(codes::NOT_FOUND, "No vault \"{name}\""));
        }
        if let Some(vm) = running.first() {
            return Err(vm_err!(codes::VM_RUNNING, "{vm} has the vault \"{name}\" and runs – stop it first"));
        }
        if !self.is_unlocked(name) {
            return Ok(());
        }
        vault_tool::lock(&self.paths.share(name))
    }

    /// Makes the folder of a volume that is about to be used (a folder the user chose must exist); `mode` for a folder
    /// omaflake makes (NixOS guests write through 9p as another user, plan B18)
    pub fn prepare(&self, name: &str, instances: &[InstanceConfig], mode: Option<u32>) -> Result<PathBuf> {
        if self.is_vault(name) && !self.is_unlocked(name) {
            return Err(vm_err!(
                codes::AUTH,
                "The vault \"{name}\" is locked – unlock it first (in Volumes, or omaf volumes unlock {name})"
            ));
        }
        let folder = self.folder(name, instances);
        if folder != self.paths.share(name) {
            if !folder.is_dir() {
                return Err(vm_err!("The folder of volume \"{name}\" is missing: {}", folder.display()));
            }
            return Ok(folder);
        }
        std::fs::create_dir_all(&folder).with_path(&folder)?;
        if let Some(mode) = mode {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(mode)).with_path(&folder)?;
        }
        Ok(folder)
    }

    fn instances_with(&self, c: &InstanceConfig) -> Vec<InstanceConfig> {
        let mut instances = InstanceStore::new(self.paths.clone(), "").list();
        instances.retain(|i| i.name != c.name);
        instances.push(c.clone());
        instances
    }

    /// A VM's volumes as they are: `(volume, name in the guest, folder)` each
    pub fn mounts(&self, c: &InstanceConfig) -> Vec<(String, String, PathBuf)> {
        let instances = self.instances_with(c);
        c.volume_mounts()
            .into_iter()
            .map(|m| {
                let folder = self.folder(&m.volume, &instances);
                (m.volume.clone(), Self::mount_name(&m, &folder), folder)
            })
            .collect()
    }

    /// A VM's volumes made ready for its start: `(name in the guest, folder)` each
    pub fn prepare_all(&self, c: &InstanceConfig, mode: Option<u32>) -> Result<Vec<(String, PathBuf)>> {
        let instances = self.instances_with(c);
        c.volume_mounts()
            .into_iter()
            .map(|m| {
                let folder = self.prepare(&m.volume, &instances, mode)?;
                Ok((Self::mount_name(&m, &folder), folder))
            })
            .collect()
    }

    /// Gives `vm` the volume (from its next start), in the guest under `mount` (None: its folder's name)
    pub fn attach(&self, store: &InstanceStore, volume: &str, vm: &str, mount: Option<&str>) -> Result<InstanceConfig> {
        let mut c = store.load(vm)?;
        let instances = store.list();
        if !self.list(&instances).iter().any(|v| v.name == volume) {
            return Err(vm_err!(codes::NOT_FOUND, "No volume \"{volume}\""));
        }
        let mut mounts = c.volume_mounts();
        if mounts.iter().any(|m| m.volume == volume) {
            return Err(vm_err!(codes::EXISTS, "{vm} has the volume \"{volume}\" already"));
        }
        if mounts.len() >= MAX_PER_VM {
            return Err(vm_err!("A VM has at most {} volumes", MAX_PER_VM));
        }
        let mount = mount.map(str::trim).filter(|m| !m.is_empty());
        if let Some(m) = mount {
            Self::validate_mount(m)?;
        }
        mounts.push(VolumeMount::new(volume, mount));
        Self::check_unique(&self.mounts_of(&c, &mounts, &instances))?;
        c.set_volumes(mounts);
        store.save(&c)?;
        Ok(c)
    }

    /// Changes the name `vm` sees the volume under (None: its folder's name)
    pub fn rename_mount(
        &self,
        store: &InstanceStore,
        volume: &str,
        vm: &str,
        mount: Option<&str>,
    ) -> Result<InstanceConfig> {
        let mut c = store.load(vm)?;
        let instances = store.list();
        let mut mounts = c.volume_mounts();
        let Some(m) = mounts.iter_mut().find(|m| m.volume == volume) else {
            return Err(vm_err!(codes::NOT_FOUND, "{vm} does not have the volume \"{volume}\""));
        };
        let mount = mount.map(str::trim).filter(|m| !m.is_empty());
        if let Some(n) = mount {
            Self::validate_mount(n)?;
        }
        m.mount = mount.map(String::from);
        Self::check_unique(&self.mounts_of(&c, &mounts, &instances))?;
        c.set_volumes(mounts);
        store.save(&c)?;
        Ok(c)
    }

    fn mounts_of(&self, c: &InstanceConfig, mounts: &[VolumeMount], instances: &[InstanceConfig]) -> Vec<String> {
        let mut all = instances.to_vec();
        all.retain(|i| i.name != c.name);
        all.push(c.clone());
        mounts.iter().map(|m| Self::mount_name(m, &self.folder(&m.volume, &all))).collect()
    }

    /// Two volumes of a VM cannot have the same name in it
    fn check_unique(names: &[String]) -> Result<()> {
        for (i, n) in names.iter().enumerate() {
            if names[..i].iter().any(|x| x.eq_ignore_ascii_case(n)) {
                return Err(vm_err!(codes::EXISTS, "Two volumes would be \"{n}\" in the VM – give one another name"));
            }
        }
        Ok(())
    }

    /// Takes the volume out of `vm` (from its next start); the folder stays
    pub fn detach(&self, store: &InstanceStore, volume: &str, vm: &str) -> Result<InstanceConfig> {
        let mut c = store.load(vm)?;
        let mut mounts = c.volume_mounts();
        if !mounts.iter().any(|m| m.volume == volume) {
            return Err(vm_err!(codes::NOT_FOUND, "{vm} does not have the volume \"{volume}\""));
        }
        mounts.retain(|m| m.volume != volume);
        c.set_volumes(mounts);
        store.save(&c)?;
        Ok(c)
    }

    /// Takes the volume out of every VM and forgets it; its folder – the user's files – stays
    pub fn remove(&self, store: &InstanceStore, name: &str) -> Result<()> {
        let instances = store.list();
        let Some(v) = self.list(&instances).into_iter().find(|v| v.name == name) else {
            return Err(vm_err!(codes::NOT_FOUND, "No volume \"{name}\""));
        };
        if v.unlocked {
            return Err(vm_err!("Lock the vault \"{name}\" before you remove it"));
        }
        for vm in &v.vms {
            self.detach(store, name, vm)?;
        }
        let mut f = self.read();
        f.volumes.retain(|x| x.name != name);
        self.write(&f)?;
        // A default folder with nothing but what macOS leaves in it goes, so the list forgets it too; one that stays
        // would bring the volume back (plan B199) – said, not hidden
        if !v.custom
            && !InstanceStore::remove_share_if_empty(&v.folder)
            && InstanceStore::holds_only_metadata(&v.folder)
        {
            return Err(vm_err!(
                "{} holds only what macOS left there but could not be deleted, so the volume stays in the list – delete the folder in the Finder",
                v.folder.display()
            ));
        }
        Ok(())
    }
}

/// The tools behind a vault: `hdiutil` on macOS, gocryptfs on Linux. The password goes to their standard input, never
/// as an argument.
mod vault_tool {
    use std::path::Path;

    use crate::shell::{RunOptions, Shell};
    use omaflake_core::codes;
    use omaflake_core::error::Result;
    use omaflake_core::vm_err;

    fn run(exe: &str, args: &[&str], password: Option<&str>) -> Result<crate::shell::ShellResult> {
        let opts = RunOptions { input: password.map(str::as_bytes), ..RunOptions::default() };
        Shell::run(exe, args, &opts)
    }

    fn failed(what: &str, r: &crate::shell::ShellResult) -> omaflake_core::error::Error {
        // macOS 27's hdiutil warns that `attach -mountpoint` is deprecated (in favour of `diskutil image attach`) –
        // not the reason
        let why: Vec<&str> = r.stderr.lines().filter(|l| !l.contains("is deprecated")).collect();
        let why = why.join("\n");
        let why = why.trim();
        if why.contains("Authentication error") || why.contains("Password incorrect") || r.status == 12 {
            return vm_err!(codes::AUTH, "Wrong password");
        }
        vm_err!("{what} failed: {}", if why.is_empty() { r.stdout.trim() } else { why })
    }

    /// An empty container of up to 1 TB that takes only the room its files need
    #[cfg(target_os = "macos")]
    pub fn create(container: &Path, name: &str, password: &str) -> Result<()> {
        let c = container.to_string_lossy();
        let args = [
            "create",
            "-size",
            "1t",
            "-type",
            "SPARSEBUNDLE",
            "-fs",
            "APFS",
            "-volname",
            name,
            "-encryption",
            "AES-256",
            "-stdinpass",
            &c,
        ];
        let r = run("/usr/bin/hdiutil", &args, Some(password))?;
        if r.status != 0 {
            return Err(failed("Making the vault", &r));
        }
        Ok(())
    }

    #[cfg(target_os = "macos")]
    pub fn unlock(container: &Path, folder: &Path, password: &str) -> Result<()> {
        let (c, f) = (container.to_string_lossy(), folder.to_string_lossy());
        // The password first: hdiutil says "attach failed" in the system's language, with status 1 for any reason –
        // reading the container's info fails only for a wrong password once the container is there
        if container.exists() && run("/usr/bin/hdiutil", &["imageinfo", "-stdinpass", &c], Some(password))?.status != 0
        {
            return Err(vm_err!(codes::AUTH, "Wrong password"));
        }
        // Not in the Finder's sidebar as a disk of its own (-nobrowse): it is the volume's folder
        let args = ["attach", "-stdinpass", "-nobrowse", "-noautoopen", "-owners", "on", "-mountpoint", &f, &c];
        let r = run("/usr/bin/hdiutil", &args, Some(password))?;
        if r.status != 0 {
            return Err(failed("Unlocking the vault", &r));
        }
        Ok(())
    }

    #[cfg(target_os = "macos")]
    pub fn lock(folder: &Path) -> Result<()> {
        let r = run("/usr/bin/hdiutil", &["detach", &folder.to_string_lossy()], None)?;
        if r.status != 0 {
            return Err(failed("Locking the vault", &r));
        }
        Ok(())
    }

    // Linux: gocryptfs (needs no root; FUSE). OPEN: not tried on a Linux host yet.
    #[cfg(not(target_os = "macos"))]
    pub fn create(container: &Path, _name: &str, password: &str) -> Result<()> {
        std::fs::create_dir_all(container).map_err(|e| vm_err!("{}: {e}", container.display()))?;
        let r = run("gocryptfs", &["-init", "-q", &container.to_string_lossy()], Some(password))?;
        if r.status != 0 {
            return Err(failed("Making the vault", &r));
        }
        Ok(())
    }

    #[cfg(not(target_os = "macos"))]
    pub fn unlock(container: &Path, folder: &Path, password: &str) -> Result<()> {
        let r = run("gocryptfs", &["-q", &container.to_string_lossy(), &folder.to_string_lossy()], Some(password))?;
        if r.status != 0 {
            return Err(failed("Unlocking the vault", &r));
        }
        Ok(())
    }

    #[cfg(not(target_os = "macos"))]
    pub fn lock(folder: &Path) -> Result<()> {
        let f = folder.to_string_lossy();
        let r = match run("fusermount3", &["-u", &f], None) {
            Ok(r) if r.status == 0 => r,
            _ => run("fusermount", &["-u", &f], None)?,
        };
        if r.status != 0 {
            return Err(failed("Locking the vault", &r));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::temp_paths;

    fn vm(name: &str, volumes: Option<Vec<&str>>, share: bool) -> InstanceConfig {
        let mut c = crate::testing::config(name);
        c.share = share;
        c.volumes = volumes.map(|v| v.into_iter().map(|n| VolumeMount::new(n, None)).collect());
        c
    }

    #[test]
    fn mount_names() {
        for good in ["Projects", "My Code", "a.b", "Ähm"] {
            assert!(Volumes::validate_mount(good).is_ok(), "{good}");
        }
        for bad in ["", ".x", " x", "x ", "a/b", "a,b", "a=b", &"x".repeat(32)] {
            assert!(Volumes::validate_mount(bad).is_err(), "{bad}");
        }
        let m = VolumeMount::new("v", None);
        assert_eq!(Volumes::mount_name(&m, Path::new("/x/Work")), "Work");
        assert_eq!(Volumes::mount_name(&m, Path::new("/x/.hidden")), "v");
        assert_eq!(Volumes::mount_name(&VolumeMount::new("v", Some("Mine")), Path::new("/x/Work")), "Mine");
    }

    #[test]
    fn names() {
        assert!(Volumes::validate_name("projects-1").is_ok());
        for bad in ["", "-a", "A", "a b", "a_b", &"x".repeat(32)] {
            assert!(Volumes::validate_name(bad).is_err(), "{bad}");
        }
        assert_eq!(Volumes::own_name("work"), "work");
        assert_eq!(Volumes::own_name(&format!("{}-b", "a".repeat(30))), "a".repeat(30));
    }

    #[test]
    fn default_folder_is_made_with_mode_a_chosen_one_must_exist() {
        use std::os::unix::fs::PermissionsExt;
        let (_t, p) = temp_paths();
        let v = Volumes::new(p.clone());
        let c = vm("s1", None, true);
        let ready = v.prepare_all(&c, Some(0o777)).unwrap();
        assert_eq!(ready, [("s1".to_string(), p.share("s1"))], "named after its folder");
        assert_eq!(std::fs::metadata(p.share("s1")).unwrap().permissions().mode() & 0o7777, 0o777);
        let mut c = vm("s2", None, true);
        let mine = p.root.join("mine");
        c.share_path = Some(mine.to_string_lossy().into_owned());
        assert!(v.prepare_all(&c, None).is_err());
        std::fs::create_dir_all(&mine).unwrap();
        std::fs::set_permissions(&mine, std::fs::Permissions::from_mode(0o700)).unwrap();
        assert_eq!(v.prepare_all(&c, Some(0o777)).unwrap(), [("mine".to_string(), mine.clone())]);
        assert_eq!(std::fs::metadata(&mine).unwrap().permissions().mode() & 0o7777, 0o700);
        assert!(!p.share("s2").exists());
    }

    #[test]
    fn a_vm_from_before_has_its_own_volume_at_its_folder() {
        let (_t, p) = temp_paths();
        let v = Volumes::new(p.clone());
        let mut old = vm("old", None, true);
        old.share_path = Some("/elsewhere".into());
        let plain = vm("plain", None, true);
        let none = vm("none", None, false);
        assert_eq!(old.volume_names(), ["old"]);
        assert!(none.volume_names().is_empty());
        let list = v.list(&[old.clone(), plain.clone(), none.clone()]);
        assert_eq!(list.iter().map(|x| x.name.as_str()).collect::<Vec<_>>(), ["old", "plain"]);
        assert_eq!(list[0].folder, PathBuf::from("/elsewhere"));
        assert!(list[0].custom && !list[1].custom);
        assert_eq!(list[1].folder, p.share("plain"));
        assert_eq!(list[1].vms, ["plain"]);
    }

    #[test]
    fn create_attach_detach_remove() {
        let (t, p) = temp_paths();
        let store = InstanceStore::new(p.clone(), "/usr/bin/false");
        let v = Volumes::new(p.clone());
        for name in ["a", "b"] {
            let c = vm(name, Some(vec![]), false);
            std::fs::create_dir_all(p.instance(name).dir).unwrap();
            store.save(&c).unwrap();
        }
        let projects = v.create("projects", None, &store.list()).unwrap();
        assert!(projects.folder.is_dir() && !projects.custom);
        assert!(v.create("projects", None, &store.list()).is_err(), "exists");
        let mine = t.path().join("mine");
        std::fs::create_dir_all(&mine).unwrap();
        let custom = v.create("mine", Some(&mine), &store.list()).unwrap();
        assert!(custom.custom && custom.folder == mine);
        assert!(v.create("gone", Some(&t.path().join("nope")), &store.list()).is_err(), "no such folder");

        v.attach(&store, "projects", "a", None).unwrap();
        v.attach(&store, "projects", "b", Some("Code")).unwrap();
        assert!(v.attach(&store, "mine", "b", Some("code")).is_err(), "one name twice in a VM");
        assert!(v.attach(&store, "mine", "a", Some("a/b")).is_err(), "no valid name");
        v.attach(&store, "mine", "a", None).unwrap();
        assert!(v.attach(&store, "projects", "a", None).is_err(), "twice");
        assert!(v.attach(&store, "nope", "a", None).is_err(), "no such volume");
        assert_eq!(store.load("a").unwrap().volume_names(), ["projects", "mine"]);
        let b = store.load("b").unwrap();
        assert_eq!(v.mounts(&b), [("projects".into(), "Code".into(), projects.folder.clone())]);
        v.rename_mount(&store, "projects", "b", None).unwrap();
        assert_eq!(v.mounts(&store.load("b").unwrap())[0].1, "projects", "back to the folder's name");
        let list = v.list(&store.list());
        assert_eq!(list.iter().find(|x| x.name == "projects").unwrap().vms, ["a", "b"]);

        v.detach(&store, "projects", "b").unwrap();
        assert!(store.load("b").unwrap().volume_names().is_empty());
        std::fs::write(projects.folder.join("keep.txt"), "x").unwrap();
        v.remove(&store, "projects").unwrap();
        assert!(store.load("a").unwrap().volume_names() == ["mine"], "taken out of its VMs");
        assert!(projects.folder.join("keep.txt").exists(), "the user's files stay");
        v.remove(&store, "mine").unwrap();
        assert!(mine.is_dir(), "a chosen folder stays");
    }

    /// A volumes.json of version 1 is read; a vault's record makes a locked vault, which a start refuses (plan B188)
    #[test]
    fn a_locked_vault_holds_its_vms_back() {
        let (_t, p) = temp_paths();
        let v = Volumes::new(p.clone());
        std::fs::create_dir_all(&p.root).unwrap();
        std::fs::write(
            p.root.join("volumes.json"),
            r#"{"$schema": "https://omaflake.dev/schema/volumes/v1.json", "volumes": [{"name": "plain", "created": "2026-12-01T10:00:00Z"}]}"#,
        )
        .unwrap();
        assert_eq!(v.read().volumes.len(), 1, "version 1 is read");
        let mut f = v.read();
        f.volumes.push(Volume { name: "secret".into(), path: None, created: omaflake_core::time::now(), vault: true });
        v.write(&f).unwrap();
        let text = std::fs::read_to_string(p.root.join("volumes.json")).unwrap();
        assert!(text.contains("volumes/v2.json") && text.contains("\"vault\" : true"), "{text}");
        assert!(!text.contains("\"vault\" : false"), "only vaults say so");
        let list = v.list(&[]);
        let secret = list.iter().find(|x| x.name == "secret").unwrap();
        assert!(secret.vault && !secret.unlocked);
        assert!(!list.iter().find(|x| x.name == "plain").unwrap().vault);
        let e = v.prepare("secret", &[], None).unwrap_err();
        assert_eq!(e.code(), Some(codes::AUTH));
        assert!(v.prepare("plain", &[], None).is_ok());
        assert!(v.lock("secret", &["a".into()]).is_err(), "a running VM has it");
        assert!(v.lock("secret", &[]).is_ok(), "locked already");
        assert!(v.unlock("plain", "x").is_err(), "no vault");
    }
}
