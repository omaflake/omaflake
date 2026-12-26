// SPDX-License-Identifier: AGPL-3.0-or-later
//! A catalog of one's own from the template (plan B216): `omaf catalog init` writes the official catalog's folder
//! `template/` (omaflake/catalog) and, beside it, the catalog's own `tools/catalog.py`, `capabilities.toml` and
//! `tags.toml` into a new folder, and puts the author in: the example's folders `<kind>/example/` become
//! `<kind>/<author>/`, their `author = "example"` the author's name, the sign workflow's `AUTHORS` the author,
//! `source.toml`'s name and homepage the catalog's. The catalog is the one home of these files – the template carries
//! no copies of the tool, and omaflake none of either. There is no `catalog.json` yet: the new catalog's
//! `tools/catalog.py` writes it.
//!
//! The catalog is read from GitHub without a token (the tree API, then raw.githubusercontent.com for the files taken,
//! 30 s each), or from a local checkout (for testing a changed template, and the tests here).

use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde_json::Value;

use omaflake_core::codes;
use omaflake_core::error::{IoContext, Result};
use omaflake_core::recipes::RecipeRef;
use omaflake_core::url::percent_encode_segment;
use omaflake_core::vm_err;

/// The catalog whose template `init` takes by default
pub const CATALOG: &str = "omaflake/catalog";
/// The template's folder in a catalog
const TEMPLATE_DIR: &str = "template/";
/// The catalog's files a new catalog gets as they are, beside the template
const SHARED: [&str; 3] = ["tools/catalog.py", "capabilities.toml", "tags.toml"];
/// The author name in the template, replaced by `init`
pub const EXAMPLE_AUTHOR: &str = "example";
/// The folders whose `example/` is the example author's
const KINDS: [&str; 4] = ["recipes", "modules", "keymaps", "looks"];
/// At most this many files, each at most this large – a template is small
const MAX_FILES: usize = 400;
const MAX_FILE: u64 = 8 * 1024 * 1024;
const TIMEOUT: Duration = Duration::from_secs(30);

/// Which catalog the template comes from: `owner/repo` (optionally `@branch`) on GitHub, or a local checkout
#[derive(Debug, Clone, PartialEq)]
pub enum TemplateSource {
    Github { repo: String, branch: String },
    Folder(PathBuf),
}

impl TemplateSource {
    /// `None` = the official catalog; an existing folder; else `owner/repo[@branch]`
    pub fn parse(from: Option<&str>) -> Result<Self> {
        let s = from.unwrap_or(CATALOG).trim();
        if Path::new(s).is_dir() {
            return Ok(TemplateSource::Folder(PathBuf::from(s)));
        }
        let s = s.trim_start_matches("https://github.com/").trim_end_matches('/');
        let (repo, branch) = s.split_once('@').unwrap_or((s, "main"));
        let parts: Vec<&str> = repo.split('/').collect();
        let ok = |p: &str| !p.is_empty() && p.chars().all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c));
        if parts.len() != 2 || !parts.iter().all(|p| ok(p)) || branch.is_empty() {
            return Err(vm_err!("Not a template: {s} – give owner/repository on GitHub, or a folder"));
        }
        Ok(TemplateSource::Github { repo: repo.to_string(), branch: branch.to_string() })
    }

    pub fn display(&self) -> String {
        match self {
            TemplateSource::Github { repo, branch } if branch == "main" => repo.clone(),
            TemplateSource::Github { repo, branch } => format!("{repo}@{branch}"),
            TemplateSource::Folder(p) => p.display().to_string(),
        }
    }

    /// The new catalog's files: (path in it, content) – the template's, then the shared ones; never `.git` or
    /// `_to_delete`
    pub fn files(&self) -> Result<Vec<(String, Vec<u8>)>> {
        let mut out = match self {
            TemplateSource::Folder(root) => {
                let mut out = Vec::new();
                let template = root.join(TEMPLATE_DIR);
                if template.is_dir() {
                    walk(&template, &template, &mut out)?;
                }
                for shared in SHARED {
                    let path = root.join(shared);
                    if path.is_file() {
                        out.push((shared.to_string(), fs::read(&path).with_path(&path)?));
                    }
                }
                out
            }
            TemplateSource::Github { repo, branch } => github_files(repo, branch)?,
        };
        out.sort_by(|a, b| a.0.cmp(&b.0));
        Ok(out)
    }
}

