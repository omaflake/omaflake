// SPDX-License-Identifier: AGPL-3.0-or-later
//! What tests of this crate and of omaflake-service start from (feature `testing`): a data folder of their own.

use crate::paths::Paths;

/// Temporary ~/.omaflake replacement per test (Swift `tempPaths()`); keep the TempDir alive
pub fn temp_paths() -> (tempfile::TempDir, Paths) {
    let dir = tempfile::Builder::new().prefix("vmtest-").tempdir().unwrap();
    let paths = Paths::new(dir.path().to_path_buf(), None);
    (dir, paths)
}
