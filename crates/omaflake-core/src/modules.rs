// SPDX-License-Identifier: AGPL-3.0-or-later
//! Modules (plan B141, B142): what is in a recipe – a desktop, a terminal, an editor, LaTeX … – as Nix (`default.nix`)
//! with a description (`module.toml`, schema module/v2): its version, the capabilities it provides and needs, the
//! modules it enhances, and the actions people can bind keys to, each with a default key. Finding and installing them
//! is `omaflake_vm::modules`.
//!
//! Capabilities are a short, fixed list in each catalog (`capabilities.toml`): what "needs a pdf-viewer" means, and
//! which are exclusive (two providers in one recipe are incompatible).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::catalog::CatalogFile;
use crate::error::Result;
use crate::file_format::FileFormat;
use crate::models::{GuestKind, ModuleMode};
use crate::parts::{CatalogPart, PartKind};
use crate::vm_err;

/// One key or mode, or several: module.toml and keymap.toml write a single one as a string, several as a list
pub mod one_or_many {
    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Form {
        One(String),
        Many(Vec<String>),
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<String>, D::Error> {
        Ok(match Form::deserialize(d)? {
            Form::One(s) => vec![s],
            Form::Many(v) => v,
        })
    }

    pub fn serialize<S: Serializer>(v: &[String], s: S) -> Result<S::Ok, S::Error> {
        match v {
            [one] => one.serialize(s),
            _ => v.serialize(s),
        }
    }
}

/// An action a module offers for key bindings (module.toml `[actions.<name>]`, module/v2: plan B147)
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct ModuleAction {
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title_de: Option<String>,
    /// The default keys ("Super+Return", "Space f f"; several: each does it)
    #[serde(with = "one_or_many")]
    pub key: Vec<String>,
    /// Only in these modes of the module (Zellij's "pane"); none: whenever its program has the keys
    #[serde(default, with = "one_or_many", skip_serializing_if = "Vec::is_empty")]
    pub mode: Vec<String>,
    /// The mode the program is in afterwards; None: it stays
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub after: Option<String>,
    /// What it does in the program's own words (Zellij's `NewPane "Down"`, a Hyprland dispatcher)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub does: Option<String>,
    /// The program's own key, shown for reference – key binding sets do not change it
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub own: bool,
    /// Works everywhere on the desktop (a launcher)
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub desktop: bool,
    /// Bound inside another module's program ("omaflake/neovim")
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context: Option<String>,
}

impl ModuleAction {
    /// The title in `language` when the module has it
    pub fn title_in(&self, language: Option<&str>) -> &str {
        match (language, &self.title_de) {
            (Some("de"), Some(t)) => t,
            _ => &self.title,
        }
    }
}

/// One module in catalog.json (catalog v4)
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CatalogModule {
    /// "<author>.<platform>.<name>"
    pub id: String,
    pub author: String,
    pub platform: GuestKind,
    pub name: String,
    pub path: String,
    pub version: String,
    pub title: String,
    pub description: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub descriptions: Option<BTreeMap<String, String>>,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub license: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub homepage: Option<String>,
    #[serde(default)]
    pub provides: Vec<String>,
    #[serde(default)]
    pub needs: Vec<String>,
    #[serde(default)]
    pub enhances: Vec<String>,
    #[serde(default)]
    pub unfree: bool,
    pub hash: String,
    pub files: Vec<CatalogFile>,
    /// The author's signature (catalog v6, plan B211): an SSH signature of `signing::message`
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub signature: Option<String>,
}

impl CatalogModule {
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

    /// "<author>/<name>"
    pub fn reference(&self) -> String {
        format!("{}/{}", self.author, self.name)
    }
}

/// A module omaflake can use: installed, or in a local folder source
#[derive(Debug, Clone, PartialEq)]
pub struct Module {
    /// "<author>.<platform>.<name>"
    pub id: String,
    pub author: String,
    pub platform: GuestKind,
    pub name: String,
    pub version: String,
    pub title: String,
    pub description: String,
    pub descriptions: BTreeMap<String, String>,
    pub tags: Vec<String>,
    pub provides: Vec<String>,
    pub needs: Vec<String>,
    /// "<author>/<name>" of modules it adds to when they are in the recipe too
    pub enhances: Vec<String>,
    /// Capabilities whose programs it runs inside (for key overlaps)
    pub runs_in: Vec<String>,
    /// All its keys work on the whole desktop
    pub desktop: bool,
    /// An editor's keys: the key rule does not apply
    pub own_keys: bool,
    /// Not free software
    pub unfree: bool,
    /// Files it needs to be built, which nobody may pass on (module/v3's `[[files]]`, plan B198; module/v4: its
    /// fields of type "file" for the build)
    pub files: Vec<crate::needed_files::NeededFile>,
    /// What it asks for, at the build or for a VM (module/v4 `[[fields]]`, plan B206; v3's `[[files]]` as file fields
    /// of the build)
    pub fields: Vec<crate::module_fields::ModuleField>,
    /// The command in the guest that takes a VM's values (module/v4, plan B206)
    pub setup: Option<crate::module_fields::ModuleSetup>,
    pub actions: BTreeMap<String, ModuleAction>,
    pub modes: BTreeMap<String, ModuleMode>,
    /// `RecipeSource::id` it came from
    pub source: String,
    /// The catalog's content hash it was installed at; None for a local folder's
    pub hash: Option<String>,
    pub folder: PathBuf,
}

impl Module {
    /// module.toml's version this omaflake reads (`"$schema" = "https://omaflake.dev/schema/module/v3.json"`; v2:
    /// modes, several keys and modes, `after`, `does`, `own`, `title_de` – plan B147; v3: `[[files]]`, plan B198;
    /// v4: `[[fields]]` and `[setup]`, plan B206; v5: the field type `github-runners`, plan B212)
    pub const VERSION: usize = 5;

