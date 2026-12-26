// SPDX-License-Identifier: AGPL-3.0-or-later
//! Catalog parts (plan B142): what recipes are made of besides themselves – looks, modules and key binding sets. They
//! come from the sources' catalogs (`looks/<author>/<name>/`, `modules/<author>/<platform>/<name>/`,
//! `keymaps/<author>/<name>/`, catalog v4) and are installed into `<data>/looks/`, `<data>/modules/`,
//! `<data>/keymaps/` – one folder each, one version each – or used as they are on disk from an enabled local folder
//! source. This is the store the three share: what is here, installing (every file checked against the catalog:
//! known paths inside the part's folder, sizes, SHA-256), removing. What a part *is* – a look, a module, key bindings –
//! is read by `looks`, `modules` and `keymaps`.

use crate::file_format::FormatFiles;
use crate::recipe_sources::LocalSource;
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::file_format::write_atomic;
use crate::paths::{Paths, Settings};
use crate::recipe_sources::{CatalogFile, SourceClient};
use crate::trash::Disposal;
use omaflake_core::codes;
use omaflake_core::error::{IoContext, Result};
use omaflake_core::file_format::{FileFormat, Step};
use omaflake_core::models::GuestKind;
use omaflake_core::models::RecipeSourceKind;
use omaflake_core::recipes::RecipeRef;
use omaflake_core::time::Date;
use omaflake_core::vm_err;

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
    fn allowed(self, rel: &str) -> bool {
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
    #[serde(with = "omaflake_core::time::iso8601")]
    pub installed: Date,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
struct InstalledPartsFile {
    parts: BTreeMap<String, InstalledPart>,
}

static INSTALLED_PARTS_STEPS: [Step; 1] = [|_| Ok(())];

/// Installs run in parallel (one `omaf serve`, several recipes at once): the swap into the part's folder and the
/// manifest's read-modify-write happen under this lock
static INSTALL_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// A part omaflake can use: in an enabled local folder source, or installed
#[derive(Debug, Clone, PartialEq)]
pub struct PartEntry {
    pub id: String,
    pub folder: PathBuf,
    /// `RecipeSource::id` – a local folder's id for its parts
    pub source: String,
    /// What was installed; None for a local folder's part
    pub installed: Option<InstalledPart>,
}

/// The parts of one kind
#[derive(Debug, Clone)]
pub struct PartStore {
    pub paths: Paths,
    pub kind: PartKind,
}

impl PartStore {
    /// `<kind>/.installed.json`, schema `installed-parts`
    pub const FILE_FORMAT: FileFormat =
        FileFormat::new("installed-parts", ".installed.json", 1, &INSTALLED_PARTS_STEPS);
    /// Limits for downloaded files (as tools/catalog.py checks them in the source)
    pub const MAX_FILE: u64 = 1024 * 1024;
    pub const MAX_PART: u64 = 5 * 1024 * 1024;

    pub fn new(paths: Paths, kind: PartKind) -> Self {
        PartStore { paths, kind }
    }

    pub fn dir(&self) -> PathBuf {
        self.paths.root.join(self.kind.dir())
    }

    fn manifest_file(&self) -> PathBuf {
        self.dir().join(".installed.json")
    }

    pub fn installed(&self) -> BTreeMap<String, InstalledPart> {
        let Ok(data) = fs::read(self.manifest_file()) else { return BTreeMap::new() };
        Self::FILE_FORMAT.decode::<InstalledPartsFile>(&data).map(|(f, _)| f.parts).unwrap_or_default()
    }

    fn save(&self, parts: &BTreeMap<String, InstalledPart>) -> Result<()> {
        let dir = self.dir();
        fs::create_dir_all(&dir).with_path(&dir)?;
        let file = self.manifest_file();
        Self::FILE_FORMAT.check_writable(&file)?;
        write_atomic(&file, &Self::FILE_FORMAT.encode(&InstalledPartsFile { parts: parts.clone() })?)
    }

    /// An installed part's folder: `<data>/<kind>/<id without the kind's word>` – looks/alice.nord,
    /// modules/omaflake.nixos.neovim, keymaps/omaflake.default
    pub fn folder(&self, id: &str) -> Option<PathBuf> {
        let (author, platform, name) = self.kind.parse_id(id)?;
        Some(self.dir().join(match platform {
            Some(p) => format!("{author}.{}.{name}", p.as_str()),
            None => format!("{author}.{name}"),
        }))
    }

    /// The content hash of a part's folder as the catalog computes it (tools/catalog.py `content_hash`): SHA-256 over
    /// `<path>` NUL `<file's SHA-256, hex>` LF of every file, sorted by path component (Python's path order),
    /// `.DS_Store` left out. None when the folder cannot be read.
    pub fn folder_hash(folder: &Path) -> Option<String> {
        use sha2::{Digest, Sha256};
        fn walk(dir: &Path, rel: &str, out: &mut Vec<(String, PathBuf)>) -> std::io::Result<()> {
            for e in fs::read_dir(dir)? {
                let e = e?;
                let name = e.file_name().to_string_lossy().into_owned();
                let path = e.path();
                let r = if rel.is_empty() { name.clone() } else { format!("{rel}/{name}") };
                let t = e.file_type()?;
                if t.is_dir() {
                    walk(&path, &r, out)?;
                } else if name != ".DS_Store" {
                    out.push((r, path));
                }
            }
            Ok(())
        }
        let mut files = Vec::new();
        walk(folder, "", &mut files).ok()?;
        files.sort_by(|a, b| a.0.split('/').cmp(b.0.split('/')));
        let mut text = String::new();
        for (rel, path) in files {
            let data = fs::read(path).ok()?;
            text.push_str(&format!("{rel}\0{}\n", omaflake_core::encoding::hex(Sha256::digest(&data))));
        }
        Some(omaflake_core::encoding::hex(Sha256::digest(text.as_bytes())))
    }

    /// The installed parts whose files are not what was installed any more – changed by hand, or mixed up by the
    /// parallel installs of 0.6.0 (plan B143): their ids
    pub fn changed(&self) -> std::collections::BTreeSet<String> {
        self.installed()
            .into_iter()
            .filter(|(id, part)| {
                self.folder(id)
                    .filter(|f| f.is_dir())
                    .and_then(|f| Self::folder_hash(&f))
                    .is_some_and(|h| h != part.hash)
            })
            .map(|(id, _)| id)
            .collect()
    }

    /// The parts of this kind under a local source's folder: (id, folder)
    pub fn local_folders(&self, root: &Path) -> Vec<(String, PathBuf)> {
        let dirs = |u: &Path| -> Vec<String> {
            let Ok(entries) = fs::read_dir(u) else { return Vec::new() };
            let mut names: Vec<String> = entries
                .flatten()
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .filter(|n| !n.starts_with('.') && RecipeRef::valid_name(n) && u.join(n).is_dir())
                .collect();
            names.sort();
            names
        };
        let base = root.join(self.kind.dir());
        let mut out = Vec::new();
        for author in dirs(&base) {
            let platforms: Vec<(Option<GuestKind>, PathBuf)> = match self.kind {
                PartKind::Module => {
                    GuestKind::ALL.iter().map(|k| (Some(*k), base.join(&author).join(k.as_str()))).collect()
                }
                _ => vec![(None, base.join(&author))],
            };
            for (platform, dir) in platforms {
                for name in dirs(&dir) {
                    let folder = dir.join(&name);
                    if folder.join(self.kind.file()).exists() {
                        out.push((self.kind.id(&author, platform, &name), folder));
                    }
                }
            }
        }
        out
    }

    /// Every part of this kind omaflake can use: the enabled local folders' first (in their order), then the installed
    /// ones; the first with an id wins
    pub fn entries(&self, settings: &Settings) -> Vec<PartEntry> {
        let mut out: Vec<PartEntry> = Vec::new();
        for s in settings.recipe_sources() {
            if s.is_enabled() && s.kind == RecipeSourceKind::Folder {
                for (id, folder) in self.local_folders(Path::new(&s.location)) {
                    if !out.iter().any(|e| e.id == id) {
                        out.push(PartEntry { id, folder, source: s.id(), installed: None });
                    }
                }
            }
        }
        for (id, entry) in self.installed() {
            let Some(folder) = self.folder(&id) else { continue };
            if folder.exists() && !out.iter().any(|e| e.id == id) {
                out.push(PartEntry { id, folder, source: entry.source.clone(), installed: Some(entry) });
            }
        }
        out
    }

    /// Takes the catalog's signatures for parts installed here at the same version and content before their author
    /// signed them (plan B213: installing skips a part that is here already). Returns how many were taken.
    pub fn adopt_signatures<'a>(&self, parts: impl IntoIterator<Item = CatalogPart<'a>>) -> usize {
        let installed = self.installed();
        let mut adopted = 0;
        for part in parts {
            let (Some(have), Some(folder), Some((author, _, _))) =
                (installed.get(part.id), self.folder(part.id), self.kind.parse_id(part.id))
            else {
                continue;
            };
            if have.version != part.version || !have.hash.eq_ignore_ascii_case(part.hash) {
                continue;
            }
            let signed = crate::signing::adopt(
                &self.paths,
                &folder,
                &author,
                self.kind.into(),
                part.id,
                part.version,
                part.hash,
                part.signature,
            );
            if signed.unwrap_or(false) {
                adopted += 1;
            }
        }
        adopted
    }

    /// Downloads a part from a catalog and keeps it; a newer version replaces the installed one. `check` reads the
    /// downloaded folder before it is kept (a part this omaflake cannot read is not installed). Returns its folder.
    pub fn install(
        &self,
        part: &CatalogPart,
        client: &SourceClient,
        check: impl FnOnce(&Path) -> Result<()>,
    ) -> Result<PathBuf> {
        // The catalog is untrusted: the entry must be the part's own folder, with known files only, within the limits
        let well_formed = self.kind.parse_id(part.id).is_some()
            && self.kind.catalog_path(part.id).as_deref() == Some(part.path)
            && part.files.iter().any(|f| f.path == self.kind.file())
            && part.files.iter().all(|f| self.kind.allowed(&f.path) && f.size <= Self::MAX_FILE)
            && part.files.iter().map(|f| f.size).sum::<u64>() <= Self::MAX_PART;
        let target = self.folder(part.id);
        let (true, Some(target)) = (well_formed, target) else {
            return Err(vm_err!("The catalog's entry for {} is not well formed", part.id));
        };
        // A part is its author, its name, its version and its content – whichever source offers it. The same version
        // with other content is not that part: nothing replaces the installed one silently (a change needs a new version)
        if let Some(have) = self.installed().get(part.id)
            && have.version == part.version
            && have.hash != part.hash
        {
            return Err(vm_err!(
                "{} {} is installed with other content than {} offers – a changed part needs a new version; remove the installed one to take this one",
                part.id,
                part.version,
                client.source.display_name()
            ));
        }
        let dir = self.dir();
        fs::create_dir_all(&dir).with_path(&dir)?;
        // Its own work folder per install: parallel installs in one process must not share one (they swapped their
        // files – a module's folder held another module's Nix)
        let work = dir.join(format!(".download-{}", crate::recipe_sources::uuid()));
        let result = (|| -> Result<()> {
            for f in part.files {
                let data = client.fetch(&format!("{}/{}", part.path, f.path))?;
                let sha = {
                    use sha2::{Digest, Sha256};
                    omaflake_core::encoding::hex(Sha256::digest(&data))
                };
                if data.len() as u64 != f.size || sha != f.sha256.to_lowercase() {
                    return Err(vm_err!(
                        "{}/{} does not match the catalog (size or SHA-256) – nothing was installed",
                        part.id,
                        f.path
                    ));
                }
                let dest = work.join(&f.path);
                if let Some(parent) = dest.parent() {
                    fs::create_dir_all(parent).with_path(parent)?;
                }
                fs::write(&dest, &data).with_path(&dest)?;
            }
            // The content hash the catalog names is the content's (an entry whose hash is not its files' would pass for
            // another part's version, and every later look would call it changed)
            if PartStore::folder_hash(&work).as_deref() != Some(part.hash.to_lowercase().as_str()) {
                return Err(vm_err!("{} does not match the catalog's content hash – nothing was installed", part.id));
            }
            check(&work)?;
            let _guard = INSTALL_LOCK.lock().unwrap_or_else(|e| e.into_inner());
            Disposal::delete(&[&target])?;
            fs::rename(&work, &target).with_path(&target)?;
            crate::signing::keep_signature(&target, part.signature)?;
            let mut installed = self.installed();
            installed.insert(
                part.id.to_string(),
                InstalledPart {
                    source: client.source.id(),
                    version: part.version.to_string(),
                    hash: part.hash.to_string(),
                    installed: omaflake_core::time::Date::now(),
                },
            );
            self.save(&installed)
        })();
        let _ = Disposal::delete(&[&work]);
        result.map(|()| target)
    }

    /// Removes an installed part (a local folder's stays there)
    pub fn remove(&self, id: &str) -> Result<()> {
        let _guard = INSTALL_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let mut installed = self.installed();
        if installed.remove(id).is_none() {
            return Err(vm_err!(codes::NOT_FOUND, "{} is not installed (a local folder's stays there)", id));
        }
        if let Some(folder) = self.folder(id) {
            Disposal::delete(&[&folder])?;
            crate::signing::keep_signature(&folder, None)?;
        }
        self.save(&installed)
    }
}

