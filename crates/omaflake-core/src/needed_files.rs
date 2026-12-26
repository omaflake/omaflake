// SPDX-License-Identifier: AGPL-3.0-or-later
//! Files a module needs to be built (plan B198) – module.toml `[[files]]` (module/v3), such as Xcode, which nobody may
//! pass on and so no cache has: what an entry says, what may be in it, and the path in the Nix Store its name and hash
//! give. Finding and adding them is `omaflake_vm::needed_files`.

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// The Nix Store's folder (the path is part of every store path's hash)
const STORE: &str = "/nix/store";

/// One `[[files]]` entry of module.toml
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NeededFile {
    /// Its name in the Nix Store – the `name` of the module's `requireFile` ("Xcode.app")
    pub name: String,
    /// Its hash as Nix writes it: SRI ("sha256-…", base64) – the `hash` of the module's `requireFile`
    pub hash: String,
    /// "recursive" (a folder or file as a NAR, the default – `nix-store --add-fixed --recursive`) or "flat" (a file)
    #[serde(default = "recursive", skip_serializing_if = "is_recursive")]
    pub mode: String,
    /// What it is, for people ("Xcode 27.2"); the name when empty
    #[serde(default)]
    pub title: String,
    /// The file names it may come as on this computer, first the one a download gives ("Xcode_27.2.xip",
    /// "Xcode.app")
    #[serde(default)]
    pub from: Vec<String>,
    /// Where to look for them ("~/Downloads", "/Applications")
    #[serde(default)]
    pub search: Vec<String>,
    /// Where to download it
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
}

/// A name the Nix Store takes: letters, digits and `+-._?=`, not starting with a dot, at most 211 characters
fn store_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 211
        && !name.starts_with('.')
        && name.chars().all(|c| c.is_ascii_alphanumeric() || "+-._?=".contains(c))
}

/// A plain file name: no path, no `.` or `..`, no control characters
fn file_name(name: &str) -> bool {
    !name.is_empty() && name != "." && name != ".." && !name.chars().any(|c| c == '/' || c == '\\' || c.is_control())
}

/// A folder a module may have searched: where downloads and apps are, or a folder below one of them
fn search_folder(dir: &str) -> bool {
    const ROOTS: [&str; 4] = ["~/Downloads", "~/Desktop", "~/Applications", "/Applications"];
    ROOTS.iter().any(|root| {
        dir == *root
            || dir
                .strip_prefix(root)
                .and_then(|rest| rest.strip_prefix('/'))
                .is_some_and(|rest| rest.split('/').all(file_name))
    })
}

fn recursive() -> String {
    "recursive".into()
}

fn is_recursive(mode: &str) -> bool {
    mode == "recursive"
}

impl NeededFile {
    pub fn title(&self) -> &str {
        if self.title.is_empty() { &self.name } else { &self.title }
    }

    /// What is wrong with the entry (None: fine) – checked when the module is read
    pub fn problem(&self) -> Option<String> {
        if !store_name(&self.name) {
            return Some(format!("files: name \"{}\" is not a Nix Store name", self.name));
        }
        // A module comes from any source: it names what to look for, not where on this computer to reach. Plain file
        // names, in the folders downloads and apps are in – anything else the user chooses on the build page
        if let Some(from) = self.from.iter().find(|f| !file_name(f)) {
            return Some(format!("files: from \"{from}\" is not a plain file name"));
        }
        if let Some(dir) = self.search.iter().find(|d| !search_folder(d)) {
            return Some(format!(
                "files: search \"{dir}\" is not in ~/Downloads, ~/Desktop, ~/Applications or /Applications"
            ));
        }
        if self.mode != "recursive" && self.mode != "flat" {
            return Some(format!("files: mode \"{}\" is recursive or flat", self.mode));
        }
        if sha256_of_sri(&self.hash).is_none() {
            return Some(format!("files: hash \"{}\" is not a sha256 hash in SRI form (sha256-…)", self.hash));
        }
        None
    }

    /// Its path in the Nix Store, as Nix computes a fixed-output path (`makeFixedOutputPath`): recursive sha256 is a
    /// "source" path of the hash; flat a path of type "output:out" of the hash of "fixed:out:sha256:<hash>:"
    pub fn store_path(&self) -> Option<String> {
        let hash = sha256_of_sri(&self.hash)?;
        let path_hash = if self.mode == "flat" {
            let inner = Sha256::digest(format!("fixed:out:sha256:{}:", crate::encoding::hex(hash)).as_bytes());
            store_path_hash("output:out", &inner, &self.name)
        } else {
            store_path_hash("source", &hash, &self.name)
        };
        Some(format!("{STORE}/{path_hash}-{}", self.name))
    }
}