    /// The oldest module.toml it reads: v2 has everything but `files`
    pub const MINIMUM: usize = 2;

    /// module.toml of `folder` as read, checked – `default_nix`: the folder has one
    pub fn parse(
        id: &str,
        text: &str,
        folder: &Path,
        default_nix: bool,
        source: String,
        hash: Option<String>,
    ) -> Result<Module> {
        let file = folder.join("module.toml");
        let m: ModuleToml =
            toml::from_str(text).map_err(|e| vm_err!("{}: not a module ({})", file.display(), e.message()))?;
        let version = match FileFormat::parse(&m.schema) {
            Some((t, v)) if t == "module" => {
                FileFormat::check(v, Self::MINIMUM, Self::VERSION, "module.toml")?;
                v
            }
            _ => return Err(vm_err!("{}: not a module (\"$schema\" = \"{}\")", file.display(), m.schema)),
        };
        // v3's [[files]] are v4's file fields of the build; v4 knows only [[fields]]
        if version >= 4 && !m.files.is_empty() {
            return Err(vm_err!(
                "{}: module/v4 names files as [[fields]] (type = \"file\", when = \"build\")",
                file.display()
            ));
        }
        if version < 4 && (!m.fields.is_empty() || m.setup.is_some()) {
            return Err(vm_err!("{}: [[fields]] and [setup] need module/v4", file.display()));
        }
        if version < 5 && m.fields.iter().any(|f| f.kind == crate::types::FieldType::GithubRunners) {
            return Err(vm_err!("{}: type = \"github-runners\" needs module/v5", file.display()));
        }
        if !default_nix {
            return Err(vm_err!("{}: a module needs default.nix", folder.display()));
        }
        if let Some(problem) = m.files.iter().find_map(crate::needed_files::NeededFile::problem) {
            return Err(vm_err!("{}: {}", file.display(), problem));
        }
        if let Some(problem) = crate::module_fields::problem(&m.fields, m.setup.as_ref()) {
            return Err(vm_err!("{}: {}", file.display(), problem));
        }
        let mut files = m.files.clone();
        files.extend(m.fields.iter().filter_map(crate::module_fields::ModuleField::needed_file));
        let fields: Vec<_> = if version < 4 {
            m.files.iter().map(crate::module_fields::ModuleField::of_file).collect()
        } else {
            m.fields
        };
        let Some((author, Some(platform), name)) = PartKind::Module.parse_id(id) else {
            return Err(vm_err!("Not a module: {id}"));
        };
        Ok(Module {
            id: id.to_string(),
            author,
            platform,
            title: if m.title.is_empty() { name.clone() } else { m.title },
            name,
            version: m.version,
            description: m.description,
            descriptions: m
                .rest
                .iter()
                .filter_map(|(k, v)| Some((k.strip_prefix("description_")?.to_string(), v.as_str()?.to_string())))
                .collect(),
            tags: m.tags,
            provides: m.provides,
            needs: m.needs,
            enhances: m.enhances,
            runs_in: m.runs_in,
            desktop: m.desktop,
            own_keys: m.own_keys,
            unfree: m.unfree,
            files,
            fields,
            setup: m.setup,
            actions: m.actions,
            modes: m.modes,
            source,
            hash,
            folder: folder.to_path_buf(),
        })
    }

    /// "<author>/<name>" – how recipes name it
    pub fn reference(&self) -> String {
        format!("{}/{}", self.author, self.name)
    }

    pub fn description_in(&self, language: Option<&str>) -> &str {
        language.and_then(|l| self.descriptions.get(l)).map(String::as_str).unwrap_or(&self.description)
    }
}

/// module.toml as read
#[derive(Debug, Deserialize)]
struct ModuleToml {
    #[serde(rename = "$schema", default)]
    schema: String,
    #[serde(default)]
    version: String,
    #[serde(default)]
    title: String,
    #[serde(default)]
    description: String,
    #[serde(default)]
    tags: Vec<String>,
    #[serde(default)]
    provides: Vec<String>,
    #[serde(default)]
    needs: Vec<String>,
    #[serde(default)]
    enhances: Vec<String>,
    #[serde(default)]
    runs_in: Vec<String>,
    #[serde(default)]
    desktop: bool,
    #[serde(default)]
    own_keys: bool,
    #[serde(default)]
    unfree: bool,
    #[serde(default)]
    actions: BTreeMap<String, ModuleAction>,
    #[serde(default)]
    modes: BTreeMap<String, ModuleMode>,
    /// module/v3 (plan B198): files it needs to be built
    #[serde(default)]
    files: Vec<crate::needed_files::NeededFile>,
    /// module/v4 (plan B206): what it asks for, and the command that takes a VM's values
    #[serde(default)]
    fields: Vec<crate::module_fields::ModuleField>,
    #[serde(default)]
    setup: Option<crate::module_fields::ModuleSetup>,
    #[serde(flatten)]
    rest: BTreeMap<String, Value>,
}

/// One capability (capabilities.toml)
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Capability {
    #[serde(default)]
    pub exclusive: bool,
    #[serde(default)]
    pub description: String,
}