/// Installs the parts `spec` needs that are not here (or not in a version it allows) – its modules, key binding sets and
/// look – from the first of `catalogs` that has each in an allowed version (the sources in their order, the official
/// catalog last: references fall back to it, plan B141). What no catalog has is logged, and an error when nothing at
/// all could be installed; the recipe's page says what is still missing. Returns the ids installed.
pub fn install_recipe_parts(
    paths: &Paths,
    spec: &crate::composition::RecipeSpec,
    catalogs: &[(omaflake_core::recipe_sources::RecipeSource, crate::recipe_sources::RecipeCatalog)],
    log: &mut dyn FnMut(&str),
) -> Result<Vec<String>> {
    let settings = Settings::load(paths);
    let modules = crate::modules::ModuleStore::new(paths.clone());
    let keymaps = crate::keymaps::KeymapStore::new(paths.clone());
    let looks = crate::looks::LookStore::new(paths.clone());
    let here_modules = modules.list(&settings);
    let here_keymaps = keymaps.list(&settings);
    let here_looks = looks.list(&settings);
    let mut wanted: Vec<(PartKind, &crate::composition::PartRef)> = Vec::new();
    for r in &spec.modules {
        if !here_modules.iter().any(|m| m.platform == spec.platform && m.reference() == r.id && r.allows(&m.version)) {
            wanted.push((PartKind::Module, r));
        }
    }
    for r in &spec.keymaps {
        if !here_keymaps.iter().any(|k| k.reference() == r.id && r.allows(&k.version)) {
            wanted.push((PartKind::Keymap, r));
        }
    }
    if let Some(r) = &spec.look
        && !here_looks.iter().any(|l| l.reference() == r.id && r.allows(&l.version))
    {
        wanted.push((PartKind::Look, r));
    }
    let mut installed = Vec::new();
    let mut missing = Vec::new();
    for (kind, r) in wanted {
        let Some(id) = kind.id_of(&r.id, Some(spec.platform)) else { continue };
        let found = catalogs.iter().find(|(_, c)| match kind {
            PartKind::Module => c.modules.iter().any(|m| m.id == id && r.allows(&m.version)),
            PartKind::Keymap => c.keymaps.iter().any(|k| k.id == id && r.allows(&k.version)),
            PartKind::Look => c.looks.iter().any(|l| l.id == id && r.allows(&l.version)),
        });
        let Some((source, catalog)) = found else {
            log(&format!("{}: in none of your sources", r.label()));
            missing.push(r.label());
            continue;
        };
        // The source does not matter, the content does: where two sources offer this version with different content,
        // one of them is not the author's part – neither is installed
        let offer = |c: &crate::recipe_sources::RecipeCatalog| -> Option<(String, String)> {
            match kind {
                PartKind::Module => c.modules.iter().find(|m| m.id == id).map(|m| (m.version.clone(), m.hash.clone())),
                PartKind::Keymap => c.keymaps.iter().find(|k| k.id == id).map(|k| (k.version.clone(), k.hash.clone())),
                PartKind::Look => c.looks.iter().find(|l| l.id == id).map(|l| (l.version.clone(), l.hash.clone())),
            }
        };
        if let Some((version, hash)) = offer(catalog)
            && let Some((other, _)) =
                catalogs.iter().find(|(_, c)| offer(c).is_some_and(|(v, h)| v == version && h != hash))
        {
            log(&format!(
                "{}: {} and {} offer version {} with different content – not installed",
                r.label(),
                source.display_name(),
                other.display_name(),
                version
            ));
            missing.push(r.label());
            continue;
        }
        let client = SourceClient::new(source.clone(), None);
        let done = match kind {
            PartKind::Module => modules.install(&id, catalog, &client).map(|m| m.title),
            PartKind::Keymap => keymaps.install(&id, catalog, &client).map(|k| k.title),
            PartKind::Look => looks.install(&id, catalog, &client).map(|l| l.title),
        };
        match done {
            Ok(title) => {
                log(&format!("Installed {title} ({}) from {}", r.id, source.display_name()));
                installed.push(id);
            }
            Err(e) => {
                log(&format!("{}: {}", r.label(), e.message()));
                missing.push(r.label());
            }
        }
    }
    if installed.is_empty() && !missing.is_empty() {
        return Err(vm_err!("Not installed: {}", missing.join(", ")));
    }
    Ok(installed)
}

