// SPDX-License-Identifier: AGPL-3.0-or-later
//! Recipes by name: their runtime defaults, their IDs and the versions of a line, references to them. Ported from
//! Models.swift and RecipeSources.swift.

use std::collections::{BTreeMap, HashMap, HashSet};

use serde::{Deserialize, Serialize};

use crate::error::Result;
use crate::models::{DisplayMode, GuestKind, NetworkMode};
use crate::omaflake_id::{OmaflakeId, OmaflakeIdKind};
use crate::platform::Platform;
use crate::recipe_sources::RecipeSource;
use crate::vm_err;

/// Runtime defaults of a recipe (its recipe.toml), as `nix eval --json .#lib.recipeDefaults` gives them.
///
/// JSON keys: `memory_gb`, `disk_gb`, `description_de` (into `descriptions["de"]`); `kind` defaults to nixos;
/// `systems` is required (plan B114); `tags` is written only when not empty; optional fields are left out when None.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "RecipeDefaultsJson", into = "RecipeDefaultsJson")]
pub struct RecipeDefaults {
    /// "nixos" if missing
    pub kind: GuestKind,
    /// What it can be built for (`Platform`, plan B114), e.g. ["aarch64-linux", "x86_64-linux"]
    pub systems: Vec<String>,
    pub cpus: u32,
    pub memory_gb: u32,
    pub disk_gb: u32,
    pub network: NetworkMode,
    pub share: bool,
    pub ephemeral: bool,
    /// Login user inside the guest (for SSH); None = the user running omaflake on the Mac
    pub user: Option<String>,
    /// Name shown to the user ("minimal"); the dictionary key is the recipe ID "<author>.<kind>.<name>"
    pub name: Option<String>,
    /// Who publishes the recipe ("omaflake" for the presets, "local" for a developer's own)
    pub author: Option<String>,
    /// Sound from the VM to the Mac (default on)
    pub audio: Option<bool>,
    /// The Mac's microphone in the VM (default off – macOS asks for permission the first time)
    pub microphone: Option<bool>,
    /// Clipboard shared with the Mac (default on)
    pub clipboard: Option<bool>,
    /// The Mac's camera in the VM (default off; NixOS guests – only while an app in the VM uses it)
    pub camera: Option<bool>,
    /// The host's MIDI devices in the VM, both ways (default off; every guest kind – plan B161)
    pub midi: Option<bool>,
    /// What the recipe is for (shown behind an "i"); `description_de` etc. in the app's language when present
    pub description: Option<String>,
    /// Language → description (only "de" is read and written, from `description_de`)
    pub descriptions: BTreeMap<String, String>,
    /// A development recipe: shown only in developer mode
    pub lab: Option<bool>,
    /// How a plain "start" shows the VM: none (headless), window, gpu (window with 3D where QEMU can) – M5
    pub display: Option<DisplayMode>,
    /// Words to find the recipe by (e.g. "latex", "neovim"); lowercase, shown in the app's recipe row (plan B97)
    pub tags: Vec<String>,
    /// SPDX identifier and where to read more (omaflake/catalog, CONTRIBUTING.md) – shown in the recipe's details
    pub license: Option<String>,
    pub homepage: Option<String>,
}

/// The JSON form of `RecipeDefaults` (Swift's hand-written `init(from:)` / `encode(to:)`)
#[derive(Clone, Serialize, Deserialize)]
struct RecipeDefaultsJson {
    #[serde(default)]
    kind: Option<GuestKind>,
    systems: Vec<String>,
    cpus: u32,
    memory_gb: u32,
    disk_gb: u32,
    network: NetworkMode,
    share: bool,
    ephemeral: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    user: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    author: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    audio: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    microphone: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    clipboard: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    camera: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    midi: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    description: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    description_de: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    lab: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    display: Option<DisplayMode>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    tags: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    license: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    homepage: Option<String>,
}

