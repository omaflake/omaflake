// SPDX-License-Identifier: AGPL-3.0-or-later
//! Authors' signatures of recipes and parts (plan B211). The maintainer's decision (2026-12-16): integrity comes from
//! the content hash – while a source is trusted, what matters is that the files are what it lists; that a source can
//! claim another's authorship is the user's to judge, by choosing sources. Beside that an author *may* sign: a valid
//! signature shows as "verified" and changes nothing else.
//!
//! A signature is an OpenSSH signature (`ssh-keygen -Y sign -n omaflake`, the SSHSIG format of OpenSSH's
//! PROTOCOL.sshsig) of [`message`] – the kind, id, version and content hash of the part – made with an Ed25519 key.
//! It carries its public key; which key is an author's is learned the first time a valid signature of the author is
//! seen (and kept in `<data>/authors.json`): later signatures with another key are not "verified" until the user
//! forgets the old key (`omaf authors forget`). Not bound to a source: an author's key is the same in every source.
//!
//! Where signatures are: in a catalog `<part's folder>.sig` beside the folder (so the folder's hash does not change),
//! copied into catalog.json as the entry's `signature` (catalog v6); installed, the same file beside the installed
//! folder; in a local folder source, beside the part's folder.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256, Sha512};

use crate::file_format::{FormatFiles, write_atomic};
use crate::paths::Paths;
use omaflake_core::error::{IoContext, Result};
use omaflake_core::file_format::{FileFormat, Step};
use omaflake_core::{codes, vm_err};

/// The namespace signatures are made in (`ssh-keygen -Y sign -n omaflake`)
pub const NAMESPACE: &str = "omaflake";

/// What a signature is about: a recipe, a module, a key binding set or a look
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SignedKind {
    Recipe,
    Module,
    Keymap,
    Look,
}

impl SignedKind {
    pub fn as_str(self) -> &'static str {
        match self {
            SignedKind::Recipe => "recipe",
            SignedKind::Module => "module",
            SignedKind::Keymap => "keymap",
            SignedKind::Look => "look",
        }
    }
}

impl From<omaflake_core::parts::PartKind> for SignedKind {
    fn from(k: omaflake_core::parts::PartKind) -> Self {
        match k {
            omaflake_core::parts::PartKind::Module => SignedKind::Module,
            omaflake_core::parts::PartKind::Keymap => SignedKind::Keymap,
            omaflake_core::parts::PartKind::Look => SignedKind::Look,
        }
    }
}

/// The text an author signs (tools/catalog.py writes the same): five lines – a header, the kind, the id
/// ("<author>.<platform|look|keymap>.<name>"), the author's version (a recipe's is its content hash) and the content
/// hash (tools/catalog.py `content_hash`)
pub fn message(kind: SignedKind, id: &str, version: &str, hash: &str) -> String {
    format!("omaflake signature v1\n{}\n{id}\n{version}\n{}\n", kind.as_str(), hash.to_lowercase())
}

/// The file a part's or recipe's signature is kept in: `<folder>.sig` beside its folder
pub fn signature_file(folder: &Path) -> PathBuf {
    let mut name = folder.file_name().map(|n| n.to_os_string()).unwrap_or_default();
    name.push(".sig");
    folder.with_file_name(name)
}

/// The signature beside a folder, if there is one (at most 4 KiB)
pub fn read_signature(folder: &Path) -> Option<String> {
    let file = signature_file(folder);
    let meta = fs::metadata(&file).ok()?;
    if meta.len() > 4096 {
        return None;
    }
    fs::read_to_string(file).ok()
}

/// A public key: OpenSSH's one-line form and its fingerprint
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PublicKey {
    /// "ssh-ed25519 AAAA…"
    pub openssh: String,
    /// "SHA256:…" as `ssh-keygen -l` shows it
    pub fingerprint: String,
}

impl PublicKey {
    fn from_blob(blob: &[u8]) -> PublicKey {
        let fingerprint = omaflake_core::encoding::base64(Sha256::digest(blob)).trim_end_matches('=').to_string();
        PublicKey {
            openssh: format!("ssh-ed25519 {}", omaflake_core::encoding::base64(blob)),
            fingerprint: format!("SHA256:{fingerprint}"),
        }
    }
}

