// SPDX-License-Identifier: AGPL-3.0-or-later
//! A source's catalog.json: its recipes, modules, key binding sets and looks with their files' hashes. Fetching one and
//! installing from it is `omaflake_vm::recipe_sources`.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::composition::PartRef;
use crate::error::Result;
use crate::file_format::FileFormat;
use crate::models::GuestKind;
use crate::platform::Platform;
use crate::vm_err;

/// catalog.json's `source`
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CatalogSource {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub homepage: Option<String>,
}

/// One file of a recipe in catalog.json
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CatalogFile {
    pub path: String,
    pub size: u64,
    pub sha256: String,
}

/// One recipe in catalog.json (Swift `RecipeCatalog.Recipe`)
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CatalogRecipe {
    pub id: String,
    pub author: String,
    pub kind: GuestKind,
    pub name: String,
    pub path: String,
    pub description: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub descriptions: Option<BTreeMap<String, String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tags: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub license: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lab: Option<bool>,
    /// What it can be built for (`Platform`)
    pub systems: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub homepage: Option<String>,
    /// What is in it (catalog v4, recipe v2): modules, the suggested look, key binding sets
    #[serde(default)]
    pub modules: Vec<PartRef>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub look: Option<PartRef>,
    #[serde(default)]
    pub keymaps: Vec<PartRef>,
    #[serde(default)]
    pub requirements: crate::models::Requirements,
    /// How a VM from it runs (display, network, share, ephemeral, devices)
    #[serde(default)]
    pub vm: BTreeMap<String, Value>,
    #[serde(default)]
    pub locales: crate::models::LocaleRules,
    pub version: String,
    pub files: Vec<CatalogFile>,
    /// The author's signature (catalog v6, plan B211): an SSH signature of `signing::message` (the version is the
    /// content hash)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub signature: Option<String>,
}

impl CatalogRecipe {
    pub fn description_in(&self, language: Option<&str>) -> &str {
        language.and_then(|l| self.descriptions.as_ref()?.get(l)).map(String::as_str).unwrap_or(&self.description)
    }

    /// It can be built and run on this host
    pub fn runs_here(&self) -> bool {
        Platform::host_system(self.kind).map(|s| self.systems.iter().any(|x| x == s)).unwrap_or(false)
    }

    /// The recipe's content hash from the catalog's file list – the same as `omaflake_vm::recipe_sources::RecipeLibrary::content_hash` of its
    /// folder, so whether a recipe is here already is known before it is downloaded (plan B110): SHA-256 over the
    /// files sorted by path, each as `path` + NUL + its SHA-256 bytes
    pub fn content_hash(&self) -> String {
        let mut files: Vec<&CatalogFile> = self.files.iter().collect();
        files.sort_by(|a, b| a.path.cmp(&b.path));
        let mut hasher = Sha256::new();
        for f in files {
            hasher.update(f.path.as_bytes());
            hasher.update([0u8]);
            hasher.update(Self::bytes(&f.sha256.to_lowercase()));
        }
        crate::encoding::hex(hasher.finalize())
    }

    /// The catalog's version of the recipe as tools/catalog.py computes it from the file list (`content_hash` there:
    /// SHA-256 over `<path>` NUL `<file's SHA-256, hex>` LF, sorted by path component) – what an author signs (plan
    /// B211). Not the content hash omaflake names recipes by (`content_hash`).
    pub fn catalog_hash(&self) -> String {
        let mut files: Vec<&CatalogFile> = self.files.iter().collect();
        files.sort_by(|a, b| a.path.split('/').cmp(b.path.split('/')));
        let text: String = files.iter().map(|f| format!("{}\0{}\n", f.path, f.sha256.to_lowercase())).collect();
        crate::encoding::hex(Sha256::digest(text.as_bytes()))
    }

    /// Hex → bytes, pair by pair (Swift `bytes(hex:)`): a pair that is not hex is skipped, a single last digit ignored
    fn bytes(hex: &str) -> Vec<u8> {
        let chars: Vec<char> = hex.chars().collect();
        let mut out = Vec::with_capacity(chars.len() / 2);
        for pair in chars.as_chunks::<2>().0 {
            let s: String = pair.iter().collect();
            // Swift's UInt8(_:radix:) also takes a sign: "+f" is 15, "-0" is 0
            let value = if s == "-0" { Some(0) } else { u8::from_str_radix(&s, 16).ok() };
            if let Some(b) = value {
                out.push(b);
            }
        }
        out
    }
}

/// catalog.json, version 3 (omaflake/catalog, tools/catalog.py). Everything in it comes from the source – untrusted:
/// paths and names are checked before anything is written.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecipeCatalog {
    pub source: CatalogSource,
    pub recipes: Vec<CatalogRecipe>,
    /// Modules, key binding sets (catalog v4, plan B142) and looks (B140)
    #[serde(default)]
    pub modules: Vec<crate::modules::CatalogModule>,
    #[serde(default)]
    pub keymaps: Vec<crate::keymaps::CatalogKeymap>,
    #[serde(default)]
    pub looks: Vec<crate::looks::CatalogLook>,
    /// The capabilities modules provide and need (capabilities.toml)
    #[serde(default)]
    pub capabilities: BTreeMap<String, crate::modules::Capability>,
}

