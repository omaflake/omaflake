// SPDX-License-Identifier: AGPL-3.0-or-later
//! `omaf catalog` (plan B216): a catalog of one's own. `init` writes the official catalog's template (omaflake/catalog:
//! its folder template/ and its tool) into a folder with the author's name in it (`omaflake_core::catalog_template`); `keygen` makes an Ed25519 key just
//! for signing with ssh-keygen and says where it goes. Nothing here talks to the service: no VM data is involved.

use std::path::PathBuf;
use std::process::Command;

use omaflake_core::catalog_template::{self, TemplateSource};
use omaflake_core::platform::{home_dir, host_tool};
use omaflake_core::recipe_sources::RecipeRef;
use omaflake_core::vm_err;

use crate::cli::{CatalogInit, CatalogKeygen};
use crate::util::Outcome;

pub fn init(a: &CatalogInit) -> Outcome {
    let source = TemplateSource::parse(a.from.as_deref())?;
    println!("Copying the template of {} …", source.display());
    let report = catalog_template::init(&source, &a.folder, &a.author, a.name.as_deref())?;
    let folder = report.folder.display();
    let author = &a.author;
    println!("{} files written to {folder}, with {author} as the author.", report.files);
    println!();
    println!("Next:");
    println!("  1. source.toml: the catalog's name, description and homepage.");
    println!("  2. Your recipes in recipes/{author}/<platform>/<name>/ – the example is recipes/{author}/nixos/hello.");
    println!("  3. cd {folder} && python3 tools/catalog.py   (Python 3.11 or newer: checks, writes catalog.json)");
    println!("  4. Try it here: omaf sources add {folder} --first");
    println!("  5. On GitHub: a new repository, then git init, commit and push – README.md says more.");
    println!("  6. Signatures: omaf catalog keygen {author}");
    Ok(())
}

pub fn keygen(a: &CatalogKeygen) -> Outcome {
    let author = &a.author;
    if !RecipeRef::valid_name(author) {
        return Err(vm_err!("Not a valid author name: {author} – lowercase letters, digits and -").into());
    }
    let file = a.file.clone().unwrap_or_else(|| home_dir().join(".ssh").join(format!("omaflake-signing-{author}")));
    let public = PathBuf::from(format!("{}.pub", file.display()));
    if file.exists() || public.exists() {
        return Err(vm_err!(
            "{} exists already – keep using that key, or name another file with --file",
            file.display()
        )
        .into());
    }
    if let Some(parent) = file.parent().filter(|p| !p.as_os_str().is_empty()) {
        std::fs::create_dir_all(parent).map_err(|e| vm_err!("{}: {e}", parent.display()))?;
    }
    // No passphrase: the key is meant for the workflow sign, which cannot type one
    let status = Command::new(host_tool("/usr/bin/ssh-keygen"))
        .args(["-q", "-t", "ed25519", "-N", "", "-C"])
        .arg(format!("{author} omaflake signing"))
        .arg("-f")
        .arg(&file)
        .status()
        .map_err(|e| vm_err!("ssh-keygen: {e}"))?;
    if !status.success() {
        return Err(vm_err!("ssh-keygen failed").into());
    }
    let key = std::fs::read_to_string(&public).map_err(|e| vm_err!("{}: {e}", public.display()))?;
    let key = key.split_whitespace().take(2).collect::<Vec<_>>().join(" ");
    println!("The signing key of {author}: {}", file.display());
    println!("Public key (put it in your catalog's README.md):");
    println!("  {key}");
    println!();
    println!("Next:");
    println!("  1. Keep the private key safe (a password manager): omaflake knows {author} by this key from the");
    println!("     first signature it sees – a new key shows as \"other key\" until people forget the old one.");
    println!(
        "  2. On GitHub: Settings → Environments → New environment catalog-signing, with the secret SIGNING_KEY –"
    );
    println!("     the content of {}. The workflow sign then signs every push to main.", file.display());
    println!("  3. Or by hand: python3 tools/catalog.py sign {} {author} && python3 tools/catalog.py", file.display());
    Ok(())
}