/// Reads SSH wire strings (uint32 length, bytes)
struct Wire<'a>(&'a [u8]);

impl<'a> Wire<'a> {
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        if self.0.len() < n {
            return None;
        }
        let (a, b) = self.0.split_at(n);
        self.0 = b;
        Some(a)
    }
    fn u32(&mut self) -> Option<u32> {
        self.take(4).map(|b| u32::from_be_bytes([b[0], b[1], b[2], b[3]]))
    }
    fn string(&mut self) -> Option<&'a [u8]> {
        let n = self.u32()? as usize;
        self.take(n)
    }
}

fn ssh_string(out: &mut Vec<u8>, s: &[u8]) {
    out.extend_from_slice(&(s.len() as u32).to_be_bytes());
    out.extend_from_slice(s);
}

/// Checks an armored SSH signature ("-----BEGIN SSH SIGNATURE-----") of `message` in omaflake's namespace: the
/// signer's key when it is valid. Only Ed25519 keys (what `ssh-keygen -t ed25519` makes); SHA-512 or SHA-256.
pub fn verify(armored: &str, message: &[u8]) -> Option<PublicKey> {
    let body: String = armored
        .lines()
        .map(str::trim)
        .skip_while(|l| *l != "-----BEGIN SSH SIGNATURE-----")
        .skip(1)
        .take_while(|l| *l != "-----END SSH SIGNATURE-----")
        .collect();
    let blob = omaflake_core::encoding::from_base64(&body)?;
    let mut w = Wire(&blob);
    if w.take(6)? != b"SSHSIG" || w.u32()? != 1 {
        return None;
    }
    let key_blob = w.string()?;
    let namespace = w.string()?;
    let reserved = w.string()?;
    let hash_alg = w.string()?;
    let sig_blob = w.string()?;
    if namespace != NAMESPACE.as_bytes() {
        return None;
    }
    let mut k = Wire(key_blob);
    if k.string()? != b"ssh-ed25519" {
        return None;
    }
    let key = k.string()?;
    let mut s = Wire(sig_blob);
    if s.string()? != b"ssh-ed25519" {
        return None;
    }
    let sig = s.string()?;
    if key.len() != 32 || sig.len() != 64 {
        return None;
    }
    let digest: Vec<u8> = match hash_alg {
        b"sha512" => Sha512::digest(message).to_vec(),
        b"sha256" => Sha256::digest(message).to_vec(),
        _ => return None,
    };
    let mut signed = b"SSHSIG".to_vec();
    ssh_string(&mut signed, namespace);
    ssh_string(&mut signed, reserved);
    ssh_string(&mut signed, hash_alg);
    ssh_string(&mut signed, &digest);
    aws_lc_rs::signature::UnparsedPublicKey::new(&aws_lc_rs::signature::ED25519, key).verify(&signed, sig).ok()?;
    Some(PublicKey::from_blob(key_blob))
}

/// What a signature says about a part
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Signed {
    /// Signed with the key known for its author (or the first seen, now known)
    Verified(PublicKey),
    /// A valid signature, but with another key than the one known for its author
    OtherKey(PublicKey),
}