/// Takes a catalog's signatures for every recipe, module, key binding set and look installed here unsigned with the
/// same content (plan B213) – after each fetch of a catalog. Returns how many were taken.
pub fn adopt_catalog_signatures(paths: &Paths, catalog: &crate::recipe_sources::RecipeCatalog) -> usize {
    crate::recipe_sources::RecipeLibrary::new(paths.clone()).adopt_signatures(catalog)
        + PartStore::new(paths.clone(), PartKind::Module).adopt_signatures(catalog.modules.iter().map(|m| m.part()))
        + PartStore::new(paths.clone(), PartKind::Keymap).adopt_signatures(catalog.keymaps.iter().map(|k| k.part()))
        + PartStore::new(paths.clone(), PartKind::Look).adopt_signatures(catalog.looks.iter().map(|l| l.part()))
}

/// The enabled remote sources' catalogs, read now, the official one last when it is not among them (for
/// `install_recipe_parts` outside the core service, which keeps the catalogs it fetched)
pub fn fetch_part_catalogs(
    settings: &Settings,
) -> Vec<(omaflake_core::recipe_sources::RecipeSource, crate::recipe_sources::RecipeCatalog)> {
    let mut sources: Vec<omaflake_core::recipe_sources::RecipeSource> = settings
        .recipe_sources()
        .into_iter()
        .filter(|s| s.is_enabled() && s.kind != RecipeSourceKind::Folder)
        .collect();
    if !sources.iter().any(omaflake_core::recipe_sources::RecipeSource::is_official) {
        sources.push(omaflake_core::recipe_sources::RecipeSource::official());
    }
    sources.into_iter().filter_map(|s| SourceClient::new(s.clone(), None).catalog().ok().map(|c| (s, c))).collect()
}

