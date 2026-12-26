// SPDX-License-Identifier: AGPL-3.0-or-later
//! What tests of this crate and of those on it start from (feature `testing`): a VM.

use crate::instances::InstanceConfig;
use crate::models::{GuestKind, NetworkMode};
use crate::recipes::RecipeDefaults;
use crate::time::parse_date;

pub fn dev_defaults() -> RecipeDefaults {
    RecipeDefaults::new(GuestKind::Nixos, None, 8, 16, 100, NetworkMode::Shared, true, false, None)
}

/// Swift test helper `config(_:network:ephemeral:share:)`
pub fn config(name: &str) -> InstanceConfig {
    InstanceConfig::new(
        name,
        "dev",
        "dev-abc-12345678",
        "/img.qcow2",
        "aarch64-linux",
        &dev_defaults(),
        2230,
        parse_date("1970-01-01T00:00:00Z").unwrap(),
    )
}