impl From<RecipeDefaultsJson> for RecipeDefaults {
    fn from(j: RecipeDefaultsJson) -> Self {
        let mut descriptions = BTreeMap::new();
        if let Some(de) = j.description_de {
            descriptions.insert("de".to_string(), de);
        }
        RecipeDefaults {
            kind: j.kind.unwrap_or(GuestKind::Nixos),
            systems: j.systems,
            cpus: j.cpus,
            memory_gb: j.memory_gb,
            disk_gb: j.disk_gb,
            network: j.network,
            share: j.share,
            ephemeral: j.ephemeral,
            user: j.user,
            name: j.name,
            author: j.author,
            audio: j.audio,
            microphone: j.microphone,
            clipboard: j.clipboard,
            camera: j.camera,
            midi: j.midi,
            description: j.description,
            descriptions,
            lab: j.lab,
            display: j.display,
            tags: j.tags,
            license: j.license,
            homepage: j.homepage,
        }
    }
}

impl From<RecipeDefaults> for RecipeDefaultsJson {
    fn from(d: RecipeDefaults) -> Self {
        RecipeDefaultsJson {
            kind: Some(d.kind),
            systems: d.systems,
            cpus: d.cpus,
            memory_gb: d.memory_gb,
            disk_gb: d.disk_gb,
            network: d.network,
            share: d.share,
            ephemeral: d.ephemeral,
            user: d.user,
            name: d.name,
            author: d.author,
            audio: d.audio,
            microphone: d.microphone,
            clipboard: d.clipboard,
            camera: d.camera,
            midi: d.midi,
            description: d.description,
            description_de: d.descriptions.get("de").cloned(),
            lab: d.lab,
            display: d.display,
            tags: d.tags,
            license: d.license,
            homepage: d.homepage,
        }
    }
}

impl RecipeDefaults {
    /// Swift's memberwise `init`; `systems` None = what this host runs of `kind`
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        kind: GuestKind,
        systems: Option<Vec<String>>,
        cpus: u32,
        memory_gb: u32,
        disk_gb: u32,
        network: NetworkMode,
        share: bool,
        ephemeral: bool,
        user: Option<String>,
    ) -> Self {
        let systems =
            systems.unwrap_or_else(|| Platform::host_system(kind).map(|s| vec![s.to_string()]).unwrap_or_default());
        RecipeDefaults {
            kind,
            systems,
            cpus,
            memory_gb,
            disk_gb,
            network,
            share,
            ephemeral,
            user,
            name: None,
            author: None,
            audio: None,
            microphone: None,
            clipboard: None,
            camera: None,
            midi: None,
            description: None,
            descriptions: BTreeMap::new(),
            lab: None,
            display: None,
            tags: Vec::new(),
            license: None,
            homepage: None,
        }
    }

    pub fn is_lab(&self) -> bool {
        self.lab.unwrap_or(false)
    }

    /// It can be built and run on this host
    pub fn runs_here(&self) -> bool {
        Platform::host_system(self.kind).map(|s| self.systems.iter().any(|x| x == s)).unwrap_or(false)
    }

    /// The description in `language` ("de"), else the English one
    pub fn description_in(&self, language: Option<&str>) -> Option<&str> {
        language.and_then(|l| self.descriptions.get(l)).or(self.description.as_ref()).map(String::as_str)
    }
}

/// Recipe identity: <author>/<kind>/<name> – e.g. omaflake/nixos/minimal and omaflake/macos/minimal. As an ID (flake
/// outputs, images, instances, `current/` links) it is "<author>.<kind>.<name>"; users see and type the name, or as much
/// of <author>/<kind>/<name> as makes it unique.
/// A recipe's ID (plan B110), the file form of its omaflake ID (`OmaflakeId`): "<author>.<kind>.<name>@<words>" – the
/// base (author, kind, name) and its content hash (`RecipeLibrary::content_hash`) as words. The same base with other
/// content is another recipe, also from the same source; the same base with the same content exists once. A recipe's
/// **line** is its source and base (`line_key`): a changed recipe is a new recipe in the same line – images are outdated
/// and VMs upgrade within their line. IDs without a hash are from before B110 (migrated) or from the plain recipe layout
/// (`nix flake check` against a recipes checkout).
pub enum RecipeId {}

/// Picks one of several matching recipes (e.g. asks in a terminal); None = none chosen
pub type Chooser<'a> = &'a dyn Fn(&[String]) -> Option<String>;

/// Where a recipe version stands in its line (plan B111): the line (`RecipeId::line_key`) and its place, 0 = the
/// newest (a local folder's recipe as it is now, else the last that came) – `RecipeLibrary::places`
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LinePlace {
    pub line: String,
    pub rank: usize,
}

