// SPDX-License-Identifier: AGPL-3.0-or-later
//! A VM as its package describes it (instance.json): its settings, its volumes, ports of other VMs. Ported from
//! Models.swift.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::error::Result;
use crate::file_format::{FileFormat, Step};
use crate::models::{DisplayMode, GuestKind, NetworkMode};
use crate::platform::Platform;
use crate::recipes::RecipeDefaults;
use crate::time::Date;

/// A volume's name at most – it is the 9p mount tag too (`omaflake_vm::volumes`)
pub const MAX_VOLUME_NAME: usize = 31;

/// The name of a VM's own volume: the VM's name, cut to a volume name's length
pub fn own_volume_name(vm: &str) -> String {
    vm.chars().take(MAX_VOLUME_NAME).collect::<String>().trim_end_matches('-').to_string()
}

/// instance.json, schema `instance` (plan B114). 0 → 1: "flavor" became "recipe" (plan B92), `kind` is always
/// there (NixOS when missing), `system` added – every VM before it was made on a Mac with Apple silicon
fn instance_v0_to_v1(o: &mut Map<String, Value>) -> Result<()> {
    FileFormat::rename_key("flavor", "recipe", o);
    if !o.contains_key("kind") {
        o.insert("kind".into(), Value::String(GuestKind::Nixos.as_str().into()));
    }
    let kind = o.get("kind").and_then(Value::as_str).and_then(GuestKind::parse).unwrap_or(GuestKind::Nixos);
    o.insert("system".into(), Value::String(Platform::legacy_system(kind).into()));
    Ok(())
}

/// 1 → 2: volumes (plan B187) – a VM with a share folder has one volume, named after itself (its folder stays where it
/// was: `Volumes::folder` reads `sharePath`)
fn instance_v1_to_v2(o: &mut Map<String, Value>) -> Result<()> {
    let share = o.get("share").and_then(Value::as_bool).unwrap_or(false);
    let name = o.get("name").and_then(Value::as_str).unwrap_or_default();
    let volumes = if share { vec![serde_json::json!({ "volume": own_volume_name(name) })] } else { vec![] };
    o.insert("volumes".into(), Value::Array(volumes));
    Ok(())
}

static INSTANCE_STEPS: [Step; 2] = [instance_v0_to_v1, instance_v1_to_v2];

/// Contents of instances/<name>.omaflake-vm/instance.json. Settings are copied from the recipe on
/// `omaf new` and belong to the instance afterwards.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InstanceConfig {
    pub name: String,
    pub recipe: String,
    /// Image name, e.g. "dev-ab12cd34ef-1a2b3c4d" (folder under ~/.omaflake/images)
    pub image: String,
    /// Absolute path of the base image (backing file of the overlay)
    /// Where the image was when the VM was made (informational since plan B108: the overlay names its image by a
    /// relative path, `InstanceStore::backing_image` finds it)
    #[serde(rename = "imagePath")]
    pub image_path: String,
    pub cpus: u32,
    #[serde(rename = "memoryGB")]
    pub memory_gb: u32,
    #[serde(rename = "diskGB")]
    pub disk_gb: u32,
    pub network: NetworkMode,
    pub share: bool,
    pub ephemeral: bool,
    #[serde(rename = "sshPort")]
    pub ssh_port: u16,
    #[serde(with = "crate::time::iso8601")]
    pub created: Date,
    /// Login user inside the guest; missing in instances created before this field existed
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user: Option<String>,
    pub kind: GuestKind,
    /// What it runs as – its image's system (`Platform`)
    pub system: String,
    /// Sound to the Mac; None = on
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub audio: Option<bool>,
    /// The Mac's microphone; None = off
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub microphone: Option<bool>,
    /// Clipboard shared with the Mac; None = on
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clipboard: Option<bool>,
    /// The Mac's camera; None = off
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub camera: Option<bool>,
    /// The host's MIDI devices; None = off
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub midi: Option<bool>,
    /// How a plain start shows the VM (from the recipe); None = headless in the CLI, a window in the app
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display: Option<DisplayMode>,
    /// Share folder the user chose before volumes (absolute path): the folder of the VM's own volume when volumes.json
    /// has no record of it (`Volumes::folder`)
    #[serde(rename = "sharePath", default, skip_serializing_if = "Option::is_none")]
    pub share_path: Option<String>,
    /// Its volumes (plan B187), each with the name the guest sees it under; None (only before schema 2): its own one
    /// when `share`
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub volumes: Option<Vec<VolumeMount>>,
    /// The VM's identity as three words (its omaflake ID `vm:<name>:<words>`, plan B110): random when it is made, new
    /// for a copy under another name, kept by a restore
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub identity: Option<String>,
    /// Monitors of a NixOS VM, each in a window of its own (plan B171); None = one
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub displays: Option<u32>,
    /// The image whose system runs after an upgrade in place (plan B178); None = `image`'s. `image` stays the disk's
    /// base.
    #[serde(rename = "systemImage", default, skip_serializing_if = "Option::is_none")]
    pub system_image: Option<String>,
    /// Ports of other VMs on this VM's localhost (plan B180), over its agent – the target in a network both are in
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub forwards: Vec<PortForward>,
}

