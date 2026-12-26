// SPDX-License-Identifier: AGPL-3.0-or-later
//! Catalog parts (plan B142): what recipes are made of besides themselves – looks, modules and key binding sets: their
//! IDs, where they are in a catalog, which files they may have. Installing and finding them is `omaflake_vm::parts`.

use serde::{Deserialize, Serialize};

use crate::catalog::CatalogFile;
use crate::models::GuestKind;
use crate::recipes::RecipeRef;
use crate::time::Date;

/// The three kinds of parts
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PartKind {
    Look,
    Module,
    Keymap,
}

impl PartKind {
    /// The folder they live in, in a catalog and in the data folder
    pub fn dir(self) -> &'static str {
        match self {
            PartKind::Look => "looks",
            PartKind::Module => "modules",
            PartKind::Keymap => "keymaps",
        }
    }

    /// The file that makes a folder one of them
    pub fn file(self) -> &'static str {
        match self {
            PartKind::Look => "look.toml",
            PartKind::Module => "module.toml",
            PartKind::Keymap => "keymap.toml",
        }
    }

    /// The word in IDs: "<author>.look.<name>", "<author>.keymap.<name>"; a module's is its platform
    fn word(self) -> &'static str {
        match self {
            PartKind::Look => "look",
            PartKind::Module => "",
            PartKind::Keymap => "keymap",
        }
    }

    /// The ID of a part: "<author>.look.<name>", "<author>.keymap.<name>", "<author>.<platform>.<name>"
    pub fn id(self, author: &str, platform: Option<GuestKind>, name: &str) -> String {
        match (self, platform) {
            (PartKind::Module, Some(p)) => format!("{author}.{}.{name}", p.as_str()),
            _ => format!("{author}.{}.{name}", self.word()),
        }
    }

    /// (author, platform for a module, name) of an ID of this kind
    pub fn parse_id(self, id: &str) -> Option<(String, Option<GuestKind>, String)> {
        let p: Vec<&str> = id.split('.').collect();
        if p.len() != 3 || !RecipeRef::valid_name(p[0]) || !RecipeRef::valid_name(p[2]) {
            return None;
        }
        let platform = match self {
            PartKind::Module => Some(GuestKind::parse(p[1])?),
            _ if p[1] == self.word() => None,
            _ => return None,
        };
        Some((p[0].to_string(), platform, p[2].to_string()))
    }

    /// The ID of "<author>/<name>" (a module: on `platform`), or of an ID itself
    pub fn id_of(self, reference: &str, platform: Option<GuestKind>) -> Option<String> {
        if self.parse_id(reference).is_some() {
            return Some(reference.to_string());
        }
        let (author, name) = reference.split_once('/')?;
        if !RecipeRef::valid_name(author) || !RecipeRef::valid_name(name) {
            return None;
        }
        match self {
            PartKind::Module => Some(self.id(author, Some(platform?), name)),
            _ => Some(self.id(author, None, name)),
        }
    }

    /// "<author>/<name>" of an ID – how recipes and people name a part
    pub fn reference(self, id: &str) -> String {
        match self.parse_id(id) {
            Some((author, _, name)) => format!("{author}/{name}"),
            None => id.to_string(),
        }
    }

    /// Where a part lives in a catalog or a local folder: "looks/<author>/<name>", "modules/<author>/<platform>/<name>"
    pub fn catalog_path(self, id: &str) -> Option<String> {
        let (author, platform, name) = self.parse_id(id)?;
        Some(match platform {
            Some(p) => format!("{}/{author}/{}/{name}", self.dir(), p.as_str()),
            None => format!("{}/{author}/{name}", self.dir()),
        })
    }

    /// The files a part may have (tools/catalog.py checks the same): a look its look.toml and a preview, key bindings
    /// their keymap.toml, a module anything inside its folder
    pub fn allowed(self, rel: &str) -> bool {
        match self {
            PartKind::Look => rel == "look.toml" || rel == "preview.png",
            PartKind::Keymap => rel == "keymap.toml",
            PartKind::Module => !rel.starts_with('/') && rel.split('/').all(|p| !p.is_empty() && p != "." && p != ".."),
        }
    }
}

/// A title or description of a part: one line, without control characters or characters that reorder or break text
/// (they are written into comments of the guest's configuration – a part is data, never code; the image flake's
/// nix/lib/validate.nix refuses the same)
pub fn plain_text(text: &str) -> bool {
    !text.chars().any(|c| {
        c.is_control() || matches!(c, '\u{2028}' | '\u{2029}' | '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}')
    })
}

/// A colour as a look writes it: "#RRGGBB"
pub fn hex_color(text: &str) -> bool {
    text.len() == 7 && text.starts_with('#') && text[1..].chars().all(|c| c.is_ascii_hexdigit())
}

/// One part as the catalog describes it – what installing needs
#[derive(Debug, Clone)]
pub struct CatalogPart<'a> {
    pub id: &'a str,
    pub path: &'a str,
    /// The author's version ("1.2.0")
    pub version: &'a str,
    /// The files' content hash – changes with any file
    pub hash: &'a str,
    pub files: &'a [CatalogFile],
    /// The author's signature, kept beside the installed folder (plan B211)
    pub signature: Option<&'a str>,
}

/// An installed part in `<data>/<kind>/.installed.json`
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InstalledPart {
    /// `RecipeSource::id` it came from
    pub source: String,
    /// The author's version
    pub version: String,
    /// The catalog's content hash it was installed at (an update has another)
    pub hash: String,
    #[serde(with = "crate::time::iso8601")]
    pub installed: Date,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_references_and_paths() {
        let m = PartKind::Module;
        assert_eq!(m.id_of("omaflake/neovim", Some(GuestKind::Nixos)).as_deref(), Some("omaflake.nixos.neovim"));
        assert_eq!(m.id_of("omaflake.macos.shell", None).as_deref(), Some("omaflake.macos.shell"));
        assert!(m.id_of("omaflake/neovim", None).is_none(), "a module needs its platform");
        assert_eq!(m.reference("omaflake.nixos.neovim"), "omaflake/neovim");
        assert_eq!(m.catalog_path("omaflake.nixos.neovim").as_deref(), Some("modules/omaflake/nixos/neovim"));
        assert!(m.parse_id("omaflake.look.x").is_none());
        let l = PartKind::Look;
        assert_eq!(l.id_of("omaflake/catppuccin", None).as_deref(), Some("omaflake.look.catppuccin"));
        assert!(l.id_of("catppuccin", None).is_none() && l.id_of("../x", None).is_none());
        assert!(l.parse_id("omaflake.nixos.x").is_none());
        assert_eq!(
            PartKind::Keymap.catalog_path("omaflake.keymap.default").as_deref(),
            Some("keymaps/omaflake/default")
        );
        assert!(
            PartKind::Module.allowed("sub/x.nix")
                && !PartKind::Module.allowed("../x")
                && !PartKind::Look.allowed("x.sh")
        );
    }
}