/// An `.installed.json` of parts (tests: what omaflake writes matches its schema)
#[cfg(test)]
pub(crate) fn sample_file() -> Vec<u8> {
    let parts = BTreeMap::from([(
        "omaflake.look.omaflake".to_string(),
        InstalledPart {
            source: "github:omaflake/catalog@main".into(),
            version: "1.0.0".into(),
            hash: "ab".into(),
            installed: omaflake_core::time::Date::now(),
        },
    )]);
    PartStore::FILE_FORMAT.encode(&InstalledPartsFile { parts }).unwrap()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Plan B213: a part installed before its author signed it takes the catalog's signature – only at the installed
    /// version and content. The signature is a throwaway key's (`ssh-keygen -Y sign -n omaflake`) over
    /// `signing::message(Module, "alice.nixos.tool", "1.0.0", HASH)`, HASH the hash of a folder with `module.toml` "x\n".
    #[test]
    fn installed_parts_adopt_a_later_signature() {
        const HASH: &str = "7466f26bdb95b75f27e9de65999fe2d3c73136ed21d17847086f62ee69288063";
        const SIGNATURE: &str = "-----BEGIN SSH SIGNATURE-----
U1NIU0lHAAAAAQAAADMAAAALc3NoLWVkMjU1MTkAAAAgl23j/a3vu0i1Gu7U85TFWCshbr
VccSfhnvU2XVcE/goAAAAIb21hZmxha2UAAAAAAAAABnNoYTUxMgAAAFMAAAALc3NoLWVk
MjU1MTkAAABAQGpFy3NxhljaBt1ljzhgJD5DVVsE1qZe4JzMRS/RNIIOam23W9zJjCMuMm
PbU4J2PAupHj2Qjn30ex7/f7OVCQ==
-----END SSH SIGNATURE-----
";
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::new(dir.path().to_path_buf(), None);
        let store = PartStore::new(paths.clone(), PartKind::Module);
        let folder = store.folder("alice.nixos.tool").unwrap();
        fs::create_dir_all(&folder).unwrap();
        fs::write(folder.join("module.toml"), "x\n").unwrap();
        assert_eq!(PartStore::folder_hash(&folder).as_deref(), Some(HASH));
        let at = |version: &str| InstalledPart {
            source: "github:alice/catalog@main".into(),
            version: version.into(),
            hash: HASH.into(),
            installed: omaflake_core::time::Date::now(),
        };
        let part = |version: &'static str, signature: Option<&'static str>| CatalogPart {
            id: "alice.nixos.tool",
            path: "modules/alice/nixos/tool",
            version,
            hash: HASH,
            files: &[],
            signature,
        };
        let sig = crate::signing::signature_file(&folder);
        // Another version installed: not this entry's
        store.save(&BTreeMap::from([("alice.nixos.tool".to_string(), at("0.9.0"))])).unwrap();
        assert_eq!(store.adopt_signatures([part("1.0.0", Some(SIGNATURE))]), 0);
        // The same version and content: taken once; without a signature nothing happens
        store.save(&BTreeMap::from([("alice.nixos.tool".to_string(), at("1.0.0"))])).unwrap();
        assert_eq!(store.adopt_signatures([part("1.0.0", None)]), 0);
        assert_eq!(store.adopt_signatures([part("1.0.0", Some(SIGNATURE))]), 1);
        assert_eq!(fs::read_to_string(&sig).unwrap(), SIGNATURE);
        assert_eq!(store.adopt_signatures([part("1.0.0", Some(SIGNATURE))]), 0);
        let mark = crate::signing::of_folder(
            &paths,
            "alice",
            crate::signing::SignedKind::Module,
            "alice.nixos.tool",
            "1.0.0",
            &folder,
        );
        assert!(mark.is_some_and(|m| m.known));
    }

    /// The real catalog next to this checkout (../catalog) as a source: a recipe's parts are installed from it – every
    /// file checked against catalog.json –, and then nothing it is made of is missing. Skipped without the checkout.
    #[test]
    fn a_recipes_parts_from_the_catalog_checkout() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../catalog");
        let Ok(data) = fs::read(root.join("catalog.json")) else { return };
        let catalog = crate::recipe_sources::RecipeCatalog::decode(&data).unwrap();
        let (_t, paths) = crate::testing::temp_paths();
        let mut s = Settings::load(&paths);
        s.sources = Some(vec![]);
        s.save(&paths).unwrap();
        let source = omaflake_core::recipe_sources::RecipeSource::new(
            RecipeSourceKind::Folder,
            &root.to_string_lossy(),
            None,
            None,
            None,
        );
        let spec = crate::composition::RecipeSpec::read(&root.join("recipes/omaflake/nixos/neovim-research")).unwrap();
        let mut lines = Vec::new();
        let installed =
            install_recipe_parts(&paths, &spec, &[(source, catalog)], &mut |l| lines.push(l.to_string())).unwrap();
        // ten modules, the key bindings, the look
        assert_eq!(installed.len(), 12, "{lines:?}");
        let s = Settings::load(&paths);
        let modules = crate::modules::ModuleStore::new(paths.clone());
        let c = crate::composition::Composition::of(
            &spec,
            &modules.list(&s),
            &crate::keymaps::KeymapStore::new(paths.clone()).list(&s),
            &modules.capabilities(&s),
        );
        assert!(c.issues.is_empty(), "{:?}", c.issues);
        assert_eq!(s.default_look.as_deref(), Some("omaflake.look.omaflake"), "the first look became the default");
        assert!(modules.capabilities(&s)["desktop"].exclusive, "the catalog's capabilities are kept");
        // a second time: everything is here
        assert!(install_recipe_parts(&paths, &spec, &[], &mut |_| {}).unwrap().is_empty());
    }

    /// Several recipes' parts installed at the same time (the app installs all recipes at once): every module's folder
    /// holds its own files, as in the catalog, and the manifest has them all. Skipped without the checkout.
    #[test]
    fn parallel_installs_keep_each_part_in_its_folder() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../catalog");
        let Ok(data) = fs::read(root.join("catalog.json")) else { return };
        let catalog = crate::recipe_sources::RecipeCatalog::decode(&data).unwrap();
        let (_t, paths) = crate::testing::temp_paths();
        let mut s = Settings::load(&paths);
        s.sources = Some(vec![]);
        s.save(&paths).unwrap();
        let source = omaflake_core::recipe_sources::RecipeSource::new(
            RecipeSourceKind::Folder,
            &root.to_string_lossy(),
            None,
            None,
            None,
        );
        let recipes = ["nixos/neovim-research", "nixos/emacs-minimal", "nixos/neovim-minimal", "macos/research"];
        std::thread::scope(|scope| {
            for r in recipes {
                let (paths, source, catalog, root) = (&paths, &source, &catalog, &root);
                scope.spawn(move || {
                    let spec = crate::composition::RecipeSpec::read(&root.join("recipes/omaflake").join(r)).unwrap();
                    install_recipe_parts(paths, &spec, &[(source.clone(), catalog.clone())], &mut |_| {}).unwrap();
                });
            }
        });
        let modules = PartStore::new(paths.clone(), PartKind::Module);
        let installed = modules.installed();
        assert!(installed.len() > 10, "{:?}", installed.keys());
        for id in installed.keys() {
            let folder = modules.folder(id).unwrap();
            let in_catalog = root.join(PartKind::Module.catalog_path(id).unwrap());
            let theirs = fs::read(in_catalog.join("default.nix")).unwrap();
            assert_eq!(fs::read(folder.join("default.nix")).unwrap(), theirs, "{id} holds another module's files");
        }
        // Each folder hashes to the catalog's hash (tools/catalog.py's formula); a changed file, an extra file or a
        // missing one is found
        assert!(modules.changed().is_empty(), "{:?}", modules.changed());
        let mut ids = installed.keys();
        let (a, b, c) = (ids.next().unwrap(), ids.next().unwrap(), ids.next().unwrap());
        fs::write(modules.folder(a).unwrap().join("default.nix"), "{ }\n").unwrap();
        fs::write(modules.folder(b).unwrap().join("extra.nix"), "{ }\n").unwrap();
        fs::write(modules.folder(c).unwrap().join(".DS_Store"), "").unwrap();
        assert_eq!(modules.changed().into_iter().collect::<Vec<_>>(), [a.clone(), b.clone()]);
    }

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