/// A volume in a VM (plan B187): the guest sees it at `/Volumes/<mount>`
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VolumeMount {
    pub volume: String,
    /// The name in the guest; None: the name of the volume's folder (`Volumes::mount_name`)
    #[serde(rename = "as", default, skip_serializing_if = "Option::is_none")]
    pub mount: Option<String>,
}

impl VolumeMount {
    pub fn new(volume: &str, mount: Option<&str>) -> VolumeMount {
        VolumeMount { volume: volume.into(), mount: mount.map(String::from) }
    }
}

/// localhost:<port> in a VM → <vm>:<to> (plan B180)
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PortForward {
    pub port: u16,
    pub vm: String,
    pub to: u16,
}

impl PortForward {
    /// "5432=db:5432, 8080=web" – each "<port>=<vm>[:<port>]" (the VM's port is the same when left out), apart
    /// by commas or spaces; an empty text is none
    pub fn parse_list(text: &str) -> std::result::Result<Vec<PortForward>, String> {
        let mut out: Vec<PortForward> = Vec::new();
        for item in text.split([',', ' ', '\n']).map(str::trim).filter(|s| !s.is_empty()) {
            let (port, target) = item.split_once('=').ok_or_else(|| item.to_string())?;
            let port: u16 = port.trim().parse().ok().filter(|p| *p > 0).ok_or_else(|| item.to_string())?;
            let (vm, to) = match target.split_once(':') {
                Some((vm, to)) => {
                    (vm.trim(), to.trim().parse().ok().filter(|p: &u16| *p > 0).ok_or_else(|| item.to_string())?)
                }
                None => (target.trim(), port),
            };
            if vm.is_empty() || out.iter().any(|f| f.port == port) {
                return Err(item.to_string());
            }
            out.push(PortForward { port, vm: vm.to_string(), to });
        }
        Ok(out)
    }

    /// The list as `parse_list` reads it
    pub fn list_text(list: &[PortForward]) -> String {
        list.iter()
            .map(
                |f| {
                    if f.port == f.to {
                        format!("{}={}", f.port, f.vm)
                    } else {
                        format!("{}={}:{}", f.port, f.vm, f.to)
                    }
                },
            )
            .collect::<Vec<_>>()
            .join(", ")
    }
}

impl InstanceConfig {
    /// instance.json (see `instance_v0_to_v1`, `instance_v1_to_v2`)
    pub const FILE_FORMAT: FileFormat = FileFormat::new("instance", "instance.json", 0, &INSTANCE_STEPS);

