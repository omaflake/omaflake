// SPDX-License-Identifier: AGPL-3.0-or-later
//! Where recipes come from (spec §11.3, plan B107): the sources in the settings. Reading and fetching them is
//! `omaflake_vm::recipe_sources`.

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::error::Result;
use crate::models::RecipeSourceKind;
use crate::url::{UrlParts, parent_path, percent_decode};
use crate::vm_err;

/// Where recipes come from. Kept in config.json (`sources`); a token for a private repository lives in the Keychain (Linux: the keyring, else a 0600 file – `SourceTokens`).
/// JSON keys: kind, location, branch, private, enabled (None fields left out).
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct RecipeSource {
    pub kind: RecipeSourceKind,
    /// github: "owner/repo"; url: the HTTPS URL of catalog.json; folder: an absolute path
    pub location: String,
    /// github: the branch (None = main)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    /// github: the repository is private – requests carry the token from the Keychain/keyring (`SourceTokens`)
    #[serde(rename = "private", default, skip_serializing_if = "Option::is_none")]
    pub is_private: Option<bool>,
    /// None = on
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub enabled: Option<bool>,
}

impl RecipeSource {
    pub fn new(
        kind: RecipeSourceKind,
        location: &str,
        branch: Option<String>,
        is_private: Option<bool>,
        enabled: Option<bool>,
    ) -> Self {
        RecipeSource { kind, location: location.into(), branch, is_private, enabled }
    }

    /// The default source: omaflake's catalog – recipes and looks (plan B140; omaflake/recipes before)
    pub fn official() -> Self {
        Self::new(RecipeSourceKind::Github, "omaflake/catalog", None, None, None)
    }

    /// "github:<owner/repo lowercased>@<branch>", "url:<location>", "folder:<path>"
    pub fn id(&self) -> String {
        match self.kind {
            RecipeSourceKind::Github => {
                format!("github:{}@{}", self.location.to_lowercase(), self.branch.as_deref().unwrap_or("main"))
            }
            RecipeSourceKind::Url => format!("url:{}", self.location),
            RecipeSourceKind::Folder => format!("folder:{}", self.location),
        }
    }

    /// Short, file-name-safe key of the source in recipe IDs (plan B110): the first 8 hex digits of SHA-256 of `id`
    pub fn tag(&self) -> String {
        Self::tag_for_key(&self.id())
    }

    /// Swift `tag(forKey:)`
    pub fn tag_for_key(key: &str) -> String {
        crate::encoding::hex(&Sha256::digest(key.as_bytes())[..4])
    }

    pub fn is_enabled(&self) -> bool {
        self.enabled.unwrap_or(true)
    }

    pub fn is_private_repository(&self) -> bool {
        self.kind == RecipeSourceKind::Github && self.is_private.unwrap_or(false)
    }

    /// omaflake/catalog on GitHub – its entries by `omaflake` are marked as official (an author name alone is not
    /// enough). The former omaflake/recipes is retired (plan B140); settings naming it are migrated to the catalog.
    pub fn is_official(&self) -> bool {
        self.kind == RecipeSourceKind::Github && self.location.eq_ignore_ascii_case("omaflake/catalog")
    }

    /// Short name for lists: "owner/repo (branch)", "<host><folder of catalog.json>"; a folder's whole path
    pub fn address_name(&self) -> String {
        match self.kind {
            RecipeSourceKind::Github => match &self.branch {
                Some(b) => format!("{} ({b})", self.location),
                None => self.location.clone(),
            },
            RecipeSourceKind::Url => match UrlParts::parse(&self.location) {
                // Swift: host + deletingLastPathComponent().path
                Some(u) => format!("{}{}", u.host, percent_decode(&parent_path(u.path))),
                None => self.location.clone(),
            },
            RecipeSourceKind::Folder => self.location.clone(),
        }
    }