/// (author, kind, name) of a recipe ID
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecipeParts {
    pub author: String,
    pub kind: GuestKind,
    pub name: String,
}

impl RecipeId {
    /// "<author>.<kind>.<name>" (Swift `make(author:kind:name:)`)
    pub fn make(author: &str, kind: GuestKind, name: &str) -> String {
        format!("{author}.{}.{name}", kind.as_str())
    }

    /// "omaflake.nixos.minimal" + a content hash (hex) → "omaflake.nixos.minimal@velvet-tiger-orbit-…" (Swift
    /// `make(base:contentHash:words:)`; `words` is `OmaflakeId::LENGTH` there by default)
    pub fn make_with_hash(base: &str, content_hash: &str, words: usize) -> String {
        format!("{base}@{}", OmaflakeId::words_hex(content_hash, words))
    }

    /// "omaflake.nixos.minimal@velvet-tiger-orbit" → "omaflake.nixos.minimal"
    pub fn base(id: &str) -> &str {
        // Swift's split(maxSplits: 1) leaves out empty parts
        let trimmed = id.trim_start_matches('@');
        match trimmed.split_once('@') {
            Some((b, _)) => b,
            None if trimmed.is_empty() => id,
            None => trimmed,
        }
    }

    /// "omaflake.nixos.minimal@velvet-tiger-orbit" → "velvet-tiger-orbit"; None without words
    pub fn words(id: &str) -> Option<&str> {
        let trimmed = id.trim_start_matches('@');
        let (_, w) = trimmed.split_once('@')?;
        let w = w.trim_start_matches('@');
        (!w.is_empty()).then_some(w)
    }

    /// The line of a recipe – its source (`RecipeSource::id`) and base – as a file-name-safe key ("<base>~<source tag>")
    pub fn line_key(base: &str, source: &str) -> String {
        format!("{}~{}", Self::base(base), RecipeSource::tag_for_key(source))
    }

    /// (author, kind, name) of an ID, with or without its hash; None for anything else
    pub fn parts(id: &str) -> Option<RecipeParts> {
        let p: Vec<&str> = Self::base(id).split('.').collect();
        if p.len() != 3 {
            return None;
        }
        let kind = GuestKind::parse(p[1])?;
        Some(RecipeParts { author: p[0].into(), kind, name: p[2].into() })
    }

    /// What to show next to a recipe's name so its line can be told apart (plan B110, B111): its source when a recipe of
    /// the same base comes from another source; None otherwise. Versions of one line are told apart by their words (shown
    /// as short as `OmaflakeId` lengths allow). `entries`: the recipes there are, ID → source.
    pub fn distinction(
        id: &str,
        entries: &HashMap<String, String>,
        source_name: &dyn Fn(&str) -> String,
    ) -> Option<String> {
        let source = entries.get(id)?;
        let other = entries.iter().any(|(k, v)| k != id && Self::base(k) == Self::base(id) && v != source);
        other.then(|| source_name(source))
    }

    /// Name to show: the recipe's `name`, else the name part of the ID
    pub fn display_name(id: &str, d: Option<&RecipeDefaults>) -> String {
        d.and_then(|d| d.name.clone()).unwrap_or_else(|| Self::name_of_id(id))
    }

    /// "omaflake.nixos.minimal" → "minimal"; other strings stay as they are
    pub fn name_of_id(id: &str) -> String {
        Self::parts(id).map(|p| p.name).unwrap_or_else(|| id.to_string())
    }

    /// "omaflake.nixos.minimal" → "omaflake/nixos/minimal"
    pub fn qualified(id: &str) -> String {
        Self::parts(id)
            .map(|p| format!("{}/{}/{}", p.author, p.kind.as_str(), p.name))
            .unwrap_or_else(|| id.to_string())
    }

    /// Recipes matching what the user typed: an ID, <author>/<kind>/<name>, <kind>/<name> or <name>
    /// (Swift `candidates(_:in:)` over a recipe-defaults dictionary).
    pub fn candidates_in(input: &str, defaults: &HashMap<String, RecipeDefaults>) -> Vec<String> {
        let ids: Vec<String> = defaults.keys().cloned().collect();
        Self::candidates(input, &ids)
    }

