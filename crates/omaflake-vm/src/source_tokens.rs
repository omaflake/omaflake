// SPDX-License-Identifier: AGPL-3.0-or-later
//! Fine-grained GitHub tokens of private recipe sources (RecipeSources.swift `SourceTokens`) – never in config.json.
//!
//! - **macOS:** the login Keychain (`security-framework`, generic password, service `SourceTokens::SERVICE`, account =
//!   `RecipeSource::id`, label "omaflake recipe source <name>").
//! - **Linux:** the Secret Service over D-Bus (GNOME Keyring, KWallet, KeePassXC …; `kernoid-crypt`)
//!   with the same service and account as attributes and the same label. When none is reachable – a server, an SSH
//!   session without a desktop – the token goes to `$XDG_CONFIG_HOME/omaflake/tokens.json` (default `~/.config`; the
//!   file 0600, its folder 0700), **unencrypted**; where it was put is returned, so the caller can say so.
//!   The same file notes which accounts are in the keyring – never what is stored there: with no keyring reachable, one
//!   that is there is told from none at all. A token in the file always counts before the keyring's.
//!
//! The system store is a trait (`SecretStore`), so tests run against a fake and a temporary file, never the user's
//! Keychain or keyring.

use crate::file_format::FormatFiles;
use crate::recipe_sources::LocalSource;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use omaflake_core::codes;
use omaflake_core::error::{Error, IoContext, Result};
use omaflake_core::file_format::{FileFormat, Step};
use omaflake_core::recipe_sources::RecipeSource;
use omaflake_core::vm_err;

/// Where a token was put
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TokenPlace {
    /// The login Keychain (macOS)
    Keychain,
    /// The desktop's keyring through the Secret Service (Linux)
    Keyring,
    /// tokens.json – no keyring was reachable
    File(PathBuf),
}

impl TokenPlace {
    /// What to tell the user beside "added": only the file needs a word
    pub fn note(&self) -> Option<String> {
        match self {
            TokenPlace::File(path) => {
                Some(format!("The token is stored unencrypted in {} – no keyring", path.display()))
            }
            _ => None,
        }
    }
}

/// Why a system store could not do something
#[derive(Debug)]
pub enum StoreError {
    /// No store reachable (no session bus, no Secret Service, no answer): the file takes over
    Unavailable,
    /// It is locked and stayed so, or the person refused
    Locked,
    /// The store answered with another error
    Failed(Error),
}

/// What to do about a secret that is there but cannot be read now
fn locked() -> Error {
    if cfg!(target_os = "macos") {
        vm_err!(
            codes::PREREQUISITE,
            "The Keychain is locked, or omaflake may not read its item – unlock it or allow it in the dialog, then try again"
        )
    } else {
        vm_err!(codes::PREREQUISITE, "The keyring is locked – unlock it, then try again")
    }
}

/// The same about one that was to be removed: it is still there
fn not_removed() -> Error {
    if cfg!(target_os = "macos") {
        vm_err!(
            codes::PREREQUISITE,
            "Not removed – the Keychain is locked, or omaflake may not change its item. Unlock it or allow it in the dialog, then try again"
        )
    } else {
        vm_err!(codes::PREREQUISITE, "Not removed – the keyring is locked. Unlock it, then try again")
    }
}

/// What to do about a secret noted in a keyring that cannot be reached
fn unreachable() -> Error {
    vm_err!(
        codes::PREREQUISITE,
        "This password or token was put in the keyring, which cannot be reached now – try again in your desktop session, after omaf service stop if omaflake was started outside it. If that keyring is gone for good: omaf credentials forget-keyring"
    )
}

/// The same about one that was to be removed
fn unreachable_not_removed() -> Error {
    vm_err!(
        codes::PREREQUISITE,
        "Not removed – it was put in the keyring, which cannot be reached now. Try again in your desktop session, after omaf service stop if omaflake was started outside it. If that keyring is gone for good: omaf credentials forget-keyring"
    )
}

/// The same about one that was to be replaced: the new one does not go to the file beside it
fn unreachable_not_stored() -> Error {
    vm_err!(
        codes::PREREQUISITE,
        "Not stored – the password or token it replaces was put in the keyring, which cannot be reached now. Try again in your desktop session, after omaf service stop if omaflake was started outside it. If that keyring is gone for good: omaf credentials forget-keyring"
    )
}

/// What came of removing a secret
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Removed {
    /// It is gone, or there was none
    Gone,
    /// None was found, but the system store did not answer: one an older omaflake put there would still be there
    NotFound,
}

impl Removed {
    /// What to tell the user beside "removed"
    pub fn note(self) -> Option<&'static str> {
        match self {
            Removed::Gone => None,
            Removed::NotFound if cfg!(target_os = "macos") => Some(
                "No stored password or token was found, but the Keychain cannot be reached: one kept there is still there, under a name that starts with “omaflake”",
            ),
            Removed::NotFound => Some(
                "No stored password or token was found, but the keyring cannot be reached: one kept there is still there, under a name that starts with “omaflake”",
            ),
        }
    }
}

/// A system store for secrets – the Keychain or the Secret Service (a fake in tests)
pub trait SecretStore {
    /// Where a token stored here is
    fn place(&self) -> TokenPlace;
    fn get(&self, account: &str) -> std::result::Result<Option<String>, StoreError>;
    /// Whether there is an item – without reading the secret (no prompt)
    fn has(&self, account: &str) -> std::result::Result<bool, StoreError>;
    fn set(&self, account: &str, label: &str, token: &str) -> std::result::Result<(), StoreError>;
    fn delete(&self, account: &str) -> std::result::Result<(), StoreError>;
}

// MARK: The file

/// v2: `keyring`
static TOKENS_STEPS: [Step; 2] = [|_| Ok(()), |_| Ok(())];

/// tokens.json: `{"$schema": …/tokens/v2.json, "tokens": {"<account>": "<token>"}, "keyring": ["<account>"]}`
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
struct TokensFile {
    #[serde(default)]
    tokens: BTreeMap<String, String>,
    /// The accounts whose secret was put, or seen, in the keyring
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    keyring: BTreeSet<String>,
}