/// Where a file of the catalog goes in the new one, if it is taken
fn taken(path: &str) -> Option<String> {
    if skipped(path) {
        return None;
    }
    match path.strip_prefix(TEMPLATE_DIR) {
        Some(rest) if !rest.is_empty() => Some(rest.to_string()),
        Some(_) => None,
        None => SHARED.contains(&path).then(|| path.to_string()),
    }
}

fn skipped(relative: &str) -> bool {
    relative.split('/').any(|s| s == ".git" || s == "_to_delete" || s == ".DS_Store")
}

fn walk(root: &Path, dir: &Path, out: &mut Vec<(String, Vec<u8>)>) -> Result<()> {
    for entry in fs::read_dir(dir).with_path(dir)? {
        let path = entry.with_path(dir)?.path();
        let relative = path.strip_prefix(root).unwrap_or(&path).to_string_lossy().replace('\\', "/");
        if skipped(&relative) {
            continue;
        }
        let meta = fs::symlink_metadata(&path).with_path(&path)?;
        if meta.is_dir() {
            walk(root, &path, out)?;
        } else if meta.is_file() {
            if meta.len() > MAX_FILE || out.len() >= MAX_FILES {
                return Err(vm_err!("The template is too large: {}", relative));
            }
            out.push((relative, fs::read(&path).with_path(&path)?));
        }
    }
    Ok(())
}

fn get(url: &str, accept: Option<&str>) -> Result<Vec<u8>> {
    let agent: ureq::Agent =
        ureq::Agent::config_builder().timeout_global(Some(TIMEOUT)).http_status_as_error(false).build().into();
    let mut request = agent.get(url).header("User-Agent", "omaflake");
    if let Some(a) = accept {
        request = request.header("Accept", a);
    }
    let network = |e: ureq::Error| vm_err!(codes::NETWORK, "{url}: {e}");
    let mut response = request.call().map_err(network)?;
    let status = response.status().as_u16();
    let body = response.body_mut().with_config().limit(MAX_FILE).read_to_vec().map_err(network)?;
    match status {
        200 => Ok(body),
        404 => Err(vm_err!(codes::NOT_FOUND, "{url}: not found (is the template public, and its branch there?)")),
        _ => Err(vm_err!(codes::NETWORK, "{url}: HTTP {status}")),
    }
}

fn github_files(repo: &str, branch: &str) -> Result<Vec<(String, Vec<u8>)>> {
    let url = format!("https://api.github.com/repos/{repo}/git/trees/{}?recursive=1", percent_encode_segment(branch));
    let tree: Value =
        serde_json::from_slice(&get(&url, Some("application/vnd.github+json"))?).map_err(|e| vm_err!("{url}: {e}"))?;
    if tree.get("truncated").and_then(Value::as_bool) == Some(true) {
        return Err(vm_err!("The template is too large: {repo}"));
    }
    let blobs: Vec<(String, String)> = tree
        .get("tree")
        .and_then(Value::as_array)
        .map(|t| {
            t.iter()
                .filter(|e| e.get("type").and_then(Value::as_str) == Some("blob"))
                .filter_map(|e| e.get("path").and_then(Value::as_str))
                .filter_map(|p| taken(p).map(|to| (p.to_string(), to)))
                .collect()
        })
        .unwrap_or_default();
    if blobs.len() > MAX_FILES {
        return Err(vm_err!("The template is too large: {repo}"));
    }
    blobs
        .into_iter()
        .map(|(path, to)| {
            let encoded = path.split('/').map(percent_encode_segment).collect::<Vec<_>>().join("/");
            let raw = format!("https://raw.githubusercontent.com/{repo}/{}/{encoded}", percent_encode_segment(branch));
            get(&raw, None).map(|data| (to, data))
        })
        .collect()
}

/// What `init` did
#[derive(Debug, Clone, PartialEq)]
pub struct InitReport {
    pub folder: PathBuf,
    pub files: usize,
}