    /// "…@<words>" (or the start of them) in the input picks one; so does a recipe's omaflake ID.
    pub fn candidates(input: &str, ids: &[String]) -> Vec<String> {
        if ids.iter().any(|i| i == input) {
            return vec![input.to_string()];
        }
        if let Some(o) = OmaflakeId::parse(input)
            && o.kind == OmaflakeIdKind::Recipe
            && let Some(base) = RecipeRef::public_id(&o.identifier)
        {
            let mut found: Vec<String> = ids
                .iter()
                .filter(|id| Self::base(id) == base && Self::words(id).is_some_and(|w| w.starts_with(&o.words)))
                .cloned()
                .collect();
            found.sort();
            return found;
        }
        let wanted = Self::words(input);
        let hash_matches = |id: &str| wanted.map(|w| Self::words(id).is_some_and(|x| x.starts_with(w))).unwrap_or(true);
        let p: Vec<&str> = Self::base(input).split('/').filter(|s| !s.is_empty()).collect();
        if p.len() == 1 && input.contains('.') && ids.iter().any(|id| Self::base(id) == Self::base(input)) {
            let mut found: Vec<String> =
                ids.iter().filter(|id| Self::base(id) == Self::base(input) && hash_matches(id)).cloned().collect();
            found.sort();
            return found;
        }
        let unique: HashSet<&String> = ids.iter().collect();
        let mut found: Vec<String> = unique
            .into_iter()
            .filter(|id| {
                let Some(f) = Self::parts(id) else { return false };
                if !hash_matches(id) {
                    return false;
                }
                match p.len() {
                    3 => f.author == p[0] && f.kind.as_str() == p[1] && f.name == p[2],
                    2 => f.kind.as_str() == p[0] && f.name == p[1],
                    1 => f.name == p[0],
                    _ => false,
                }
            })
            .cloned()
            .collect();
        found.sort();
        found
    }

    /// The single recipe for `input` among the recipe defaults (Swift `resolve(_:in:choose:)`)
    pub fn resolve_in(
        input: &str,
        defaults: &HashMap<String, RecipeDefaults>,
        choose: Option<Chooser>,
    ) -> Result<String> {
        let ids: Vec<String> = defaults.keys().cloned().collect();
        Self::resolve(input, &ids, choose)
    }

    /// The single recipe for `input`; `choose` decides between several (e.g. asks in a terminal), None = error.
    pub fn resolve(input: &str, ids: &[String], choose: Option<Chooser>) -> Result<String> {
        Self::pick(input, Self::candidates(input, ids), choose)
    }

    /// `input` names a version itself: a whole ID, an omaflake ID or words ("lab@mint-river") – not just a name
    pub fn names_version(input: &str, ids: &[String]) -> bool {
        ids.iter().any(|i| i == input) || OmaflakeId::parse(input).is_some() || Self::words(input).is_some()
    }

    /// `found` with the versions of each line narrowed to one (plan B111): the newest that `usable` accepts, else the
    /// line's newest. IDs without a place keep their own entry.
    pub fn newest_per_line(
        found: &[String],
        places: &HashMap<String, LinePlace>,
        usable: &dyn Fn(&str) -> bool,
    ) -> Vec<String> {
        let mut best: HashMap<&str, (bool, usize, &String)> = HashMap::new();
        let mut out: Vec<String> = Vec::new();
        for id in found {
            let Some(place) = places.get(id) else {
                out.push(id.clone());
                continue;
            };
            // usable first, then the newest
            let rank = (!usable(id), place.rank, id);
            let entry = best.entry(place.line.as_str()).or_insert(rank);
            if rank < *entry {
                *entry = rank;
            }
        }
        out.extend(best.into_values().map(|(_, _, id)| id.clone()));
        out.sort();
        out.dedup();
        out
    }

    /// The single recipe for `input`, where a name without words means the **newest version of its line** – a local
    /// folder's recipe as it is now, not a copy kept from an earlier build (plan B110, B111) – the newest one that
    /// `usable` accepts (e.g. has an image) when there is one. `choose` decides only between several lines (other
    /// sources, authors or kinds). A whole ID, an omaflake ID or words pick the version they name.
    pub fn resolve_newest(
        input: &str,
        ids: &[String],
        places: &HashMap<String, LinePlace>,
        usable: &dyn Fn(&str) -> bool,
        choose: Option<Chooser>,
    ) -> Result<String> {
        let found = Self::candidates(input, ids);
        if found.len() < 2 || Self::names_version(input, ids) {
            return Self::pick(input, found, choose);
        }
        Self::pick(input, Self::newest_per_line(&found, places, usable), choose)
    }