/// The 32 bytes of an SRI sha256 hash ("sha256-<base64>")
fn sha256_of_sri(sri: &str) -> Option<[u8; 32]> {
    let bytes = crate::encoding::from_base64(sri.strip_prefix("sha256-")?)?;
    bytes.try_into().ok()
}

/// Nix's `makeStorePath`: sha256 of "<type>:sha256:<hex>:/nix/store:<name>", folded to 20 bytes, in Nix's base32
fn store_path_hash(kind: &str, hash: &[u8], name: &str) -> String {
    let fingerprint = format!("{kind}:sha256:{}:{STORE}:{name}", crate::encoding::hex(hash));
    let full = Sha256::digest(fingerprint.as_bytes());
    let mut folded = [0u8; 20];
    for (i, b) in full.iter().enumerate() {
        folded[i % 20] ^= b;
    }
    nix32(&folded)
}

/// Nix's base32 (its own alphabet, the last byte first)
fn nix32(bytes: &[u8]) -> String {
    const CHARS: &[u8] = b"0123456789abcdfghijklmnpqrsvwxyz";
    let len = (bytes.len() * 8 - 1) / 5 + 1;
    (0..len)
        .rev()
        .map(|n| {
            let b = n * 5;
            let (i, j) = (b / 8, b % 8);
            let low = u16::from(bytes[i]) >> j;
            let high = bytes.get(i + 1).map_or(0, |&x| u16::from(x) << (8 - j));
            CHARS[usize::from((low | high) & 0x1f)] as char
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn xcode() -> NeededFile {
        NeededFile {
            name: "Xcode.app".into(),
            hash: "sha256-zs5OMdddog5+11qHlkkDMC7liJ4qllxmF4qiVy4zdf8=".into(),
            mode: "recursive".into(),
            title: "Xcode 27.2".into(),
            from: vec!["Xcode_27.2.xip".into(), "Xcode.app".into()],
            search: vec!["~/Downloads".into()],
            url: None,
        }
    }

    /// The path nix-store printed for Xcode 27.2 (`nix-store --add-fixed --recursive sha256 Xcode.app`, 2026-11-27)
    #[test]
    fn the_store_path_is_the_one_nix_gives() {
        assert_eq!(xcode().store_path().as_deref(), Some("/nix/store/dxy8jk1h5x4dkzxzr1j4286pxgpgc6zc-Xcode.app"));
        assert_eq!(xcode().problem(), None);
    }

    /// A flat file: what `nix-store --print-fixed-path sha256 <hex> hello.txt` gives for a file holding "hello\n"
    /// (`nix hash file`: sha256-WJG1…vgM=)
    #[test]
    fn a_flat_file_has_its_own_path() {
        let f = NeededFile {
            name: "hello.txt".into(),
            hash: "sha256-WJG1tSLV3whtD/CxEPvZ0hu0/HFjrzTQgoai6Eb2vgM=".into(),
            mode: "flat".into(),
            ..xcode()
        };
        assert_eq!(f.store_path().as_deref(), Some("/nix/store/gy454w1cxaq731grqwylhzf4pp9r5izh-hello.txt"));
    }

    #[test]
    fn bad_entries_are_named() {
        assert!(NeededFile { hash: "md5-abc".into(), ..xcode() }.problem().is_some());
        assert!(NeededFile { name: "a/b".into(), ..xcode() }.problem().is_some());
        // Names that would leave the work folder or the store's names; places a module has no business in
        for name in ["..", ".", ".hidden", "a b", ""] {
            assert!(NeededFile { name: name.into(), ..xcode() }.problem().is_some(), "{name}");
        }
        for from in ["../x", "a/b", "..", "x\ny"] {
            assert!(NeededFile { from: vec![from.into()], ..xcode() }.problem().is_some(), "{from}");
        }
        for dir in ["~/.ssh", "~", "/", "/etc", "~/Downloads/../.ssh", "~/Downloadsx", "/Applications/"] {
            assert!(NeededFile { search: vec![dir.into()], ..xcode() }.problem().is_some(), "{dir}");
        }
        for dir in ["~/Downloads", "~/Desktop/Xcode", "/Applications", "~/Applications"] {
            assert_eq!(NeededFile { search: vec![dir.into()], ..xcode() }.problem(), None, "{dir}");
        }
        assert!(NeededFile { mode: "zip".into(), ..xcode() }.problem().is_some());
    }
}
