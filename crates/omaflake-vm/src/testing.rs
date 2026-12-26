// SPDX-License-Identifier: AGPL-3.0-or-later
//! What tests of this crate and of omaflake-service start from (feature `testing`): a data folder of their own, a VM.

use omaflake_core::models::{GuestKind, NetworkMode};
use omaflake_core::time::parse_date;

use crate::models::{InstanceConfig, RecipeDefaults};
use crate::paths::Paths;

/// Temporary ~/.omaflake replacement per test (Swift `tempPaths()`); keep the TempDir alive
pub fn temp_paths() -> (tempfile::TempDir, Paths) {
    let dir = tempfile::Builder::new().prefix("vmtest-").tempdir().unwrap();
    let paths = Paths::new(dir.path().to_path_buf(), None);
    (dir, paths)
}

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