    /// `resolve_newest` among the recipe defaults
    pub fn resolve_newest_in(
        input: &str,
        defaults: &HashMap<String, RecipeDefaults>,
        places: &HashMap<String, LinePlace>,
        usable: &dyn Fn(&str) -> bool,
        choose: Option<Chooser>,
    ) -> Result<String> {
        let ids: Vec<String> = defaults.keys().cloned().collect();
        Self::resolve_newest(input, &ids, places, usable, choose)
    }

    fn pick(input: &str, found: Vec<String>, choose: Option<Chooser>) -> Result<String> {
        if found.len() == 1 {
            return Ok(found[0].clone());
        }
        if found.is_empty() {
            return Err(vm_err!("Recipe \"{input}\" is not in your recipes"));
        }
        if let Some(choose) = choose
            && let Some(picked) = choose(&found)
        {
            return Ok(picked);
        }
        // As short as the words tell them apart, per base
        let mut groups: HashMap<&str, Vec<String>> = HashMap::new();
        for id in &found {
            groups.entry(Self::base(id)).or_default().extend(Self::words(id).map(str::to_string));
        }
        let n = OmaflakeId::shortest(groups.values().cloned());
        let names: Vec<String> = found.iter().map(|id| OmaflakeId::recipe(id, n)).collect();
        Err(vm_err!("Recipe \"{input}\" exists several times – choose one: {}", names.join(", ")))
    }
}

/// (author, kind, name) of a recipe reference
pub type RefParts = (String, GuestKind, String);

/// "<author>/<kind>/<name>" or "<author>.<kind>.<name>" – both forms a recipe is named by
pub enum RecipeRef {}

impl RecipeRef {
    /// Lowercase letters, digits and "-", not starting with "-"
    pub fn valid_name(s: &str) -> bool {
        match s.chars().next() {
            None | Some('-') => false,
            Some(_) => s.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-'),
        }
    }

    /// (author, kind, name) if the reference is well formed
    pub fn parts(r: &str) -> Option<RefParts> {
        let sep = if r.contains('/') { '/' } else { '.' };
        let p: Vec<&str> = r.split(sep).collect();
        if p.len() != 3 || !Self::valid_name(p[0]) || !Self::valid_name(p[2]) {
            return None;
        }
        let kind = GuestKind::parse(p[1])?;
        Some((p[0].to_string(), kind, p[2].to_string()))
    }

    /// "<author>.<kind>.<name>" of a reference
    pub fn id(r: &str) -> Option<String> {
        Self::parts(r).map(|(a, k, n)| format!("{a}.{}.{n}", k.as_str()))
    }