impl TokensFile {
    fn token(&self, account: &str) -> Option<&String> {
        self.tokens.get(account).filter(|t| !t.is_empty())
    }
}

/// The file tokens go to without a keyring, and that notes what is in one
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TokenFile {
    pub path: PathBuf,
}

impl TokenFile {
    /// Schema `tokens` (plan B114); version 1 is the first
    pub const FILE_FORMAT: FileFormat = FileFormat::new("tokens", "tokens.json", 1, &TOKENS_STEPS);

    /// `$XDG_CONFIG_HOME/omaflake/tokens.json`, `~/.config/…` without it (a relative one is ignored, as the XDG spec says)
    pub fn standard() -> TokenFile {
        Self::under(std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from), &crate::platform::home_dir())
    }

    pub fn under(config_home: Option<PathBuf>, home: &Path) -> TokenFile {
        let config = config_home.filter(|c| c.is_absolute()).unwrap_or_else(|| home.join(".config"));
        TokenFile { path: config.join("omaflake").join("tokens.json") }
    }

    fn read(&self) -> Result<TokensFile> {
        match std::fs::read(&self.path) {
            Ok(data) => Ok(Self::FILE_FORMAT.decode(&data)?.0),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(TokensFile::default()),
            Err(e) => Err(e).with_path(&self.path),
        }
    }

    /// Changes the file; it goes once it holds nothing. One change at a time, also across processes: the service and
    /// a command beside it both write here.
    fn change(&self, change: impl Fn(&mut TokensFile)) -> Result<()> {
        let changed = || -> Result<Option<TokensFile>> {
            let before = self.read()?;
            let mut after = before.clone();
            change(&mut after);
            Ok((after != before).then_some(after))
        };
        if changed()?.is_none() {
            return Ok(());
        }
        let dir = self.path.parent().unwrap_or_else(|| Path::new("."));
        let _lock = Self::lock(dir)?;
        match changed()? {
            None => Ok(()),
            Some(file) if file == TokensFile::default() => {
                std::fs::remove_file(&self.path).with_path(&self.path)?;
                let _ = std::fs::remove_dir(dir); // only an empty one
                Ok(())
            }
            Some(file) => self.write(dir, &file),
        }
    }

    /// The folder, made when it is not there, locked until the file returned is dropped
    fn lock(dir: &Path) -> Result<std::fs::File> {
        use std::os::unix::fs::{DirBuilderExt, MetadataExt};
        loop {
            if !dir.exists() {
                std::fs::DirBuilder::new().recursive(true).mode(0o700).create(dir).with_path(dir)?;
            }
            let lock = match std::fs::File::open(dir) {
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
                opened => opened.with_path(dir)?,
            };
            lock.lock().with_path(dir)?;
            // Whoever had it before may have removed the folder with its last entry
            let held = lock.metadata().with_path(dir)?.ino();
            if std::fs::metadata(dir).is_ok_and(|now| now.ino() == held) {
                return Ok(lock);
            }
        }
    }

    fn write(&self, dir: &Path, file: &TokensFile) -> Result<()> {
        use std::io::Write;
        use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
        Self::FILE_FORMAT.check_writable(&self.path)?;
        let data = Self::FILE_FORMAT.encode(file)?;
        // Written 0600 from the start (a temporary file next to it, then renamed)
        let tmp = dir.join(format!(".tokens.json.tmp-{}", std::process::id()));
        {
            let _ = std::fs::remove_file(&tmp);
            let mut f =
                std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&tmp).with_path(&tmp)?;
            f.write_all(&data).with_path(&tmp)?;
        }
        std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600)).with_path(&tmp)?;
        std::fs::rename(&tmp, &self.path).with_path(&self.path)
    }

    /// Keeps the account's token here
    pub fn set(&self, account: &str, token: &str) -> Result<()> {
        self.change(|f| {
            f.tokens.insert(account.to_string(), token.to_string());
            f.keyring.remove(account);
        })
    }

    /// Removes the account's token and its note
    pub fn delete(&self, account: &str) -> Result<()> {
        self.change(|f| {
            f.tokens.remove(account);
            f.keyring.remove(account);
        })
    }

    /// Notes that the account's secret is in the keyring, or no longer
    fn note(&self, account: &str, there: bool) -> Result<()> {
        self.change(|f| {
            if there {
                f.keyring.insert(account.to_string());
            } else {
                f.keyring.remove(account);
            }
        })
    }

    /// The keyring took the account's secret: the note, and no token here any more
    fn moved_to_keyring(&self, account: &str) -> Result<()> {
        self.change(|f| {
            f.tokens.remove(account);
            f.keyring.insert(account.to_string());
        })
    }
}

// MARK: Store and file together

/// A system store, with the file as the fallback where there is one (Linux)
pub struct Tokens {
    pub store: Box<dyn SecretStore>,
    pub file: Option<TokenFile>,
}

impl Tokens {
    /// This computer's: the Keychain on macOS; the Secret Service, else tokens.json, on Linux
    pub fn system() -> Tokens {
        #[cfg(target_os = "macos")]
        {
            Tokens { store: Box::new(keychain::Keychain), file: None }
        }
        #[cfg(target_os = "linux")]
        {
            Tokens { store: Box::new(secret_service_store::SecretServiceStore), file: Some(TokenFile::standard()) }
        }
        #[cfg(not(any(target_os = "macos", target_os = "linux")))]
        {
            Tokens { store: Box::new(NoStore), file: Some(TokenFile::standard()) }
        }
    }

    pub fn token(&self, source: &RecipeSource) -> Result<Option<String>> {
        self.get_account(&source.id())
    }

    pub fn has(&self, source: &RecipeSource) -> bool {
        self.has_account(&source.id())
    }

    /// Stores the token (None or "" removes it) and says where it went (None: removed), see `set_account`
    pub fn set(&self, token: Option<&str>, source: &RecipeSource) -> Result<Option<TokenPlace>> {
        self.set_account(&source.id(), &format!("omaflake recipe source {}", source.display_name()), token)
    }

