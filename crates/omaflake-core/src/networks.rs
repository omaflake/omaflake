// SPDX-License-Identifier: AGPL-3.0-or-later
//! omaflake's networks between VMs (spec §11.12) as the API shows them: a network, its switch's status.

use std::collections::BTreeMap;
use std::net::Ipv4Addr;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::time::Date;

pub type Mac = [u8; 6];

/// The first two octets of every network's subnet
pub const PREFIX: [u8; 2] = [10, 231];

/// The switch's own host number in each network
pub const SWITCH_HOST: u8 = 1;

/// MAC prefix of every card on omaflake's networks: locally administered, unicast, "om"
pub const MAC_PREFIX: [u8; 3] = [0x02, 0x6f, 0x6d];

/// One network
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Network {
    /// Its name ("dev"): lowercase letters, digits and dashes – it is part of paths and of what the guest sees
    pub name: String,
    /// The third octet of its subnet `10.231.<number>.0/24` (1–254)
    pub number: u8,
    #[serde(with = "crate::time::iso8601")]
    pub created: Date,
    /// VM name → its host number
    #[serde(default)]
    pub members: BTreeMap<String, u8>,
}

/// `Tunnel::from` of a tunnel that opens on this computer's localhost (the Mac's, or a Linux host's)
pub const HOST: &str = "mac";

/// Prefix of an automatic tunnel's id: `auto:<docker vm>:<port>:<member>` (plan B224)
pub const AUTO: &str = "auto:";

/// A tunnel (plan B224): `to`'s port `to_port` on the localhost of `from` – a VM, or this computer (`HOST`) – at
/// `port`. Between VMs it needs a network both are in.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Tunnel {
    /// "t<n>" for one made by hand; `auto:…` for one made from a Docker VM's published ports (never stored)
    pub id: String,
    pub from: String,
    pub to: String,
    pub port: u16,
    #[serde(rename = "toPort")]
    pub to_port: u16,
    pub on: bool,
}

impl Tunnel {
    pub fn is_auto(&self) -> bool {
        self.id.starts_with(AUTO)
    }

    pub fn auto_id(docker: &str, port: u16, member: &str) -> String {
        format!("{AUTO}{docker}:{port}:{member}")
    }
}

impl Network {
    pub fn address(&self, host: u8) -> Ipv4Addr {
        Ipv4Addr::new(PREFIX[0], PREFIX[1], self.number, host)
    }

    pub fn switch_address(&self) -> Ipv4Addr {
        self.address(SWITCH_HOST)
    }

    /// "10.231.3.0/24"
    pub fn subnet(&self) -> String {
        format!("{}/24", self.address(0))
    }

    pub fn mac(&self, host: u8) -> Mac {
        mac_for(self.number, host)
    }

    pub fn switch_mac(&self) -> Mac {
        self.mac(SWITCH_HOST)
    }

    /// The address of a member
    pub fn member_address(&self, vm: &str) -> Option<Ipv4Addr> {
        self.members.get(vm).map(|h| self.address(*h))
    }
}

pub fn mac_for(number: u8, host: u8) -> Mac {
    [MAC_PREFIX[0], MAC_PREFIX[1], MAC_PREFIX[2], number, host, 0]
}

/// One port's numbers in status.json
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PortStatus {
    /// "qemu" or "vz"
    pub kind: String,
    /// The card's MAC, once it sent a frame
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mac: Option<String>,
    /// The member behind that MAC
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vm: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub address: Option<String>,
    /// From the VM into the switch
    #[serde(rename = "rxFrames")]
    pub rx_frames: u64,
    #[serde(rename = "rxBytes")]
    pub rx_bytes: u64,
    /// From the switch to the VM
    #[serde(rename = "txFrames")]
    pub tx_frames: u64,
    #[serde(rename = "txBytes")]
    pub tx_bytes: u64,
    #[serde(rename = "dropped")]
    pub dropped: u64,
}

/// Bytes from one VM to another (unicast frames only)
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Flow {
    pub from: String,
    pub to: String,
    pub bytes: u64,
}

/// status.json of a running switch
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SwitchStatus {
    pub network: String,
    pub pid: i32,
    #[serde(with = "crate::time::iso8601")]
    pub started: Date,
    #[serde(with = "crate::time::iso8601")]
    pub updated: Date,
    pub ports: Vec<PortStatus>,
    #[serde(default)]
    pub flows: Vec<Flow>,
}

/// "02:6f:6d:01:0a:00"
pub fn mac_text(m: &Mac) -> String {
    m.iter().map(|b| format!("{b:02x}")).collect::<Vec<_>>().join(":")
}

/// A VM's card on a network, as a backend attaches it
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Attachment {
    pub network: String,
    pub mac: Mac,
    pub address: Ipv4Addr,
    /// QEMU connects here (`-netdev stream`)
    pub qemu_socket: PathBuf,
    /// omaf-runner sends its datagrams here (`VZFileHandleNetworkDeviceAttachment`)
    pub vz_socket: PathBuf,
}