    /// A GitHub repository ("https://github.com/owner/repo", "github.com/owner/repo/tree/branch", "owner/repo") or an HTTPS
    /// URL of a catalog.json (or of its folder)
    pub fn of_address(input: &str, is_private: bool) -> Result<RecipeSource> {
        let text = input.trim();
        if text.is_empty() {
            return Err(vm_err!("Enter a GitHub repository, an HTTPS URL or a folder"));
        }
        let private = is_private.then_some(true);
        if let Some((owner, repo, branch)) = Self::github_url(text) {
            // Swift: replacingOccurrences(of: ".git", with: "")
            let repo = repo.replace(".git", "");
            return Ok(RecipeSource::new(
                RecipeSourceKind::Github,
                &format!("{owner}/{repo}"),
                branch.map(str::to_string),
                private,
                None,
            ));
        }
        if let Some((owner, repo)) = text.split_once('/')
            && Self::github_name(owner)
            && Self::github_name(repo)
        {
            return Ok(RecipeSource::new(RecipeSourceKind::Github, text, None, private, None));
        }
        let invalid = || vm_err!("Only HTTPS addresses, GitHub repositories and folders can be recipe sources");
        if text.chars().any(|c| c.is_whitespace() || c.is_control()) {
            return Err(invalid());
        }
        let Some(url) = UrlParts::parse(text) else { return Err(invalid()) };
        if url.scheme.to_lowercase() != "https" || url.host.is_empty() {
            return Err(invalid());
        }
        let last = url.path.split('/').rfind(|s| !s.is_empty()).unwrap_or("");
        if last == "catalog.json" {
            return Ok(RecipeSource::new(RecipeSourceKind::Url, text, None, None, None));
        }
        let path = format!("{}/catalog.json", url.path.trim_end_matches('/'));
        let location = format!("{}://{}{}{}", url.scheme, url.authority, path, url.suffix);
        Ok(RecipeSource::new(RecipeSourceKind::Url, &location, None, None, None))
    }

    /// `[A-Za-z0-9][A-Za-z0-9._-]*` – an owner or repository name as Swift's pattern took it
    fn github_name(s: &str) -> bool {
        let mut chars = s.chars();
        match chars.next() {
            Some(c) if c.is_ascii_alphanumeric() => {}
            _ => return false,
        }
        chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
    }

    /// Swift's `^(?:https?://)?(?:www\.)?github\.com/(name)/(name)(?:\.git)?(?:/tree/([^/?#]+))?/?$` →
    /// (owner, repository, branch)
    fn github_url(text: &str) -> Option<(&str, &str, Option<&str>)> {
        let rest = text.strip_prefix("https://").or_else(|| text.strip_prefix("http://")).unwrap_or(text);
        let rest = rest.strip_prefix("www.").unwrap_or(rest);
        let rest = rest.strip_prefix("github.com/")?;
        let rest = rest.strip_suffix('/').unwrap_or(rest);
        let parts: Vec<&str> = rest.split('/').collect();
        let (owner, repo, branch) = match parts.as_slice() {
            [o, r] => (*o, *r, None),
            [o, r, "tree", b] => (*o, *r, Some(*b)),
            _ => return None,
        };
        if !Self::github_name(owner) || !Self::github_name(repo) {
            return None;
        }
        if let Some(b) = branch
            && (b.is_empty() || b.contains(['?', '#']))
        {
            return None;
        }
        Some((owner, repo, branch))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn source_ids_and_tags() {
        let s = RecipeSource::official();
        assert_eq!(s.id(), "github:omaflake/catalog@main");
        assert_eq!(s.tag().len(), 8);
        assert_eq!(s.tag(), RecipeSource::tag_for_key("github:omaflake/catalog@main"));
        // The retired omaflake/recipes is not official any more (plan B140)
        assert!(!RecipeSource::new(RecipeSourceKind::Github, "omaflake/recipes", None, None, None).is_official());
        assert!(s.is_official() && s.is_enabled() && !s.is_private_repository());
        let json =
            serde_json::to_string(&RecipeSource::new(RecipeSourceKind::Github, "a/b", None, Some(true), None)).unwrap();
        assert_eq!(json, r#"{"kind":"github","location":"a/b","private":true}"#);
    }
}
