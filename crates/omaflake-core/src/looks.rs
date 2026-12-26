// SPDX-License-Identifier: AGPL-3.0-or-later
//! Looks (plan B140, B141): how a guest looks – colours and a few choices, as data (`look.toml`, schema look/v1).
//! Finding and installing them, and the default one, is `omaflake_vm::looks`.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::catalog::CatalogFile;
use crate::error::Result;
use crate::file_format::FileFormat;
use crate::models::Swatches;
use crate::parts::CatalogPart;
use crate::vm_err;

/// One look in catalog.json (catalog v4)
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CatalogLook {
    /// "<author>.look.<name>"
    pub id: String,
    pub author: String,
    pub name: String,
    pub path: String,
    pub title: String,
    pub description: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub descriptions: Option<BTreeMap<String, String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tags: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub license: Option<String>,
    /// "dark" | "light"; None for a plain look
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub appearance: Option<String>,
    #[serde(default)]
    pub plain: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub homepage: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub swatches: Option<Swatches>,
    /// The author's version ("1.0.0")
    pub version: String,
    /// The files' content hash: an installed look with another has an update
    pub hash: String,
    pub files: Vec<CatalogFile>,
    /// The author's signature (catalog v6, plan B211): an SSH signature of `signing::message`
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub signature: Option<String>,
}

impl CatalogLook {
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

/// A look omaflake can use: installed, or in a local folder source
#[derive(Debug, Clone, PartialEq)]
pub struct Look {
    /// "<author>.look.<name>"
    pub id: String,
    pub author: String,
    pub name: String,
    pub title: String,
    pub description: String,
    pub descriptions: BTreeMap<String, String>,
    pub tags: Vec<String>,
    pub appearance: Option<String>,
    pub plain: bool,
    pub swatches: Option<Swatches>,
    pub homepage: Option<String>,
    /// `RecipeSource::id` it came from (a local folder's id for its live looks)
    pub source: String,
    /// The author's version (look.toml's `version`)
    pub version: String,
    /// The catalog's content hash it was installed at; None for a local folder's look
    pub hash: Option<String>,
    pub folder: PathBuf,
    /// look.toml as data – what the image flake gets
    pub data: Value,
}

impl Look {
    /// look.toml's version this omaflake reads (`"$schema" = "https://omaflake.dev/schema/look/v1.json"`)
    pub const VERSION: usize = 1;

    /// look.toml of `folder` as read, checked
    pub fn parse(id: &str, text: &str, folder: &Path, source: String, hash: Option<String>) -> Result<Look> {
        let file = folder.join("look.toml");
        let table: toml::Table =
            toml::from_str(text).map_err(|e| vm_err!("{}: not a look ({})", file.display(), e.message()))?;
        let data = serde_json::to_value(&table)?;
        let schema = data.get("$schema").and_then(Value::as_str).unwrap_or_default();
        match FileFormat::parse(schema) {
            Some((t, v)) if t == "look" => FileFormat::check(v, Self::VERSION, Self::VERSION, "look.toml")?,
            _ => return Err(vm_err!("{}: not a look (\"$schema\" = \"{schema}\")", file.display())),
        };
        let plain = data.get("plain").and_then(Value::as_bool).unwrap_or(false);
        if !plain
            && !(data.get("colors").is_some_and(Value::is_object) && data.get("terminal").is_some_and(Value::is_object))
        {
            return Err(vm_err!("{}: a look needs [colors] and [terminal]", file.display()));
        }
        // Data only, checked before anything is built from it (the image flake checks all of it once more, field by
        // field): texts are one line, colours are colours – nothing that could end a string or a comment in the
        // guest's configuration
        if let Some((key, _)) = table.iter().find(|(key, v)| {
            (key.as_str() == "title" || key.starts_with("description"))
                && !v.as_str().is_some_and(crate::parts::plain_text)
        }) {
            return Err(vm_err!("{}: {key} is one line of text", file.display()));
        }
        fn colours(value: &Value, out: &mut Vec<String>) {
            match value {
                Value::String(s) => out.push(s.clone()),
                Value::Array(a) => a.iter().for_each(|v| colours(v, out)),
                Value::Object(o) => o.values().for_each(|v| colours(v, out)),
                _ => {}
            }
        }
        let mut found = Vec::new();
        for section in ["colors", "terminal"] {
            if let Some(v) = data.get(section) {
                colours(v, &mut found);
            }
        }
        if let Some(bad) = found.iter().find(|c| !crate::parts::hex_color(c)) {
            return Err(vm_err!("{}: \"{}\" is not a colour (#RRGGBB)", file.display(), bad.escape_debug()));
        }
        let (author, name) = id.split_once(".look.").unwrap_or(("", id));
        let s = |k: &str| data.get(k).and_then(Value::as_str).map(str::to_string);
        let colors = data.get("colors");
        let color = |k: &str| colors.and_then(|c| c.get(k)).and_then(Value::as_str).unwrap_or_default().to_string();
        let terminal = |k: &str| -> Vec<String> {
            data.get("terminal")
                .and_then(|t| t.get(k))
                .and_then(Value::as_array)
                .map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect())
                .unwrap_or_default()
        };
        Ok(Look {
            id: id.to_string(),
            author: author.to_string(),
            name: name.to_string(),
            title: s("title").unwrap_or_else(|| name.to_string()),
            description: s("description").unwrap_or_default(),
            descriptions: data
                .as_object()
                .map(|o| {
                    o.iter()
                        .filter_map(|(k, v)| {
                            Some((k.strip_prefix("description_")?.to_string(), v.as_str()?.to_string()))
                        })
                        .collect()
                })
                .unwrap_or_default(),
            tags: data
                .get("tags")
                .and_then(Value::as_array)
                .map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect())
                .unwrap_or_default(),
            appearance: s("appearance"),
            plain,
            swatches: (!plain).then(|| Swatches {
                background: color("background"),
                surface: color("surface"),
                text: color("text"),
                accent: color("accent"),
                urgent: color("urgent"),
                terminal: [terminal("normal"), terminal("bright")].concat(),
            }),
            homepage: s("homepage"),
            source,
            version: s("version").unwrap_or_default(),
            hash,
            folder: folder.to_path_buf(),
            data,
        })
    }

    /// "<author>/<name>" – how people name it
    pub fn reference(&self) -> String {
        format!("{}/{}", self.author, self.name)
    }

    pub fn description_in(&self, language: Option<&str>) -> &str {
        language.and_then(|l| self.descriptions.get(l)).map(String::as_str).unwrap_or(&self.description)
    }
}