    /// For the CLI and the app: the internal ID of "<author>/<kind>/<name>" (or of an ID), None if not well formed
    pub fn public_id(r: &str) -> Option<String> {
        Self::id(r)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_flake_json() {
        // Output of `nix eval --json .#lib.recipeDefaults` (shortened, 2026-10-16)
        let json = r#"{"lab":{"systems":["aarch64-linux"],"cpus":4,"disk_gb":60,"ephemeral":true,"memory_gb":8,"network":"isolated","share":false}}"#;
        let d: HashMap<String, RecipeDefaults> = serde_json::from_str(json).unwrap();
        let expected = RecipeDefaults::new(
            GuestKind::Nixos,
            Some(vec!["aarch64-linux".into()]),
            4,
            8,
            60,
            NetworkMode::Isolated,
            false,
            true,
            None,
        );
        assert_eq!(d["lab"], expected);
    }

    #[test]
    fn decodes_kind() {
        let json = r#"{"omaflake.macos.minimal":{"kind":"macos","systems":["aarch64-darwin"],"author":"omaflake","name":"minimal","cpus":4,"disk_gb":60,"ephemeral":false,"memory_gb":8,"network":"shared","share":true,"user":"me"}}"#;
        let d: HashMap<String, RecipeDefaults> = serde_json::from_str(json).unwrap();
        let m = &d["omaflake.macos.minimal"];
        assert!(m.kind == GuestKind::Macos && m.author.as_deref() == Some("omaflake"));
        assert_eq!(m.user.as_deref(), Some("me"));
    }

    #[test]
    fn display_description_lab_from_toml_json() {
        let json = r#"{"systems":["aarch64-linux"],"cpus":4,"memory_gb":4,"disk_gb":40,"network":"shared","share":true,"ephemeral":false,"display":"gpu","description":"NixOS","description_de":"NixOS (de)","lab":true}"#;
        let d: RecipeDefaults = serde_json::from_str(json).unwrap();
        assert!(d.display == Some(DisplayMode::Gpu) && d.is_lab());
        assert_eq!(d.description_in(Some("de")), Some("NixOS (de)"));
        assert_eq!(d.description_in(Some("fr")), Some("NixOS"));
        let c =
            crate::instances::InstanceConfig::new("a", "f", "i", "/i", "aarch64-linux", &d, 2222, crate::time::now());
        assert_eq!(c.display, Some(DisplayMode::Gpu));
        // encoding keeps the fields (round trip)
        let again: RecipeDefaults = serde_json::from_slice(&serde_json::to_vec(&d).unwrap()).unwrap();
        assert_eq!(again, d);
        let text = serde_json::to_string(&d).unwrap();
        assert!(text.contains("\"description_de\"") && !text.contains("\"tags\"") && !text.contains("\"user\""));
    }

    #[test]
    fn recipes_need_systems() {
        let without = r#"{"cpus":1,"memory_gb":1,"disk_gb":1,"network":"none","share":false,"ephemeral":false}"#;
        assert!(serde_json::from_str::<RecipeDefaults>(without).is_err());
        let x86 = r#"{"systems":["x86_64-linux"],"cpus":1,"memory_gb":1,"disk_gb":1,"network":"none","share":false,"ephemeral":false}"#;
        let d: RecipeDefaults = serde_json::from_str(x86).unwrap();
        assert_eq!(d.runs_here(), Platform::host_system(GuestKind::Nixos) == Some("x86_64-linux"));
    }

    fn d(author: &str, kind: GuestKind, name: &str) -> RecipeDefaults {
        let mut f = RecipeDefaults::new(kind, None, 4, 4, 40, NetworkMode::Shared, true, false, None);
        f.name = Some(name.into());
        f.author = Some(author.into());
        f
    }

    fn defaults() -> HashMap<String, RecipeDefaults> {
        HashMap::from([
            ("omaflake.nixos.minimal".to_string(), d("omaflake", GuestKind::Nixos, "minimal")),
            ("omaflake.macos.minimal".to_string(), d("omaflake", GuestKind::Macos, "minimal")),
            ("omaflake.nixos.dev".to_string(), d("omaflake", GuestKind::Nixos, "dev")),
            ("alice.nixos.dev".to_string(), d("alice", GuestKind::Nixos, "dev")),
        ])
    }

    #[test]
    fn resolves_as_much_as_needed() {
        let defaults = defaults();
        assert_eq!(RecipeId::resolve_in("omaflake.nixos.dev", &defaults, None).unwrap(), "omaflake.nixos.dev");
        assert_eq!(RecipeId::resolve_in("macos/minimal", &defaults, None).unwrap(), "omaflake.macos.minimal");
        assert_eq!(RecipeId::resolve_in("alice/nixos/dev", &defaults, None).unwrap(), "alice.nixos.dev");
        assert!(RecipeId::resolve_in("minimal", &defaults, None).is_err()); // two guest kinds
        assert!(RecipeId::resolve_in("nixos/dev", &defaults, None).is_err()); // two authors
        assert!(RecipeId::resolve_in("nope", &defaults, None).is_err());
        // the chooser decides between several
        let last = |c: &[String]| c.last().cloned();
        assert_eq!(RecipeId::resolve_in("dev", &defaults, Some(&last)).unwrap(), "omaflake.nixos.dev");
        assert_eq!(RecipeId::candidates_in("dev", &defaults), vec!["alice.nixos.dev", "omaflake.nixos.dev"]);
    }

    /// A name without words means the newest version of its line; words, IDs and omaflake IDs pick older ones; only
    /// several lines are asked about (plan B111)
    #[test]
    fn a_name_means_the_newest_of_its_line() {
        let (live, kept, other) =
            ("omaflake.nixos.lab@zoo-zoo", "omaflake.nixos.lab@abandon-ability", "me.nixos.lab@cat");
        let ids: Vec<String> = [live, kept].iter().map(|s| s.to_string()).collect();
        let place = |line: &str, rank| LinePlace { line: line.into(), rank };
        let mut places: HashMap<String, LinePlace> =
            [(live.to_string(), place("lab~folder", 0)), (kept.to_string(), place("lab~folder", 1))].into();
        let any = |_: &str| true;
        let never: Chooser = &|_| panic!("asked although one line matches");
        for input in ["lab", "nixos/lab", "omaflake/nixos/lab", "omaflake.nixos.lab"] {
            assert_eq!(RecipeId::resolve_newest(input, &ids, &places, &any, Some(never)).unwrap(), live, "{input}");
        }
        // words and whole IDs still pick the older version
        assert_eq!(RecipeId::resolve_newest("lab@aban", &ids, &places, &any, Some(never)).unwrap(), kept);
        assert_eq!(RecipeId::resolve_newest(kept, &ids, &places, &any, Some(never)).unwrap(), kept);
        // the newest usable one (e.g. with an image) before the newest
        let has_image = |id: &str| id == kept;
        assert_eq!(RecipeId::resolve_newest("lab", &ids, &places, &has_image, None).unwrap(), kept);
        // two lines: asked, between their newest versions only
        let mut all = ids.clone();
        all.push(other.into());
        places.insert(other.into(), place("lab~github", 0));
        let asked = std::cell::RefCell::new(Vec::new());
        let first = |c: &[String]| {
            asked.borrow_mut().extend(c.iter().cloned());
            c.first().cloned()
        };
        assert_eq!(RecipeId::resolve_newest("lab", &all, &places, &any, Some(&first)).unwrap(), other);
        assert_eq!(*asked.borrow(), vec![other.to_string(), live.to_string()]);
        let err = RecipeId::resolve_newest("lab", &all, &places, &any, None).unwrap_err().to_string();
        assert!(err.contains("several times") && !err.contains("abandon"), "{err}");
        // without places (e.g. no versions known) it asks as before
        assert!(RecipeId::resolve_newest("lab", &ids, &HashMap::new(), &any, None).is_err());
    }

    #[test]
    fn parts_and_names() {
        assert_eq!(RecipeId::parts("omaflake.macos.minimal").unwrap().kind, GuestKind::Macos);
        assert!(RecipeId::parts("minimal").is_none() && RecipeId::parts("x.windows.y").is_none());
        assert_eq!(RecipeId::name_of_id("omaflake.macos.minimal"), "minimal");
        assert_eq!(RecipeId::qualified("alice.nixos.dev"), "alice/nixos/dev");
        assert_eq!(RecipeId::base("a.nixos.b@x-y"), "a.nixos.b");
        assert_eq!(RecipeId::words("a.nixos.b@x-y"), Some("x-y"));
        assert_eq!(RecipeId::words("a.nixos.b"), None);
    }

    /// The source next to a name only when another source has a recipe of the same base (plan B110, B111)
    #[test]
    fn distinction_only_when_needed() {
        let (a, b, c) = ("o.nixos.m@abandon", "o.nixos.m@zoo", "o.nixos.x@zoo");
        let name = |s: &str| s.to_uppercase();
        let m = |pairs: &[(&str, &str)]| {
            pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect::<HashMap<_, _>>()
        };
        assert_eq!(RecipeId::distinction(c, &m(&[(a, "s1"), (b, "s2"), (c, "s1")]), &name), None);
        assert_eq!(RecipeId::distinction(a, &m(&[(a, "s1"), (b, "s2")]), &name), Some("S1".into()));
        assert_eq!(RecipeId::distinction(a, &m(&[(a, "s1"), (b, "s1")]), &name), None);
        // versions: words in sub-rows
    }

    #[test]
    fn references() {
        assert_eq!(RecipeRef::id("omaflake/nixos/minimal").as_deref(), Some("omaflake.nixos.minimal"));
        assert_eq!(RecipeRef::id("omaflake.macos.lab").as_deref(), Some("omaflake.macos.lab"));
        for bad in ["omaflake/linux/x", "../nixos/x", "a/nixos/B", "a/nixos", "-a/nixos/x", "Omaflake/nixos/minimal"] {
            assert!(RecipeRef::id(bad).is_none(), "{bad}");
        }
    }
}