    /// Its volumes with their names in the guest (plan B187)
    pub fn volume_mounts(&self) -> Vec<VolumeMount> {
        match &self.volumes {
            Some(v) => v.clone(),
            None if self.share => vec![VolumeMount::new(&own_volume_name(&self.name), None)],
            None => vec![],
        }
    }

    /// The names of its volumes
    pub fn volume_names(&self) -> Vec<String> {
        self.volume_mounts().into_iter().map(|m| m.volume).collect()
    }

    /// Sets its volumes; `share` says whether it has any (what older clients read)
    pub fn set_volumes(&mut self, mounts: Vec<VolumeMount>) {
        self.share = !mounts.is_empty();
        self.volumes = Some(mounts);
    }

    /// Swift's `init(name:recipe:image:imagePath:system:settings:sshPort:created:)`; pass `crate::time::now()` for Swift's
    /// default `created: Date()`
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        name: &str,
        recipe: &str,
        image: &str,
        image_path: &str,
        system: &str,
        settings: &RecipeDefaults,
        ssh_port: u16,
        created: Date,
    ) -> Self {
        InstanceConfig {
            name: name.into(),
            recipe: recipe.into(),
            image: image.into(),
            image_path: image_path.into(),
            cpus: settings.cpus,
            memory_gb: settings.memory_gb,
            disk_gb: settings.disk_gb,
            network: settings.network,
            share: settings.share,
            ephemeral: settings.ephemeral,
            ssh_port,
            created,
            user: settings.user.clone(),
            kind: settings.kind,
            system: system.into(),
            audio: settings.audio,
            microphone: settings.microphone,
            clipboard: settings.clipboard,
            camera: settings.camera,
            midi: settings.midi,
            display: settings.display,
            share_path: None,
            volumes: Some(if settings.share { vec![VolumeMount::new(&own_volume_name(name), None)] } else { vec![] }),
            identity: None,
            displays: None,
            system_image: None,
            forwards: vec![],
        }
    }

    /// Most monitors a VM can have (plan B171): virtio-gpu takes 16 outputs, four windows are plenty
    pub const MAX_DISPLAYS: u32 = 4;

    /// How many monitors it has: 1 to `MAX_DISPLAYS`
    pub fn displays_count(&self) -> u32 {
        self.displays.unwrap_or(1).clamp(1, Self::MAX_DISPLAYS)
    }

    pub fn clipboard_on(&self) -> bool {
        self.clipboard.unwrap_or(true)
    }

    pub fn camera_on(&self) -> bool {
        self.camera.unwrap_or(false)
    }

    pub fn midi_on(&self) -> bool {
        self.midi.unwrap_or(false)
    }

    pub fn sound_on(&self) -> bool {
        self.audio.unwrap_or(true)
    }

    pub fn microphone_on(&self) -> bool {
        self.sound_on() && self.microphone.unwrap_or(false)
    }

    pub fn guest_kind(&self) -> GuestKind {
        self.kind
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::config;

    #[test]
    fn a_vms_own_volume() {
        assert_eq!(own_volume_name("work"), "work");
        assert_eq!(own_volume_name(&format!("{}-b", "a".repeat(30))), "a".repeat(30));
    }

    /// Ports of other VMs (plan B180): "<port>=<vm>[:<port>]" apart by commas or spaces, written back the same way
    #[test]
    fn port_forwards_as_text() {
        let list = PortForward::parse_list("5432=docker:5432, 2375=docker 8080=web:80").unwrap();
        assert_eq!(
            list,
            [
                PortForward { port: 5432, vm: "docker".into(), to: 5432 },
                PortForward { port: 2375, vm: "docker".into(), to: 2375 },
                PortForward { port: 8080, vm: "web".into(), to: 80 },
            ]
        );
        assert_eq!(PortForward::list_text(&list), "5432=docker, 2375=docker, 8080=web:80");
        assert_eq!(PortForward::parse_list("  ").unwrap(), []);
        for bad in ["5432", "x=docker", "0=docker", "5432=docker:0", "5432=", "1=a, 1=b"] {
            assert!(PortForward::parse_list(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn instance_without_share_path_decodes() {
        let data = serde_json::to_vec(&config("s3")).unwrap();
        let c: InstanceConfig = serde_json::from_slice(&data).unwrap();
        assert_eq!(c.share_path, None);
        assert_eq!(c, config("s3"));
    }

    /// instance.json before B114: no $schema, no system, maybe no kind and the old "flavor" key
    #[test]
    fn instance_version_zero_is_migrated() {
        let old = r#"{"name":"a","flavor":"dev","image":"i","imagePath":"/i","cpus":2,"memoryGB":2,"diskGB":10,"network":"shared","share":false,"ephemeral":false,"sshPort":2222,"created":"2026-10-01T00:00:00Z"}"#;
        let (c, migrated) = InstanceConfig::FILE_FORMAT.decode::<InstanceConfig>(old.as_bytes()).unwrap();
        assert!(migrated);
        assert!(c.recipe == "dev" && c.kind == GuestKind::Nixos && c.system == "aarch64-linux");
        let current = InstanceConfig::FILE_FORMAT.encode(&c).unwrap();
        assert!(!InstanceConfig::FILE_FORMAT.decode::<InstanceConfig>(&current).unwrap().1);
    }

    /// A file the Swift version wrote (testdata/instance-v1.json) reads, and writing it again gives the same bytes
    #[test]
    fn swift_instance_fixture_round_trips() {
        let data = include_bytes!("../testdata/instance-v1.json");
        let (c, migrated) = InstanceConfig::FILE_FORMAT.decode::<InstanceConfig>(data).unwrap();
        assert!(migrated, "version 1 gets volumes");
        assert_eq!(c.memory_gb, 16);
        assert_eq!(c.share_path.as_deref(), Some("/Volumes/data/share"));
        assert_eq!(c.volumes, Some(vec![VolumeMount::new("research", None)]));
        assert_eq!(crate::time::iso8601::format(&c.created), "2026-10-21T10:00:00Z");
        let written = InstanceConfig::FILE_FORMAT.encode(&c).unwrap();
        let expected = String::from_utf8_lossy(data)
            .trim_end()
            .replace("instance/v1.json", "instance/v2.json")
            .replace(
                "  \"system\" : \"aarch64-linux\"\n",
                "  \"system\" : \"aarch64-linux\",\n  \"volumes\" : [\n    {\n      \"volume\" : \"research\"\n    }\n  ]\n",
            );
        assert_eq!(String::from_utf8(written).unwrap(), expected);
    }

    /// Schema 2 (plan B187): a VM with a share folder has its own volume, one without none
    #[test]
    fn instance_v1_gets_volumes() {
        let without = r#"{"$schema":"https://omaflake.dev/schema/instance/v1.json","name":"b","recipe":"dev","image":"i","imagePath":"/i","cpus":2,"memoryGB":2,"diskGB":10,"network":"shared","share":false,"ephemeral":false,"sshPort":2222,"created":"2026-10-01T00:00:00Z","kind":"nixos","system":"aarch64-linux"}"#;
        let (c, _) = InstanceConfig::FILE_FORMAT.decode::<InstanceConfig>(without.as_bytes()).unwrap();
        assert_eq!(c.volumes, Some(vec![]));
        let mut c = config("x");
        assert_eq!(c.volume_names(), ["x"]);
        c.set_volumes(vec![]);
        assert!(!c.share && c.volume_names().is_empty());
        c.set_volumes(vec![VolumeMount::new("a", None), VolumeMount::new("b", Some("B"))]);
        assert!(c.share && c.volume_names() == ["a", "b"]);
        let text = serde_json::to_string(&c.volumes).unwrap();
        assert_eq!(text, r#"[{"volume":"a"},{"volume":"b","as":"B"}]"#);
    }
}
