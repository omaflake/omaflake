// SPDX-License-Identifier: AGPL-3.0-or-later
//! Which `omaf` runs (plan B165): [`CoreIdentity`] read from the executable's file

use std::path::Path;
use std::sync::OnceLock;

use omaflake_core::time;
use omaflake_core::types::CoreIdentity;

/// The executable at `path` (resolved), None when it cannot be read
pub fn of(path: &Path) -> Option<CoreIdentity> {
    let path = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
    let meta = std::fs::metadata(&path).ok()?;
    Some(CoreIdentity {
        executable: path.to_string_lossy().into_owned(),
        size: meta.len(),
        // In milliseconds, as it travels – so a core compares equal with what it said in `initialize`
        modified: time::whole_millis(time::from_system_time(meta.modified().ok()?)?),
    })
}

/// This process's executable – as it is on disk now
pub fn current() -> Option<CoreIdentity> {
    of(&std::env::current_exe().ok()?)
}

/// This process's executable as it was when the process started (its first call; `Server::new` makes it). A
/// service must answer this: asked later, after its app was replaced in place, `current` reads the new file and
/// an old service passes for the new one – the app then keeps it (2026-11-27: a new 0.8.1 build talked to the
/// service of the 0.8.1 build before and showed its colours)
pub fn at_start() -> Option<CoreIdentity> {
    static AT_START: OnceLock<Option<CoreIdentity>> = OnceLock::new();
    AT_START.get_or_init(current).clone()
}
