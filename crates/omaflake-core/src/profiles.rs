// SPDX-License-Identifier: AGPL-3.0-or-later
//! Profiles (plan B141, B142): how big a VM is – CPU cores and RAM. Which ones there are is `omaflake_vm::profiles`.

use serde::{Deserialize, Serialize};

use crate::error::Result;
use crate::vm_err;

/// One profile in config.json
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Profile {
    /// Stable ID ("p-…")
    pub id: String,
    /// The user's own name for it ("Small", "Big")
    pub name: String,
    pub cpus: u32,
    #[serde(rename = "memoryGB")]
    pub memory_gb: u32,
}

/// What a profile's fields are changed to: None leaves a field as it is
#[derive(Debug, Clone, Default)]
pub struct ProfileChange {
    pub name: Option<String>,
    pub cpus: Option<u32>,
    pub memory_gb: Option<u32>,
}

impl Profile {
    /// The most a profile gives (the New VM page's ranges)
    pub const MAX_CPUS: u32 = 64;
    pub const MAX_MEMORY_GB: u32 = 512;

    /// What it needs to be kept
    pub fn check(&self) -> Result<()> {
        if self.name.trim().is_empty() {
            return Err(vm_err!("A profile needs a name"));
        }
        if self.cpus == 0 || self.cpus > Self::MAX_CPUS || self.memory_gb == 0 || self.memory_gb > Self::MAX_MEMORY_GB {
            return Err(vm_err!("A profile has 1 to 64 CPU cores and 1 to 512 GB of RAM"));
        }
        Ok(())
    }

    /// Takes the changed fields
    pub fn apply(&mut self, c: &ProfileChange) {
        if let Some(v) = &c.name {
            self.name = v.trim().to_string();
        }
        if let Some(v) = c.cpus {
            self.cpus = v;
        }
        if let Some(v) = c.memory_gb {
            self.memory_gb = v;
        }
    }
}
