// SPDX-License-Identifier: AGPL-3.0-or-later
//! Key binding sets (plan B141, B142): data (`keymap.toml`, schema keymap/v2) that gives keys to the actions modules
//! offer – `[keys."<author>/<name>"]` tables of action → key, keys, or `{ key, after }` (plan B147). A module works
//! without any set (its module.toml has a default key for each action); a recipe names sets in order and a later one wins
//! for the same action. Finding and installing them is `omaflake_vm::keymaps`.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::catalog::CatalogFile;
use crate::error::Result;
use crate::file_format::FileFormat;
use crate::parts::{CatalogPart, PartKind};
use crate::vm_err;

/// What a set gives an action (keymap/v2, plan B147): a key ("Ctrl+g"), several keys, or a table with `key` and/or
/// `after` (the mode the program is in afterwards)
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(from = "EntryForm", into = "EntryForm")]
pub struct KeyEntry {
    /// Empty: the module's key stays
    pub key: Vec<String>,
    pub after: Option<String>,
}

#[derive(Serialize, Deserialize)]
#[serde(untagged)]
enum EntryForm {
    One(String),
    Many(Vec<String>),
    Table(EntryTable),
}

/// A set gives an action a key and/or the mode after it – nothing else: what an action does is its module's (a set
/// is data; a field like `does` is refused, not ignored, so it never reaches the image build)
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct EntryTable {
    #[serde(default, with = "crate::modules::one_or_many", skip_serializing_if = "Vec::is_empty")]
    key: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    after: Option<String>,
}

impl From<EntryForm> for KeyEntry {
    fn from(f: EntryForm) -> Self {
        match f {
            EntryForm::One(k) => KeyEntry { key: vec![k], after: None },
            EntryForm::Many(key) => KeyEntry { key, after: None },
            EntryForm::Table(EntryTable { key, after }) => KeyEntry { key, after },
        }
    }
}

impl From<KeyEntry> for EntryForm {
    fn from(e: KeyEntry) -> Self {
        match (e.key.len(), e.after) {
            (1, None) => EntryForm::One(e.key.into_iter().next().unwrap_or_default()),
            (_, None) if !e.key.is_empty() => EntryForm::Many(e.key),
            (_, after) => EntryForm::Table(EntryTable { key: e.key, after }),
        }
    }
}

impl KeyEntry {
    pub fn key(k: &str) -> Self {
        KeyEntry { key: vec![k.to_string()], after: None }
    }

    /// For people: "Ctrl+g", "h / Left", "Ctrl+g, then Pane"
    pub fn describe(&self) -> String {
        let keys = self.key.join(" / ");
        match &self.after {
            Some(a) if keys.is_empty() => format!("then {a}"),
            Some(a) => format!("{keys}, then {a}"),
            None => keys,
        }
    }
}

/// module "<author>/<name>" → action → what the set gives it
pub type Keys = BTreeMap<String, BTreeMap<String, KeyEntry>>;

/// One key binding set in catalog.json (catalog v4)
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CatalogKeymap {
    /// "<author>.keymap.<name>"
    pub id: String,
    pub author: String,
    pub name: String,
    pub path: String,
    pub version: String,
    pub title: String,
    pub description: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub descriptions: Option<BTreeMap<String, String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub license: Option<String>,
    #[serde(default)]
    pub keys: Keys,
    pub hash: String,
    pub files: Vec<CatalogFile>,
    /// The author's signature (catalog v6, plan B211): an SSH signature of `signing::message`
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub signature: Option<String>,
}

impl CatalogKeymap {
    pub fn part(&self) -> CatalogPart<'_> {
        CatalogPart {
            id: &self.id,
            path: &self.path,
            version: &self.version,
            hash: &self.hash,
            files: &self.files,
            signature: self.signature.as_deref(),
        }
    }

    pub fn description_in(&self, language: Option<&str>) -> &str {
        language.and_then(|l| self.descriptions.as_ref()?.get(l)).map(String::as_str).unwrap_or(&self.description)
    }
}

/// A key binding set omaflake can use
#[derive(Debug, Clone, PartialEq)]
pub struct Keymap {
    /// "<author>.keymap.<name>"
    pub id: String,
    pub author: String,
    pub name: String,
    pub version: String,
    pub title: String,
    pub description: String,
    pub descriptions: BTreeMap<String, String>,
    pub keys: Keys,
    pub source: String,
    pub hash: Option<String>,
    pub folder: PathBuf,
}

impl Keymap {
    /// keymap.toml's version this omaflake reads
    pub const VERSION: usize = 2;

    /// keymap.toml of `folder` as read, checked
    pub fn parse(id: &str, text: &str, folder: &Path, source: String, hash: Option<String>) -> Result<Keymap> {
        let file = folder.join("keymap.toml");
        let k: KeymapToml =
            toml::from_str(text).map_err(|e| vm_err!("{}: not key bindings ({})", file.display(), e.message()))?;
        match FileFormat::parse(&k.schema) {
            Some((t, v)) if t == "keymap" => {
                FileFormat::check(v, Self::VERSION, Self::VERSION, "keymap.toml")?;
            }
            _ => return Err(vm_err!("{}: not key bindings (\"$schema\" = \"{}\")", file.display(), k.schema)),
        }
        let Some((author, _, name)) = PartKind::Keymap.parse_id(id) else {
            return Err(vm_err!("Not key bindings: {id}"));
        };
        // Data only, checked before anything is built from it (the image flake checks it once more): texts are one
        // line, keys are keys
        if !crate::parts::plain_text(&k.title) || !crate::parts::plain_text(&k.description) {
            return Err(vm_err!("{}: title and description are one line of text", file.display()));
        }
        for (module, actions) in &k.keys {
            for (action, entry) in actions {
                if let Some(key) = entry.key.iter().find(|key| crate::composition::parse_key(key).is_none()) {
                    return Err(vm_err!(
                        "{}: {module} {action} – \"{}\" is not a key",
                        file.display(),
                        key.escape_debug()
                    ));
                }
            }
        }
        Ok(Keymap {
            id: id.to_string(),
            author,
            title: if k.title.is_empty() { name.clone() } else { k.title },
            name,
            version: k.version,
            description: k.description,
            descriptions: k
                .rest
                .iter()
                .filter_map(|(key, v)| Some((key.strip_prefix("description_")?.to_string(), v.as_str()?.to_string())))
                .collect(),
            keys: k.keys,
            source,
            hash,
            folder: folder.to_path_buf(),
        })
    }

    /// "<author>/<name>"
    pub fn reference(&self) -> String {
        format!("{}/{}", self.author, self.name)
    }

    pub fn description_in(&self, language: Option<&str>) -> &str {
        language.and_then(|l| self.descriptions.get(l)).map(String::as_str).unwrap_or(&self.description)
    }
}

#[derive(Debug, Deserialize)]
struct KeymapToml {
    #[serde(rename = "$schema", default)]
    schema: String,
    #[serde(default)]
    version: String,
    #[serde(default)]
    title: String,
    #[serde(default)]
    description: String,
    #[serde(default)]
    keys: Keys,
    #[serde(flatten)]
    rest: BTreeMap<String, Value>,
}