    /// Any secret by its account (a source's ID, `credential:<id>` – plan B137). None: there is none; one in a store that
    /// stayed locked, or noted in a keyring that cannot be reached, is an error that says what to do.
    pub fn get_account(&self, account: &str) -> Result<Option<String>> {
        let file = self.file.as_ref().map(TokenFile::read).transpose();
        if let Ok(Some(token)) = file.as_ref().map(|f| f.as_ref().and_then(|f| f.token(account))) {
            return Ok(Some(token.clone()));
        }
        match self.store.get(account) {
            Ok(Some(token)) => {
                self.seen(account, true);
                Ok(Some(token))
            }
            Ok(None) => {
                file?;
                self.seen(account, false);
                Ok(None)
            }
            Err(StoreError::Locked) => {
                self.seen(account, true);
                Err(locked())
            }
            Err(StoreError::Failed(e)) => Err(e),
            Err(StoreError::Unavailable) if file?.is_some_and(|f| f.keyring.contains(account)) => Err(unreachable()),
            Err(StoreError::Unavailable) => Ok(None),
        }
    }

    pub fn has_account(&self, account: &str) -> bool {
        let file = self.file.as_ref().and_then(|f| f.read().ok()).unwrap_or_default();
        if file.token(account).is_some() {
            return true;
        }
        match self.store.has(account) {
            Ok(there) => {
                self.seen(account, there);
                there
            }
            Err(_) => file.keyring.contains(account),
        }
    }

    /// The store answered: the note says what it said (an item of an older omaflake has none yet, one removed in another
    /// program still has one). What was asked for does not fail with it.
    fn seen(&self, account: &str, there: bool) {
        if let Some(file) = &self.file {
            let _ = file.note(account, there);
        }
    }

    /// Stores a secret under `account` (None or "" removes it, see `remove_account`). An older one is replaced where the
    /// new one goes and removed from the other place only once that one is kept – when storing fails, the old one still
    /// counts. With the old one in a keyring that cannot be reached, nothing is stored.
    pub fn set_account(&self, account: &str, label: &str, token: Option<&str>) -> Result<Option<TokenPlace>> {
        let Some(token) = token.filter(|t| !t.is_empty()) else {
            return self.remove_account(account).map(|_| None);
        };
        // Noted before it is stored: ended between the two, omaflake looks for one too many, not one too few
        let before = self.store.has(account);
        let noted = match (&before, &self.file) {
            (Ok(there), Some(file)) => {
                file.note(account, true)?;
                *there
            }
            (Err(_), Some(file)) => file.read()?.keyring.contains(account),
            (_, None) => false,
        };
        let stored = self.store.set(account, label, token);
        if let (Err(_), Ok(false), Some(file)) = (&stored, &before, &self.file) {
            file.note(account, false)?;
        }
        match stored {
            Ok(()) => {
                if let Some(file) = &self.file {
                    file.moved_to_keyring(account)?;
                }
                Ok(Some(self.store.place()))
            }
            Err(StoreError::Locked) => Err(vm_err!("The keyring was not unlocked – the token was not stored")),
            Err(StoreError::Failed(e)) => Err(e),
            Err(StoreError::Unavailable) if noted => Err(unreachable_not_stored()),
            Err(StoreError::Unavailable) => {
                let file = self.file.as_ref().ok_or_else(|| Error::unsupported("Storing a token (no keychain)"))?;
                file.set(account, token)?;
                Ok(Some(TokenPlace::File(file.path.clone())))
            }
        }
    }

    /// Removes a secret from the store and the file; an error means it is still there. The note goes last: ended before,
    /// omaflake looks for it once more.
    pub fn remove_account(&self, account: &str) -> Result<Removed> {
        match self.store.delete(account) {
            Ok(()) => {
                if let Some(file) = &self.file {
                    file.delete(account)?;
                }
                Ok(Removed::Gone)
            }
            Err(StoreError::Locked) => {
                self.seen(account, true);
                Err(not_removed())
            }
            Err(StoreError::Failed(e)) => Err(e),
            Err(StoreError::Unavailable) => {
                let Some(file) = &self.file else { return Ok(Removed::NotFound) };
                let kept = file.read()?;
                if kept.keyring.contains(account) {
                    return Err(unreachable_not_removed());
                }
                file.delete(account)?;
                Ok(if kept.token(account).is_some() { Removed::Gone } else { Removed::NotFound })
            }
        }
    }

    /// Forgets what was noted in a keyring that is gone for good, and says how many it were: from then on omaflake works
    /// as without one. Whatever is in that keyring stays there, and is found again should it come back.
    pub fn forget_keyring(&self) -> Result<usize> {
        let Some(file) = &self.file else { return Ok(0) };
        let noted = file.read()?.keyring;
        let Some(one) = noted.first() else { return Ok(0) };
        if self.store.has(one).is_ok() {
            return Err(vm_err!("The keyring can be reached – nothing was forgotten"));
        }
        file.change(|f| f.keyring.retain(|a| !noted.contains(a)))?;
        Ok(noted.len())
    }
}

/// No system store (neither macOS nor Linux): every token goes to the file
#[cfg(not(any(target_os = "macos", target_os = "linux")))]
struct NoStore;

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
impl SecretStore for NoStore {
    fn place(&self) -> TokenPlace {
        TokenPlace::Keyring
    }
    fn get(&self, _: &str) -> std::result::Result<Option<String>, StoreError> {
        Err(StoreError::Unavailable)
    }
    fn has(&self, _: &str) -> std::result::Result<bool, StoreError> {
        Err(StoreError::Unavailable)
    }
    fn set(&self, _: &str, _: &str, _: &str) -> std::result::Result<(), StoreError> {
        Err(StoreError::Unavailable)
    }
    fn delete(&self, _: &str) -> std::result::Result<(), StoreError> {
        Err(StoreError::Unavailable)
    }
}

/// The tokens of this computer's store – what the CLI and the core API use
pub enum SourceTokens {}

impl SourceTokens {
    pub const SERVICE: &'static str = "app.omaflake.recipe-source";

    /// The stored token; None: there is none. A store that stayed locked is an error.
    pub fn token(source: &RecipeSource) -> Result<Option<String>> {
        Tokens::system().token(source)
    }