/// One key known for an author
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuthorKey {
    /// "ssh-ed25519 AAAA…"
    pub key: String,
    pub fingerprint: String,
    /// When it was first seen
    #[serde(with = "omaflake_core::time::iso8601")]
    pub seen: omaflake_core::time::Date,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
struct AuthorsFile {
    authors: BTreeMap<String, Vec<AuthorKey>>,
}

static AUTHORS_STEPS: [Step; 1] = [|_| Ok(())];
static AUTHORS_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// The authors' keys known here (`<data>/authors.json`, schema `authors`)
#[derive(Debug, Clone)]
pub struct AuthorKeys {
    pub paths: Paths,
    /// The keys that ship with omaflake (`SHIPPED`; tests give their own)
    pub shipped: &'static [(&'static str, &'static str)],
}

/// Authors whose key ships with omaflake (the maintainer's decision, 2026-12-16): for them only this key counts – not
/// the first one seen – and it cannot be forgotten. omaflake's own entries in omaflake/catalog are signed with it by
/// the catalog's workflow `sign` (the secret OMAFLAKE_SIGNING_KEY of its environment `catalog-signing`).
/// omaflake's key: made by the maintainer on 2026-12-16 (comment omaflake-catalog), the private half only in that secret.
pub const SHIPPED: &[(&str, &str)] =
    &[("omaflake", "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIFe/XC3b4ZaVGXuothE5mk0b6NxM0Gg59mQfQhuvqRl5")];

impl AuthorKeys {
    pub const FILE_FORMAT: FileFormat = FileFormat::new("authors", "authors.json", 1, &AUTHORS_STEPS);

    pub fn new(paths: Paths) -> Self {
        AuthorKeys { paths, shipped: SHIPPED }
    }

    /// The key that ships with omaflake for `author`, if any – its key part ("ssh-ed25519 AAAA…", no comment)
    fn shipped_key(&self, author: &str) -> Option<String> {
        self.shipped
            .iter()
            .find(|(a, _)| *a == author)
            .map(|(_, k)| k.split_whitespace().take(2).collect::<Vec<_>>().join(" "))
    }

    fn file(&self) -> PathBuf {
        self.paths.root.join("authors.json")
    }

    /// Author → keys
    pub fn list(&self) -> BTreeMap<String, Vec<AuthorKey>> {
        let Ok(data) = fs::read(self.file()) else { return BTreeMap::new() };
        Self::FILE_FORMAT.decode::<AuthorsFile>(&data).map(|(f, _)| f.authors).unwrap_or_default()
    }

    fn save(&self, authors: &BTreeMap<String, Vec<AuthorKey>>) -> Result<()> {
        let file = self.file();
        if let Some(dir) = file.parent() {
            fs::create_dir_all(dir).with_path(dir)?;
        }
        Self::FILE_FORMAT.check_writable(&file)?;
        write_atomic(&file, &Self::FILE_FORMAT.encode(&AuthorsFile { authors: authors.clone() })?)
    }

    /// Checks `signature` of a part by `author`: None when there is none or it is not valid for this content; the
    /// first valid key of an author is kept as theirs
    pub fn check(
        &self,
        author: &str,
        kind: SignedKind,
        id: &str,
        version: &str,
        hash: &str,
        signature: Option<&str>,
    ) -> Option<Signed> {
        let key = verify(signature?, message(kind, id, version, hash).as_bytes())?;
        if let Some(shipped) = self.shipped_key(author) {
            return Some(if shipped == key.openssh { Signed::Verified(key) } else { Signed::OtherKey(key) });
        }
        let _guard = AUTHORS_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let mut authors = self.list();
        match authors.get(author) {
            Some(keys) if keys.iter().any(|k| k.key == key.openssh) => Some(Signed::Verified(key)),
            Some(keys) if !keys.is_empty() => Some(Signed::OtherKey(key)),
            _ => {
                authors.insert(
                    author.to_string(),
                    vec![AuthorKey {
                        key: key.openssh.clone(),
                        fingerprint: key.fingerprint.clone(),
                        seen: omaflake_core::time::Date::now(),
                    }],
                );
                // Not kept (a read-only data folder, say): still verified this time
                let _ = self.save(&authors);
                Some(Signed::Verified(key))
            }
        }
    }

    /// Forgets the keys known for an author: the next valid signature's key becomes theirs
    pub fn forget(&self, author: &str) -> Result<()> {
        if self.shipped_key(author).is_some() {
            return Err(vm_err!("The key of {author} ships with omaflake – it cannot be forgotten"));
        }
        let _guard = AUTHORS_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let mut authors = self.list();
        if authors.remove(author).is_none() {
            return Err(vm_err!(codes::NOT_FOUND, "No key is known for {author}"));
        }
        self.save(&authors)
    }
}

/// A folder's signature checked against its content (the folder's hash now): what a page shows for a part here
pub fn check_folder(
    paths: &Paths,
    author: &str,
    kind: SignedKind,
    id: &str,
    version: &str,
    folder: &Path,
) -> Option<Signed> {
    let signature = read_signature(folder)?;
    // tools/catalog.py's content hash (a recipe's catalog version is the same; omaflake's own recipe ids use another)
    let hash = crate::parts::PartStore::folder_hash(folder)?;
    let version = if kind == SignedKind::Recipe { hash.as_str() } else { version };
    AuthorKeys::new(paths.clone()).check(author, kind, id, version, &hash, Some(&signature))
}

/// Takes a catalog's signature for a folder installed before its author signed it (plan B213): installing skips what
/// is here already, so without this a recipe or part installed before 0.9.4 would never show as verified. Only when
/// the folder has no signature yet, its content is the entry's (`hash`) and the signature is valid for it. Returns
/// whether the signature was written.
#[allow(clippy::too_many_arguments)]
pub fn adopt(
    paths: &Paths,
    folder: &Path,
    author: &str,
    kind: SignedKind,
    id: &str,
    version: &str,
    hash: &str,
    signature: Option<&str>,
) -> Result<bool> {
    let Some(signature) = signature else { return Ok(false) };
    if !folder.is_dir() || signature_file(folder).exists() {
        return Ok(false);
    }
    if crate::parts::PartStore::folder_hash(folder).as_deref() != Some(hash.to_lowercase().as_str()) {
        return Ok(false);
    }
    if AuthorKeys::new(paths.clone()).check(author, kind, id, version, hash, Some(signature)).is_none() {
        return Ok(false);
    }
    keep_signature(folder, Some(signature))?;
    Ok(true)
}

/// Writes (or, with None, removes) the signature beside an installed folder
pub fn keep_signature(folder: &Path, signature: Option<&str>) -> Result<()> {
    let file = signature_file(folder);
    match signature {
        Some(s) => write_atomic(&file, s.as_bytes()),
        None if file.exists() => crate::trash::Disposal::delete(&[&file]),
        None => Ok(()),
    }
}

/// What the API says of a check
pub fn dto(signed: Option<Signed>) -> Option<omaflake_core::types::SignatureDto> {
    signed.map(|s| match s {
        Signed::Verified(k) => omaflake_core::types::SignatureDto { fingerprint: k.fingerprint, known: true },
        Signed::OtherKey(k) => omaflake_core::types::SignatureDto { fingerprint: k.fingerprint, known: false },
    })
}

/// The signature of a part or recipe here (installed, or in a local folder source), checked against its files now
pub fn of_folder(
    paths: &Paths,
    author: &str,
    kind: SignedKind,
    id: &str,
    version: &str,
    folder: &Path,
) -> Option<omaflake_core::types::SignatureDto> {
    dto(check_folder(paths, author, kind, id, version, folder))
}

/// The signature of a catalog's entry, checked against the content hash the catalog names (what installing checks)
#[allow(clippy::too_many_arguments)]
pub fn of_entry(
    paths: &Paths,
    author: &str,
    kind: SignedKind,
    id: &str,
    version: &str,
    hash: &str,
    signature: Option<&str>,
) -> Option<omaflake_core::types::SignatureDto> {
    dto(AuthorKeys::new(paths.clone()).check(author, kind, id, version, hash, signature))
}

/// `authors.list`: the keys that ship with omaflake, then every other author's known keys, by author
pub fn authors_answer(paths: &Paths) -> omaflake_core::types::AuthorsAnswer {
    let keys = AuthorKeys::new(paths.clone());
    authors_of(&keys)
}

fn authors_of(keys: &AuthorKeys) -> omaflake_core::types::AuthorsAnswer {
    use omaflake_core::types::AuthorKeyDto;
    let mut authors: Vec<AuthorKeyDto> = keys
        .shipped
        .iter()
        .filter_map(|(author, key)| {
            let blob = omaflake_core::encoding::from_base64(key.split_whitespace().nth(1)?)?;
            let k = PublicKey::from_blob(&blob);
            Some(AuthorKeyDto {
                author: author.to_string(),
                fingerprint: k.fingerprint,
                key: k.openssh,
                seen: None,
                shipped: true,
            })
        })
        .collect();
    for (author, list) in keys.list() {
        if keys.shipped_key(&author).is_some() {
            continue; // only the shipped key counts for them
        }
        authors.extend(list.into_iter().map(|k| AuthorKeyDto {
            author: author.clone(),
            fingerprint: k.fingerprint,
            key: k.key,
            seen: Some(k.seen),
            shipped: false,
        }));
    }
    omaflake_core::types::AuthorsAnswer { authors }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Made with `ssh-keygen -t ed25519 -N '' -f k` and `ssh-keygen -Y sign -n omaflake -f k m` of
    /// `message(Module, "alice.nixos.tool", "1.0.0", "ab"*32)` (a throwaway key, made for this test only)
    pub(crate) const SIGNATURE: &str = "-----BEGIN SSH SIGNATURE-----
U1NIU0lHAAAAAQAAADMAAAALc3NoLWVkMjU1MTkAAAAg3WGkWO+0WZNS0YzLlh7MlayGK1
OdnPrtZUJEPAjWGO8AAAAIb21hZmxha2UAAAAAAAAABnNoYTUxMgAAAFMAAAALc3NoLWVk
MjU1MTkAAABAUbbftG1XTpV49exwaNtK0zv6DrjaLNgZLEjmRhOTPkl27zdkZ1YlxKtoFI
jtSG08/aF1EGe4SKTnjnsAQGb0Aw==
-----END SSH SIGNATURE-----
";
    pub(crate) const KEY: &str = "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIN1hpFjvtFmTUtGMy5YezJWshitTnZz67WVCRDwI1hjv";

    fn msg() -> String {
        message(SignedKind::Module, "alice.nixos.tool", "1.0.0", &"ab".repeat(32))
    }

    #[test]
    fn verifies_what_ssh_keygen_signed() {
        let key = verify(SIGNATURE, msg().as_bytes()).expect("valid");
        assert_eq!(key.openssh, KEY);
        // as `ssh-keygen -lf` shows it
        assert_eq!(key.fingerprint, "SHA256:3QU/x0Zh6+PbRREkMCH/1ZdNJwmOY8qjnDXjbBjPemY");
        // Another content, another version, another namespace: not valid
        assert!(
            verify(SIGNATURE, message(SignedKind::Module, "alice.nixos.tool", "1.0.1", &"ab".repeat(32)).as_bytes())
                .is_none()
        );
        assert!(
            verify(SIGNATURE, message(SignedKind::Recipe, "alice.nixos.tool", "1.0.0", &"ab".repeat(32)).as_bytes())
                .is_none()
        );
        assert!(verify(&SIGNATURE.replace('A', "B"), msg().as_bytes()).is_none());
        assert!(verify("not a signature", msg().as_bytes()).is_none());
    }

    /// `SIGNATURE` with its bytes changed: the signer's key (32 bytes) starts at 33, the signature's R and S (32 each)
    /// are the last 64
    fn changed(change: impl Fn(&mut Vec<u8>)) -> String {
        let body: String = SIGNATURE.lines().filter(|l| !l.starts_with('-')).collect();
        let mut blob = omaflake_core::encoding::from_base64(&body).expect("base64");
        change(&mut blob);
        let body = omaflake_core::encoding::base64(&blob);
        format!("-----BEGIN SSH SIGNATURE-----\n{body}\n-----END SSH SIGNATURE-----\n")
    }

    /// Valid as it is; not with any one bit of the key, of R or of S changed
    #[test]
    fn a_changed_bit_is_not_valid() {
        assert!(verify(&changed(|_| ()), msg().as_bytes()).is_some());
        let len = {
            let body: String = SIGNATURE.lines().filter(|l| !l.starts_with('-')).collect();
            omaflake_core::encoding::from_base64(&body).expect("base64").len()
        };
        for at in (33..65).chain(len - 64..len) {
            for bit in 0..8 {
                assert!(verify(&changed(|b| b[at] ^= 1 << bit), msg().as_bytes()).is_none(), "byte {at}, bit {bit}");
            }
        }
    }

    /// Another author's key with this signature, and S + L (the same point, but not the one encoding RFC 8032 allows):
    /// not valid
    #[test]
    fn another_key_or_encoding_is_not_valid() {
        let other =
            omaflake_core::encoding::from_base64(SHIPPED[0].1.split(' ').nth(1).expect("a key")).expect("base64");
        assert!(
            verify(&changed(|b| b[33..65].copy_from_slice(&other[other.len() - 32..])), msg().as_bytes()).is_none()
        );
        // L, the order of the base point: 2^252 + 27742317777372353535851937790883648493, little endian
        const L: [u8; 32] = [
            0xed, 0xd3, 0xf5, 0x5c, 0x1a, 0x63, 0x12, 0x58, 0xd6, 0x9c, 0xf7, 0xa2, 0xde, 0xf9, 0xde, 0x14, 0, 0, 0, 0,
            0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0x10,
        ];
        let malleable = changed(|b| {
            let at = b.len() - 32;
            let mut carry = 0;
            for (s, l) in b[at..].iter_mut().zip(L) {
                let sum = u16::from(*s) + u16::from(l) + carry;
                *s = sum as u8;
                carry = sum >> 8;
            }
        });
        assert!(verify(&malleable, msg().as_bytes()).is_none());
    }

    #[test]
    fn the_first_key_of_an_author_is_kept() {
        let dir = tempfile::tempdir().unwrap();
        let keys = AuthorKeys::new(Paths::new(dir.path().to_path_buf(), None));
        let check = |author: &str| {
            keys.check(author, SignedKind::Module, "alice.nixos.tool", "1.0.0", &"ab".repeat(32), Some(SIGNATURE))
        };
        assert!(matches!(check("alice"), Some(Signed::Verified(_))));
        assert!(matches!(check("alice"), Some(Signed::Verified(_))));
        assert_eq!(keys.list()["alice"].len(), 1);
        // Another author's key known already: the same signature is not theirs
        let mut other = keys.list();
        let mut k = other["alice"][0].clone();
        k.key = "ssh-ed25519 AAAAother".into();
        other.insert("bob".into(), vec![k]);
        keys.save(&other).unwrap();
        assert!(matches!(check("bob"), Some(Signed::OtherKey(_))));
        keys.forget("bob").unwrap();
        assert!(matches!(check("bob"), Some(Signed::Verified(_))));
        assert!(keys.forget("carol").is_err());
        // No signature, or one of other content
        assert_eq!(keys.check("alice", SignedKind::Module, "alice.nixos.tool", "1.0.0", &"ab".repeat(32), None), None);
        assert_eq!(
            keys.check("alice", SignedKind::Module, "alice.nixos.tool", "2.0.0", &"ab".repeat(32), Some(SIGNATURE)),
            None
        );
    }

    /// A key that ships with omaflake: only it counts for its author, the first key seen does not, and it cannot be
    /// forgotten; the list shows it first
    #[test]
    fn a_shipped_key_is_the_only_one_for_its_author() {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::new(dir.path().to_path_buf(), None);
        let check = |keys: &AuthorKeys| {
            keys.check("omaflake", SignedKind::Module, "alice.nixos.tool", "1.0.0", &"ab".repeat(32), Some(SIGNATURE))
        };
        static RIGHT: [(&str, &str); 1] = [(
            "omaflake",
            concat!(
                "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIN1hpFjvtFmTUtGMy5YezJWshitTnZz67WVCRDwI1hjv",
                " omaflake-catalog"
            ),
        )];
        static WRONG: [(&str, &str); 1] =
            [("omaflake", "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIOtherOtherOtherOtherOtherOtherOtherOther")];
        let right = AuthorKeys { paths: paths.clone(), shipped: &RIGHT };
        assert!(matches!(check(&right), Some(Signed::Verified(_))));
        assert!(right.list().is_empty(), "nothing kept for a shipped author");
        assert!(right.forget("omaflake").is_err());
        let wrong = AuthorKeys { paths, shipped: &WRONG };
        assert!(matches!(check(&wrong), Some(Signed::OtherKey(_))));
        assert!(wrong.list().is_empty(), "the first key seen does not become theirs");
        let answer = authors_of(&right);
        assert_eq!(answer.authors.len(), 1);
        assert_eq!(answer.authors[0].fingerprint, "SHA256:3QU/x0Zh6+PbRREkMCH/1ZdNJwmOY8qjnDXjbBjPemY");
        assert!(answer.authors[0].shipped && answer.authors[0].seen.is_none());
    }

    #[test]
    fn signature_file_is_beside_the_folder() {
        assert_eq!(
            signature_file(Path::new("/d/modules/alice.nixos.tool")),
            Path::new("/d/modules/alice.nixos.tool.sig")
        );
    }
}