/// Writes the template into `folder` (new or empty) for `author`; `name` is the catalog's name (default: the author)
pub fn init(source: &TemplateSource, folder: &Path, author: &str, name: Option<&str>) -> Result<InitReport> {
    if !RecipeRef::valid_name(author) {
        return Err(vm_err!("Not a valid author name: {author} – lowercase letters, digits and -"));
    }
    if author == "omaflake" || author == "my" {
        return Err(vm_err!("The author name {author} is taken – choose your own"));
    }
    if folder.exists() && fs::read_dir(folder).with_path(folder)?.next().is_some() {
        return Err(vm_err!(codes::EXISTS, "{} is not empty", folder.display()));
    }
    let files = source.files()?;
    if !files.iter().any(|(p, _)| p == "tools/catalog.py") || !files.iter().any(|(p, _)| p == "source.toml") {
        return Err(vm_err!(
            "Not a catalog with a template: {} has no template/source.toml or tools/catalog.py",
            source.display()
        ));
    }
    let name = name.unwrap_or(author);
    let mut count = 0;
    for (relative, data) in files {
        let Some((relative, data)) = personalize(&relative, data, author, name) else { continue };
        count += 1;
        let path = folder.join(&relative);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).with_path(parent)?;
        }
        fs::write(&path, data).with_path(&path)?;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let tool = folder.join("tools/catalog.py");
        let _ = fs::set_permissions(&tool, fs::Permissions::from_mode(0o755));
    }
    Ok(InitReport { folder: folder.to_path_buf(), files: count })
}

/// One file of the template with the author in it: (new relative path, new content); None = left out (an example's
/// signature – made with the template's key, it would not be the author's)
fn personalize(relative: &str, data: Vec<u8>, author: &str, name: &str) -> Option<(String, Vec<u8>)> {
    let example = |kind: &str| format!("{kind}/{EXAMPLE_AUTHOR}/");
    let mut path = relative.to_string();
    let mut own = false;
    for kind in KINDS {
        if let Some(rest) = relative.strip_prefix(&example(kind)) {
            path = format!("{kind}/{author}/{rest}");
            own = true;
        }
    }
    if own && path.ends_with(".sig") {
        return None;
    }
    let Ok(text) = String::from_utf8(data.clone()) else { return Some((path, data)) };
    let text = if own && path.ends_with(".toml") {
        replace_line(&text, "author = ", &format!("author = \"{author}\""))
    } else if path == ".github/workflows/sign.yml" {
        replace_value(&text, "AUTHORS: ", author)
    } else if path == "source.toml" {
        let t = replace_line(&text, "name = ", &format!("name = {}", toml_string(name)));
        replace_line(
            &t,
            "homepage = ",
            &format!("homepage = {}", toml_string(&format!("https://github.com/{author}/omaflake-catalog"))),
        )
    } else {
        text
    };
    Some((path, text.into_bytes()))
}

/// Replaces every line that starts with `prefix` (after indentation) by `line`, keeping the indentation
fn replace_line(text: &str, prefix: &str, line: &str) -> String {
    map_lines(text, |l| {
        let indent = &l[..l.len() - l.trim_start().len()];
        l.trim_start().starts_with(prefix).then(|| format!("{indent}{line}"))
    })
}

/// Replaces the value after `key` on its lines, keeping the indentation (YAML `KEY: value`)
fn replace_value(text: &str, key: &str, value: &str) -> String {
    map_lines(text, |l| {
        let indent = &l[..l.len() - l.trim_start().len()];
        l.trim_start().starts_with(key).then(|| format!("{indent}{key}{value}"))
    })
}

fn map_lines(text: &str, f: impl Fn(&str) -> Option<String>) -> String {
    let mut out = String::with_capacity(text.len());
    for piece in text.split_inclusive('\n') {
        let (line, end) = match piece.strip_suffix('\n') {
            Some(l) => (l, "\n"),
            None => (piece, ""),
        };
        out.push_str(&f(line).unwrap_or_else(|| line.to_string()));
        out.push_str(end);
    }
    out
}

