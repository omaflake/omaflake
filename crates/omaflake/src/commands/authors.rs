// SPDX-License-Identifier: AGPL-3.0-or-later
//! `omaf authors` (plan B211): the keys known for the authors of recipes and parts. The first valid signature of an
//! author makes its key theirs; signatures with that key show as "verified", with another key as "other key". When
//! an author changes their key, forget the old one: the next valid signature's key becomes theirs.

use omaflake_core::Paths;
use omaflake_core::signing::{SignedKind, of_entry, of_folder};
use omaflake_sdk::types::SignatureDto;
use serde_json::json;

use super::service;
use crate::util::{Env, Outcome, pad};

/// What a list line adds for a signature: "  ✔ verified", "  ⚠ other key", or nothing
pub fn mark(signature: Option<&SignatureDto>) -> &'static str {
    match signature {
        Some(s) if s.known => "  ✔ verified",
        Some(_) => "  ⚠ other key",
        None => "",
    }
}

/// A recipe's mark (plan B211): as `mark`, and "  ⚠ unverified" for one without a signature unless the setting
/// `allowUnverifiedAuthors` is on
pub fn recipe_mark(mark: &'static str, allow_unverified: bool) -> &'static str {
    if mark.is_empty() && !allow_unverified { "  ⚠ unverified" } else { mark }
}

/// The mark of a part or recipe here (its folder's signature against its files now)
pub fn folder_mark(
    paths: &Paths,
    author: &str,
    kind: SignedKind,
    id: &str,
    version: &str,
    folder: &std::path::Path,
) -> &'static str {
    mark(of_folder(paths, author, kind, id, version, folder).as_ref())
}

/// The mark of a catalog's entry
#[allow(clippy::too_many_arguments)]
pub fn entry_mark(
    paths: &Paths,
    author: &str,
    kind: SignedKind,
    id: &str,
    version: &str,
    hash: &str,
    signature: Option<&str>,
) -> &'static str {
    mark(of_entry(paths, author, kind, id, version, hash, signature).as_ref())
}

pub fn list() -> Outcome {
    let env = Env::new();
    let answer = omaflake_core::signing::authors_answer(&env.paths);
    for a in &answer.authors {
        let when = match a.seen {
            _ if a.shipped => "ships with omaflake".to_string(),
            Some(seen) => format!("first seen {}", omaflake_sdk::time::local(seen, "%Y-%m-%d")),
            None => String::new(),
        };
        println!("  {}{}  {when}", pad(&a.author, 20), a.fingerprint);
    }
    if answer.authors.is_empty() {
        println!("(no author's key yet – the first valid signature of an author makes its key theirs)");
    }
    Ok(())
}

pub fn forget(author: &str) -> Outcome {
    service::rpc("authors.forget", json!({"author": author}))?;
    println!("Forgot the keys of {author} – the next valid signature's key becomes theirs.");
    Ok(())
}
