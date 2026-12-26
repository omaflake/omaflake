// SPDX-License-Identifier: AGPL-3.0-or-later
//! Port of Platform.swift: the systems guests are built for, and which of them this build of omaflake runs.

use crate::error::Error;
use crate::models::GuestKind;
use crate::vm_err;

/// Architectures, named like Nix names systems (plan B114): what a recipe can be built for (`systems` in recipe.toml),
/// what an image was built for and what a VM runs as (`system` in image.json and instance.json).
pub enum Platform {}

impl Platform {
    /// The systems omaflake knows per guest kind
    pub fn systems(kind: GuestKind) -> &'static [&'static str] {
        match kind {
            GuestKind::Nixos => &["aarch64-linux", "x86_64-linux"],
            GuestKind::Macos => &["aarch64-darwin"],
        }
    }

    /// The system this host builds and runs guests of `kind` as; None = that kind does not run here
    pub fn host_system(kind: GuestKind) -> Option<&'static str> {
        #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
        {
            Some(match kind {
                GuestKind::Nixos => "aarch64-linux",
                GuestKind::Macos => "aarch64-darwin",
            })
        }
        #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
        {
            (kind == GuestKind::Nixos).then_some("x86_64-linux")
        }
        #[cfg(all(target_os = "linux", target_arch = "aarch64"))]
        {
            (kind == GuestKind::Nixos).then_some("aarch64-linux")
        }
        #[cfg(not(any(
            all(target_os = "macos", target_arch = "aarch64"),
            all(target_os = "linux", target_arch = "x86_64"),
            all(target_os = "linux", target_arch = "aarch64")
        )))]
        {
            let _ = kind;
            None
        }
    }

    /// The system of a file or recipe from before B114, which has none: everything then ran on a Mac with Apple silicon
    pub fn legacy_system(kind: GuestKind) -> &'static str {
        if kind == GuestKind::Macos { "aarch64-darwin" } else { "aarch64-linux" }
    }

    /// A guest of `system` runs on this host
    pub fn runs_here(system: &str) -> bool {
        GuestKind::ALL.iter().any(|k| Self::host_system(*k) == Some(system))
    }

    /// "aarch64-linux" → "aarch64" (the part shown next to a recipe or image)
    pub fn architecture(system: &str) -> &str {
        system.split('-').find(|s| !s.is_empty()).unwrap_or(system)
    }

    /// The error for a guest that does not run here
    pub fn not_here(what: &str, system: &str) -> Error {
        vm_err!(
            crate::codes::UNSUPPORTED_SYSTEM,
            "{what} is built for {system} – this computer runs {}",
            Self::host_description()
        )
    }

    /// What runs here, for messages ("aarch64-linux, aarch64-darwin")
    pub fn host_description() -> String {
        let systems: Vec<&str> = GuestKind::ALL.iter().filter_map(|k| Self::host_system(*k)).collect();
        if systems.is_empty() { "no guests".into() } else { systems.join(", ") }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn architectures() {
        assert_eq!(Platform::architecture("x86_64-linux"), "x86_64");
        assert_eq!(Platform::architecture("aarch64-darwin"), "aarch64");
        assert_eq!(Platform::legacy_system(GuestKind::Macos), "aarch64-darwin");
        assert_eq!(Platform::legacy_system(GuestKind::Nixos), "aarch64-linux");
        let foreign = if Platform::host_system(GuestKind::Nixos) == Some("x86_64-linux") {
            "aarch64-linux"
        } else {
            "x86_64-linux"
        };
        assert!(!Platform::runs_here(foreign));
        if let Some(own) = Platform::host_system(GuestKind::Nixos) {
            assert!(Platform::runs_here(own));
        }
        assert!(Platform::not_here("x", "y").message().starts_with("x is built for y – this computer runs "));
    }
}