    /// A token is stored for this source. Reads only the item's attributes, not the secret: no Keychain prompt, also
    /// for an item another program (an older omaflake) wrote.
    pub fn has(source: &RecipeSource) -> bool {
        Tokens::system().has(source)
    }

    /// Stores the token (None or "" removes it); where it went (`TokenPlace::note` says when it is a file)
    pub fn set(token: Option<&str>, source: &RecipeSource) -> Result<Option<TokenPlace>> {
        Tokens::system().set(token, source)
    }

    /// Removes the token, see `Tokens::remove_account`
    pub fn remove(source: &RecipeSource) -> Result<Removed> {
        Tokens::system().remove_account(&source.id())
    }
}

// MARK: macOS

/// Plan B204: a newly built omaf (ad hoc signed: a new signature) reading a Keychain item makes macOS ask in a dialog
/// whether it may – until someone answers, the read waits and nothing says why. A read that takes longer than
/// `KEYCHAIN_PATIENCE` says so: through the hook the service sets (a message in every client), else on standard error.
#[cfg(target_os = "macos")]
pub mod keychain_wait {
    use std::sync::Mutex;
    use std::sync::mpsc::{self, RecvTimeoutError};
    use std::time::Duration;

    pub const KEYCHAIN_PATIENCE: Duration = Duration::from_secs(3);
    pub const WAITING: &str =
        "Waiting for the Keychain – macOS asks whether omaflake may read its item; answer its dialog";

    type Hook = Box<dyn Fn() + Send + Sync>;
    static HOOK: Mutex<Option<Hook>> = Mutex::new(None);

    /// What says that a read waits (the service: a message to its clients)
    pub fn set_hook(hook: impl Fn() + Send + Sync + 'static) {
        if let Ok(mut h) = HOOK.lock() {
            *h = Some(Box::new(hook));
        }
    }

    fn say() {
        match HOOK.lock().ok().as_ref().and_then(|h| h.as_ref()) {
            Some(hook) => hook(),
            None => eprintln!("omaf: {WAITING}"),
        }
    }

    /// Runs `read`; when it takes longer than `KEYCHAIN_PATIENCE`, says why it waits
    pub fn watch<T>(read: impl FnOnce() -> T) -> T {
        let (done, wait) = mpsc::channel::<()>();
        std::thread::spawn(move || {
            if matches!(wait.recv_timeout(KEYCHAIN_PATIENCE), Err(RecvTimeoutError::Timeout)) {
                say();
            }
        });
        let result = read();
        let _ = done.send(());
        result
    }
}

#[cfg(target_os = "macos")]
mod keychain {
    use super::{SecretStore, SourceTokens, StoreError, TokenPlace};
    use omaflake_core::vm_err;

    pub struct Keychain;

    /// errSecItemNotFound
    const NOT_FOUND: i32 = -25300;
    /// errSecNotAvailable, errSecNoSuchKeychain, errSecNoDefaultKeychain
    const NO_KEYCHAIN: [i32; 3] = [-25291, -25294, -25307];
    /// errSecUserCanceled, errSecAuthFailed, errSecInteractionNotAllowed (over SSH), errSecInteractionRequired
    const REFUSED: [i32; 4] = [-128, -25293, -25308, -25315];

    /// Why an item was not read or removed; None: there is no such item
    fn refusal(code: i32) -> Option<StoreError> {
        match code {
            NOT_FOUND => None,
            code if NO_KEYCHAIN.contains(&code) => Some(StoreError::Unavailable),
            code if REFUSED.contains(&code) => Some(StoreError::Locked),
            code => Some(StoreError::Failed(vm_err!("The Keychain answered with an error ({})", code))),
        }
    }

    #[cfg(test)]
    #[test]
    fn a_locked_keychain_is_not_an_empty_one() {
        assert!(refusal(-25300).is_none());
        assert!(matches!(refusal(-25307), Some(StoreError::Unavailable)));
        for code in REFUSED {
            assert!(matches!(refusal(code), Some(StoreError::Locked)), "{code}");
        }
        assert!(matches!(refusal(-50), Some(StoreError::Failed(e)) if e.message().contains("-50")));
    }

    impl SecretStore for Keychain {
        fn place(&self) -> TokenPlace {
            TokenPlace::Keychain
        }

        fn get(&self, account: &str) -> Result<Option<String>, StoreError> {
            let read = super::keychain_wait::watch(|| {
                security_framework::passwords::get_generic_password(SourceTokens::SERVICE, account)
            });
            match read {
                Ok(data) => Ok(String::from_utf8(data).ok()),
                Err(e) => refusal(e.code()).map_or(Ok(None), Err),
            }
        }

        fn has(&self, account: &str) -> Result<bool, StoreError> {
            use security_framework::item::{ItemClass, ItemSearchOptions, Limit};
            Ok(ItemSearchOptions::new()
                .class(ItemClass::generic_password())
                .service(SourceTokens::SERVICE)
                .account(account)
                .load_attributes(true)
                .limit(Limit::Max(1))
                .search()
                .is_ok_and(|found| !found.is_empty()))
        }

        fn set(&self, account: &str, label: &str, token: &str) -> Result<(), StoreError> {
            use security_framework::item::{ItemClass, ItemSearchOptions, ItemUpdateOptions, update_item};
            super::keychain_wait::watch(|| {
                security_framework::passwords::set_generic_password(SourceTokens::SERVICE, account, token.as_bytes())
            })
            .map_err(|e| match refusal(e.code()) {
                Some(StoreError::Locked) => StoreError::Locked,
                _ => StoreError::Failed(vm_err!("Cannot store the token in the Keychain ({})", e.code())),
            })?;
            // Its name in Keychain Access, apart: with the password it would be what an older item is looked for by, and
            // one that had another name would not be found. The password is stored whatever comes of it.
            let mut item = ItemSearchOptions::new();
            item.class(ItemClass::generic_password()).service(SourceTokens::SERVICE).account(account);
            let _ = update_item(&item, ItemUpdateOptions::new().set_label(label));
            Ok(())
        }