fn toml_string(s: &str) -> String {
    let escaped: String = s
        .chars()
        .flat_map(|c| match c {
            '"' => vec!['\\', '"'],
            '\\' => vec!['\\', '\\'],
            c if c.is_control() => vec![],
            c => vec![c],
        })
        .collect();
    format!("\"{escaped}\"")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn template(root: &Path) {
        let w = |p: &str, s: &str| {
            let path = root.join(p);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, s).unwrap();
        };
        w("tools/catalog.py", "print()\n");
        w("capabilities.toml", "[capabilities]\n");
        w("modules/omaflake/nixos/other/module.toml", "not taken\n");
        let root = root.join("template");
        let w = |p: &str, s: &str| {
            let path = root.join(p);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, s).unwrap();
        };
        w("source.toml", "# c\nname = \"example\"\ndescription = \"d\"\nhomepage = \"https://github.com/example/x\"\n");
        w("recipes/example/nixos/hello/recipe.toml", "author = \"example\"\nlicense = \"MIT\"\n");
        w("recipes/example/nixos/hello.sig", "SIG");
        w("modules/example/nixos/thing/module.toml", "author = \"example\"\n");
        w(".github/workflows/sign.yml", "jobs:\n  sign:\n    env:\n      AUTHORS: example\n");
        w("README.md", "author = \"example\" stays here\n");
        w(".git/HEAD", "ref\n");
    }

    #[test]
    fn init_puts_the_author_in() {
        let t = tempfile::tempdir().unwrap();
        template(&t.path().join("tpl"));
        let out = t.path().join("mine");
        let source = TemplateSource::parse(Some(t.path().join("tpl").to_str().unwrap())).unwrap();
        let report = init(&source, &out, "alice", Some("My \"catalog\"")).unwrap();
        assert_eq!(report.files, 7);
        let read = |p: &str| fs::read_to_string(out.join(p)).unwrap();
        assert_eq!(read("recipes/alice/nixos/hello/recipe.toml"), "author = \"alice\"\nlicense = \"MIT\"\n");
        assert_eq!(read("modules/alice/nixos/thing/module.toml"), "author = \"alice\"\n");
        assert!(read(".github/workflows/sign.yml").ends_with("      AUTHORS: alice\n"));
        let source_toml = read("source.toml");
        assert!(source_toml.contains("name = \"My \\\"catalog\\\"\"\n"), "{source_toml}");
        assert!(source_toml.contains("homepage = \"https://github.com/alice/omaflake-catalog\"\n"));
        assert!(source_toml.starts_with("# c\n"));
        assert_eq!(read("README.md"), "author = \"example\" stays here\n");
        assert!(!out.join("recipes/example").exists());
        assert!(!out.join(".git").exists());
        assert!(!out.join("template").exists() && !out.join("modules/omaflake").exists());
        assert_eq!(read("tools/catalog.py"), "print()\n");
        assert_eq!(read("capabilities.toml"), "[capabilities]\n");
        // the template's signature is not the author's: not kept
        assert!(!out.join("recipes/alice/nixos/hello.sig").exists());
    }

    #[test]
    fn init_refuses_a_full_folder_and_bad_names() {
        let t = tempfile::tempdir().unwrap();
        template(&t.path().join("tpl"));
        let source = TemplateSource::Folder(t.path().join("tpl"));
        fs::write(t.path().join("full"), "").ok();
        let full = t.path().join("full-dir");
        fs::create_dir_all(&full).unwrap();
        fs::write(full.join("x"), "").unwrap();
        assert!(init(&source, &full, "alice", None).is_err());
        assert!(init(&source, &t.path().join("a"), "W41X", None).is_err());
        assert!(init(&source, &t.path().join("b"), "omaflake", None).is_err());
        assert!(init(&TemplateSource::Folder(t.path().join("nothing")), &t.path().join("c"), "alice", None).is_err());
    }

    #[test]
    fn sources_parse() {
        assert_eq!(
            TemplateSource::parse(None).unwrap(),
            TemplateSource::Github { repo: CATALOG.into(), branch: "main".into() }
        );
        assert_eq!(
            TemplateSource::parse(Some("https://github.com/a/b@dev")).unwrap(),
            TemplateSource::Github { repo: "a/b".into(), branch: "dev".into() }
        );
        assert!(TemplateSource::parse(Some("a/b/c")).is_err());
        assert!(TemplateSource::parse(Some("a b/c")).is_err());
    }
}