impl RecipeCatalog {
    /// The catalog's version this omaflake reads – `$schema` https://omaflake.dev/schema/catalog/v5.json (recipes v2
    /// with modules, key binding sets and looks, plan B142; v5: modules v2 with modes, key binding sets v2, plan
    /// B147). Older catalogs are not read (no compatibility before 1.0, plan B141). A catalog comes from its source and
    /// is only read, never rewritten.
    /// v6: an optional author's `signature` per entry (plan B211) – v5 stays readable (the catalog writes v5 until
    /// an omaflake that reads v6 is released).
    pub const VERSION: usize = 6;
    pub const MINIMUM: usize = 5;

    /// Reads catalog.json: its version from `$schema` (type must be "catalog"), checked with
    /// `FileFormat::check(…, file: "catalog.json")`. Errors read "Not a recipe catalog (catalog.json): …".
    pub fn decode(data: &[u8]) -> Result<RecipeCatalog> {
        let Ok(Value::Object(object)) = serde_json::from_slice::<Value>(data) else {
            return Err(vm_err!("Not a recipe catalog (catalog.json): not JSON"));
        };
        let found = match object.get("$schema").and_then(Value::as_str) {
            Some(schema) => match FileFormat::parse(schema) {
                Some((t, v)) if t == "catalog" => v,
                _ => return Err(vm_err!("Not a recipe catalog (catalog.json): {schema}")),
            },
            None => object.get("schema").and_then(Value::as_u64).unwrap_or(0) as usize,
        };
        FileFormat::check(found, Self::MINIMUM, Self::VERSION, "catalog.json")?;
        serde_json::from_value::<RecipeCatalog>(Value::Object(object))
            .map_err(|e| vm_err!("Not a recipe catalog (catalog.json): {e}"))
    }

    /// A catalog with nothing in it (tests, and what a source without one shows)
    pub fn empty(name: &str) -> RecipeCatalog {
        RecipeCatalog {
            source: CatalogSource { name: name.to_string(), description: None, homepage: None },
            recipes: vec![],
            modules: vec![],
            keymaps: vec![],
            looks: vec![],
            capabilities: BTreeMap::new(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codes;

    #[test]
    fn hex_bytes_as_swift_reads_them() {
        assert_eq!(CatalogRecipe::bytes("00ff10"), vec![0, 255, 16]);
        assert_eq!(CatalogRecipe::bytes("0zff1"), vec![255]); // "0z" skipped, a single last digit ignored
        assert_eq!(CatalogRecipe::bytes("+f-0"), vec![15, 0]);
    }

    #[test]
    fn catalog_versions() {
        let v5 = br#"{"$schema":"https://omaflake.dev/schema/catalog/v5.json","source":{"name":"x"},"recipes":[],
            "modules":[{"id":"a.nixos.m","author":"a","platform":"nixos","name":"m","path":"modules/a/nixos/m","version":"1.0.0",
            "title":"M","description":"d","provides":["editor"],"hash":"h","files":[]}],
            "keymaps":[{"id":"a.keymap.k","author":"a","name":"k","path":"keymaps/a/k","version":"1.0.0","title":"K",
            "description":"d","keys":{"a/m":{"one":"Ctrl+g","two":["h","Left"],"three":{"after":"pane"}}},"hash":"h","files":[]}],
            "capabilities":{"editor":{"exclusive":false,"description":"e"}}}"#;
        let c = RecipeCatalog::decode(v5).unwrap();
        assert_eq!((c.modules[0].reference().as_str(), c.capabilities.len()), ("a/m", 1));
        let keys = &c.keymaps[0].keys["a/m"];
        assert_eq!((keys["one"].describe(), keys["two"].describe()), ("Ctrl+g".to_string(), "h / Left".to_string()));
        assert_eq!((keys["three"].key.len(), keys["three"].after.as_deref()), (0, Some("pane")));
        // older catalogs are not read (no compatibility before 1.0, plan B141); newer ones neither
        for old in [
            &br#"{"schema":1,"source":{"name":"old"},"recipes":[]}"#[..],
            br#"{"$schema":"https://omaflake.dev/schema/catalog/v3.json","source":{"name":"x"},"recipes":[]}"#,
            br#"{"$schema":"https://omaflake.dev/schema/catalog/v4.json","source":{"name":"x"},"recipes":[]}"#,
        ] {
            assert_eq!(RecipeCatalog::decode(old).unwrap_err().code(), Some(codes::UNREADABLE_FILE));
        }
        // v6: a signature per entry (plan B211)
        let v6 = br#"{"$schema":"https://omaflake.dev/schema/catalog/v6.json","source":{"name":"x"},"recipes":[],
            "looks":[{"id":"a.look.l","author":"a","name":"l","path":"looks/a/l","version":"1.0.0","title":"L",
            "description":"d","plain":false,"hash":"h","files":[],"signature":"-----BEGIN SSH SIGNATURE-----"}]}"#;
        let c = RecipeCatalog::decode(v6).unwrap();
        assert_eq!(c.looks[0].signature.as_deref(), Some("-----BEGIN SSH SIGNATURE-----"));
        let v7 = br#"{"$schema":"https://omaflake.dev/schema/catalog/v7.json","source":{"name":"x"},"recipes":[]}"#;
        assert_eq!(RecipeCatalog::decode(v7).unwrap_err().code(), Some(codes::NEWER_FILE));
        let foreign = br#"{"$schema":"https://omaflake.dev/schema/image/v1.json","source":{"name":"x"},"recipes":[]}"#;
        assert!(
            RecipeCatalog::decode(foreign).unwrap_err().message().starts_with("Not a recipe catalog (catalog.json): ")
        );
        assert_eq!(RecipeCatalog::decode(b"[").unwrap_err().message(), "Not a recipe catalog (catalog.json): not JSON");
    }
}