        fn delete(&self, account: &str) -> Result<(), StoreError> {
            super::keychain_wait::watch(|| {
                security_framework::passwords::delete_generic_password(SourceTokens::SERVICE, account)
            })
            .or_else(|e| refusal(e.code()).map_or(Ok(()), Err))
        }
    }
}

// MARK: Linux

#[cfg(target_os = "linux")]
mod secret_service_store {
    use std::collections::BTreeMap;
    use std::sync::mpsc;
    use std::time::Duration;

    use kernoid_crypt::keystore::{Error as KeyringError, secret_service::Secrets};

    use super::{SecretStore, SourceTokens, StoreError, TokenPlace};

    /// The Secret Service of the session bus. Every call runs on its own thread with a time limit: a keyring that never
    /// answers is treated as none.
    pub struct SecretServiceStore;

    /// Reading: a few seconds; storing may wait for the user to unlock the keyring – longer than a service that does not
    /// answer takes to be given up (30 s), so past it the user was asked
    const READ: Duration = Duration::from_secs(5);
    const WRITE: Duration = Duration::from_secs(60);

    /// What omaflake's items are found by – not `keystore::get`'s, whose account is `username`: items kept since 0.4
    /// have to stay readable
    fn attributes(account: &str) -> BTreeMap<String, String> {
        let pairs = [("service", SourceTokens::SERVICE), ("account", account)];
        pairs.into_iter().map(|(name, value)| (name.to_string(), value.to_string())).collect()
    }

    /// A session bus can be there at all: an address, or the systemd user bus socket
    fn session_bus() -> bool {
        std::env::var_os("DBUS_SESSION_BUS_ADDRESS").is_some_and(|a| !a.is_empty())
            || std::env::var_os("XDG_RUNTIME_DIR")
                .is_some_and(|d| !d.is_empty() && std::path::Path::new(&d).join("bus").exists())
    }

    /// A keyring that stayed locked or refused is an answer: the token must not go to the file instead. Anything else – no
    /// service, no session, no collection – is as if there were no keyring.
    pub(super) fn mapped(e: KeyringError) -> StoreError {
        match e {
            KeyringError::Refused(_) => StoreError::Locked,
            _ => StoreError::Unavailable,
        }
    }

    fn run<T: Send + 'static>(
        limit: Duration,
        f: impl FnOnce(&mut Secrets) -> Result<T, KeyringError> + Send + 'static,
    ) -> Result<T, StoreError> {
        if !session_bus() {
            return Err(StoreError::Unavailable);
        }
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let result = Secrets::open().and_then(|mut secrets| f(&mut secrets));
            let _ = tx.send(result);
        });
        match rx.recv_timeout(limit) {
            Ok(result) => result.map_err(mapped),
            Err(_) if limit == WRITE => Err(StoreError::Locked),
            Err(_) => Err(StoreError::Unavailable),
        }
    }

    impl SecretStore for SecretServiceStore {
        fn place(&self) -> TokenPlace {
            TokenPlace::Keyring
        }

        fn get(&self, account: &str) -> Result<Option<String>, StoreError> {
            let item = attributes(account);
            match run(READ, move |secrets| secrets.get(&item)) {
                Ok(secret) => Ok(secret.and_then(|s| String::from_utf8(s).ok())),
                // No answer in time, but it is there: the desktop still asks to unlock it
                Err(StoreError::Unavailable) if matches!(self.has(account), Ok(true)) => Err(StoreError::Locked),
                Err(e) => Err(e),
            }
        }

        fn has(&self, account: &str) -> Result<bool, StoreError> {
            let item = attributes(account);
            run(READ, move |secrets| secrets.has(&item))
        }

        fn set(&self, account: &str, label: &str, token: &str) -> Result<(), StoreError> {
            let (item, label, token) = (attributes(account), label.to_string(), token.to_string());
            run(WRITE, move |secrets| secrets.set(&label, &item, token.as_bytes()))
        }

        fn delete(&self, account: &str) -> Result<(), StoreError> {
            let item = attributes(account);
            // May ask to unlock it, as storing does
            match run(WRITE, move |secrets| secrets.delete(&item)) {
                Err(StoreError::Unavailable) if matches!(self.has(account), Ok(true)) => Err(StoreError::Locked),
                done => done,
            }
        }
    }

    #[cfg(test)]
    #[test]
    fn only_a_refusal_is_an_answer() {
        assert!(matches!(mapped(KeyringError::Refused("locked".into())), StoreError::Locked));
        assert!(matches!(mapped(KeyringError::Unreachable("no bus".into())), StoreError::Unavailable));
        assert!(matches!(mapped(KeyringError::Other("no collection".into())), StoreError::Unavailable));
    }
}

/// The JSON object of tokens.json, for the schema test
#[cfg(test)]
pub(crate) fn sample_file() -> Vec<u8> {
    let mut tokens = BTreeMap::new();
    tokens.insert("github:o/r".to_string(), "t".to_string());
    let keyring = BTreeSet::from(["credential:c".to_string()]);
    TokenFile::FILE_FORMAT.encode(&TokensFile { tokens, keyring }).unwrap()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;
    use std::cell::RefCell;
    use std::collections::HashMap;
    use std::os::unix::fs::PermissionsExt;

    /// A keyring in memory; `reachable` false = no Secret Service, `locked` = the user does not unlock it
    struct Fake {
        reachable: bool,
        locked: bool,
        items: RefCell<HashMap<String, (String, String)>>,
    }

    impl Fake {
        fn new(reachable: bool) -> Fake {
            Fake { reachable, locked: false, items: RefCell::new(HashMap::new()) }
        }
        fn up(&self) -> std::result::Result<(), StoreError> {
            if self.reachable { Ok(()) } else { Err(StoreError::Unavailable) }
        }
    }

    impl SecretStore for std::rc::Rc<Fake> {
        fn place(&self) -> TokenPlace {
            TokenPlace::Keyring
        }
        fn get(&self, account: &str) -> std::result::Result<Option<String>, StoreError> {
            self.up()?;
            match self.items.borrow().get(account) {
                Some(_) if self.locked => Err(StoreError::Locked),
                item => Ok(item.map(|i| i.1.clone())),
            }
        }
        fn has(&self, account: &str) -> std::result::Result<bool, StoreError> {
            self.up()?;
            Ok(self.items.borrow().contains_key(account))
        }
        fn set(&self, account: &str, label: &str, token: &str) -> std::result::Result<(), StoreError> {
            self.up()?;
            if self.locked {
                return Err(StoreError::Locked);
            }
            self.items.borrow_mut().insert(account.into(), (label.into(), token.into()));
            Ok(())
        }
        fn delete(&self, account: &str) -> std::result::Result<(), StoreError> {
            self.up()?;
            if self.locked && self.items.borrow().contains_key(account) {
                return Err(StoreError::Locked);
            }
            self.items.borrow_mut().remove(account);
            Ok(())
        }
    }

    fn source() -> RecipeSource {
        RecipeSource::parse("https://github.com/someone/private-recipes", true).unwrap()
    }

    fn tokens(fake: &std::rc::Rc<Fake>, dir: &Path) -> Tokens {
        Tokens { store: Box::new(fake.clone()), file: Some(TokenFile::under(Some(dir.to_path_buf()), dir)) }
    }

    #[test]
    fn the_keyring_first() {
        let dir = tempfile::tempdir().unwrap();
        let fake = std::rc::Rc::new(Fake::new(true));
        let t = tokens(&fake, dir.path());
        let s = source();
        assert!(!t.has(&s) && t.token(&s).unwrap().is_none());
        assert_eq!(t.set(Some("ghp_x"), &s).unwrap(), Some(TokenPlace::Keyring));
        assert!(t.has(&s));
        assert_eq!(t.token(&s).unwrap().as_deref(), Some("ghp_x"));
        let items = fake.items.borrow();
        let (label, _) = &items[&s.id()];
        assert_eq!(label, &format!("omaflake recipe source {}", s.display_name()));
        drop(items);
        // The file only notes where it is
        let written = std::fs::read_to_string(dir.path().join("omaflake/tokens.json")).unwrap();
        assert!(written.contains(&s.id()) && !written.contains("ghp_x"), "{written}");
        assert_eq!(t.set(None, &s).unwrap(), None);
        assert!(!t.has(&s) && fake.items.borrow().is_empty());
        assert!(!dir.path().join("omaflake/tokens.json").exists());
    }

    #[test]
    fn without_a_keyring_a_private_file() {
        let dir = tempfile::tempdir().unwrap();
        let fake = std::rc::Rc::new(Fake::new(false));
        let t = tokens(&fake, dir.path());
        let s = source();
        let file = dir.path().join("omaflake/tokens.json");
        let place = t.set(Some("ghp_y"), &s).unwrap().unwrap();
        assert_eq!(place, TokenPlace::File(file.clone()));
        assert!(place.note().unwrap().contains("unencrypted"), "{:?}", place.note());
        assert_eq!(std::fs::metadata(&file).unwrap().permissions().mode() & 0o777, 0o600);
        assert_eq!(std::fs::metadata(file.parent().unwrap()).unwrap().permissions().mode() & 0o777, 0o700);
        assert!(t.has(&s));
        assert_eq!(t.token(&s).unwrap().as_deref(), Some("ghp_y"));
        let written: Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
        assert_eq!(written["$schema"], "https://omaflake.dev/schema/tokens/v2.json");
        assert_eq!(written["tokens"][s.id()], "ghp_y");
        // another source's token stays when one is removed; the file goes with the last
        let other = RecipeSource::parse("https://github.com/someone/more", true).unwrap();
        t.set(Some("ghp_z"), &other).unwrap();
        t.set(None, &s).unwrap();
        assert!(!t.has(&s) && t.has(&other));
        t.set(None, &other).unwrap();
        assert!(!file.exists());
    }

    /// Who does not unlock the keyring has not agreed to a token anyone can read in a file
    #[test]
    fn a_locked_keyring_writes_no_file() {
        let dir = tempfile::tempdir().unwrap();
        let fake = std::rc::Rc::new(Fake { locked: true, ..Fake::new(true) });
        let t = tokens(&fake, dir.path());
        let s = source();
        let error = t.set(Some("ghp_x"), &s).unwrap_err();
        assert!(error.message().contains("not unlocked"), "{error}");
        assert!(!t.has(&s) && t.token(&s).unwrap().is_none());
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
    }

    /// "None stored" would send the user to set a password that is there
    #[test]
    fn a_locked_keyring_is_not_an_empty_one() {
        let dir = tempfile::tempdir().unwrap();
        let (kept, other) = (source(), RecipeSource::parse("https://github.com/someone/more", true).unwrap());
        let items = RefCell::new(HashMap::from([(kept.id(), (String::new(), "ghp_x".to_string()))]));
        let fake = std::rc::Rc::new(Fake { locked: true, items, ..Fake::new(true) });
        let t = tokens(&fake, dir.path());
        assert!(t.has(&kept));
        let error = t.token(&kept).unwrap_err();
        assert!(error.message().contains("is locked") && error.message().contains("unlock it"), "{error}");
        assert_eq!(error.code(), Some(codes::PREREQUISITE));
        assert_eq!(t.token(&other).unwrap(), None);
        // One in the file is read all the same
        t.file.as_ref().unwrap().set(&kept.id(), "ghp_file").unwrap();
        assert_eq!(t.token(&kept).unwrap().as_deref(), Some("ghp_file"));
    }

    /// "Removed" is said only of what is gone; once unlocked, it goes
    #[test]
    fn a_locked_keyring_keeps_what_was_to_be_removed() {
        let dir = tempfile::tempdir().unwrap();
        let s = source();
        let items = || RefCell::new(HashMap::from([(source().id(), (String::new(), "ghp_x".to_string()))]));
        let locked = std::rc::Rc::new(Fake { locked: true, items: items(), ..Fake::new(true) });
        let error = tokens(&locked, dir.path()).set(None, &s).unwrap_err();
        assert!(error.message().starts_with("Not removed") && error.message().contains("try again"), "{error}");
        assert!(tokens(&locked, dir.path()).has(&s));
        // What is not there needs no unlocking
        let other = RecipeSource::parse("https://github.com/someone/more", true).unwrap();
        tokens(&locked, dir.path()).set(None, &other).unwrap();
        let open = std::rc::Rc::new(Fake { items: items(), ..Fake::new(true) });
        let t = tokens(&open, dir.path());
        t.set(None, &s).unwrap();
        assert!(!t.has(&s));
    }

    /// The old one counts until the new one is kept
    #[test]
    fn a_token_that_is_not_stored_leaves_the_old_one() {
        let dir = tempfile::tempdir().unwrap();
        let s = source();
        tokens(&std::rc::Rc::new(Fake::new(false)), dir.path()).set(Some("old"), &s).unwrap();
        let locked = std::rc::Rc::new(Fake { locked: true, ..Fake::new(true) });
        let t = tokens(&locked, dir.path());
        assert!(t.set(Some("new"), &s).is_err());
        assert_eq!(t.token(&s).unwrap().as_deref(), Some("old"));
    }

    /// A token moves out of the file once the keyring is there (stored again)
    #[test]
    fn never_in_both() {
        let dir = tempfile::tempdir().unwrap();
        let s = source();
        let off = std::rc::Rc::new(Fake::new(false));
        tokens(&off, dir.path()).set(Some("old"), &s).unwrap();
        let on = std::rc::Rc::new(Fake::new(true));
        let t = tokens(&on, dir.path());
        assert_eq!(t.token(&s).unwrap().as_deref(), Some("old"));
        assert_eq!(t.set(Some("new"), &s).unwrap(), Some(TokenPlace::Keyring));
        assert!(t.file.as_ref().unwrap().read().unwrap().tokens.is_empty());
        assert_eq!(t.token(&s).unwrap().as_deref(), Some("new"));
    }

    fn there(token: &str) -> std::rc::Rc<Fake> {
        let items = RefCell::new(HashMap::from([(source().id(), (String::new(), token.to_string()))]));
        std::rc::Rc::new(Fake { items, ..Fake::new(true) })
    }

    fn away() -> std::rc::Rc<Fake> {
        std::rc::Rc::new(Fake::new(false))
    }

    fn noted(t: &Tokens) -> bool {
        t.file.as_ref().unwrap().read().unwrap().keyring.contains(&source().id())
    }

    /// One noted in a keyring that cannot be reached is neither missing nor removed, and gets no second one beside it
    #[test]
    fn an_unreachable_keyring_is_not_none() {
        let dir = tempfile::tempdir().unwrap();
        let s = source();
        let keyring = std::rc::Rc::new(Fake::new(true));
        tokens(&keyring, dir.path()).set(Some("ghp_x"), &s).unwrap();
        let written = || std::fs::read(dir.path().join("omaflake/tokens.json")).unwrap();
        let before = written();
        let t = tokens(&away(), dir.path());
        assert!(t.has(&s));
        for (error, start) in [
            (t.token(&s).unwrap_err(), "This password or token was put in the keyring"),
            (t.set(Some("new"), &s).unwrap_err(), "Not stored"),
            (t.set(None, &s).unwrap_err(), "Not removed"),
        ] {
            assert!(error.message().starts_with(start) && error.message().contains("cannot be reached"), "{error}");
            assert!(error.message().contains("desktop session"), "{error}");
            assert_eq!(error.code(), Some(codes::PREREQUISITE));
        }
        assert_eq!(written(), before);
        // Another one is none of its business
        let other = RecipeSource::parse("https://github.com/someone/more", true).unwrap();
        assert!(matches!(t.set(Some("ghp_z"), &other).unwrap(), Some(TokenPlace::File(_))));
        assert_eq!(t.remove_account(&other.id()).unwrap(), Removed::Gone);
        // Back in the desktop session all is as it was
        let t = tokens(&keyring, dir.path());
        assert_eq!(t.token(&s).unwrap().as_deref(), Some("ghp_x"));
        t.set(None, &s).unwrap();
        assert!(!t.has(&s) && !noted(&t));
    }

    /// An older omaflake's item is noted when it is seen; until then "removed" is said with a reservation
    #[test]
    fn an_older_item_is_noted_when_seen() {
        let dir = tempfile::tempdir().unwrap();
        let s = source();
        let off = tokens(&away(), dir.path());
        assert_eq!(off.token(&s).unwrap(), None);
        let removed = off.remove_account(&s.id()).unwrap();
        assert_eq!(removed, Removed::NotFound);
        assert!(removed.note().unwrap().contains("still there"));
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
        // Seen by asking for it, reading it, and by a keyring that stays locked
        let look: [fn(&Tokens) -> bool; 2] = [|t| t.has(&source()), |t| t.token(&source()).unwrap().is_some()];
        for look in look {
            let dir = tempfile::tempdir().unwrap();
            let t = tokens(&there("ghp_x"), dir.path());
            assert!(!noted(&t) && look(&t) && noted(&t));
        }
        let locked = std::rc::Rc::new(Fake { locked: true, items: there("ghp_x").items.clone(), ..Fake::new(true) });
        let t = tokens(&locked, dir.path());
        assert!(t.remove_account(&s.id()).is_err() && noted(&t));
        assert!(off.remove_account(&s.id()).is_err());
    }

    /// Ended between the note and the keyring, or between the keyring and the file: nothing is lost, and the note goes
    /// once the keyring answers
    #[test]
    fn a_note_left_behind_does_no_harm() {
        let s = source();
        // Noted, never stored – the file's token still counts, with the keyring and without
        let dir = tempfile::tempdir().unwrap();
        let t = tokens(&away(), dir.path());
        t.set(Some("old"), &s).unwrap();
        t.file.as_ref().unwrap().note(&s.id(), true).unwrap();
        assert_eq!(t.token(&s).unwrap().as_deref(), Some("old"));
        assert!(t.set(None, &s).is_err(), "it may be in the keyring as well");
        assert_eq!(t.token(&s).unwrap().as_deref(), Some("old"));
        let t = tokens(&std::rc::Rc::new(Fake::new(true)), dir.path());
        assert_eq!(t.token(&s).unwrap().as_deref(), Some("old"));
        assert_eq!(t.remove_account(&s.id()).unwrap(), Removed::Gone);
        assert!(!t.has(&s) && !noted(&t));
        // Stored, the file's token not removed yet: the new one was never confirmed, the old one counts; removing gets both
        let dir = tempfile::tempdir().unwrap();
        tokens(&away(), dir.path()).set(Some("old"), &s).unwrap();
        let keyring = there("new");
        let t = tokens(&keyring, dir.path());
        t.file.as_ref().unwrap().note(&s.id(), true).unwrap();
        assert_eq!(t.token(&s).unwrap().as_deref(), Some("old"));
        t.set(None, &s).unwrap();
        assert!(keyring.items.borrow().is_empty() && !t.has(&s));
        // Removed, the note still there: the keyring says there is none, and the note goes
        let dir = tempfile::tempdir().unwrap();
        let t = tokens(&std::rc::Rc::new(Fake::new(true)), dir.path());
        t.file.as_ref().unwrap().note(&s.id(), true).unwrap();
        assert_eq!(t.token(&s).unwrap(), None);
        assert!(!noted(&t));
        t.file.as_ref().unwrap().note(&s.id(), true).unwrap();
        assert!(!t.has(&s) && !noted(&t));
    }

    /// The way out when the keyring is gone for good; should it come back, what is in it does not count before the new one
    #[test]
    fn a_lost_keyring_can_be_forgotten() {
        let dir = tempfile::tempdir().unwrap();
        let s = source();
        let keyring = std::rc::Rc::new(Fake::new(true));
        let on = tokens(&keyring, dir.path());
        assert_eq!(on.forget_keyring().unwrap(), 0);
        on.set(Some("old"), &s).unwrap();
        assert!(on.forget_keyring().unwrap_err().message().contains("can be reached"));
        assert!(noted(&on));
        let off = tokens(&away(), dir.path());
        assert_eq!(off.forget_keyring().unwrap(), 1);
        assert_eq!(off.token(&s).unwrap(), None);
        assert_eq!(off.remove_account(&s.id()).unwrap(), Removed::NotFound);
        assert!(matches!(off.set(Some("new"), &s).unwrap(), Some(TokenPlace::File(_))));
        assert_eq!(on.token(&s).unwrap().as_deref(), Some("new"));
        on.set(None, &s).unwrap();
        assert!(keyring.items.borrow().is_empty());
    }

    /// Version 1 is read, and written as version 2 with the first change
    #[test]
    fn an_older_file_is_brought_up_to_date() {
        let dir = tempfile::tempdir().unwrap();
        let file = TokenFile::under(Some(dir.path().to_path_buf()), dir.path());
        std::fs::create_dir_all(file.path.parent().unwrap()).unwrap();
        let v1 = br#"{"$schema":"https://omaflake.dev/schema/tokens/v1.json","tokens":{"a":"1"}}"#;
        std::fs::write(&file.path, v1).unwrap();
        let t = Tokens { store: Box::new(away()), file: Some(file.clone()) };
        assert_eq!(t.get_account("a").unwrap().as_deref(), Some("1"));
        assert_eq!(std::fs::read(&file.path).unwrap(), v1);
        file.note("b", true).unwrap();
        let written: Value = serde_json::from_slice(&std::fs::read(&file.path).unwrap()).unwrap();
        assert_eq!(written["$schema"], "https://omaflake.dev/schema/tokens/v2.json");
        assert_eq!((&written["tokens"]["a"], &written["keyring"][0]), (&Value::from("1"), &Value::from("b")));
    }

    /// Reading notes too, so several write at once: none loses what another wrote
    #[test]
    fn changes_at_once_do_not_undo_each_other() {
        let dir = tempfile::tempdir().unwrap();
        let file = TokenFile::under(Some(dir.path().to_path_buf()), dir.path());
        std::thread::scope(|scope| {
            for i in 0..8 {
                let file = &file;
                scope.spawn(move || {
                    for _ in 0..20 {
                        file.set(&format!("gone{i}"), "x").unwrap();
                        file.delete(&format!("gone{i}")).unwrap();
                    }
                    file.set(&format!("token{i}"), "x").unwrap();
                    file.note(&format!("note{i}"), true).unwrap();
                });
            }
        });
        let kept = file.read().unwrap();
        assert_eq!((kept.tokens.len(), kept.keyring.len()), (8, 8));
    }

    /// A file that cannot be read may hold it: not "none"
    #[test]
    fn a_damaged_file_is_not_an_empty_one() {
        let dir = tempfile::tempdir().unwrap();
        let file = TokenFile::under(Some(dir.path().to_path_buf()), dir.path());
        std::fs::create_dir_all(file.path.parent().unwrap()).unwrap();
        std::fs::write(&file.path, "{").unwrap();
        assert!(tokens(&away(), dir.path()).token(&source()).is_err());
        assert_eq!(tokens(&there("x"), dir.path()).token(&source()).unwrap().as_deref(), Some("x"));
    }

    #[test]
    fn the_files_place() {
        let home = Path::new("/home/u");
        assert_eq!(TokenFile::under(None, home).path, Path::new("/home/u/.config/omaflake/tokens.json"));
        assert_eq!(TokenFile::under(Some("rel".into()), home).path, Path::new("/home/u/.config/omaflake/tokens.json"));
        assert_eq!(TokenFile::under(Some("/x".into()), home).path, Path::new("/x/omaflake/tokens.json"));
    }

    /// A newer tokens.json (a newer omaflake's) is not overwritten
    #[test]
    fn a_newer_file_stays() {
        let dir = tempfile::tempdir().unwrap();
        let file = TokenFile::under(Some(dir.path().to_path_buf()), dir.path());
        std::fs::create_dir_all(file.path.parent().unwrap()).unwrap();
        std::fs::write(&file.path, br#"{"$schema":"https://omaflake.dev/schema/tokens/v9.json","tokens":{}}"#).unwrap();
        assert!(file.set("a", "b").is_err());
    }
}
